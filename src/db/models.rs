use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Serialize, Deserialize, FromRow, Clone)]
pub struct ApiToken {
    pub id: Uuid,
    pub label: String,
    pub token_hash: String,
    pub is_admin: bool,
    pub webhook_url: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, Deserialize, FromRow, Clone)]
pub struct SimCard {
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

#[derive(Debug, Serialize, Deserialize, FromRow, Clone)]
pub struct SmsMessage {
    pub id: Uuid,
    pub sim_id: Uuid,
    pub direction: String,
    pub remote: String,
    pub body: String,
    pub pdu_raw: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub delivered_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, Deserialize, FromRow, Clone)]
pub struct CallLog {
    pub id: Uuid,
    pub sim_id: Uuid,
    pub direction: String,
    pub remote: String,
    pub state: String,
    pub started_at: DateTime<Utc>,
    pub answered_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_secs: Option<i32>,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, FromRow, Clone)]
pub struct TraceSpan {
    pub id: Uuid,
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub name: String,
    pub level: String,
    pub target: String,
    pub status: String,
    pub error_message: Option<String>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_ms: Option<i64>,
    pub sim_id: Option<Uuid>,
    pub token_id: Option<Uuid>,
    pub http_method: Option<String>,
    pub http_path: Option<String>,
    pub http_status: Option<i32>,
    pub client_ip: Option<String>,
    pub at_command: Option<String>,
    pub at_response: Option<String>,
    pub modem_port: Option<String>,
    pub call_id: Option<Uuid>,
    pub sms_id: Option<Uuid>,
}

#[derive(Debug, Serialize, Deserialize, FromRow, Clone)]
pub struct TraceEvent {
    pub id: Uuid,
    pub span_id: Option<String>,
    pub trace_id: String,
    pub level: String,
    pub target: String,
    pub message: String,
    pub fields: Option<sqlx::types::JsonValue>,
    pub occurred_at: DateTime<Utc>,
}
