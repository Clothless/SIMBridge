pub mod dto;
pub mod docs;
pub mod routes;
pub mod middleware;

use axum::{
    routing::{get, post},
    Router, Extension,
};
use sqlx::PgPool;
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;
use utoipa_redoc::{Redoc, Servable};
use tower_http::{trace::TraceLayer, cors::CorsLayer};
use crate::api::docs::ApiDoc;
use crate::modem::ModemManager;

pub fn router(pool: PgPool, modem_manager: ModemManager) -> Router {
    let openapi = ApiDoc::openapi();

    let api_routes = Router::new()
        .route("/sims", get(routes::sims::list_sims))
        .route("/sims/:id", get(routes::sims::get_sim))
        
        .route("/sms/send", post(routes::sms::send_sms))
        .route("/sms/inbox", get(routes::sms::get_inbox))
        
        .route("/calls/dial", post(routes::calls::dial))
        .route("/calls/answer", post(routes::calls::answer_call))
        .route("/calls/hangup", post(routes::calls::hangup_call))
        .route("/ussd/send", post(routes::calls::send_ussd))
        .route("/modems/at-command", post(routes::calls::execute_at_command))
        
        .nest("/tokens", Router::new()
            .route("/", post(routes::tokens::create_token).get(routes::tokens::list_tokens))
            .layer(axum::middleware::from_fn(crate::api::middleware::admin::admin_only_middleware))
        )
        
        .nest("/traces", Router::new()
            .route("/spans", get(routes::traces::spans))
            .layer(axum::middleware::from_fn(crate::api::middleware::admin::admin_only_middleware))
        )
        
        .layer(axum::middleware::from_fn(crate::api::middleware::auth::require_auth_middleware));

    let public_routes = Router::new()
        .route("/health", get(routes::health::health_check));

    Router::new()
        .merge(public_routes)
        .nest("/", api_routes)
        // Docs
        .merge(SwaggerUi::new("/docs").url("/docs/openapi.json", openapi.clone()))
        .merge(Redoc::with_url("/docs/redoc", openapi))
        .layer(Extension(modem_manager))
        .layer(Extension(pool))
        .layer(axum::middleware::from_fn(crate::api::middleware::trace_request::trace_request_middleware))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
}
