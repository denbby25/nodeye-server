use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::{
    audit::{self, Actor, Module},
    auth::Problem,
    time_zone,
};

#[derive(Clone, Copy, Deserialize)]
pub enum Range {
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "24h")]
    Day,
    #[serde(rename = "7d")]
    Week,
    #[serde(rename = "30d")]
    Month,
    #[serde(rename = "1y")]
    Year,
}

pub async fn summary(db: &SqlitePool, probe: Uuid) -> Result<Value, sqlx::Error> {
    sqlx::query_scalar(
        "WITH raw AS (
            SELECT count(*) AS checks,coalesce(sum(success),0) AS up,
                avg(latency_ms) FILTER (WHERE observed_at>=strftime('%Y-%m-%dT%H:%M:%f000Z','now','-1 day')) AS average_ms
            FROM metrics.probe_result WHERE probe_id=?1 AND NOT pending
              AND observed_at>=strftime('%Y-%m-%dT%H:%M:%f000Z','now','-30 days')
         ), older AS (
            SELECT coalesce(sum(checks),0) AS checks,coalesce(sum(successes),0) AS up
            FROM metrics.probe_daily WHERE probe_id=?1 AND day>=date('now','-1 year') AND day<date('now','-30 days')
         )
         SELECT json_object('average_ms',raw.average_ms,'month',100.0*raw.up/raw.checks,
            'year',100.0*(raw.up+older.up)/(raw.checks+older.checks))
         FROM raw,older",
    )
    .bind(probe.hyphenated())
    .fetch_one(db)
    .await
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
        log::info!("Cleared {count} uptime events");
    }
    Ok(Value::Null)
}

pub async fn chart(db: &SqlitePool, probe: Uuid, range: Range) -> Result<Value, Problem> {
    let end = Utc::now().timestamp();
    let (start, points) = match range {
        Range::Year => {
            let rows: Vec<Value> = sqlx::query_scalar(
                "SELECT json_object('time',strftime('%s',day)*1000,'value',1.0*latency_total/nullif(successes,0))
                 FROM metrics.probe_daily WHERE probe_id=?1 AND day>=date('now','-1 year') ORDER BY day",
            )
            .bind(probe.hyphenated())
            .fetch_all(db)
            .await?;
            (end - 366 * 86_400, rows)
        }
        mode => {
            let period = match mode {
                Range::Hour => 3_600,
                Range::Day => 86_400,
                Range::Week => 7 * 86_400,
                Range::Month => 30 * 86_400,
                Range::Year => unreachable!(),
            };
            let start = end - period;
            let rows: Vec<Value> = sqlx::query_scalar(
                "SELECT json_object('time',(?2+slot*?3)*1000,'value',average_ms)
                 FROM (
                    SELECT (unixepoch(observed_at)-?2)/?3 AS slot,avg(latency_ms) AS average_ms
                    FROM metrics.probe_result WHERE probe_id=?1
                      AND observed_at>=strftime('%Y-%m-%dT%H:%M:%f000Z',?2,'unixepoch')
                    GROUP BY slot ORDER BY slot
                 )",
            )
            .bind(probe.hyphenated())
            .bind(start)
            .bind(period / 120)
            .fetch_all(db)
            .await?;
            (start, rows)
        }
    };
    Ok(json!({"start":start*1000,"end":end*1000,"points":points}))
}
