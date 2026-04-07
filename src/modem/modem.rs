use std::sync::{Arc, Mutex};
use std::time::Duration;
use serialport::{SerialPort, DataBits, StopBits, Parity, FlowControl};
use regex::Regex;
use tracing::{info, warn, debug};
use tokio::sync::broadcast;
use crate::error::AppError;

#[derive(Clone)]
pub struct Modem {
    pub port_name: String,
    pub(crate) port: Arc<Mutex<Box<dyn SerialPort>>>,
    line_ending: Arc<Mutex<String>>,
    pub pcui_modem: Arc<Mutex<Option<Box<Modem>>>>,
    pub is_pcui: bool,
    pub(crate) resp_tx: broadcast::Sender<String>,
}

#[derive(Debug)]
pub struct IncomingSms {
    pub id: i32,
    pub sender: String,
    pub timestamp: String,
    pub body: String,
}

impl Modem {
    pub fn new_sync(port_name: &str) -> Result<Self, AppError> {
        let port = serialport::new(port_name, 115_200)
            .data_bits(DataBits::Eight)
            .flow_control(FlowControl::None)
            .parity(Parity::None)
            .stop_bits(StopBits::One)
            .timeout(Duration::from_millis(1000))
            .open()?;

        let (tx, _) = broadcast::channel(16);
        Ok(Self {
            port_name: port_name.to_string(),
            port: Arc::new(Mutex::new(port)),
            line_ending: Arc::new(Mutex::new("\r\n".to_string())),
            pcui_modem: Arc::new(Mutex::new(None)),
            is_pcui: false,
            resp_tx: tx,
        })
    }

    pub async fn new(port_name: String) -> Result<Self, AppError> {
        let pn = port_name.clone();
        tokio::task::spawn_blocking(move || Self::new_sync(&pn))
            .await
            .map_err(|e| AppError::ModemError(e.to_string()))?
    }

    pub async fn probe(&self) -> bool {
        let port = self.port.clone();
        let le = self.line_ending.clone();
        let port_name = self.port_name.clone();

        tokio::task::spawn_blocking(move || {
            let bauds: &[u32] = &[115_200, 9_600, 57_600, 38_400, 19_200];
            let endings: &[&str] = &["\r\n", "\r"];

            for &baud in bauds {
                {
                    let mut p = port.lock().unwrap();
                    let _ = p.set_baud_rate(baud);
                    let _ = p.set_flow_control(FlowControl::None);
                    let _ = p.clear(serialport::ClearBuffer::All);
                }

                for &ending in endings {
                    {
                        let mut l = le.lock().unwrap();
                        *l = ending.to_string();
                    }

                    let cmd = format!("AT{}", ending);
                    debug!("Probing {} at {} baud with ending {:?}", port_name, baud, ending);

                    {
                        let mut p = port.lock().unwrap();
                        let _ = p.write_all(cmd.as_bytes());
                        let _ = p.flush();
                    }

                    std::thread::sleep(Duration::from_millis(500));

                    let resp = {
                        let mut p = port.lock().unwrap();
                        let mut buf = vec![0u8; 256];
                        match p.read(&mut buf) {
                            Ok(n) if n > 0 => String::from_utf8_lossy(&buf[..n]).to_string(),
                            _ => String::new(),
                        }
                    };

                    debug!("Probe response on {}: {:?}", port_name, resp);

                    if resp.contains("OK") {
                        // info!("Modem {} synced at {} baud, ending {:?}", port_name, baud, ending);
                        return true;
                    }
                }
            }

            // warn!("Modem {} did not respond to any probe combination", port_name);
            false
        })
            .await
            .unwrap_or(false)
    }

    pub async fn setup(&self) -> Result<(), AppError> {
        // self.send_command_ok("ATE0").await?;
        // let _ = self.send_command_ok("AT+CVHU=0").await;
        self.send_command_ok("AT+CMGF=1").await?;

        // Set character set to GSM (standard for USSD in Algeria)
        self.send_command_ok("AT+CSCS=\"GSM\"").await?;
        // Ensure USSD result codes are enabled and set to correct mode
        // self.send_command_ok("AT+CUSD=1").await?;

        // 1. Basic Reset & Echo Off (makes parsing easier)
        self.send_command_ok("ATZ").await?;
        self.send_command_ok("ATE0").await?;

        // 2. Enable Verbose Error Reporting (gives "ERROR: 21" instead of just "ERROR")
        self.send_command_ok("AT+CMEE=2").await?;

        // 3. Enable ALL Huawei Unsolicited Reports
        // 0 = Show all, including call status, signal changes, and mode switches
        self.send_command_ok("AT^CURC=1").await?; 

        // 4. Enable Network Registration reporting
        // 2 = Give us the location/cell ID whenever it changes
        self.send_command_ok("AT+CREG=2").await?;

        // 5. Enable SMS Notifications
        // 2,1 = Tell us immediately when a new SMS arrives and where it's stored
        self.send_command_ok("AT+CNMI=2,2,0,0,0").await?;

        // This ensures you see the phone number of incoming calls
        let _ = self.send_command_ok("AT+CLIP=1").await;
        
        // 7. Force VoIP/Digital Voice Mode (Huawei specific)
        // 0 = USB PCUI Audio, 1 = Earphone, 2 = Aux
        let _ = self.send_command_ok("AT^CVOICE=0").await;


        let _ = self.send_command("AT+CPMS=\"SM\",\"SM\",\"SM\"").await;

        // Only send AT+CFUN=1 if modem is actually in a low-power state.
        // Sending it blindly causes many USB modems to reboot mid-session.
        let cfun_resp = self.send_command("AT+CFUN?").await.unwrap_or_default();
        if cfun_resp.contains("+CFUN: 0") || cfun_resp.contains("+CFUN: 4") {
            info!("Modem {} in low-power mode — switching to full functionality", self.port_name);
            let _ = self.send_command("AT+CFUN=1").await;
            tokio::time::sleep(Duration::from_secs(4)).await;
            self.send_command_ok("ATE0").await?;
            self.send_command_ok("AT+CMEE=2").await?;
        }

        self.send_command_ok("AT+CMGF=1").await?;
        
        // Let's probe if this modem supports Voice-over-USB
        self.probe_voice_capabilities().await;
        
        Ok(())
    }

    pub async fn probe_voice_capabilities(&self) {
        info!("🎙️ Probing {} for Huawei Voice-over-USB support...", self.port_name);
        
        // 1. Ask modem what voice modes it supports
        let cvoice_check = self.send_command("AT^CVOICE=?").await.unwrap_or_default();
        if cvoice_check.contains("ERROR") {
            warn!("Modem {} does NOT support ^CVOICE (No hardware voice codec detected).", self.port_name);
            return;
        }

        // 2. Enable Voice format (0 = PCM over USB)
        let _ = self.send_command("AT^CVOICE=0").await;
        
        // 3. Set Audio Gain (Maximum)
        let _ = self.send_command("AT+VGR=255").await; // RX
        let _ = self.send_command("AT+VGT=255").await; // TX
        
        // 4. Route Voice to secondary diagnostic/PCUI port!
        let pcui_route = self.send_command("AT^DDSETEX=2").await.unwrap_or_default();
        
        if pcui_route.contains("OK") {
            info!("✅ SUCCESS! Voice successfully routed to the hidden PCUI COM Port on {}!", self.port_name);
        } else {
            warn!("Modem {} accepted voice codec but rejected PCUI routing. Response: {:?}", self.port_name, pcui_route);
        }
    }

    async fn send_command_ok(&self, cmd: &str) -> Result<(), AppError> {
        let resp = self.send_command(cmd).await?;
        if resp.contains("OK") {
            Ok(())
        } else {
            Err(AppError::ModemError(format!(
                "Command '{}' on {} returned: {:?}",
                cmd, self.port_name, resp.trim()
            )))
        }
    }

    pub async fn send_command(&self, command: &str) -> Result<String, AppError> {
        let port = self.port.clone();
        let le = self.line_ending.clone();
        let port_name = self.port_name.clone();
        let mut rx = self.resp_tx.subscribe();
        
        let clean_cmd = command
            .trim_end_matches(|c| c == '\r' || c == '\n')
            .to_string();

        let ending = le.lock().unwrap().clone();
        let full_cmd = format!("{}{}", clean_cmd, ending);

        // 1. Send the command to the port
        {
            let mut p = port.lock().unwrap();
            // NOTE: Do NOT clear input buffer here. Clearing would destroy
            // unsolicited events (RING, ^CCALLSTATE) that check_for_events relies on.
            // The port mutex already guarantees exclusive access.
            p.write_all(full_cmd.as_bytes())?;
            let _ = p.flush();
        }

        // 2. Wait for the response from the broadcast channel (populated by check_for_events)
        let mut full_response = String::new();
        let timeout_duration = Duration::from_secs(5);
        let start_time = std::time::Instant::now();

        while start_time.elapsed() < timeout_duration {
            match tokio::time::timeout(Duration::from_millis(100), rx.recv()).await {
                Ok(Ok(line)) => {
                    let line_str: String = line;
                    full_response.push_str(&line_str);
                    full_response.push_str("\n");
                    // Most AT commands end with OK, ERROR, or specific terminators
                    if line_str.contains("OK") || line_str.contains("ERROR") || line_str.contains("CONNECT") || line_str.trim() == ">" {
                        debug!("Modem {} {:?} → {:?}", port_name, clean_cmd, full_response);
                        return Ok(full_response);
                    }
                }
                Ok(Err(_)) => {
                    // Channel lagged, retry might be needed or we just continue
                }
                Err(_) => {
                    // Short timeout reached, loop continues until total timeout
                }
            }
        }

        warn!("Modem {} {:?} → TIMEOUT (Partial: {:?})", port_name, clean_cmd, full_response);
        Ok(full_response)
    }

    pub async fn send_raw_command(&self, cmd: &str) -> Result<String, AppError> {
        // We use the existing send_command logic which handles the serial port locking
        let response = self.send_command(cmd).await?;
        Ok(response)
    }

    pub async fn send_ussd(&self, code: &str) -> Result<String, AppError> {
        // 1: Enable result code presentation
        // code: The string (e.g., "*710#")
        // 15: Language/Data Coding Scheme (Standard for most networks)
        let cmd = format!("AT+CUSD=1,\"{}\",15", code);
        let response = self.send_command(&cmd).await?;

        if response.contains("OK") {
            // USSD is a session. The modem says OK to acknowledge the command sent,
            // but the network's answer will arrive as a +CUSD: URC in your manager loop.
            Ok("USSD request sent successfully".into())
        } else {
            Err(AppError::ModemError(format!("USSD failed: {}", response)))
        }
    }

    pub async fn check_sim_status(&self) -> Result<String, AppError> {
        let resp = self.send_command("AT+CPIN?").await?;
        Ok(if resp.contains("+CPIN: READY") {
            "Ready".to_string()
        } else if resp.contains("+CPIN: SIM PIN") {
            "Locked (PIN)".to_string()
        } else if resp.contains("+CPIN: SIM PUK") {
            "Locked (PUK)".to_string()
        } else if resp.contains("SIM not inserted") || resp.contains("+CME ERROR: 10") {
            "No SIM".to_string()
        } else if resp.contains("ERROR") {
            warn!("Modem {} CPIN error: {:?}", self.port_name, resp.trim());
            format!("Error: {}", resp.trim())
        } else {
            "Unknown".to_string()
        })
    }

    pub async fn get_iccid(&self) -> Result<Option<String>, AppError> {
        // Try vendor-specific AT commands first (fast path).
        // AT+CCID / AT+QCCID / AT+ICCID cover ~95% of modems.
        // AT+CRSM is the universal fallback: it reads EF_ICCID (file 0x2FE2)
        // directly from the SIM file system and works on every 3GPP-compliant modem.
        let vendor_cmds = [
            super::at_commands::AT_ICCID,      // AT+CCID  — 3GPP TS 27.007
            super::at_commands::AT_QCCID,      // AT+QCCID — Quectel
            super::at_commands::AT_ICCID_ALT,  // AT+ICCID — Sierra / Huawei
            "AT^ICCID",                        // Huawei AT^ namespace
            "AT+ZCCID",                        // ZTE
        ];

        // ICCID is 18-22 digits. ≥18 excludes 15-digit IMSIs.
        // Some cards pad to 20 digits with a trailing F nibble.
        let re_digits = Regex::new(r"\b(\d{18,22}F?)\b").unwrap();

        for attempt in 1..=3 {
            // ── Vendor commands ───────────────────────────────────────────
            for cmd in &vendor_cmds {
                match self.send_command(cmd).await {
                    Ok(resp) => {
                        // debug!("Modem {} {} response: {:?}", self.port_name, cmd, resp);
                        if !resp.contains("ERROR") {
                            if let Some(caps) = re_digits.captures(&resp) {
                                let iccid = caps[1].trim_end_matches('F').to_string();
                                // info!("Modem {} ICCID via {}: {}", self.port_name, cmd, iccid);
                                return Ok(Some(iccid));
                            }
                        }
                    }
                    Err(e) => debug!("Modem {} {} error: {}", self.port_name, cmd, e),
                }
            }

            // ── Universal fallback: AT+CRSM reads EF_ICCID from the SIM ──
            // AT+CRSM=<instruction>,<fileId>,<P1>,<P2>,<Lc>
            //   176 = READ_BINARY
            //   12258 = 0x2FE2 (EF_ICCID file ID, always at this path in any SIM)
            //   0,0,10 = read 10 bytes from offset 0 (ICCID is always 10 bytes / 20 BCD digits)
            match self.send_command("AT+CRSM=176,12258,0,0,10").await {
                Ok(resp) => {
                    // debug!("Modem {} AT+CRSM response: {:?}", self.port_name, resp);
                    if let Some(iccid) = parse_crsm_iccid(&resp) {
                        // info!("Modem {} ICCID via AT+CRSM: {}", self.port_name, iccid);
                        return Ok(Some(iccid));
                    }
                }
                Err(e) => debug!("Modem {} AT+CRSM error: {}", self.port_name, e),
            }

            debug!(
                "Modem {} ICCID attempt {}/3 — retrying after 1s",
                self.port_name, attempt
            );
            tokio::time::sleep(Duration::from_secs(1)).await;
        }

        warn!("Modem {} could not retrieve ICCID after all attempts", self.port_name);
        Ok(None)
    }

    pub async fn get_imsi(&self) -> Result<Option<String>, AppError> {
        let resp = self.send_command("AT+CIMI").await?;
        let re = Regex::new(r"\b(\d{15})\b").unwrap();
        Ok(re.captures(&resp).map(|c| c[1].to_string()))
    }

    pub async fn get_phone_number(&self) -> Result<Option<String>, AppError> {
        let resp = self.send_command("AT+CNUM").await?;
        let re = Regex::new(r#"\+CNUM: "[^"]*","([^"]+)""#).unwrap();
        Ok(re.captures(&resp).map(|c| c[1].to_string()))
    }

    pub async fn list_messages(&self) -> Result<Vec<IncomingSms>, AppError> {
        // 1. Ensure we are reading from the SIM memory
        let _ = self.send_command("AT+CPMS=\"SM\",\"SM\",\"SM\"").await?;
        
        // 2. Fetch all messages
        let resp = self.send_command("AT+CMGL=\"ALL\"").await?;
        let mut messages = Vec::new();
        let re_header =
            Regex::new(r#"\+CMGL:\s*(\d+),"[^"]*","([^"]*)",(?:[^,]*),"([^"]*)""#).unwrap();
        let lines: Vec<&str> = resp.lines().collect();
        let mut i = 0;
        while i < lines.len() {
            if let Some(caps) = re_header.captures(lines[i]) {
                let id = caps[1].parse().unwrap_or(0);
                let sender = caps[2].to_string();
                let timestamp = caps[3].to_string();
                let mut body = String::new();
                i += 1;
                while i < lines.len()
                    && !lines[i].starts_with("+CMGL:")
                    && !lines[i].trim().eq_ignore_ascii_case("OK")
                {
                    if !lines[i].trim().is_empty() {
                        body.push_str(lines[i]);
                        body.push('\n');
                    }
                    i += 1;
                }
                messages.push(IncomingSms {
                    id,
                    sender,
                    timestamp,
                    body: body.trim().to_string(),
                });
                continue;
            }
            i += 1;
        }
        Ok(messages)
    }

    pub async fn send_sms(&self, number: &str, body: &str) -> Result<(), AppError> {
        let port = self.port.clone();
        let le = self.line_ending.clone();
        let port_name = self.port_name.clone();
        let number = number.to_string();
        let body = body.to_string();

        tokio::task::spawn_blocking(move || -> Result<(), AppError> {
            let ending = le.lock().unwrap().clone();

            // 1. Clear buffers and send the initial AT+CMGS command
            {
                let mut p = port.lock().unwrap();
                p.clear(serialport::ClearBuffer::All)?;
                let cmd = format!("AT+CMGS=\"{}\"{}", number, ending);
                p.write_all(cmd.as_bytes())?;
                p.flush()?;
            }

            // 2. WAIT FOR PROMPT ('>') with 3s timeout
            let mut prompt_received = false;
            let start = std::time::Instant::now();
            while start.elapsed() < Duration::from_secs(3) {
                let mut buf = [0u8; 64];
                let n = {
                    let mut p = port.lock().unwrap();
                    p.read(&mut buf).unwrap_or(0)
                };
                if n > 0 && String::from_utf8_lossy(&buf[..n]).contains('>') {
                    prompt_received = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }

            if !prompt_received {
                return Err(AppError::ModemError(format!("Modem {} timed out waiting for '>' prompt", port_name)));
            }

            // 3. Send Body + CTRL+Z (0x1A)
            {
                let mut p = port.lock().unwrap();
                let mut payload = body.as_bytes().to_vec();
                payload.push(26); // ASCII for CTRL+Z
                p.write_all(&payload)?;
                p.flush()?;
            }

            // 4. WAIT FOR CONFIRMATION (+CMGS or OK) with 15s timeout
            // Sending over cellular can be slow, so we give it a healthy window.
            let mut success = false;
            let mut final_response = String::new();
            let start = std::time::Instant::now();

            while start.elapsed() < Duration::from_secs(15) {
                let mut buf = [0u8; 128];
                let n = {
                    let mut p = port.lock().unwrap();
                    p.read(&mut buf).unwrap_or(0)
                };

                if n > 0 {
                    let chunk = String::from_utf8_lossy(&buf[..n]);
                    final_response.push_str(&chunk);

                    if final_response.contains("OK") || final_response.contains("+CMGS:") {
                        success = true;
                        break;
                    } else if final_response.contains("ERROR") {
                        return Err(AppError::ModemError(format!("Modem returned error: {}", final_response)));
                    }
                }
                std::thread::sleep(Duration::from_millis(100));
            }

            if success {
                info!("Successfully sent SMS to {} via {}", number, port_name);
                Ok(())
            } else {
                Err(AppError::ModemError(format!("Timeout waiting for SMS delivery confirmation on {}", port_name)))
            }
        })
            .await
            .map_err(|e| AppError::ModemError(e.to_string()))?
    }

    pub async fn delete_message(&self, id: i32) -> Result<(), AppError> {
        self.send_command_ok(&format!("AT+CMGD={}", id)).await
    }

    pub fn check_for_incoming_call(&self) -> Option<String> {
        let mut buf = [0u8; 1024];
        let n = {
            let mut p = self.port.lock().unwrap();
            // Non-blocking read of whatever is in the buffer right now
            p.read(&mut buf).unwrap_or(0)
        };

        if n == 0 { return None; }

        let response = String::from_utf8_lossy(&buf[..n]);

        // Check for the CLIP pattern which contains the number
        if response.contains("+CLIP:") {
            // Simple regex or string split to get the number between quotes
            let parts: Vec<&str> = response.split('"').collect();
            if parts.len() > 1 {
                return Some(parts[1].to_string());
            }
        } else if response.contains("RING") {
            return Some("Unknown Number".to_string());
        }

        None
    }

    // Inside impl Modem in modem.rs
    pub async fn dial(&self, number: &str) -> Result<(), AppError> {
        let port = self.port.clone();
        let le = self.line_ending.clone();
        let port_name = self.port_name.clone();
        let number = number.to_string();

        tokio::task::spawn_blocking(move || -> Result<(), AppError> {
            let ending = le.lock().unwrap().clone();

            // ✅ No '+' prefix — that's only for E.164 international format.
            // Local numbers (06xx, 07xx) must be dialed as-is.
            // Trailing ';' is mandatory to signal a VOICE call (without it = data call).
            let cmd = format!("ATD{};{}", number, ending);

            {
                let mut p = port.lock().unwrap();
                // Flush stale URCs (^RSSI, ^MODE etc.) before sending
                let _ = p.clear(serialport::ClearBuffer::Input);
                p.write_all(cmd.as_bytes())?;
                let _ = p.flush();
            }

            // ATD; for voice returns OK quickly, but ^RSSI URCs may arrive first.
            // We read in a tight loop, skipping known URC prefixes, until we see
            // a meaningful result or hit the 5s timeout.
            let urc_prefixes = [
                "^RSSI:", "^MODE:", "^DSFLOWRPT:", "^CCALLSTATE:",
                "+CLIP:", "^CEND:", "^CONN:", "^ORIG:",
            ];

            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut response = String::new();

            while std::time::Instant::now() < deadline {
                let chunk = {
                    let mut p = port.lock().unwrap();
                    let mut buf = vec![0u8; 256];
                    match p.read(&mut buf) {
                        Ok(n) if n > 0 => String::from_utf8_lossy(&buf[..n]).to_string(),
                        _ => String::new(),
                    }
                };

                if !chunk.is_empty() {
                    response.push_str(&chunk);

                    // Evaluate only non-URC lines
                    let meaningful: Vec<&str> = response
                        .lines()
                        .map(|l| l.trim())
                        .filter(|l| {
                            !l.is_empty() && !urc_prefixes.iter().any(|u| l.starts_with(u))
                        })
                        .collect();

                    if meaningful.iter().any(|l| *l == "OK") {
                        info!("📡 [HARDWARE] Dial accepted on {} — waiting for remote ring", port_name);
                        return Ok(());
                    }

                    // ^ORIG: appears on Huawei when the call is being set up — also a success signal
                    if response.contains("^ORIG:") {
                        info!("📡 [HARDWARE] Dial initiated (^ORIG) on {}", port_name);
                        return Ok(());
                    }

                    if meaningful.iter().any(|l| {
                        l.contains("ERROR") || l.contains("NO DIALTONE") || l.contains("NO CARRIER")
                    }) {
                        return Err(AppError::ModemError(format!(
                            "Dial rejected on {}: {}",
                            port_name, response.trim()
                        )));
                    }
                }

                std::thread::sleep(Duration::from_millis(100));
            }

            Err(AppError::ModemError(format!(
                "Dial timed out on {} — no OK/^ORIG received. Last buffer: {}",
                port_name, response.trim()
            )))
        })
            .await
            .map_err(|e| AppError::ModemError(e.to_string()))?
    }

    pub async fn answer_call(&self) -> Result<(), AppError> {
        // ATA is the standard GSM command to answer an incoming call
        let response = self.send_command("ATA").await?;

        if response.contains("OK") || response.contains("^CONN") || response.contains("CONNECT") {

            info!("Successfully answered call on {}", self.port_name);
            Ok(())
        } else {
            Err(AppError::ModemError(format!("Failed to answer call: {}", response)))
        }
    }

    pub async fn hangup_call(&self) -> Result<(), AppError> {
        // 1. Try AT+CHUP (specifically for hanging up voice calls)
        let response = self.send_command("AT+CHUP").await?;

        if response.contains("OK") {
            info!("Successfully hung up call via CHUP on {}", self.port_name);
            return Ok(());
        }

        // 2. Fallback to ATH if CHUP failed
        let response = self.send_command("ATH").await?;
        if response.contains("OK") {
            Ok(())
        } else {
            Err(AppError::ModemError(format!("Failed to hang up: {}", response)))
        }
    }
}

/// Parses the hex payload from an AT+CRSM response and decodes it as an ICCID.
///
/// Response format: +CRSM: <sw1>,<sw2>,"<hex>"
/// sw1=144 (0x90) means success.
///
/// The SIM stores ICCID in BCD format with nibbles swapped:
///   Bytes on SIM: 98 91 10 26 84 00 00 14 44 07
///   After swap:   89 19 01 62 48 00 00 41 44 70  → "8919016248000041447"
fn parse_crsm_iccid(response: &str) -> Option<String> {
    // Extract the hex string from +CRSM: sw1,sw2,"hexdata"
    let re = Regex::new(r#"\+CRSM:\s*(\d+),\s*\d+,\s*"([0-9A-Fa-f]+)""#).unwrap();
    let caps = re.captures(response)?;

    let sw1: u32 = caps[1].parse().ok()?;
    // sw1 must be 0x90 (144) or 0x91 (145) to indicate success
    if sw1 != 144 && sw1 != 145 {
        return None;
    }

    let hex = &caps[2];
    if hex.len() < 10 {
        return None; // need at least 5 bytes
    }

    // Decode BCD with nibble swap: byte 0x89 → digits '8','9'
    let mut iccid = String::new();
    for i in (0..hex.len()).step_by(2) {
        if i + 1 >= hex.len() {
            break;
        }
        // Each byte is two hex chars; SIM stores nibbles swapped so we swap them back
        let high = &hex[i..i + 1];
        let low = &hex[i + 1..i + 2];
        // low nibble first (it's the "tens" digit after swap)
        if low != "F" && low != "f" {
            iccid.push_str(low);
        }
        if high != "F" && high != "f" {
            iccid.push_str(high);
        }
    }

    if iccid.len() >= 15 {
        Some(iccid)
    } else {
        None
    }
}