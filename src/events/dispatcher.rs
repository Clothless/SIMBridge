use serde::Serialize;
use reqwest::Client;
use std::time::Duration;
use tracing::{info, warn, error};

#[derive(Serialize, Debug, Clone)]
pub struct WebhookPayload {
    pub event_type: String,
    pub data: serde_json::Value,
}

pub struct WebhookDispatcher {
    client: Client,
    max_retries: u32,
}

impl WebhookDispatcher {
    pub fn new(timeout_secs: u64, max_retries: u32) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .unwrap_or_default();

        Self { client, max_retries }
    }

    #[tracing::instrument(name="webhook_dispatch", skip(self, payload), fields(url=%url, event_type=%payload.event_type, attempt, http_status))]
    pub async fn dispatch(&self, url: &str, payload: &WebhookPayload) {
        let mut attempt = 1;

        while attempt <= self.max_retries {
            tracing::Span::current().record("attempt", &attempt);
            info!("Dispatching webhook to {} (attempt {}/{})", url, attempt, self.max_retries);

            match self.client.post(url).json(payload).send().await {
                Ok(response) => {
                    tracing::Span::current().record("http_status", &response.status().as_u16());
                    if response.status().is_success() {
                        info!("Webhook dispatched successfully");
                        return;
                    } else {
                        warn!("Webhook returned error status: {}", response.status());
                    }
                }
                Err(e) => {
                    error!("Webhook dispatch failed: {:?}", e);
                }
            }

            tokio::time::sleep(Duration::from_secs(2u64.pow(attempt))).await;
            attempt += 1;
        }

        error!("Webhook dispatch failed after {} attempts", self.max_retries);
    }
}
