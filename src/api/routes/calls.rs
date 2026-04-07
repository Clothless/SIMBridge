use axum::{Extension, Json};
use axum::http::StatusCode;
use sqlx::PgPool;
use uuid::Uuid;
use crate::{api::dto::{DialRequest, CallResponse}, error::AppError};
use crate::api::dto::CallActionRequest;
use tracing::info;
use crate::modem::manager::ModemManager;
use crate::api::dto::UssdRequest;
use crate::api::dto::RawAtRequest;

#[tracing::instrument(name="call_dial", skip(pool, manager, payload), fields(number=%payload.number, iccid=%payload.iccid))]
pub async fn dial(
    Extension(pool): Extension<PgPool>,
    Extension(manager): Extension<ModemManager>,
    Json(payload): Json<DialRequest>,
) -> Result<Json<CallResponse>, AppError> {
    // 1. Physical Dial
    manager.dial_by_iccid(&payload.iccid, &payload.number).await?;

    // 2. Find SIM ID for logging
    let sim = sqlx::query!("SELECT id FROM sim_cards WHERE iccid = $1", payload.iccid)
        .fetch_one(&pool)
        .await?;

    // 3. Log the outbound call attempt
    let log = sqlx::query!(
        "INSERT INTO call_logs (id, sim_id, direction, remote, state) 
         VALUES ($1, $2, 'Outbound', $3, 'Dialing') 
         RETURNING *",
        Uuid::new_v4(), sim.id, payload.number
    ).fetch_one(&pool).await?;

    Ok(Json(CallResponse {
        id: log.id,
        sim_id: log.sim_id,
        direction: log.direction,
        remote: log.remote,
        state: log.state,
        started_at: log.started_at,
        duration_secs: None,
    }))
}

#[utoipa::path(
    post,
    path = "/ussd/send",
    tag = "USSD",
    request_body = UssdRequest,
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "USSD request initiated"),
        (status = 401, description = "Unauthorized")
    )
)]
pub async fn send_ussd(
    Extension(manager): Extension<ModemManager>,
    Json(payload): Json<UssdRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    info!("🚀 [USSD] Request received for ICCID: {} with code: {}", payload.iccid, payload.code);

    let result = manager.send_ussd_by_iccid(&payload.iccid, &payload.code).await?;
    
    info!("✅ [USSD] Modem accepted command: {}", result);

    Ok(Json(serde_json::json!({
        "status": "sent",
        "message": result
    })))
}


#[utoipa::path(
    post,
    path = "/modems/at-command",
    tag = "Diagnostics",
    request_body = RawAtRequest,
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Command executed", body = String),
        (status = 401, description = "Unauthorized")
    )
)]
pub async fn execute_at_command(
    Extension(manager): Extension<ModemManager>,
    Json(payload): Json<RawAtRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let raw_response = manager.send_raw_at_command(&payload.iccid, &payload.command).await?;
    
    Ok(Json(serde_json::json!({
        "command": payload.command,
        "response": raw_response.trim()
    })))
}

/// POST /calls/answer
pub async fn answer_call(
    Extension(manager): Extension<ModemManager>,
    Json(payload): Json<CallActionRequest>,
) -> Result<StatusCode, AppError> {
    // Routes to manager -> modem.answer_call()
    manager.answer_call_by_iccid(&payload.iccid).await?;
    info!("✅ Manually answered call for SIM: {}", payload.iccid);
    Ok(StatusCode::OK)
}

/// POST /calls/hangup
/// Use this to reject an incoming call or end an active one
pub async fn hangup_call(
    Extension(manager): Extension<ModemManager>,
    Json(payload): Json<CallActionRequest>,
) -> Result<StatusCode, AppError> {
    manager.hangup_call_by_iccid(&payload.iccid).await?;
    info!("📴 Call terminated for SIM: {}", payload.iccid);
    Ok(StatusCode::OK)
}