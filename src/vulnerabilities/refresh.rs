use chrono::Utc;
use nodeye_monitoring::vulnerabilities::{MAX_RETRIES, RETRY_INTERVAL, ScanResult};
use sqlx::{SqliteConnection, SqlitePool};
use uuid::Uuid;

use super::{notify_critical, store};

#[derive(sqlx::FromRow)]
pub(super) struct Target {
    pub(super) container_id: String,
    previous_id: String,
}

pub(super) async fn clear(conn: &mut SqliteConnection, agent: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM vulnerability_refresh WHERE agent_id=?1")
        .bind(agent.hyphenated())
        .execute(conn)
        .await?;
    Ok(())
}

// A full scan covers replacements queued before its inventory was read.
pub(super) async fn cover(
    conn: &mut SqliteConnection,
    agent: Uuid,
    report: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE vulnerability_refresh SET covered_report=?2 WHERE agent_id=?1")
        .bind(agent.hyphenated())
        .bind(report.hyphenated())
        .execute(conn)
        .await?;
    Ok(())
}

pub(super) async fn finish_full(
    conn: &mut SqliteConnection,
    agent: Uuid,
    report: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM vulnerability_refresh WHERE agent_id=?1 AND covered_report=?2")
        .bind(agent.hyphenated())
        .bind(report.hyphenated())
        .execute(conn)
        .await?;
    Ok(())
}

pub(super) async fn claim(
    conn: &mut SqliteConnection,
    agent: Uuid,
    now: i64,
    lease: i64,
    pending: Uuid,
) -> Result<Option<Target>, sqlx::Error> {
    let claimed = sqlx::query(
        "UPDATE vulnerability_scan SET lease_until=?3, pending_report_id=?4
         WHERE agent_id=?1 AND enabled AND lease_until<=?2 AND report_id IS NOT NULL
           AND EXISTS (SELECT 1 FROM agent a WHERE a.id=?1 AND a.ready AND a.enabled)
           AND EXISTS (SELECT 1 FROM vulnerability_refresh r WHERE r.agent_id=?1 AND r.next_scan<=?2 AND r.attempts<=?5)",
    ).bind(agent.hyphenated()).bind(now).bind(lease).bind(pending.hyphenated()).bind(MAX_RETRIES).execute(&mut *conn).await?;
    if claimed.rows_affected() == 0 {
        return Ok(None);
    }
    sqlx::query_as(
        "UPDATE vulnerability_refresh SET attempts=attempts+1, next_scan=?3
         WHERE agent_id=?1 AND container_id=(
             SELECT container_id FROM vulnerability_refresh WHERE agent_id=?1 AND next_scan<=?2 AND attempts<=?4
             ORDER BY next_scan,container_id LIMIT 1)
         RETURNING container_id,previous_id",
    ).bind(agent.hyphenated()).bind(now).bind(lease+RETRY_INTERVAL).bind(MAX_RETRIES)
        .fetch_optional(conn).await
}

pub(super) async fn complete(
    db: &SqlitePool,
    agent: Uuid,
    lease: i64,
    pending: Uuid,
    target: Target,
    result: Option<ScanResult>,
) -> Result<(), sqlx::Error> {
    let now = Utc::now().timestamp();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let active: Option<String> = sqlx::query_scalar(
        "SELECT report_id FROM vulnerability_scan
         WHERE agent_id=?1 AND enabled AND lease_until=?2 AND pending_report_id=?3
           AND report_id IS NOT NULL
           AND EXISTS (SELECT 1 FROM agent a WHERE a.id=?1 AND a.ready AND a.enabled)",
    )
    .bind(agent.hyphenated())
    .bind(lease)
    .bind(pending.hyphenated())
    .fetch_optional(&mut *tx)
    .await?;
    let Some(active) = active else { return Ok(()) };
    let current: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM vulnerability_refresh WHERE agent_id=?1 AND container_id=?2 AND previous_id=?3)",
    ).bind(agent.hyphenated()).bind(&target.container_id).bind(&target.previous_id).fetch_one(&mut *tx).await?;
    let merged = match result {
        Some(ScanResult::Batched(status))
            if current
                && status.error.is_none()
                && status.docker_error.is_none()
                && status.host_error.is_none() =>
        {
            store::merge_image(
                &mut tx,
                &active,
                pending,
                &target.container_id,
                &target.previous_id,
                &status,
            )
            .await?
        }
        _ => None,
    };
    if merged.is_some() {
        notify_critical(&mut tx, agent, None, Some(pending)).await?;
    }
    sqlx::query(
        "UPDATE vulnerability_scan SET lease_until=0, pending_report_id=NULL,
             scanned_at=COALESCE(?2,scanned_at) WHERE agent_id=?1",
    )
    .bind(agent.hyphenated())
    .bind(merged.map(|_| now))
    .execute(&mut *tx)
    .await?;
    if current {
        sqlx::query(
            "DELETE FROM vulnerability_refresh WHERE agent_id=?1 AND container_id=?2 AND (?3 OR attempts>?4)",
        ).bind(agent.hyphenated()).bind(&target.container_id).bind(merged == Some(false)).bind(MAX_RETRIES).execute(&mut *tx).await?;
        sqlx::query(
            "UPDATE vulnerability_refresh SET next_scan=?3 WHERE agent_id=?1 AND container_id=?2",
        )
        .bind(agent.hyphenated())
        .bind(&target.container_id)
        .bind(now + RETRY_INTERVAL)
        .execute(&mut *tx)
        .await?;
    }
    store::discard_stale(&mut tx, agent).await?;
    tx.commit().await?;
    if current && merged != Some(false) {
        log::warn!(
            "Vulnerability refresh for container {} on agent {agent} completed with errors",
            target.container_id
        );
    }
    Ok(())
}
