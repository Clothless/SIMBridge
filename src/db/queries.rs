use crate::db::models::{ApiToken, SimCard, SmsMessage};
use sqlx::{PgPool, Result};
use uuid::Uuid;

pub async fn get_token_by_hash(pool: &PgPool, token_hash: &str) -> Result<Option<ApiToken>> {
    sqlx::query_as!(
        ApiToken,
        "SELECT * FROM api_tokens WHERE token_hash = $1",
        token_hash
    )
    .fetch_optional(pool)
    .await
}

pub async fn list_sims(pool: &PgPool) -> Result<Vec<SimCard>> {
    sqlx::query_as!(SimCard, "SELECT * FROM sim_cards")
        .fetch_all(pool)
        .await
}

pub async fn get_sim(pool: &PgPool, id: Uuid) -> Result<Option<SimCard>> {
    sqlx::query_as!(SimCard, "SELECT * FROM sim_cards WHERE id = $1", id)
        .fetch_optional(pool)
        .await
}

pub async fn get_sim_by_port(pool: &PgPool, port: &str) -> Result<Option<SimCard>> {
    sqlx::query_as!(SimCard, "SELECT * FROM sim_cards WHERE port = $1", port)
        .fetch_optional(pool)
        .await
}

pub async fn upsert_sim(
    pool: &PgPool,
    port: &str,
    iccid: Option<&str>,
    phone_number: Option<&str>,
    operator: Option<&str>,
    state: &str,
    signal: Option<i32>,
) -> Result<SimCard> {
    sqlx::query_as!(
        SimCard,
        r#"
        INSERT INTO sim_cards (port, iccid, phone_number, operator, state, signal, last_seen_at)
        VALUES ($1, $2, $3, $4, $5, $6, NOW())
        ON CONFLICT (port) DO UPDATE
        SET iccid = EXCLUDED.iccid,
            phone_number = EXCLUDED.phone_number,
            operator = EXCLUDED.operator,
            state = EXCLUDED.state,
            signal = EXCLUDED.signal,
            last_seen_at = NOW()
        RETURNING *
        "#,
        port,
        iccid,
        phone_number,
        operator,
        state,
        signal
    )
    .fetch_one(pool)
    .await
}

pub async fn create_sms(
    pool: &PgPool,
    sim_id: Uuid,
    direction: &str,
    remote: &str,
    body: &str,
    pdu_raw: Option<&str>,
    status: &str,
) -> Result<SmsMessage> {
    sqlx::query_as!(
        SmsMessage,
        r#"
        INSERT INTO sms_messages (sim_id, direction, remote, body, pdu_raw, status)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING *
        "#,
        sim_id,
        direction,
        remote,
        body,
        pdu_raw,
        status
    )
    .fetch_one(pool)
    .await
}

pub async fn mark_token_used(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query!("UPDATE api_tokens SET last_used_at = NOW() WHERE id = $1", id)
        .execute(pool)
        .await?;
    Ok(())
}
