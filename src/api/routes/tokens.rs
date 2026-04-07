use axum::{Extension, Json};
use sqlx::PgPool;
use crate::{api::dto::{CreateTokenRequest, CreateTokenResponse, TokenInfoResponse}, error::AppError};
use sha2::{Sha256, Digest};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::RngCore;

#[utoipa::path(
    post,
    path = "/tokens",
    request_body = CreateTokenRequest,
    tag = "Tokens",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Token created", body = CreateTokenResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse)
    )
)]
pub async fn create_token(
    Extension(pool): Extension<PgPool>,
    Json(payload): Json<CreateTokenRequest>,
) -> Result<Json<CreateTokenResponse>, AppError> {
    // Generate a secure random token
    let mut random_bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut random_bytes);
    let cleartext_token = format!("sim_{}", URL_SAFE_NO_PAD.encode(random_bytes));

    // Hash it for DB storage
    let mut hasher = Sha256::new();
    hasher.update(cleartext_token.as_bytes());
    let token_hash = hex::encode(hasher.finalize());

    // Assume current user is admin for this endpoint, realistically we'd check req extensions
    let id = sqlx::query!(
        "INSERT INTO api_tokens (label, token_hash, is_admin, webhook_url) VALUES ($1, $2, $3, $4) RETURNING id",
        payload.label, token_hash, payload.is_admin, payload.webhook_url
    )
    .fetch_one(&pool)
    .await?
    .id;

    Ok(Json(CreateTokenResponse {
        token: cleartext_token,
        id,
    }))
}

#[utoipa::path(
    get,
    path = "/tokens",
    tag = "Tokens",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "List of tokens", body = Vec<TokenInfoResponse>)
    )
)]
pub async fn list_tokens(Extension(pool): Extension<PgPool>) -> Result<Json<Vec<TokenInfoResponse>>, AppError> {
    let tokens = sqlx::query_as!(
        TokenInfoResponse,
        "SELECT id, label, is_admin, webhook_url, created_at, last_used_at FROM api_tokens"
    )
    .fetch_all(&pool)
    .await?;

    Ok(Json(tokens))
}
