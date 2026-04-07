use axum::{Extension, Json, extract::Query};
use serde::Deserialize;
use sqlx::PgPool;
use uuid::Uuid;
use crate::{api::dto::{SendSmsRequest, SmsResponse}, error::AppError};
use crate::modem::ModemManager;

#[derive(Deserialize)]
pub struct SmsQuery {
    pub sim_id: Option<Uuid>,
    pub limit: Option<i64>,
    pub page: Option<i64>,
}

#[utoipa::path(
    post,
    path = "/sms/send",
    tag = "SMS",
    request_body = SendSmsRequest,
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Message placed in outbox or sent synchronously depending on mode", body = SmsResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 422, description = "Invalid request", body = ErrorResponse)
    )
)]
#[tracing::instrument(name="sms_send", skip(pool, manager, payload))]
pub async fn send_sms(
    Extension(pool): Extension<PgPool>,
    Extension(manager): Extension<ModemManager>,
    Json(payload): Json<SendSmsRequest>,
) -> Result<Json<SmsResponse>, AppError> {
    // 1. Physical Send via ICCID
    manager.send_sms_by_iccid(&payload.iccid, &payload.to, &payload.body).await?;

    // 2. Find the database UUID for this ICCID to link the message record
    let sim_record = sqlx::query!(
        "SELECT id FROM sim_cards WHERE iccid = $1",
        payload.iccid
    )
        .fetch_optional(&pool)
        .await?
        .ok_or_else(|| AppError::Config("Physical SIM sent message, but ICCID not found in database".into()))?;

    // 3. Log the successful outbound message
    let msg = crate::db::queries::create_sms(
        &pool,
        sim_record.id,
        "Outbound",
        &payload.to,
        &payload.body,
        None,
        "Sent"
    ).await?;

    Ok(Json(SmsResponse {
        id: msg.id,
        sim_id: msg.sim_id,
        direction: msg.direction,
        remote: msg.remote,
        body: msg.body,
        status: msg.status,
        error: msg.error,
        created_at: msg.created_at,
    }))
}

#[utoipa::path(
    get,
    path = "/sms/inbox",
    tag = "SMS",
    security(("bearer_auth" = [])),
    params(
        ("sim_id" = Option<Uuid>, Query, description = "Filter by SIM ID"),
        ("page" = Option<i64>, Query, description = "Page offset (default 0)"),
        ("limit" = Option<i64>, Query, description = "Items per page (default 20)")
    ),
    responses(
        (status = 200, description = "Inbox items", body = Vec<SmsResponse>)
    )
)]
pub async fn get_inbox(
    Extension(pool): Extension<PgPool>,
    Query(query): Query<SmsQuery>,
) -> Result<Json<Vec<SmsResponse>>, AppError> {
    let limit = query.limit.unwrap_or(20);
    let offset = query.page.unwrap_or(0) * limit;

    // Simple raw query building for exact field filtering.
    // In production, consider using query builders like `sea-query`.
    let recs = sqlx::query!(
        r#"
        SELECT * FROM sms_messages WHERE direction = 'Inbound' 
        AND ($1::uuid IS NULL OR sim_id = $1::uuid)
        ORDER BY created_at DESC LIMIT $2 OFFSET $3
        "#,
        query.sim_id, limit, offset
    )
    .fetch_all(&pool)
    .await?;

    let responses: Vec<SmsResponse> = recs.into_iter().map(|s| SmsResponse {
        id: s.id,
        sim_id: s.sim_id,
        direction: s.direction,
        remote: s.remote,
        body: s.body,
        status: s.status,
        error: s.error,
        created_at: s.created_at,
    }).collect();

    Ok(Json(responses))
}
