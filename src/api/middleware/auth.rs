use axum::{
    extract::Request,
    middleware::Next,
    response::Response,
};
use sqlx::PgPool;
use crate::{db::{queries, models::ApiToken}, error::AppError};
use sha2::{Sha256, Digest};

#[derive(Clone)]
pub struct CurrentUser(pub ApiToken);

pub async fn require_auth_middleware(
    mut req: Request,
    next: Next,
) -> Result<Response, AppError> {
    let pool = req.extensions().get::<PgPool>().ok_or(AppError::Anyhow(anyhow::anyhow!("DB Pool missing")))?;

    // Extract Bearer token
    let auth_header = req.headers().get("Authorization").and_then(|h| h.to_str().ok());
    let token_str = if let Some(h) = auth_header {
        if h.starts_with("Bearer ") {
            h.trim_start_matches("Bearer ").to_string()
        } else {
            return Err(AppError::Unauthorized);
        }
    } else {
        return Err(AppError::Unauthorized);
    };

    // Hash the cleartext token
    let mut hasher = Sha256::new();
    hasher.update(token_str.as_bytes());
    let hashed = hex::encode(hasher.finalize());

    // Validate in DB
    tracing::info!("Validating token hash: {}", hashed);
    let token_opt = queries::get_token_by_hash(pool, &hashed).await?;
    
    if token_opt.is_none() {
        tracing::warn!("Token not found for hash: {}", hashed);
        return Err(AppError::Unauthorized);
    }
    
    let token = token_opt.unwrap();
    tracing::info!("Token authorized for: {} (Admin: {})", token.label, token.is_admin);
    
    // Add token context to request extensions
    let _ = queries::mark_token_used(pool, token.id).await;

    // Attach to trace span if possible
    tracing::Span::current().record("token_id", &token.id.to_string().as_str());

    req.extensions_mut().insert(CurrentUser(token));

    let res = next.run(req).await;
    Ok(res)
}
