use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use nodeye_monitoring::uptime_heartbeat::Candidates;
pub(crate) use nodeye_monitoring::uptime_heartbeat::{
    DETAIL_HEARTBEAT_SLOTS, HeartbeatCheck, LIST_HEARTBEAT_SLOTS, apply_heartbeats,
    selected_heartbeat_slots,
};
use sqlx::SqlitePool;
use uuid::Uuid;

pub(crate) async fn candidates(
    db: &SqlitePool,
    probe: Option<Uuid>,
    slots: i64,
) -> Result<Vec<(String, HeartbeatCheck)>, sqlx::Error> {
    type Row = (String, DateTime<Utc>, i32, DateTime<Utc>, bool, bool);
    let mut rows = sqlx::query_as::<_, Row>(
        "SELECT r.probe_id,p.last_checked_at,p.interval_seconds,r.observed_at,r.success,r.pending
         FROM uptime_probe p CROSS JOIN metrics.probe_result r
         WHERE r.probe_id=p.id AND p.last_checked_at IS NOT NULL AND (?2 IS NULL OR p.id=?2)
           AND r.observed_at >= strftime('%Y-%m-%dT%H:%M:%f000Z',p.last_checked_at,'-' || ((?1 + 1) * p.interval_seconds) || ' seconds')
           AND r.observed_at <= p.last_checked_at
         ORDER BY r.probe_id,r.observed_at DESC",
    )
    .bind(slots).bind(probe.map(|id| id.hyphenated()))
    .fetch(db);
    let mut checks = Candidates::new(slots);
    while let Some((id, anchor, interval, observed, success, pending)) = rows.try_next().await? {
        checks.push(id, anchor, interval, observed, success, pending);
    }
    Ok(checks.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn candidate_query_keeps_latest_check_per_bucket() {
        use sqlx::sqlite::SqlitePoolOptions;

        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        sqlx::raw_sql(
            "ATTACH DATABASE ':memory:' AS metrics;
             CREATE TABLE metrics.probe_result (
                 probe_id TEXT NOT NULL, observed_at TEXT NOT NULL, success INTEGER NOT NULL,
                 latency_ms INTEGER, message TEXT, pending INTEGER NOT NULL,
                 PRIMARY KEY (probe_id, observed_at)
             );",
        )
        .execute(&db)
        .await
        .unwrap();
        let probe = Uuid::new_v4();
        let anchor = DateTime::from_timestamp(1_764_000_000, 0).unwrap();
        sqlx::query(
            "INSERT INTO uptime_probe (id,name,target,interval_seconds,last_checked_at)
             VALUES (?1,'Check','http://localhost',60,?2)",
        )
        .bind(probe.hyphenated())
        .bind(anchor)
        .execute(&db)
        .await
        .unwrap();
        for (offset, success) in [(0, true), (-5, false), (-30, false), (-120, true)] {
            sqlx::query(
                "INSERT INTO metrics.probe_result (probe_id,observed_at,success,pending)
                 VALUES (?1,?2,?3,false)",
            )
            .bind(probe.hyphenated())
            .bind(anchor + chrono::TimeDelta::seconds(offset))
            .bind(success)
            .execute(&db)
            .await
            .unwrap();
        }
        let rows = candidates(&db, None, 24).await.unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].1.bucket, 0);
        assert!(rows[0].1.success);
        assert_eq!(rows[1].1.bucket, 1);
        assert_eq!(rows[2].1.bucket, 2);
        assert_eq!(
            candidates(&db, Some(probe), 24)
                .await
                .unwrap()
                .iter()
                .map(|row| (row.1.bucket, row.1.observed_at, row.1.success))
                .collect::<Vec<_>>(),
            rows.iter()
                .map(|row| (row.1.bucket, row.1.observed_at, row.1.success))
                .collect::<Vec<_>>()
        );
        assert!(
            candidates(&db, Some(Uuid::new_v4()), 24)
                .await
                .unwrap()
                .is_empty()
        );
    }
}
