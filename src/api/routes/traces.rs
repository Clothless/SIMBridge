// Admin specific querying. Will implement stub for now.
use axum::{Extension, Json};
use sqlx::PgPool;
use crate::error::AppError;

pub async fn spans(Extension(_pool): Extension<PgPool>) -> Result<Json<serde_json::Value>, AppError> {
    Ok(Json(serde_json::json!([])))
}
