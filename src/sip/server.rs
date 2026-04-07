use std::sync::Arc;
use tokio::net::UdpSocket;
use tracing::{info, error, debug};
use rsip::{SipMessage, Method, StatusCode};
use rsip::message::HeadersExt;
use std::collections::HashMap;
use std::net::SocketAddr;
use tokio::sync::{RwLock, broadcast};

use crate::modem::ModemManager;

#[derive(Clone, Default)]
pub struct SipRegistrar {
    // Maps SIP URI (e.g., sip:client1@SIMBridge) to their physical IP:Port
    pub clients: Arc<RwLock<HashMap<String, SocketAddr>>>,
    // Reference back to ModemManager to control hardware upon SIP events
    pub modem_manager: Arc<RwLock<Option<ModemManager>>>,
    // Share socket for sending INVITEs/BYEs from port 5060
    pub socket: Arc<RwLock<Option<Arc<UdpSocket>>>>,
    // Tracks active call dialogs: ICCID -> ToTag (from MicroSIP)
    pub active_sessions: Arc<RwLock<HashMap<String, String>>>,
}

impl SipRegistrar {
    pub async fn set_modem_manager(&self, manager: ModemManager) {
        let mut lock = self.modem_manager.write().await;
        *lock = Some(manager);
    }
    pub async fn trigger_incoming_call(&self, iccid: &str, caller_id: Option<&str>) {
        let clients = self.clients.read().await;
        
        info!("🔔 SIP GATEWAY: SIM {} is ringing (Caller: {}). Alerting {} registered softphones...", 
            iccid, caller_id.unwrap_or("Unknown"), clients.len());
        
        let socket_lock = self.socket.read().await;
        let socket = match socket_lock.as_ref() {
            Some(s) => s.clone(),
            None => {
                error!("Cannot send SIP INVITE: Main socket not provided to registrar.");
                return;
            }
        };

        for (uri, addr) in clients.iter() {
            info!("📲 Sending SIP INVITE to softphone {} at [{}]", uri, addr);
            
            // Standards-Compliant Invite logic
            let sdp = format!(
                "v=0\r\n\
                 o=- 0 0 IN IP4 0.0.0.0\r\n\
                 s=SIMBridge Call\r\n\
                 c=IN IP4 0.0.0.0\r\n\
                 t=0 0\r\n\
                 m=audio 10000 RTP/AVP 8\r\n\
                 a=rtpmap:8 PCMA/8000\r\n"
            );

            // Refined headers: Added Contact, Allow, User-Agent, and improved Via.
            // Using 127.0.0.1 as a placeholder for local bridge signaling.
            let invite_raw = format!(
                "INVITE {} SIP/2.0\r\n\
                 Via: SIP/2.0/UDP 127.0.0.1:5060;branch=z9hG4bK-{}\r\n\
                 From: \"SIMBridge\" <sip:bridge@127.0.0.1>;tag=sim-{}\r\n\
                 To: <{}>\r\n\
                 Call-ID: call-{}@simbridge\r\n\
                 CSeq: 1 INVITE\r\n\
                 Contact: <sip:bridge@127.0.0.1:5060>\r\n\
                 Max-Forwards: 70\r\n\
                 Allow: INVITE, ACK, CANCEL, BYE, OPTIONS, MESSAGE\r\n\
                 User-Agent: SIMBridge/0.1.0\r\n\
                 Content-Type: application/sdp\r\n\
                 Content-Length: {}\r\n\r\n{}",
                uri, iccid, iccid, uri, iccid, sdp.len(), sdp
            );

            let _ = socket.send_to(invite_raw.as_bytes(), addr).await;
        }
    }
}

pub async fn run_sip_server(registrar: SipRegistrar) {
    let addr = "0.0.0.0:5060";
    let socket = match UdpSocket::bind(addr).await {
        Ok(s) => Arc::new(s),
        Err(e) => {
            error!("Failed to bind SIP Server on {}: {}", addr, e);
            return;
        }
    };

    // Share the socket back into the registrar so it can send INVITEs from port 5060
    {
        let mut lock = registrar.socket.write().await;
        *lock = Some(socket.clone());
    }
    
    info!("🚀 SIP Server bound securely on udp://{}", addr);
    
    let mut buf = [0u8; 4096];
    
    // ── Start Hardware Event Listener ───────────────────────────────────────
    let registrar_listener = registrar.clone();
    let socket_listener = socket.clone();
    tokio::spawn(async move {
        let mut rx = {
            let manager_lock = registrar_listener.modem_manager.read().await;
            if let Some(m) = manager_lock.as_ref() {
                m.broadcast_tx.subscribe()
            } else {
                return;
            }
        };

        info!("📡 SIP Server listening for hardware state changes...");
        while let Ok(event) = rx.recv().await {
            match event {
                 crate::modem::manager::ModemEvent::Disconnected { iccid } => {
                    let clients = registrar_listener.clients.read().await;
                    let sessions = registrar_listener.active_sessions.read().await;
                    let to_tag = sessions.get(&iccid).cloned();
                    
                    for (uri, addr) in clients.iter() {
                        let to_header = if let Some(tag) = &to_tag {
                            format!("<{}>;tag={}", uri, tag)
                        } else {
                            format!("<{}>", uri)
                        };

                        let bye = format!(
                            "BYE {} SIP/2.0\r\n\
                             Via: SIP/2.0/UDP 127.0.0.1:5060;branch=z9hG4bK-hangup-{}\r\n\
                             From: <sip:bridge@127.0.0.1>;tag=sim-{}\r\n\
                             To: {}\r\n\
                             Call-ID: call-{}@simbridge\r\n\
                             CSeq: 2 BYE\r\n\
                             Max-Forwards: 70\r\n\r\n",
                            uri, iccid, iccid, to_header, iccid
                        );
                        info!("📤 [SIP] Sending BYE to MicroSIP for ICCID {} (To-Tag: {:?})", iccid, to_tag);
                        let _ = socket_listener.send_to(bye.as_bytes(), addr).await;
                    }
                    drop(sessions);
                    let mut sessions_write = registrar_listener.active_sessions.write().await;
                    sessions_write.remove(&iccid);
                }
                _ => {}
            }
        }
    });

    loop {
        match socket.recv_from(&mut buf).await {
            Ok((size, peer)) => {
                let raw_data = &buf[..size];
                
                // Parse raw UDP bytes into rsip message
                match rsip::SipMessage::try_from(raw_data) {
                    Ok(mut msg) => {
                        handle_sip_message(&socket, registrar.clone(), peer, &mut msg, raw_data).await;
                    }
                    Err(e) => {
                        debug!("Malformed SIP packet from {}: {}", peer, e);
                    }
                }
            }
            Err(e) => {
                error!("SIP UdpSocket error: {}", e);
            }
        }
    }
}

async fn handle_sip_message(
    main_socket: &UdpSocket,
    registrar: SipRegistrar,
    peer: SocketAddr,
    msg: &mut SipMessage,
    _raw_debug: &[u8]
) {
    match msg {
        SipMessage::Request(req) => {
            match req.method {
                Method::Register => {
                    // 1. Correctly extract AOR (Address of Record) using Typed Headers
                    if let Ok(to) = req.to_header() {
                        let typed_to: rsip::headers::To = to.clone().into();
                        let aor = typed_to.uri().expect("Invalid URI in To header").to_string();

                        info!("☎️ SIP REGISTER: Softphone {} mapped to [{}]", aor, peer);
                        registrar.clients.write().await.insert(aor, peer);

                        // 2. Build 200 OK Response
                        let mut response = rsip::Response::default();
                        response.status_code = StatusCode::OK;

                        // MicroSIP requires these headers mirrored back
                        response.headers.push(req.via_header().unwrap().clone().into());
                        response.headers.push(req.from_header().unwrap().clone().into());
                        response.headers.push(req.to_header().unwrap().clone().into());
                        response.headers.push(req.call_id_header().unwrap().clone().into());
                        response.headers.push(req.cseq_header().unwrap().clone().into());

                        // Add Contact header so MicroSIP knows where the server is
                        response.headers.push(rsip::Header::Contact(
                            rsip::headers::Contact::try_from("<sip:bridge@127.0.0.1:5060>").unwrap()
                        ));

                        let response_bytes: String = response.into();
                        if let Err(e) = main_socket.send_to(response_bytes.as_bytes(), peer).await {
                            error!("Failed to send SIP OK to {}: {}", peer, e);
                        }
                    }
                }

                Method::Invite => {
                    // 1. Extract Dialed Number
                    let to_uri = req.uri.to_string();
                    let dialed_number = to_uri.split(':').nth(1)
                        .and_then(|s| s.split('@').next())
                        .map(|s| s.to_string())
                        .unwrap_or_default();

                    info!("📞 [DIAL] Outgoing call request to: {}", dialed_number);

                    // 2. Send 100 Trying immediately to prevent MicroSIP timeout
                    let mut ringing = rsip::Response::default();
                    ringing.status_code = StatusCode::Ringing;
                    ringing.headers.push(req.via_header().unwrap().clone().into());
                    ringing.headers.push(req.from_header().unwrap().clone().into());
                    ringing.headers.push(req.to_header().unwrap().clone().into());
                    ringing.headers.push(req.call_id_header().unwrap().clone().into());
                    ringing.headers.push(req.cseq_header().unwrap().clone().into());
                    let _ = main_socket.send_to(String::from(ringing).as_bytes(), peer).await;

                    // 3. Extract Remote RTP Port from SDP
                    let body = String::from_utf8_lossy(&req.body);
                    let rtp_port = body.lines()
                        .find(|l| l.starts_with("m=audio"))
                        .and_then(|l| l.split_whitespace().nth(1))
                        .and_then(|p| p.parse::<u16>().ok())
                        .unwrap_or(10000);

                    // Clone data for the async dial task
                    let reg_clone = registrar.clone();
                    let num_clone = dialed_number.clone();
                    let via = req.via_header().unwrap().clone();
                    let from = req.from_header().unwrap().clone();
                    let to = req.to_header().unwrap().clone();
                    let cid = req.call_id_header().unwrap().clone();
                    let cseq = req.cseq_header().unwrap().clone();

                    tokio::spawn(async move {
                        let manager_lock = reg_clone.modem_manager.read().await;
                        if let Some(manager) = manager_lock.as_ref() {
                            if let Some(iccid) = manager.get_first_available_iccid().await {
                                // Execute Dialing sequence
                                if let Err(e) = manager.dial_by_iccid(&iccid, &num_clone).await {
                                    error!("Dial failed: {}", e);
                                    // ✅ Send 487 Request Terminated so MicroSIP doesn't hang
                                    let mut fail = rsip::Response::default();
                                    fail.status_code = StatusCode::RequestTerminated;
                                    fail.headers.push(via.clone().into());
                                    fail.headers.push(from.clone().into());
                                    fail.headers.push(to.clone().into());
                                    fail.headers.push(cid.clone().into());
                                    fail.headers.push(cseq.clone().into());
                                    let out = reg_clone.socket.read().await;
                                    if let Some(s) = out.as_ref() {
                                        let _ = s.send_to(String::from(fail).as_bytes(), peer).await;
                                    }
                                    return;
                                }

                                // 4. Send 200 OK once dialing starts
                                let mut ok = rsip::Response::default();
                                ok.status_code = StatusCode::OK;
                                ok.headers.push(via.into());
                                ok.headers.push(from.into());
                                ok.headers.push(to.into());
                                ok.headers.push(cid.into());
                                ok.headers.push(cseq.into());
                                ok.headers.push(rsip::headers::ContentType::from("application/sdp").into());

                                let sdp = format!(
                                    "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=SIMBridge\r\nc=IN IP4 127.0.0.1\r\nt=0 0\r\nm=audio 10000 RTP/AVP 8\r\na=rtpmap:8 PCMA/8000\r\n"
                                );
                                ok.body = sdp.into_bytes();

                                let out_socket_lock = reg_clone.socket.read().await;
                                if let Some(out_socket) = out_socket_lock.as_ref() {
                                    let _ = out_socket.send_to(String::from(ok).as_bytes(), peer).await;
                                }

                                // 5. Start Audio Bridge
                                if let Ok(modem) = manager.get_modem_by_iccid(&iccid).await {
                                    let client_rtp_addr = SocketAddr::new(peer.ip(), rtp_port);
                                    let local_rtp_port = 10000;
                                    let bridge = crate::sip::audio_bridge::VoiceBridge::new(modem, client_rtp_addr, local_rtp_port);
                                    std::sync::Arc::new(bridge).start().await;
                                }
                            }
                        }
                    });
                }

                Method::Ack => {
                    debug!("🤝 SIP ACK received from {}. Call is now officially established.", peer);
                    // No response needed for ACK, but logging it confirms the handshake finished
                }

                Method::Bye => {
                    let reg_clone = registrar.clone();
                    let call_id = req.call_id_header().map(|h| h.to_string()).unwrap_or_default();
                    // CID looks like: "Call-ID: call-8921302243166538785@simbridge"
                    let iccid = call_id.split("call-").nth(1).unwrap_or("")
                                       .split('@').next().unwrap_or("")
                                       .to_string();

                    info!("🛑 [SIP] BYE received for ICCID: '{}' from {}", iccid, peer);

                    tokio::spawn(async move {
                        let manager_lock = reg_clone.modem_manager.read().await;
                        if let Some(manager) = manager_lock.as_ref() {
                            if !iccid.is_empty() {
                                info!("📡 [HARDWARE] Hanging up specific modem: {}", iccid);
                                let _ = manager.hangup_call_by_iccid(&iccid).await;
                                let mut sessions = reg_clone.active_sessions.write().await;
                                sessions.remove(&iccid);
                            } else {
                                info!("📡 [HARDWARE] Unknown ICCID in BYE, resetting all modems as fallback");
                                let _ = manager.hangup_all().await;
                            }
                        }
                    });

                    let mut ok = rsip::Response::default();
                    ok.status_code = StatusCode::OK;
                    ok.headers.push(req.via_header().unwrap().clone().into());
                    ok.headers.push(req.from_header().unwrap().clone().into());
                    ok.headers.push(req.to_header().unwrap().clone().into());
                    ok.headers.push(req.call_id_header().unwrap().clone().into());
                    ok.headers.push(req.cseq_header().unwrap().clone().into());
                    let _ = main_socket.send_to(String::from(ok).as_bytes(), peer).await;
                }

                Method::Options => {
                    let mut ok = rsip::Response::default();
                    ok.status_code = StatusCode::OK;
                    ok.headers.push(req.via_header().unwrap().clone().into());
                    ok.headers.push(req.from_header().unwrap().clone().into());
                    ok.headers.push(req.to_header().unwrap().clone().into());
                    ok.headers.push(req.call_id_header().unwrap().clone().into());
                    ok.headers.push(req.cseq_header().unwrap().clone().into());
                    let _ = main_socket.send_to(String::from(ok).as_bytes(), peer).await;
                }
                _ => {}
            }
        }
        SipMessage::Response(res) => {
            // Logic for handling OK responses to our own INVITEs (Inbound Calls)
            if res.status_code == StatusCode::OK {
                if let Ok(call_id) = res.call_id_header() {
                    let cid = call_id.to_string();
                    if cid.contains("@simbridge") {
                        if let (Ok(via), Ok(from), Ok(to), Ok(cseq)) = (
                            res.via_header(),
                            res.from_header(),
                            res.to_header(),    // ← IMPORTANT: contains the To-tag MicroSIP added
                            res.cseq_header(),
                        ) {
                            // Build a CLEAN ACK for the 3-way handshake
                            // Extract only the raw CSeq number (e.g. from "CSeq: 1 INVITE" get "1")
                            let cseq_str = cseq.to_string();
                            let cseq_num = cseq_str.split_whitespace().nth(1).unwrap_or("1");
                            
                            let via_str = via.to_string();
                            let from_str = from.to_string();
                            let to_str = to.to_string();
                            let call_id_str = call_id.to_string();

                            let to_val = to.to_string();
                            let ruri = if let Some(start) = to_val.find('<') {
                                if let Some(end) = to_val.find('>') {
                                    &to_val[start+1..end]
                                } else { "sip:bridge@127.0.0.1" }
                            } else { "sip:bridge@127.0.0.1" };

                            let ack = format!(
"ACK {} SIP/2.0\r\n\
{}\r\n\
{}\r\n\
{}\r\n\
{}\r\n\
CSeq: {} ACK\r\n\
Max-Forwards: 70\r\n\
Content-Length: 0\r\n\r\n",
                                ruri, via_str, from_str, to_str, call_id_str, cseq_num
                            );

                            let _ = main_socket.send_to(ack.as_bytes(), peer).await;
                            debug!("✅ Sent CLEAN ACK to MicroSIP for inbound call answer");
                        }
                        let iccid = cid.split("call-").nth(1).unwrap_or("")
                                       .split('@').next().unwrap_or("")
                                       .trim();

                        let body = String::from_utf8_lossy(&res.body);
                        let rtp_port = body.lines()
                            .find(|l| l.starts_with("m=audio"))
                            .and_then(|l| l.split_whitespace().nth(1))
                            .and_then(|p| p.parse::<u16>().ok())
                            .unwrap_or(10000);

                        let client_rtp_addr = SocketAddr::new(peer.ip(), rtp_port);
                        let reg_clone = registrar.clone();
                        let iccid_clone = iccid.to_string();

                        let mut to_tag = None;
                        if let Ok(to) = res.to_header() {
                            if let Some(t) = to.to_string().split("tag=").nth(1) {
                                to_tag = Some(t.split(';').next().unwrap_or(t).to_string());
                            }
                        }

                        tokio::spawn(async move {
                            // Retransmission Guard: Check if we already have an active session for this ICCID
                            {
                                let sessions = reg_clone.active_sessions.read().await;
                                if sessions.contains_key(&iccid_clone) {
                                    debug!("🔁 [SIP] 200 OK retransmission for ICCID {} — already answered, ignoring", iccid_clone);
                                    return;
                                }
                            }

                            let manager_lock = reg_clone.modem_manager.read().await;
                            if let Some(manager) = manager_lock.as_ref() {
                                // Save the To-tag if we found one (marking the call as answered)
                                if let Some(tag) = to_tag {
                                    info!("📝 [SIP] Saved To-Tag for ICCID {}: {}", iccid_clone, tag);
                                    let mut sessions = reg_clone.active_sessions.write().await;
                                    sessions.insert(iccid_clone.clone(), tag);
                                }

                                info!("📞 [SIP] MicroSIP answered — sending ATA to modem (ICCID: '{}')", iccid_clone);
                                let result = manager.answer_call_by_iccid(&iccid_clone).await;
                                info!("📅 [HARDWARE] ATA result: {:?}", result);

                                // Modem channel stabilization delay
                                tokio::time::sleep(tokio::time::Duration::from_millis(1000)).await;

                                if let Ok(modem) = manager.get_modem_by_iccid(&iccid_clone).await {
                                    let local_rtp_port = 10000;
                                    info!("🎙️ Starting Audio Bridge for modem {} -> client {} (Local Port: {})", modem.port_name, client_rtp_addr, local_rtp_port);
                                    let bridge = crate::sip::audio_bridge::VoiceBridge::new(modem, client_rtp_addr, local_rtp_port);
                                    std::sync::Arc::new(bridge).start().await;
                                }
                            }
                        });
                    }
                }
            }
        }
    }
}
