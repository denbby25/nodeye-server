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
use nodeye_monitoring::uptime_history::{Chart, Summary};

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
) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(String, String, DateTime<Utc>, String, String)> = sqlx::query_as(
        "SELECT p.id,p.name,e.observed_at,e.status,e.message FROM metrics.probe_event e
         JOIN uptime_probe p ON e.probe_id=p.id
         WHERE ?1 IS NULL OR e.probe_id=?1 ORDER BY e.observed_at DESC,e.probe_id LIMIT 100",
    )
    .bind(probe.map(|id| id.hyphenated()))
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(probe, name, observed_at, status, message)| {
        json!({"probe":probe,"name":name,"observed_at":observed_at,"timestamp":time_zone::display(observed_at,zone),
               "status":status,"message":message})
    }).collect())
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
        audit::record(
            &mut tx,
            actor,
            Module::Uptime,
            "Cleared uptime events",
            &target,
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
