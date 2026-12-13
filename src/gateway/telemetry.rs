use chrono::Utc;
use nodeye_monitoring::telemetry;
#[cfg(test)]
use prost_types::Timestamp;
use serde_json::Value;
use sqlx::{Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use crate::protocol as wire;

pub(super) async fn record_gap(
    db: &SqlitePool,
    agent: Uuid,
    boot: Uuid,
    first: i64,
    last: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    cursor(&mut tx, agent, boot, last).await?;
    sqlx::query(
        "INSERT INTO metrics.telemetry_gap (agent_id, boot_id, first_sequence, last_sequence)
         VALUES (?1,?2,?3,?4) ON CONFLICT (agent_id,boot_id,first_sequence) DO NOTHING",
    )
    .bind(agent.hyphenated())
    .bind(boot.hyphenated())
    .bind(first)
    .bind(last)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

async fn cursor(
    tx: &mut Transaction<'_, Sqlite>,
    agent: Uuid,
    boot: Uuid,
    sequence: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO agent_cursor (agent_id,boot_id,acknowledged) VALUES (?1,?2,?3)
        ON CONFLICT (agent_id,boot_id) DO UPDATE SET acknowledged=EXCLUDED.acknowledged, updated_at=strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')")
        .bind(agent.hyphenated()).bind(boot.hyphenated()).bind(sequence).execute(&mut **tx).await?;
    Ok(())
}

pub(super) async fn accept_metrics(
    db: &SqlitePool,
    agent: Uuid,
    boot: Uuid,
    sequence: i64,
    batch: wire::MetricBatch,
) -> Result<Option<Value>, sqlx::Error> {
    let now = Utc::now();
    let observed = telemetry::observed_at(batch.observed_at, now);
    let publish = sequence > 0 && telemetry::fresh(observed, now);
    let mut tx = db.begin().await?;
    if publish {
        sqlx::query("UPDATE agent SET last_seen_at=strftime('%Y-%m-%dT%H:%M:%f000Z', 'now') WHERE id=?1 AND enabled")
            .bind(agent.hyphenated())
            .execute(&mut *tx)
            .await?;
    }
    cursor(&mut tx, agent, boot, sequence).await?;
    tx.commit().await?;
    Ok(publish.then(|| telemetry::metric_data(batch, observed)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    #[tokio::test]
    async fn records_gap_and_cursor_atomically_by_enrollment_and_boot() {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let agent = Uuid::new_v4();
        let boot = Uuid::new_v4();
        sqlx::query("INSERT INTO agent (id,name,token_hash,ready) VALUES (?,'Host',X'01',true)")
            .bind(agent.hyphenated())
            .execute(&db)
            .await
            .unwrap();
        let sample = wire::MetricBatch {
            observed_at: Some(Timestamp::from(std::time::SystemTime::now())),
            ..Default::default()
        };
        assert!(
            accept_metrics(&db, agent, boot, 1, sample.clone())
                .await
                .unwrap()
                .is_some()
        );
        assert!(record_gap(&db, agent, boot, 2, 4).await.is_err());
        let cursor: i64 = sqlx::query_scalar("SELECT acknowledged FROM agent_cursor")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(cursor, 1);

        sqlx::raw_sql(
            "ATTACH DATABASE ':memory:' AS metrics;
            CREATE TABLE metrics.telemetry_gap (
                agent_id TEXT, boot_id TEXT, first_sequence INTEGER, last_sequence INTEGER,
                PRIMARY KEY (agent_id, boot_id, first_sequence)
            );",
        )
        .execute(&db)
        .await
        .unwrap();
        record_gap(&db, agent, boot, 2, 4).await.unwrap();
        accept_metrics(&db, agent, Uuid::new_v4(), 1, sample)
            .await
            .unwrap();
        let cursors: Vec<i64> =
            sqlx::query_scalar("SELECT acknowledged FROM agent_cursor ORDER BY acknowledged")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(cursors, [1, 4]);
        let gap: (i64, i64) =
            sqlx::query_as("SELECT first_sequence,last_sequence FROM metrics.telemetry_gap")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(gap, (2, 4));
    }
}
