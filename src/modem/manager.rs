use crate::db::queries::upsert_sim;
use crate::error::AppError;
use crate::modem::detector::detect_modems;
use crate::modem::Modem;
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::{RwLock, broadcast};
use tracing::{debug, error, info, warn};

#[derive(Debug, Clone)]
pub enum ModemEvent {
    Ring { iccid: String, caller: Option<String> },
    Connected { iccid: String },
    Disconnected { iccid: String },
    Signal { iccid: String, rssi: String },
}

#[derive(Clone)]
pub struct ModemManager {
    inner: Arc<RwLock<ModemManagerInner>>,
    db_pool: PgPool,
    port_glob: String,
    pub sip_registrar: crate::sip::server::SipRegistrar,
    pub broadcast_tx: broadcast::Sender<ModemEvent>,
}

struct ModemManagerInner {
    modems: HashMap<String, Modem>,
    pending_ports: Vec<String>,
    iccid_cache: HashMap<String, String>,
    /// Ports that currently have an active incoming call (prevents duplicate INVITEs per ring cycle)
    active_calls: HashSet<String>,
}

impl ModemManager {
    pub fn new(db_pool: PgPool, port_glob: String, sip_registrar: crate::sip::server::SipRegistrar) -> Self {
        let (tx, _) = broadcast::channel(100);
        Self {
            inner: Arc::new(RwLock::new(ModemManagerInner {
                modems: HashMap::new(),
                pending_ports: Vec::new(),
                iccid_cache: HashMap::new(),
                active_calls: HashSet::new(),
            })),
            db_pool,
            port_glob,
            sip_registrar,
            broadcast_tx: tx,
        }
    }

    pub async fn modem_count(&self) -> usize {
        self.inner.read().await.modems.len()
    }

    pub async fn get_modems(&self) -> Vec<Modem> {
        self.inner.read().await.modems.values().cloned().collect()
    }
    pub async fn get_first_available_iccid(&self) -> Option<String> {
        self.inner.read().await.iccid_cache.values().next().cloned()
    }

    #[tracing::instrument(skip(self), name = "modem_poll")]
    pub async fn poll_and_update(&self) -> Result<(), AppError> {
        let detected_ports = detect_modems(&self.port_glob)?;

        // ── 1. Remove modems that are no longer physically present ───────────
        {
            let mut inner = self.inner.write().await;
            let gone: Vec<String> = inner
                .modems
                .keys()
                .filter(|p| !detected_ports.contains(p))
                .cloned()
                .collect();
            for port in gone {
                info!("❌ SIM DISCONNECTED | Port: {} removed", port);
                inner.modems.remove(&port);
                inner.iccid_cache.remove(&port);
            }
        }

        // ── 2. Probe any port not yet fully identified ────────────────────────
        for port in detected_ports {
            let needs_action = {
                let inner = self.inner.read().await;
                !inner.pending_ports.contains(&port) && !inner.iccid_cache.contains_key(&port)
            };

            if !needs_action {
                continue;
            }

            {
                let mut inner = self.inner.write().await;
                inner.pending_ports.push(port.clone());
            }

            let manager = self.clone();
            let port_clone = port.clone();
            tokio::spawn(async move {
                match manager.initialize_modem_task(port_clone.clone()).await {
                    Ok(()) => debug!("Init task done for {}", port_clone),
                    Err(_) => {}
                }
                let mut inner = manager.inner.write().await;
                inner.pending_ports.retain(|p| p != &port_clone);
            });
        }

        Ok(())
    }

    async fn initialize_modem_task(&self, port: String) -> Result<(), AppError> {
        let _ = upsert_sim(
            &self.db_pool,
            &port,
            None,
            None,
            None,
            "Initializing...",
            None,
        )
        .await;

        // Reuse existing handle if we opened this port in a prior attempt.
        let modem = {
            let inner = self.inner.read().await;
            inner.modems.get(&port).cloned()
        };

        let modem = match modem {
            Some(m) => {
                debug!("Reusing modem handle for {}", port);
                m
            }
            None => {
                debug!("Opening new modem handle for {}", port);
                let m = Modem::new(port.clone()).await?;

                if !m.probe().await {
                    // warn!("Port {} did not respond to AT probe — will retry next poll", port);
                    let _ = upsert_sim(&self.db_pool, &port, None, None, None, "No Response", None)
                        .await;
                    return Err(AppError::ModemError(format!(
                        "Port {} did not respond to AT probe",
                        port
                    )));
                }


                if let Err(e) = m.setup().await {
                    warn!("Modem {} setup errors (continuing): {}", port, e);
                }

                // Store handle so future retries reuse the open port.
                // Note: sync_sms_all will NOT touch this port until it appears
                // in iccid_cache — so concurrent SMS syncing won't interfere
                // with the ICCID retrieval happening below.
                {
                    let mut inner = self.inner.write().await;
                    inner.modems.insert(port.clone(), m.clone());
                }
                m
            }
        };

        // ── SIM status ────────────────────────────────────────────────────────
        let sim_status = modem
            .check_sim_status()
            .await
            .unwrap_or_else(|_| "Error (Comm Failed)".to_string());

        // info!("Modem {} SIM status: {}", port, sim_status);

        if sim_status != "Ready" {
            let _ = upsert_sim(&self.db_pool, &port, None, None, None, &sim_status, None).await;
            return Ok(());
        }

        // ── Identity retrieval ────────────────────────────────────────────────
        let iccid = modem.get_iccid().await.unwrap_or(None);
        let phone_number = modem.get_phone_number().await.unwrap_or(None);
        let imsi = if iccid.is_none() && phone_number.is_none() {
             modem.get_imsi().await.unwrap_or(None)
        } else { None };

        // Composite Identity: Use ICCID first, then Phone, then IMSI
        let best_id = iccid.clone()
            .or_else(|| phone_number.clone())
            .or_else(|| imsi.clone());

        let final_status = if best_id.is_some() { "Ready" } else { "Ready (Unidentified)" };
        
        let _ = upsert_sim(
            &self.db_pool,
            &port,
            iccid.as_deref(),
            phone_number.as_deref(),
            imsi.as_deref(),
            final_status,
            None,
        )
        .await;

        // Inside initialize_modem_task
        if let Some(id) = best_id {
            let mut inner = self.inner.write().await;

            // Check if another port already has this SIM registered
            let duplicate = inner
                .iccid_cache
                .iter()
                .find(|(p, existing_id)| **existing_id == id && *p != &port)
                .map(|(p, _)| p.clone());

            if let Some(existing_port) = duplicate {
                info!("🔗 Dynamically pairing PCUI audio port {} with primary modem {}", port, existing_port);
                
                // Pair them without removing from the active manager, so we still hear RING events on both!
                // Update this modem status first
                if let Some(this_modem) = inner.modems.get_mut(&port) {
                    this_modem.is_pcui = true;
                }
                
                // Then link it to the primary modem
                if let Some(this_modem_clone) = inner.modems.get(&port).map(|m| m.clone()) {
                    if let Some(primary_modem) = inner.modems.get_mut(&existing_port) {
                        let mut pcui_lock = primary_modem.pcui_modem.lock().unwrap();
                        *pcui_lock = Some(Box::new(this_modem_clone));
                    }
                }
            }

            // Always register the port in the identity cache
            inner.iccid_cache.insert(port.clone(), id.clone());
            info!("🚀 Modem {} is identified and bridged (ID: {})", port, id);
        }
        Ok(())
    }

    pub async fn send_sms_by_iccid(&self, iccid: &str, to: &str, body: &str) -> Result<(), AppError> {
        let modem = {
            let inner = self.inner.read().await;
            let port_name = inner.iccid_cache.iter()
                .find(|(_, id)| *id == iccid)
                .map(|(port, _)| port.clone());

            port_name.and_then(|p| inner.modems.get(&p).cloned())
        };

        if let Some(m) = modem {
            m.send_sms(to, body).await
        } else {
            Err(AppError::ModemError(format!("SIM with ICCID {} is not currently connected", iccid)))
        }
    }

    pub async fn send_ussd_by_iccid(&self, iccid: &str, code: &str) -> Result<String, AppError> {
        let inner = self.inner.read().await;
        let port = inner.iccid_cache.iter()
            .find(|(_, id)| *id == iccid)
            .map(|(p, _)| p.clone());

        if let Some(p) = port {
            if let Some(m) = inner.modems.get(&p) {
                return m.send_ussd(code).await;
            }
        }
        Err(AppError::ModemError("SIM not found".into()))
    }

    pub async fn send_raw_at_command(&self, iccid: &str, command: &str) -> Result<String, AppError> {
        let inner = self.inner.read().await;
        
        let port = inner.iccid_cache.iter()
            .find(|(_, id)| *id == iccid)
            .map(|(p, _)| p.clone());
            
        if let Some(p) = port {
            if let Some(m) = inner.modems.get(&p) {
                return m.send_command(command).await;
            }
        }
        Err(AppError::ModemError("SIM not found".into()))
    }

    pub async fn answer_call_by_iccid(&self, iccid: &str) -> Result<(), AppError> {
        let inner = self.inner.read().await;
        // BUG FIX: Must route ATA to the PRIMARY command port, not the PCUI audio port.
        // Previously this found any port matching the ICCID, which could be the PCUI port.
        let port = inner.iccid_cache.iter()
            .find(|(p, id)| {
                if *id != iccid { return false; }
                if let Some(m) = inner.modems.get(*p) {
                    return !m.is_pcui;
                }
                false
            })
            .map(|(p, _)| p.clone());

        if let Some(p) = port {
            if let Some(m) = inner.modems.get(&p) {
                info!("📞 [HARDWARE] Answering call on primary port {}", p);
                let resp = m.send_command("ATA").await?;
                if resp.contains("OK") || resp.contains("CONNECT") {
                    return Ok(());
                } else {
                    return Err(AppError::ModemError(format!("ATA failed: {}", resp)));
                }
            }
        }
        Err(AppError::ModemError("Primary SIM port not found".into()))
    }

    pub async fn hangup_call_by_iccid(&self, iccid: &str) -> Result<(), AppError> {
        let inner = self.inner.read().await;
        let port = inner.iccid_cache.iter()
            .find(|(_, id)| *id == iccid)
            .map(|(p, _)| p.clone());

        if let Some(p) = port {
            if let Some(m) = inner.modems.get(&p) {
                return m.hangup_call().await;
            }
        }
        Err(AppError::ModemError("SIM not found or disconnected".into()))
    }

    pub async fn hangup_all(&self) -> Result<(), AppError> {
        let inner = self.inner.read().await;
        for (port, modem) in inner.modems.iter() {
            if !modem.is_pcui {
                debug!("📡 [HARDWARE] Resetting port {} with ATH", port);
                // ATH is the universal "Hang up and reset" command
                let _ = modem.send_command("ATH").await;
            }
        }
        Ok(())
    }

    /// Wait for the remote party to answer an outbound call.
    /// Uses the broadcast channel so it doesn't race with check_for_events
    /// which is consuming bytes from the serial port every 100ms.
    pub async fn wait_for_call_connected(&self, iccid: &str, timeout_secs: u64) -> bool {
        let mut rx = self.broadcast_tx.subscribe();
        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(timeout_secs);

        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                warn!("⏰ [CALL] wait_for_call_connected timed out for {}", iccid);
                return false;
            }

            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Ok(ModemEvent::Connected { iccid: ev_iccid })) if ev_iccid == iccid => {
                    info!("📞 [CALL] Remote party answered — Connected event received for {}", iccid);
                    return true;
                }
                Ok(Ok(ModemEvent::Disconnected { iccid: ev_iccid })) if ev_iccid == iccid => {
                    info!("📵 [CALL] Remote party rejected/busy for {}", iccid);
                    return false;
                }
                Ok(Err(_)) => {
                    // Channel lagged or closed
                    return false;
                }
                Err(_) => {
                    // Timeout
                    return false;
                }
                _ => {
                    // Other events (RING from a different SIM, signal, etc.) — keep waiting
                    continue;
                }
            }
        }
    }


    pub async fn dial_by_iccid(&self, iccid: &str, number: &str) -> Result<(), AppError> {
        let inner = self.inner.read().await;
        
        // Find the primary port (not PCUI) for this SIM
        let port = inner.iccid_cache.iter()
            .find(|(p, id)| {
                if *id != iccid { return false; }
                if let Some(m) = inner.modems.get(*p) {
                    return !m.is_pcui;
                }
                false
            })
            .map(|(p, _)| p.clone());

        if let Some(p) = port {
            if let Some(m) = inner.modems.get(&p) {
                info!("📡 [HARDWARE] Sending dial command to primary port {}", p);
                return m.dial(number).await;
            }
        }
        Err(AppError::ModemError("Primary SIM port not found for dialing".into()))
    }

    pub async fn get_modem_by_iccid(&self, iccid: &str) -> Result<Modem, AppError> {
        let inner = self.inner.read().await;
        let port = inner.iccid_cache.iter()
            .find(|(_, id)| *id == iccid)
            .map(|(p, _)| p.clone());

        if let Some(p) = port {
            if let Some(m) = inner.modems.get(&p) {
                return Ok(m.clone());
            }
        }
        Err(AppError::ModemError("SIM not found".into()))
    }

    pub async fn sync_sms_all(&self) -> Result<(), AppError> {
        // Read both maps in one lock acquisition to get a consistent view.
        let (modems, iccid_cache) = {
            let inner = self.inner.read().await;
            (inner.modems.clone(), inner.iccid_cache.clone())
        };

        for (port, modem) in modems {
            if !iccid_cache.contains_key(&port) {
                debug!("Skipping SMS sync on {} — not yet fully identified", port);
                continue;
            }

            let status = modem.check_sim_status().await.unwrap_or_default();
            if status != "Ready" {
                debug!("Skipping SMS sync on {} — status: {}", port, status);
                continue;
            }

            match modem.list_messages().await {
                Ok(messages) if messages.is_empty() => {}
                Ok(messages) => {
                    info!("Modem {} has {} message(s) to sync", port, messages.len());

                    let sim = match crate::db::queries::get_sim_by_port(&self.db_pool, &port).await
                    {
                        Ok(Some(s)) => s,
                        Ok(None) => {
                            warn!("Modem {} has messages but no DB record — skipping", port);
                            continue;
                        }
                        Err(e) => {
                            error!("DB lookup failed for {}: {}", port, e);
                            continue;
                        }
                    };

                    for msg in messages {
                        let decoded_body = if is_hex_encoded_ucs2(&msg.body) {
                            decode_ucs2_hex(&msg.body)
                        } else {
                            msg.body.clone()
                        };

                        info!("📩 INCOMING SMS | Port: {} | From: {} | Body: {}", port, msg.sender, decoded_body);
                        let result = crate::db::queries::create_sms(
                            &self.db_pool,
                            sim.id,
                            "Inbound",
                            &msg.sender,
                            &decoded_body,
                            Some(&msg.timestamp),
                            "Received",
                        )
                        .await;
                        if result.is_ok() {
                            let _ = modem.delete_message(msg.id).await;
                        }
                    }
                }
                Err(e) => error!("Failed to list messages on {}: {}", port, e),
            }
        }

        Ok(())
    }

    pub async fn send_sms(&self, sim_id: uuid::Uuid, to: &str, body: &str) -> Result<(), AppError> {
        let sim_record = crate::db::queries::get_sim(&self.db_pool, sim_id)
            .await?
            .ok_or_else(|| AppError::Config("SIM not found in DB".into()))?;

        let iccid = sim_record.iccid.ok_or_else(|| AppError::Config("SIM has no ICCID".into()))?;

        let modem = {
            let inner = self.inner.read().await;
            let port = inner.iccid_cache.iter()
                .find(|(_, id)| **id == iccid)
                .map(|(p, _)| p.clone());

            port.and_then(|p| inner.modems.get(&p).cloned())
        };

        if let Some(m) = modem {
            m.send_sms(to, body).await
        } else {
            Err(AppError::ModemError("Modem not physically connected".into()))
        }
    }

    pub async fn check_for_events(&self) {
        // BUG FIX: Collect snapshot of modems and release lock immediately.
        // Previously the read-lock was held for the entire loop, blocking
        // initialize_modem_task which needs a write-lock to complete.
        let modems_snapshot: Vec<(String, Modem)> = {
            let inner = self.inner.read().await;
            inner.modems.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        };

        for (port, modem) in &modems_snapshot {
            let mut buf = [0u8; 1024];
            let n = {
                if let Ok(mut p) = modem.port.try_lock() {
                    p.read(&mut buf).unwrap_or(0)
                } else {
                    0
                }
            };

            if n == 0 { continue; }

            let raw_response = String::from_utf8_lossy(&buf[..n]);
            
            for line in raw_response.lines() {
                let line = line.trim();
                if line.is_empty() { continue; }

                info!("📡 [RAW EVENT] {}: {}", port, line);

                let mut handled_as_event = false;

                if line.contains("^CCALLSTATE:") {
                    handled_as_event = true;
                    let parts: Vec<&str> = line.split(',').collect();
                    if parts.len() >= 2 {
                        let state = parts[1].trim();
                        let status_text = match state {
                            "0" => "Initiating/Dialing",
                            "1" => "Ringing (Alerting)",
                            "2" => "Incoming Call",
                            "3" => "Connected (Active)",
                            "4" => "Disconnecting",
                            "5" => "On Hold",
                            "6" => "Waiting",
                            _ => "Unknown",
                        };
                        info!("📞 [CALL STATE] {}: {}", port, status_text);

                        // Broadcast Connected event so wait_for_call_connected can unblock
                        if state == "3" {
                            let inner = self.inner.read().await;
                            if let Some(iccid) = inner.iccid_cache.get(port) {
                                let _ = self.broadcast_tx.send(ModemEvent::Connected { iccid: iccid.clone() });
                            }
                        }
                        // State 4/6 = call ending
                        if state == "4" || state == "6" {
                            let inner = self.inner.read().await;
                            if let Some(iccid) = inner.iccid_cache.get(port) {
                                let _ = self.broadcast_tx.send(ModemEvent::Disconnected { iccid: iccid.clone() });
                            }
                        }
                    }
                }

                // Also detect generic CONNECT (some modems use this instead of ^CCALLSTATE)
                if line == "CONNECT" || line.starts_with("CONNECT ") {
                    handled_as_event = true;
                    let inner = self.inner.read().await;
                    if let Some(iccid) = inner.iccid_cache.get(port) {
                        info!("📞 [CALL] CONNECT on {}", port);
                        let _ = self.broadcast_tx.send(ModemEvent::Connected { iccid: iccid.clone() });
                    }
                }

                if line.contains("^RSSI:") {
                    handled_as_event = true;
                    // info!("📶 [SIGNAL] {} strength: {}", port, line);
                }
                
                if line.contains("^MODE:") {
                    handled_as_event = true;
                    info!("🌐 [NETWORK] {} mode changed: {}", port, line);
                }

                // BUG FIX: Deduplicate RING events per port.
                if line.contains("RING") || line.contains("+CLIP:") {
                    handled_as_event = true;
                    let caller_num = extract_number(line);

                    // Check if this port is already in an active call
                    let already_alerting = {
                        let inner = self.inner.read().await;
                        inner.active_calls.contains(port)
                    };

                    if line.contains("+CLIP:") {
                        // CLIP always carries the real caller number — use it to update
                        if let Some(num) = &caller_num {
                            info!("📞 [CALL] Caller Number: {}", num);
                        }
                    }

                    if !already_alerting {
                        info!("🔔 [CALL] NEW incoming call on {} — triggering SIP INVITE", port);

                        // Mark this port as actively ringing
                        {
                            let mut inner = self.inner.write().await;
                            inner.active_calls.insert(port.clone());
                        }

                        let registrar = self.sip_registrar.clone();
                        let port_clone = port.to_string();
                        let manager_clone = self.clone();
                        let caller_num_clone = caller_num.clone();
                        tokio::spawn(async move {
                            let mut attempts = 0;
                            loop {
                                let inner = manager_clone.inner.read().await;
                                match inner.iccid_cache.get(&port_clone) {
                                    Some(iccid) => {
                                        let iccid_clone = iccid.clone();
                                        drop(inner);
                                        registrar.trigger_incoming_call(&iccid_clone, caller_num_clone.as_deref()).await;
                                        break;
                                    }
                                    None => {
                                        attempts += 1;
                                        if attempts >= 10 {
                                            warn!("⚠️ [CALL] Port {} has no ICCID after 5s — sending INVITE with port ID as fallback", port_clone);
                                            drop(inner);
                                            registrar.trigger_incoming_call(&port_clone, caller_num_clone.as_deref()).await;
                                            break;
                                        }
                                        drop(inner);
                                        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                                    }
                                }
                            }
                            {
                                let mut inner = manager_clone.inner.write().await;
                                inner.active_calls.remove(&port_clone);
                            }
                        });
                    }
                }

                if line.contains("+CMTI:") | line.contains("+CMT:") {
                    handled_as_event = true;
                    info!("📩 [SMS] New message notification: {}", line);
                    let manager_clone = self.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                        if let Err(e) = manager_clone.sync_sms_all().await {
                            error!("❌ Failed to automatically sync SMS: {}", e);
                        }
                    });
                }

                if line.contains("+CBM:") {
                    handled_as_event = true;
                    info!("📩 [CBM] new cell broadcast message has been received: {}", line);
                }

                // If it wasn't a standard unsolicited event, it might be a response to a command
                // or contains an OK/ERROR terminator. Send it to the response channel.
                if !handled_as_event || line.contains("OK") || line.contains("ERROR") {
                    let _ = modem.resp_tx.send(line.to_string());
                }

                // Clear the active_calls flag when the call ends
                if line.contains("NO CARRIER") || 
                   line.contains("BUSY") || 
                   line.contains("^CEND") || 
                   line.contains("DISCONNECT") {
                    info!("🚫 [CALL] Call ended on {}", port);

                    // Remove the active call lock so the next call can ring
                    {
                        let mut inner = self.inner.write().await;
                        inner.active_calls.remove(port);
                    }

                    // ✅ CRITICAL: Send ATH to fully release the modem voice channel.
                    // Without this, the GSM network thinks the SIM is still in a call.
                    // This causes "number is in another call" on subsequent inbound attempts.
                    let manager_clone = self.clone();
                    let port_clone = port.to_string();
                    tokio::spawn(async move {
                        // Small delay to let the modem process the disconnect internally
                        tokio::time::sleep(std::time::Duration::from_millis(500)).await;

                        let inner = manager_clone.inner.read().await;

                        // Send ATH only to the primary command port (not PCUI)
                        if let Some(modem) = inner.modems.get(&port_clone) {
                            if !modem.is_pcui {
                                info!("🔄 [HARDWARE] Sending ATH to release voice channel on {}", port_clone);
                                let _ = modem.send_command("ATH").await;
                            }
                        }

                        // Broadcast Disconnected so the SIP server can send BYE to MicroSIP
                        if let Some(iccid) = inner.iccid_cache.get(&port_clone) {
                            let _ = manager_clone.broadcast_tx.send(ModemEvent::Disconnected { iccid: iccid.clone() });
                        }
                    });
                }
            }
        }
    }
}

fn handle_huawei_call_state(port: &str, line: &str) {
    let parts: Vec<&str> = line.split(',').collect();
    if parts.len() >= 2 {
        let state = parts[1];
        let status_text = match state {
            "0" => "Initiating/Dialing",
            "1" => "Ringing (Alerting)",
            "2" => "Incoming Call",
            "3" => "Connected (Active)",
            "4" => "Disconnecting",
            "5" => "On Hold",
            "6" => "Waiting",
            _ => "Unknown",
        };
        info!("📞 [CALL STATE] {}: {}", port, status_text);
    }
}

fn extract_number(resp: &str) -> Option<String> {
    let parts: Vec<&str> = resp.split('"').collect();
    if parts.len() > 1 {
        Some(parts[1].to_string())
    } else {
        None
    }
}


pub async fn run_modem_manager(manager: ModemManager, interval_secs: u64) {
    info!("🚀 Modem manager started (Non-blocking mode)");

    // ── Task A: High-Priority Event monitor (RING, CLIP) ──────────────────────
    let monitor_manager = manager.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(100));
        loop {
            interval.tick().await;
            monitor_manager.check_for_events().await;
        }
    });

    // ── Task B: Background hardware Scanner (Discovery & SMS Sync) ──────────
    let scanner_manager = manager.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(interval_secs.max(1)));
        loop {
            interval.tick().await;
            debug!("⚙️ [HARDWARE] Starting background discovery poll...");
            if let Err(e) = scanner_manager.poll_and_update().await {
                error!("❌ Poll error: {}", e);
            }
            if let Err(e) = scanner_manager.sync_sms_all().await {
                error!("❌ SMS sync error: {}", e);
            }
        }
    });
}

/// Checks if a given string represents a valid stream of hex characters 
/// representing UCS2 (UTF-16BE / ASCII multiples)
fn is_hex_encoded_ucs2(input: &str) -> bool {
    let s = input.trim();
    // Must be at least 4 chars long, multiple of 4, and only contain hex.
    // E.g., 0056006F -> length 8.
    if s.is_empty() || s.len() % 4 != 0 {
        return false;
    }
    s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Decodes an even-length continuous hex string (UCS2/UTF16-BE) to plain String.
fn decode_ucs2_hex(input: &str) -> String {
    let s = input.trim();
    let mut u16s = Vec::with_capacity(s.len() / 4);
    
    for i in (0..s.len()).step_by(4) {
        let chunk = &s[i..i+4];
        if let Ok(val) = u16::from_str_radix(chunk, 16) {
            u16s.push(val);
        } else {
            return input.to_string(); // fallback
        }
    }

    match String::from_utf16(&u16s) {
        Ok(decoded) => decoded,
        Err(_) => input.to_string(), // fallback if invalid unicode
    }
}
