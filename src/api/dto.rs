use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;
use chrono::{DateTime, Utc};

// Auth

#[derive(Serialize, Deserialize, ToSchema)]
pub struct CreateTokenRequest {
    #[schema(example = "Prod Webhook Key")]
    pub label: String,
    
    #[schema(example = "true")]
    pub is_admin: bool,
    
    #[schema(example = "https://example.com/webhook")]
    pub webhook_url: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct CreateTokenResponse {
    #[schema(example = "sim_abc123...")]
    pub token: String,
    
    #[schema(example = "550e8400-e29b-41d4-a716-446655440000")]
    pub id: Uuid,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct TokenInfoResponse {
    pub id: Uuid,
    pub label: String,
    pub is_admin: bool,
    pub webhook_url: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

// Sim

#[derive(Serialize, Deserialize, ToSchema)]
pub struct SimCardResponse {
    pub id: Uuid,
    pub port: String,
    pub iccid: Option<String>,
    pub phone_number: Option<String>,
    pub operator: Option<String>,
    pub state: String,
    pub signal: Option<i32>,
    pub registered_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

#[derive(serde::Deserialize)]
pub struct UssdRequest {
    pub iccid: String,
    pub code: String,
}

#[derive(serde::Deserialize)]
pub struct RawAtRequest {
    pub iccid: String,
    pub command: String,
}

// SMS

#[derive(Serialize, Deserialize, ToSchema)]
pub struct SendSmsRequest {
    #[schema(example = "550e8400-e29b-41d4-a716-446655440000")]
    pub iccid: String,
    
    #[schema(example = "+1234567890")]
    pub to: String,
    
    #[schema(example = "Hello from SIMBridge")]
    pub body: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct SmsResponse {
    pub id: Uuid,
    pub sim_id: Uuid,
    pub direction: String,
    pub remote: String,
    pub body: String,
    pub status: String,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
}

// Calls

#[derive(Serialize, Deserialize, ToSchema)]
pub struct DialRequest {
    #[schema(example = "550e8400-e29b-41d4-a716-446655440000")]
    pub sim_id: Uuid,
    
    #[schema(example = "+1234567890")]
    pub number: String,
    pub iccid: String
}

#[derive(serde::Deserialize)]
pub struct CallActionRequest {
    pub iccid: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct CallResponse {
    pub id: Uuid,
    pub sim_id: Uuid,
    pub direction: String,
    pub remote: String,
    pub state: String,
    pub started_at: DateTime<Utc>,
    pub duration_secs: Option<i32>,
}

// General

#[derive(Serialize, Deserialize, ToSchema)]
pub struct ErrorResponse {
    #[schema(example = "Not found")]
    pub error: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct HealthResponse {
    pub status: String,
    pub db: String,
    pub modem_count: usize,
    pub uptime_secs: u64,
}
