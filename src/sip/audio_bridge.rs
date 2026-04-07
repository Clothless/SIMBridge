use std::sync::Arc;
use tokio::net::UdpSocket;
use std::net::SocketAddr;
use tracing::{info, error, debug};
use crate::modem::Modem;
use tokio::time::{interval, Duration};
use std::io::Write;

/// The VoiceBridge manages the bi-directional audio stream between
/// the Modem's PCUI port (Raw PCM) and the SIP Client (RTP/G.711).
pub struct VoiceBridge {
    pub modem: Modem,
    pub client_rtp_addr: SocketAddr,
    pub local_rtp_port: u16,
}

impl VoiceBridge {
    pub fn new(modem: Modem, client_rtp_addr: SocketAddr, local_rtp_port: u16) -> Self {
        Self { modem, client_rtp_addr, local_rtp_port }
    }

    pub async fn start(self: Arc<Self>) {
        info!("🎙️ Starting Audio Bridge for modem {} -> client {}", self.modem.port_name, self.client_rtp_addr);

        let bridge_rx = self.clone();
        let bridge_tx = self.clone();

        // 1. Task: Modem (PCM) -> Client (RTP)
        tokio::spawn(async move {
            if let Err(e) = bridge_rx.run_upstream_loop().await {
                error!("❌ Audio Bridge Upstream Error: {}", e);
            }
        });

        // 2. Task: Client (RTP) -> Modem (PCM)
        tokio::spawn(async move {
            if let Err(e) = bridge_tx.run_downstream_loop().await {
                error!("❌ Audio Bridge Downstream Error: {}", e);
            }
        });
    }

    /// Reads raw PCM from Modem PCUI and sends RTP to Client.
    async fn run_upstream_loop(&self) -> anyhow::Result<()> {
        let pcui = {
            let pcui_lock = self.modem.pcui_modem.lock().unwrap();
            match pcui_lock.as_ref() {
                Some(p) => p.clone(),
                None => {
                    error!("Cannot start audio bridge: No PCUI port paired for {}", self.modem.port_name);
                    return Ok(());
                }
            }
        };
        // lock is dropped here

        let port = pcui.port.clone();
        let udp_socket = UdpSocket::bind("0.0.0.0:0").await?; // Transient local port for RTP
        let mut seq: u16 = 0;
        let mut timestamp: u32 = 0;

        // PCUI provides raw PCM (8000Hz, 16-bit, Mono)
        // 20ms of audio = 160 samples = 320 bytes.
        let mut pcm_buf = [0u8; 320];
        let mut interval = interval(Duration::from_millis(20));

        loop {
            interval.tick().await;

            let n = {
                let mut p = port.lock().unwrap();
                p.read(&mut pcm_buf).unwrap_or(0)
            };

            if n > 0 {
                // Convert PCM to G.711 ALAW logic will go here
                // For now, let's just log and prepare the RTP packet
                let alaw_payload: Vec<u8> = pcm_buf.chunks_exact(2)
                    .map(|c| {
                        let sample = i16::from_le_bytes([c[0], c[1]]);
                        ezk_g711::alaw::encode(sample)
                    })
                    .collect();

                // Construct a basic RTP packet (12 byte header)
                // [V=2,P=0,X=0,CC=0] [M, PT=8 (PCMA)] [Sequence Number]
                // [Timestamp] [SSRC]
                let mut rtp_packet = Vec::with_capacity(12 + alaw_payload.len());
                rtp_packet.push(0x80); // V=2
                rtp_packet.push(0x08); // PT=8 (PCMA)
                rtp_packet.extend_from_slice(&seq.to_be_bytes());
                rtp_packet.extend_from_slice(&timestamp.to_be_bytes());
                rtp_packet.extend_from_slice(&[0, 0, 0, 1]); // SSRC=1
                rtp_packet.extend_from_slice(&alaw_payload);

                let _ = udp_socket.send_to(&rtp_packet, self.client_rtp_addr).await;
                
                if seq % 50 == 0 {
                    info!("📡 [PCM->RTP] Data flow active for {} (Seq: {})", self.modem.port_name, seq);
                }

                seq = seq.wrapping_add(1);
                timestamp = timestamp.wrapping_add(160);
            }
        }
    }

    /// Receives RTP from Client and writes raw PCM to Modem PCUI.
    async fn run_downstream_loop(&self) -> anyhow::Result<()> {
        let pcui = {
            let pcui_lock = self.modem.pcui_modem.lock().unwrap();
            match pcui_lock.as_ref() {
                Some(p) => p.clone(),
                None => {
                    error!("Cannot start audio bridge: No PCUI port paired for {}", self.modem.port_name);
                    return Ok(());
                }
            }
        };
        // lock is dropped here

        use socket2::{Socket, Domain, Type, Protocol};
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;

        // Allow the bridge to take over the port even if a previous call's socket is in TIME_WAIT
        socket.set_reuse_address(true)?;
        #[cfg(not(windows))]
        socket.set_reuse_port(true)?;

        let local_addr = SocketAddr::new("0.0.0.0".parse()?, self.local_rtp_port);
        socket.bind(&local_addr.into())?;
        let udp_socket = UdpSocket::from_std(socket.into())?;

        info!("🎧 Audio downstream listening on port {} (SO_REUSEADDR)", self.local_rtp_port);
        let mut buf = [0u8; 2048];

        loop {
            let (n, addr) = udp_socket.recv_from(&mut buf).await?;
            if addr != self.client_rtp_addr {
                continue; // Only process packets from the intended client
            }

            // RTP Header is 12 bytes.
            if n > 12 {
                let payload = &buf[12..n];
                let mut pcm_bytes = Vec::with_capacity(payload.len() * 2);

                for &alaw_byte in payload {
                    let sample = ezk_g711::alaw::decode(alaw_byte);
                    pcm_bytes.extend_from_slice(&sample.to_le_bytes());
                }

                // Write to PCUI (Huawei Expects raw i16 little-endian samples)
                {
                    let mut p = pcui.port.lock().unwrap();
                    let _ = p.write_all(&pcm_bytes);
                    if n % 50 == 0 {
                        debug!("🔊 [RTP->PCM] Written payload chunk to {}", pcui.port_name);
                    }
                }
            }
        }
    }
}
