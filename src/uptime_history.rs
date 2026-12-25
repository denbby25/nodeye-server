use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::{
    audit::{self, Actor, Module},
    auth::Problem,
    logging, time_zone,
};

pub(crate) use nodeye_monitoring::uptime_history::Range;
use nodeye_monitoring::uptime_history::{
    Chart, EVENT_PAGE_SIZE, Event, EventCursor, EventPage, Summary,
};

pub async fn summary(db: &SqlitePool, probe: Uuid) -> Result<Value, sqlx::Error> {
    let (average, up, checks, older_up, older_checks): (Option<f64>, i64, i64, i64, i64) = sqlx::query_as(
        "WITH raw AS (
            SELECT count(*) AS checks,coalesce(sum(success),0) AS up,
                avg(latency_ms) FILTER (WHERE observed_at>=strftime('%Y-%m-%dT%H:%M:%f000Z','now','-1 day')) AS average_ms
            FROM metrics.probe_result WHERE probe_id=?1 AND NOT pending
              AND observed_at>=strftime('%Y-%m-%dT%H:%M:%f000Z','now','-30 days')
         ), older AS (
            SELECT coalesce(sum(checks),0) AS checks,coalesce(sum(successes),0) AS up
            FROM metrics.probe_daily WHERE probe_id=?1 AND day>=date('now','-1 year') AND day<date('now','-30 days')
         )
         SELECT raw.average_ms,raw.up,raw.checks,older.up,older.checks
         FROM raw,older",
    )
    .bind(probe.hyphenated())
    .fetch_one(db)
    .await?;
    Ok(json!(Summary::from_counts(
        average,
        (up, checks),
        (older_up, older_checks)
    )))
}

pub async fn events(
    db: &SqlitePool,
    probe: Option<Uuid>,
    zone: Tz,
    before: Option<EventCursor>,
) -> Result<EventPage, sqlx::Error> {
    let rows: Vec<(uuid::fmt::Hyphenated, String, DateTime<Utc>, String, String)> = sqlx::query_as(
        "SELECT p.id,p.name,e.observed_at,e.status,e.message FROM metrics.probe_event e
         JOIN uptime_probe p ON e.probe_id=p.id
         WHERE (?1 IS NULL OR e.probe_id=?1)
           AND (?2 IS NULL OR e.observed_at<?2 OR (e.observed_at=?2 AND e.probe_id>?3))
         ORDER BY e.observed_at DESC,e.probe_id LIMIT ?4",
    )
    .bind(probe.map(|id| id.hyphenated()))
    .bind(before.map(|cursor| cursor.observed_at))
    .bind(before.map(|cursor| cursor.probe.hyphenated()))
    .bind((EVENT_PAGE_SIZE + 1) as i64)
    .fetch_all(db)
    .await?;
    Ok(EventPage::new(
        rows.into_iter()
            .map(|(probe, name, observed_at, status, message)| Event {
                probe: probe.into_uuid(),
                name,
                observed_at,
                timestamp: time_zone::display(observed_at, zone),
                status,
                message: Some(message),
            })
            .collect(),
    ))
}

pub async fn clear(
    db: &SqlitePool,
    actor: Actor<'_>,
    probe: Option<Uuid>,
) -> Result<Value, Problem> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let count = sqlx::query("DELETE FROM metrics.probe_event WHERE ?1 IS NULL OR probe_id=?1")
        .bind(probe.map(|id| id.hyphenated()))
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if count > 0 {
        let target = probe.map_or_else(|| "Uptime events".into(), |id| id.to_string());
        let name: Option<String> = match probe {
            Some(id) => {
                sqlx::query_scalar("SELECT name FROM uptime_probe WHERE id=?1")
                    .bind(id.hyphenated())
                    .fetch_optional(&mut *tx)
                    .await?
            }
            None => Some("All uptime checks".into()),
        };
        audit::record_with_details(
            &mut tx,
            actor,
            Module::Uptime,
            "Cleared uptime events",
            &target,
            name.as_deref(),
        )
        .await?;
    }
    tx.commit().await?;
    if count > 0 {
        if let Some(probe) = probe {
            let name = sqlx::query_scalar::<_, String>("SELECT name FROM uptime_probe WHERE id=?1")
                .bind(probe.hyphenated())
                .fetch_optional(db)
                .await
                .unwrap_or_else(|error| {
                    log::warn!(
                        "Could not read the name of uptime monitor {probe}: {}",
                        logging::cause(&error)
                    );
                    None
                });
            log::info!(
                "Operator {:?} cleared {count} events for uptime monitor {}",
                actor.name,
                logging::resource(probe, name.as_deref())
            );
        } else {
            log::info!("Operator {:?} cleared {count} uptime events", actor.name);
        }
    }
    Ok(Value::Null)
}

pub async fn chart(db: &SqlitePool, probe: Uuid, range: Range) -> Result<Value, Problem> {
    let end = Utc::now().timestamp();
    let start = end - range.seconds();
    let points = match range {
        Range::Year => {
            sqlx::query_as(
                "SELECT CAST(strftime('%s',day) AS INTEGER)*1000,1.0*latency_total/nullif(successes,0)
                 FROM metrics.probe_daily WHERE probe_id=?1 AND day>=date('now','-1 year') ORDER BY day",
            )
            .bind(probe.hyphenated())
            .fetch_all(db)
            .await?
        }
        mode => {
            sqlx::query_as(
                "SELECT (?2+slot*?3)*1000,average_ms
                 FROM (
                    SELECT (unixepoch(observed_at)-?2)/?3 AS slot,avg(latency_ms) AS average_ms
                    FROM metrics.probe_result WHERE probe_id=?1
                      AND observed_at>=strftime('%Y-%m-%dT%H:%M:%f000Z',?2,'unixepoch')
                    GROUP BY slot ORDER BY slot
                 )",
            )
            .bind(probe.hyphenated())
            .bind(start)
            .bind(mode.seconds() / 120)
            .fetch_all(db)
            .await?
        }
    };
    Ok(json!(Chart::new(start, end, points)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    #[tokio::test]
    async fn events_page_by_time_and_probe_with_no_gaps() {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        sqlx::raw_sql(
            "ATTACH DATABASE ':memory:' AS metrics;
             CREATE TABLE metrics.probe_event (probe_id TEXT NOT NULL, observed_at TEXT NOT NULL,
                 status TEXT NOT NULL, message TEXT NOT NULL, PRIMARY KEY (probe_id,observed_at));",
        )
        .execute(&db)
        .await
        .unwrap();
        let probes = [Uuid::from_u128(1), Uuid::from_u128(2)];
        let now: DateTime<Utc> = "2026-01-02T00:00:00.123Z".parse().unwrap();
        for (index, probe) in probes.into_iter().enumerate() {
            sqlx::query("INSERT INTO uptime_probe (id,name,target,interval_seconds) VALUES (?1,'Check','http://localhost',30)")
                .bind(probe.hyphenated()).execute(&db).await.unwrap();
            for offset in index as i64..102 {
                sqlx::query("INSERT INTO metrics.probe_event VALUES (?1,?2,'up','Recovered')")
                    .bind(probe.hyphenated())
                    .bind(now - chrono::Duration::seconds(offset))
                    .execute(&db)
                    .await
                    .unwrap();
            }
        }
        let head = events(&db, None, Tz::UTC, None).await.unwrap();
        assert_eq!(head.events.len(), 100);
        let cursor = head.next.unwrap();
        let second = events(&db, None, Tz::UTC, Some(cursor)).await.unwrap();
        assert_eq!(second.events.len(), 100);
        assert_eq!(second.events[0].observed_at, cursor.observed_at);
        assert!(second.events[0].probe > cursor.probe);
        let third = events(&db, None, Tz::UTC, second.next).await.unwrap();
        assert_eq!(third.events.len(), 3);
        assert!(third.next.is_none());
        let events_wire = json!(head.events);
        assert_eq!(events_wire[0]["probe"], json!(probes[0]));
        assert_eq!(events_wire[0]["observed_at"], json!(now));
        assert_eq!(events_wire[0]["message"], "Recovered");

        let selected = events(&db, Some(probes[0]), Tz::UTC, None).await.unwrap();
        let tail = events(&db, Some(probes[0]), Tz::UTC, selected.next)
            .await
            .unwrap();
        assert_eq!(tail.events.len(), 2);
        assert!(tail.events.iter().all(|event| event.probe == probes[0]));
        assert!(tail.next.is_none());
    }
}
