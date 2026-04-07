use axum::{Extension, Json, extract::Path};
use sqlx::PgPool;
use uuid::Uuid;
use crate::{api::dto::{SimCardResponse}, error::AppError};

#[utoipa::path(
    get,
    path = "/sims",
    tag = "SIM Cards",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "List all SIM cards", body = Vec<SimCardResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse)
    )
)]
pub async fn list_sims(Extension(pool): Extension<PgPool>) -> Result<Json<Vec<SimCardResponse>>, AppError> {
    let sims = crate::db::queries::list_sims(&pool).await?;
    let resp: Vec<SimCardResponse> = sims
        .into_iter()
        .filter(|s| s.iccid.is_some()) // Only return COM ports that have a detected SIM card
        .map(|s| SimCardResponse {
            id: s.id,
            port: s.port,
            iccid: s.iccid,
            phone_number: s.phone_number,
            operator: s.operator,
            state: s.state,
            signal: s.signal,
            registered_at: s.registered_at,
            last_seen_at: s.last_seen_at,
        })
        .collect();

    Ok(Json(resp))
}

#[utoipa::path(
    get,
    path = "/sims/{id}",
    tag = "SIM Cards",
    params(
        ("id" = Uuid, Path, description = "Database ID of SIM card to get")
    ),
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "SIM card found", body = SimCardResponse),
        (status = 404, description = "Not found", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse)
    )
)]
pub async fn get_sim(
    Extension(pool): Extension<PgPool>,
    Path(id): Path<Uuid>,
) -> Result<Json<SimCardResponse>, AppError> {
    let sim = crate::db::queries::get_sim(&pool, id)
        .await?
        .ok_or(AppError::NotFound("SIMcard not found".into()))?;

    Ok(Json(SimCardResponse {
        id: sim.id,
        port: sim.port,
        iccid: sim.iccid,
        phone_number: sim.phone_number,
        operator: sim.operator,
        state: sim.state,
        signal: sim.signal,
        registered_at: sim.registered_at,
        last_seen_at: sim.last_seen_at,
    }))
}
