use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum AppError {
    #[error("Database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("Serial port error: {0}")]
    SerialPort(#[from] serialport::Error),

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("Unauthorized")]
    Unauthorized,

    #[error("Forbidden")]
    Forbidden,

    #[error("Modem error: {0}")]
    ModemError(String),

    #[error("Validation error: {0}")]
    ValidationError(String),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Anyhow(#[from] anyhow::Error),

    #[error("Configuration error: {0}")]
    Config(String),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, error_message) = match self {
            AppError::Database(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error".to_string()),
            AppError::SerialPort(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error".to_string()),
            AppError::Anyhow(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error".to_string()),
            AppError::Io(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error".to_string()),
            AppError::NotFound(ref msg) => (StatusCode::NOT_FOUND, msg.clone()),
            AppError::Unauthorized => (StatusCode::UNAUTHORIZED, "Unauthorized".to_string()),
            AppError::Forbidden => (StatusCode::FORBIDDEN, "Forbidden".to_string()),
            AppError::ModemError(ref msg) => (StatusCode::BAD_GATEWAY, msg.clone()),
            AppError::ValidationError(ref msg) => (StatusCode::UNPROCESSABLE_ENTITY, msg.clone()),
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error".to_string())
        };

        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!("Server error: {:?}", self);
        }

        let body = Json(json!({
            "error": error_message
        }));

        (status, body).into_response()
    }
}
