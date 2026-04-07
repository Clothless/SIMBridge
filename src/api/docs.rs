use utoipa::{OpenApi, Modify};
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};

#[derive(OpenApi)]
#[openapi(
    paths(
        super::routes::sims::list_sims,
        super::routes::sims::get_sim,
        super::routes::sms::send_sms,
        super::routes::sms::get_inbox,
        // super::routes::calls::call_dial,
        super::routes::tokens::create_token,
        super::routes::tokens::list_tokens,
        super::routes::health::health_check,
    ),
    components(
        schemas(
            crate::api::dto::SimCardResponse,
            crate::api::dto::SendSmsRequest,
            crate::api::dto::SmsResponse,
            crate::api::dto::DialRequest,
            crate::api::dto::CallResponse,
            crate::api::dto::CreateTokenRequest,
            crate::api::dto::CreateTokenResponse,
            crate::api::dto::TokenInfoResponse,
            crate::api::dto::ErrorResponse,
            crate::api::dto::HealthResponse,
        )
    ),
    modifiers(&SecurityAddon),
    tags(
        (name = "Health", description = "Health endpoints"),
        (name = "Tokens", description = "Administration tokens"),
        (name = "SIM Cards", description = "SIM card endpoints"),
        (name = "SMS", description = "SMS sending and inbox operations"),
        (name = "Calls", description = "Voice call operations"),
        (name = "Traces", description = "Telemetry and trace queries")
    )
)]
pub struct ApiDoc;

pub struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "bearer_auth",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .bearer_format("API Key")
                        .build(),
                ),
            )
        }
    }
}
