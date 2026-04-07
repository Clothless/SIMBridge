use axum::{extract::Request, middleware::Next, response::Response};
use tracing::{info_span, Instrument};

pub async fn trace_request_middleware(
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().to_string();
    let path = req.uri().path().to_string();
    
    // In Axum, extracting IP can be done via headers or ConnectInfo. Simple fallback here.
    let ip = req
        .headers()
        .get("x-forwarded-for")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("unknown")
        .to_string();

    let span = info_span!(
        "http_request",
        method = %method,
        path = %path,
        client_ip = %ip,
        token_id = tracing::field::Empty,
        http_status = tracing::field::Empty
    );

    let res = next.run(req).instrument(span.clone()).await;

    // Record response status
    span.record("http_status", &res.status().as_u16());

    res
}
