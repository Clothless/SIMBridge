use serde::Deserialize;

#[derive(Debug, Deserialize, Clone)]
pub struct Config {
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    pub modems: ModemsConfig,
    pub tracing: TracingConfig,
    pub webhooks: WebhooksConfig,
    pub docs: DocsConfig,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ServerConfig {
    pub bind: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct DatabaseConfig {
    pub url: String,
    pub max_connections: u32,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ModemsConfig {
    pub poll_interval_secs: u64,
    pub sms_poll_interval_secs: u64,
    pub port_glob: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct TracingConfig {
    pub level: String,
    pub pg_buffer_size: usize,
    pub pg_flush_interval_ms: u64,
    pub pg_batch_size: usize,
}

#[derive(Debug, Deserialize, Clone)]
pub struct WebhooksConfig {
    pub timeout_secs: u64,
    pub max_retries: u32,
}

#[derive(Debug, Deserialize, Clone)]
pub struct DocsConfig {
    pub enabled: bool,
    pub title: String,
    pub version: String,
}

impl Config {
    pub fn load() -> Result<Self, config::ConfigError> {
        config::Config::builder()
            .add_source(config::File::with_name("config.toml").required(false))
            .add_source(config::Environment::with_prefix("SIMBRIDGE").separator("__"))
            .build()?
            .try_deserialize()
    }
}
