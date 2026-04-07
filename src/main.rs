pub mod api;
pub mod config;
pub mod db;
pub mod error;
pub mod modem;
pub mod tracing_layer;
pub mod events;
pub mod sip;

use std::time::Duration;
use tokio::sync::mpsc;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};
use sqlx::postgres::PgPoolOptions;
use crate::modem::{ModemManager, run_modem_manager};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // 1. Load config
    let cfg = config::Config::load()?;

    // 2. Setup Tracing
    let (trace_tx, trace_rx) = mpsc::channel(cfg.tracing.pg_buffer_size);
    let pg_layer = tracing_layer::pg_layer::PgTracingLayer::new(trace_tx);

    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new(&cfg.tracing.level))
        .with(tracing_subscriber::fmt::layer().json()) // stdout JSON logger
        .with(pg_layer)
        .init();

    tracing::info!("Initializing SIMBridge...");

    // 3. Connect DB
    tracing::info!("Connecting to PostgreSQL: {}", cfg.database.url);
    let pool = PgPoolOptions::new()
        .max_connections(cfg.database.max_connections)
        .connect(&cfg.database.url)
        .await?;

    // Run Migrations (Assuming we run them via slqx-cli, but let's do programmatically if possible later. For now just connect).

    // 7. Initialize SIP Gateway / VoIP Bridge
    let sip_registrar = sip::server::SipRegistrar::default();
    tokio::spawn(sip::server::run_sip_server(sip_registrar.clone()));

    // 8. Initialize Modem Manager
    let modem_manager = ModemManager::new(
        pool.clone(), 
        cfg.modems.port_glob.clone(),
        sip_registrar.clone()
    );

    // 8b. Link SIP back to Modem Manager for bidirectional control
    sip_registrar.set_modem_manager(modem_manager.clone()).await;
    
    // 9. Start Modem Manager Background Task
    tokio::spawn(run_modem_manager(
        modem_manager.clone(),
        cfg.modems.poll_interval_secs,
    ));

    // 10. Start Trace Writer Background Task
    tokio::spawn(tracing_layer::pg_layer::pg_trace_writer_task(
        pool.clone(),
        trace_rx,
        cfg.tracing.pg_batch_size,
        Duration::from_millis(cfg.tracing.pg_flush_interval_ms),
    ));

    // 11. Build Web Router
    let app = api::router(pool, modem_manager);

    // 6. Start Server
    let listener = tokio::net::TcpListener::bind(&cfg.server.bind).await?;
    tracing::info!("Server listening on {}", cfg.server.bind);
    axum::serve(listener, app).await?;

    Ok(())
}
