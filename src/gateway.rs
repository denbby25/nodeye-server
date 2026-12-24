pub(crate) mod processes;
mod service;
mod telemetry;

pub(crate) use nodeye_monitoring::gateway::Gateway;
pub(crate) use service::service;

pub(super) async fn cache_agent_data(
    db: &sqlx::SqlitePool,
    agent: uuid::Uuid,
    token_hash: &[u8],
    snapshot: serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE agent SET agent_data=?3
        WHERE id=?1 AND token_hash=?2 AND ready AND enabled AND agent_data IS NOT ?3",
    )
    .bind(agent.hyphenated())
    .bind(token_hash)
    .bind(snapshot.to_string())
    .execute(db)
    .await?;
    Ok(())
}
