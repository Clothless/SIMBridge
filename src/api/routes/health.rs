use axum::{Extension, Json};
use crate::{api::dto::HealthResponse, error::AppError, modem::ModemManager};
use sqlx::PgPool;
use std::time::Instant;
use once_cell::sync::Lazy;

static START_TIME: Lazy<Instant> = Lazy::new(Instant::now);

#[utoipa::path(
    get,
    path = "/health",
    tag = "Health",
    responses(
        (status = 200, description = "Service is healthy", body = HealthResponse)
    )
)]
pub async fn health_check(
    Extension(pool): Extension<PgPool>,
    Extension(modem_manager): Extension<ModemManager>,
) -> Result<Json<HealthResponse>, AppError> {
    // Check DB
    let db_status = match sqlx::query!("SELECT 1 as val").fetch_one(&pool).await {
        Ok(_) => "Ok".to_string(),
        Err(_) => "Error".to_string(),
    };

    let modem_count = modem_manager.modem_count().await;
    let uptime = START_TIME.elapsed().as_secs();

    Ok(Json(HealthResponse {
        status: "Ok".to_string(),
        db: db_status,
        modem_count,
        uptime_secs: uptime,
    }))
}
