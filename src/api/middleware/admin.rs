use axum::{
    extract::Request,
    middleware::Next,
    response::Response,
};
use crate::{api::middleware::auth::CurrentUser, error::AppError};

pub async fn admin_only_middleware(
    req: Request,
    next: Next,
) -> Result<Response, AppError> {
    let current_user = req
        .extensions()
        .get::<CurrentUser>()
        .ok_or(AppError::Unauthorized)?;

    if !current_user.0.is_admin {
        return Err(AppError::Forbidden);
    }

    Ok(next.run(req).await)
}
