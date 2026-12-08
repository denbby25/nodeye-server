use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    App,
    alerts::{self, Source},
    audit::{self, Actor, Module},
    auth::{self, Problem},
    protocol::{UptimeMonitor, UptimeResult},
    time_zone,
    uptime_settings::{Kind, MAX_MONITORS, MAX_SETTINGS_BYTES, Settings},
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeServer {
    agent: Option<Uuid>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub probe: Option<Uuid>,
    server: Option<ProbeServer>,
    name: String,
    target: String,
    interval_seconds: i32,
    enabled: bool,
    settings: Option<Settings>,
    maintenance: Option<bool>,
}

#[derive(sqlx::FromRow)]
struct Stored {
    name: String,
    target: String,
    interval_seconds: i32,
    enabled: bool,
    agent_id: Option<Hyphenated>,
    settings: Option<String>,
    maintenance: bool,
}

pub async fn save(
    app: &App,
    actor: Actor<'_>,
    request: Uuid,
    edit: Edit,
) -> Result<Value, Problem> {
    if !auth::valid_name(&edit.name) || !(10..=3600).contains(&edit.interval_seconds) {
        return Err(Problem::INVALID);
    }
    let id = edit.probe.unwrap_or(request);
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let previous: Option<Stored> = sqlx::query_as("SELECT name,target,interval_seconds,enabled,agent_id,settings,maintenance FROM uptime_probe WHERE id=?1")
        .bind(id.hyphenated()).fetch_optional(&mut *tx).await?;
    if edit.probe.is_some() && previous.is_none() {
        return Err(Problem::MISSING);
    }
    if edit.probe.is_none() && previous.is_some() {
        return Ok(json!({"id":id}));
    }
    let agent = match edit.server {
        Some(server) => server.agent.map(|value| value.hyphenated()),
        None => previous.as_ref().and_then(|value| value.agent_id),
    };
    let agent = agent.ok_or(invalid("Choose an agent to run this monitor."))?;
    let ready: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent WHERE id=?1 AND ready)")
            .bind(agent)
            .fetch_one(&mut *tx)
            .await?;
    if !ready {
        return Err(Problem::MISSING);
    }
    if previous
        .as_ref()
        .is_none_or(|old| old.agent_id != Some(agent))
        && !online_agents(&mut *tx, &app.gateway.uptime_agents())
            .await?
            .contains(&agent.into_uuid())
    {
        return Err(Problem::OFFLINE);
    }

    let name = edit.name.trim();
    let mut target = edit.target.trim().to_owned();
    let maintenance = edit
        .maintenance
        .unwrap_or_else(|| previous.as_ref().is_some_and(|value| value.maintenance));
    let mut settings = edit
        .settings
        .or_else(|| {
            previous
                .as_ref()
                .and_then(|value| value.settings.as_ref())
                .and_then(|value| serde_json::from_str(value).ok())
        })
        .unwrap_or_else(|| legacy_settings(&target));
    if matches!(settings.kind, Kind::Manual | Kind::Group) {
        settings.retries = 0;
    }
    if settings.kind == Kind::Push {
        target = previous
            .as_ref()
            .filter(|value| {
                value.agent_id == Some(agent)
                    && value
                        .settings
                        .as_ref()
                        .and_then(|raw| serde_json::from_str::<Settings>(raw).ok())
                        .is_some_and(|old| old.kind == Kind::Push)
            })
            .map_or_else(
                || format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()),
                |value| value.target.clone(),
            );
    }
    settings.validate(&target).map_err(invalid)?;
    if settings.kind == Kind::Group {
        settings.members.sort_unstable();
        settings.members.dedup();
        let valid: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM uptime_probe WHERE agent_id=?1 AND id<>?2
             AND coalesce(settings->>'kind','http')<>'group' AND id IN (SELECT value FROM json_each(?3))",
        )
        .bind(agent)
        .bind(id.hyphenated())
        .bind(json!(settings.members))
        .fetch_one(&mut *tx)
        .await?;
        if valid != settings.members.len() as i64 {
            return Err(invalid(
                "Every group member must be a monitor on the selected agent.",
            ));
        }
    }
    let encoded = serde_json::to_string(&settings).expect("serializable monitor settings");
    if encoded.len() > MAX_SETTINGS_BYTES {
        return Err(invalid("Reduce the size of the monitor settings."));
    }

    let definition_changed = previous.as_ref().is_none_or(|old| {
        old.target != target
            || old.agent_id != Some(agent)
            || old.settings.as_deref() != Some(encoded.as_str())
    });
    if settings.kind == Kind::Docker
        && previous.as_ref().is_none_or(|old| {
            old.agent_id != Some(agent)
                || old.target != target
                || old
                    .settings
                    .as_ref()
                    .and_then(|raw| serde_json::from_str::<Settings>(raw).ok())
                    .is_none_or(|settings| settings.kind != Kind::Docker)
        })
    {
        let inventory = docker_targets(app, agent.into_uuid())?;
        if !inventory.iter().any(|value| value["name"] == target) {
            return Err(invalid("Select a known Docker container on this agent."));
        }
    }

    let action = if let Some(old) = previous {
        if !definition_changed
            && old.interval_seconds == edit.interval_seconds
            && old.enabled == edit.enabled
            && old.name == name
            && old.maintenance == maintenance
        {
            return Ok(json!({"id":id}));
        }
        let restart = definition_changed
            || old.interval_seconds != edit.interval_seconds
            || old.enabled != edit.enabled;
        sqlx::query("UPDATE uptime_probe SET name=?2,target=?3,interval_seconds=?4,enabled=?5,agent_id=?6,settings=?7,
            version=version+?8,status=iif(?8,'pending',status),failures=iif(?8,0,failures),successes=iif(?8,0,successes),
            latency_ms=iif(?8,NULL,latency_ms),last_checked_at=iif(?8,NULL,last_checked_at),
            last_message=iif(?8,NULL,last_message),certificate_days=iif(?8,NULL,certificate_days),
            alert_day=iif(?9 OR maintenance<>?10,NULL,alert_day),certificate_alert_day=iif(?9,NULL,certificate_alert_day),
            maintenance=?10
            WHERE id=?1")
            .bind(id.hyphenated()).bind(name).bind(&target).bind(edit.interval_seconds).bind(edit.enabled)
            .bind(agent).bind(&encoded).bind(restart).bind(definition_changed).bind(maintenance).execute(&mut *tx).await?;
        "Updated uptime check"
    } else {
        if sqlx::query_scalar::<_, i64>("SELECT count(*) FROM uptime_probe")
            .fetch_one(&mut *tx)
            .await?
            >= MAX_MONITORS as i64
        {
            return Err(Problem::LIMITED);
        }
        sqlx::query(
            "INSERT INTO uptime_probe (id,name,target,interval_seconds,enabled,agent_id,settings,maintenance)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        )
        .bind(id.hyphenated())
        .bind(name)
        .bind(&target)
        .bind(edit.interval_seconds)
        .bind(edit.enabled)
        .bind(agent)
        .bind(&encoded)
        .bind(maintenance)
        .execute(&mut *tx)
        .await?;
        "Added uptime check"
    };
    audit::record(&mut tx, actor, Module::Uptime, action, &id.to_string()).await?;
    tx.commit().await?;
    log::info!("{action} {id}");
    Ok(json!({"id":id}))
}

fn legacy_settings(target: &str) -> Settings {
    Settings {
        kind: if target.starts_with("tcp:") {
            Kind::Tcp
        } else {
            Kind::Http
        },
        ..Settings::default()
    }
}

pub async fn set_enabled(
    app: &App,
    actor: Actor<'_>,
    ids: &[Uuid],
    enabled: bool,
) -> Result<Value, Problem> {
    if ids.is_empty() || ids.len() > MAX_MONITORS {
        return Err(Problem::INVALID);
    }
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let action = if enabled {
        "Resumed uptime check"
    } else {
        "Paused uptime check"
    };
    let mut changed = 0;
    for id in ids {
        let current: Option<(bool, Option<String>)> =
            sqlx::query_as("SELECT enabled,agent_id FROM uptime_probe WHERE id=?1")
                .bind(id.hyphenated())
                .fetch_optional(&mut *tx)
                .await?;
        let (current, agent) = current.ok_or(Problem::MISSING)?;
        if current == enabled {
            continue;
        }
        if enabled && agent.is_none() {
            return Err(invalid("Choose an agent to run this monitor."));
        }
        sqlx::query("UPDATE uptime_probe SET enabled=?2,version=version+1,status='pending',failures=0,successes=0,
            latency_ms=NULL,last_checked_at=NULL,last_message=NULL,certificate_days=NULL WHERE id=?1")
            .bind(id.hyphenated()).bind(enabled).execute(&mut *tx).await?;
        audit::record(&mut tx, actor, Module::Uptime, action, &id.to_string()).await?;
        changed += 1;
    }
    tx.commit().await?;
    if changed > 0 {
        log::info!("{action} ({changed} monitors)");
    }
    Ok(Value::Null)
}

pub(crate) async fn remove(
    db: &SqlitePool,
    actor: Actor<'_>,
    probe: Uuid,
) -> Result<Value, Problem> {
    let mut tx = db.begin().await?;
    if sqlx::query("DELETE FROM uptime_probe WHERE id=?1")
        .bind(probe.hyphenated())
        .execute(&mut *tx)
        .await?
        .rows_affected()
        == 0
    {
        return Err(Problem::MISSING);
    }
    sqlx::query("DELETE FROM metrics.probe_result WHERE probe_id=?1")
        .bind(probe.hyphenated())
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM metrics.probe_daily WHERE probe_id=?1")
        .bind(probe.hyphenated())
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM metrics.probe_event WHERE probe_id=?1")
        .bind(probe.hyphenated())
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        actor,
        Module::Uptime,
        "Removed uptime check",
        &probe.to_string(),
    )
    .await?;
    tx.commit().await?;
    log::info!("Removed uptime check {probe}");
    Ok(Value::Null)
}

fn invalid(message: &'static str) -> Problem {
    Problem(
        axum::http::StatusCode::BAD_REQUEST,
        "invalid_monitor",
        message,
    )
}

pub fn docker_targets(app: &App, agent: Uuid) -> Result<Vec<Value>, Problem> {
    let inventory = app.gateway.known_inventory(agent).ok_or(Problem(
        axum::http::StatusCode::CONFLICT,
        "docker_unavailable",
        "Docker inventory is unavailable. Check the agent connection and Docker access.",
    ))?;
    Ok(inventory.data["containers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|container| {
            let name = container["name"].as_str()?;
            (!name.is_empty()).then(|| json!({"name":name,"state":container["state"]}))
        })
        .collect())
}

pub async fn online_agents<'db>(
    db: impl sqlx::SqliteExecutor<'db>,
    connected: &[Uuid],
) -> Result<Vec<Uuid>, sqlx::Error> {
    let ids: Vec<Hyphenated> = sqlx::query_scalar(
        "SELECT id FROM agent WHERE ready AND enabled
            AND last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-4 seconds')
            AND id IN (SELECT value FROM json_each(?1))",
    )
    .bind(json!(connected))
    .fetch_all(db)
    .await?;
    Ok(ids.into_iter().map(Hyphenated::into_uuid).collect())
}

pub async fn assignments(db: &SqlitePool, agent: Uuid) -> Result<Vec<UptimeMonitor>, sqlx::Error> {
    let rows = sqlx::query_as::<_, (String, i32, String, i32, Option<String>)>(
        "SELECT p.id,p.version,p.target,p.interval_seconds,p.settings FROM uptime_probe p JOIN agent a ON a.id=p.agent_id
         WHERE p.agent_id=?1 AND p.enabled AND a.ready AND a.enabled ORDER BY p.id",
    )
    .bind(agent.hyphenated())
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, version, target, interval_seconds, settings)| {
            let settings_json = settings.unwrap_or_else(|| {
                serde_json::to_string(&legacy_settings(&target))
                    .expect("serializable monitor settings")
            });
            UptimeMonitor {
                id,
                version,
                target,
                interval_seconds: interval_seconds as u32,
                settings_json,
            }
        })
        .collect())
}

pub async fn accept(
    db: &SqlitePool,
    agent: Uuid,
    result: UptimeResult,
    now: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    let (Ok(id), Some(observed)) = (
        Uuid::parse_str(&result.id),
        DateTime::from_timestamp_millis(result.observed_millis),
    ) else {
        return Ok(());
    };
    if observed < now - chrono::Duration::days(30)
        || observed > now + chrono::Duration::minutes(5)
        || result.latency_ms.is_some_and(|value| value > 60_000)
        || result.message.len() > 160
    {
        return Ok(());
    }
    let id = id.hyphenated();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let previous: Option<(String, bool)> =
        sqlx::query_as("SELECT status,alert_day IS NOT NULL FROM uptime_probe WHERE id=?1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((previous_status, outage_alerted)) = previous else {
        return Ok(());
    };
    let updated: Option<AlertState> = sqlx::query_as(
        "UPDATE uptime_probe SET latency_ms=?4,last_checked_at=?5,last_message=?6,certificate_days=?7,
        failures=CASE WHEN ?8 THEN 0 WHEN ?4 IS NULL THEN min(failures+1,11) ELSE 0 END,
        successes=CASE WHEN ?4 IS NULL THEN 0 ELSE min(successes+1,2) END,
        status=CASE WHEN ?8 THEN 'pending'
                    WHEN ?4 IS NULL AND failures>=coalesce(settings->>'retries',2) THEN 'down'
                    WHEN ?4 IS NOT NULL AND (successes>=1 OR status='pending') THEN 'up' ELSE status END,
        alert_day=CASE WHEN ?4 IS NOT NULL AND (successes>=1 OR status='pending') THEN NULL ELSE alert_day END
        WHERE id=?1 AND version=?2 AND agent_id=?3 AND enabled AND
            (last_checked_at IS NULL OR last_checked_at<?5)
            AND EXISTS(SELECT 1 FROM agent WHERE id=?3 AND ready AND enabled)
        RETURNING name,status,maintenance,alert_day,certificate_alert_day,
            coalesce(settings->>'certificate_alert_days',0) AS certificate_alert_days",
    )
    .bind(id)
    .bind(result.version)
    .bind(agent.hyphenated())
    .bind(result.latency_ms)
    .bind(observed)
    .bind(&result.message)
    .bind(result.certificate_days)
    .bind(result.pending)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(state) = updated else {
        return Ok(());
    };
    let inserted = sqlx::query(
        "INSERT INTO metrics.probe_result (probe_id,observed_at,success,latency_ms,message,pending)
        VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(probe_id,observed_at) DO NOTHING",
    )
    .bind(id)
    .bind(observed)
    .bind(result.latency_ms.is_some())
    .bind(result.latency_ms)
    .bind(&result.message)
    .bind(result.pending)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        != 0;
    if inserted && !result.pending {
        sqlx::query(
            "INSERT INTO metrics.probe_daily (probe_id,day,checks,successes,latency_total)
             VALUES (?1,date(?2),1,?3,coalesce(?4,0))
             ON CONFLICT(probe_id,day) DO UPDATE SET checks=checks+1,
                 successes=successes+excluded.successes,latency_total=latency_total+excluded.latency_total",
        )
        .bind(id).bind(observed).bind(result.latency_ms.is_some()).bind(result.latency_ms)
        .execute(&mut *tx).await?;
    }
    let status_changed = inserted
        && !state.maintenance
        && matches!(state.status.as_str(), "up" | "down")
        && previous_status != state.status;
    if status_changed {
        sqlx::query("INSERT INTO metrics.probe_event (probe_id,observed_at,status,message) VALUES (?1,?2,?3,?4)")
            .bind(id).bind(observed).bind(&state.status).bind(&result.message).execute(&mut *tx).await?;
    }
    let recovered =
        status_changed && previous_status == "down" && state.status == "up" && outage_alerted;
    let recorded = record_alerts(&mut tx, id, agent, now, state, &result, recovered).await?;
    tx.commit().await?;
    if recorded {
        log::info!("Recorded an alert for uptime monitor {id}");
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct AlertState {
    name: String,
    status: String,
    maintenance: bool,
    alert_day: Option<NaiveDate>,
    certificate_alert_day: Option<NaiveDate>,
    certificate_alert_days: u32,
}

async fn record_alerts(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    id: Hyphenated,
    agent: Uuid,
    now: DateTime<Utc>,
    state: AlertState,
    result: &UptimeResult,
    recovered: bool,
) -> Result<bool, sqlx::Error> {
    let down = result.latency_ms.is_none() && state.status == "down";
    let expiry = result
        .certificate_days
        .filter(|days| state.certificate_alert_days > 0 && *days <= state.certificate_alert_days);
    let certificate_cleared = result.certificate_days.filter(|days| {
        state.certificate_alert_day.is_some() && *days > state.certificate_alert_days
    });
    if certificate_cleared.is_some() {
        sqlx::query("UPDATE uptime_probe SET certificate_alert_day=NULL WHERE id=?1")
            .bind(id)
            .execute(&mut **tx)
            .await?;
    }
    let certificate_recovered =
        certificate_cleared.filter(|_| state.certificate_alert_days > 0 && !result.pending);
    if state.maintenance
        || !(down || recovered || expiry.is_some() || certificate_recovered.is_some())
    {
        return Ok(false);
    }
    let zone: Option<String> = sqlx::query_scalar(
        "SELECT time_zone FROM local_instance
         WHERE alert_settings->>'enabled' AND COALESCE(alert_settings->>'uptime', 1)",
    )
    .fetch_optional(&mut **tx)
    .await?;
    let Some(zone) = zone else { return Ok(false) };
    let today = time_zone::local_date(now, &zone);
    let agent = agent.to_string();
    let mut recorded = false;
    if down && state.alert_day.is_none() {
        sqlx::query("UPDATE uptime_probe SET alert_day=?2 WHERE id=?1")
            .bind(id)
            .bind(today)
            .execute(&mut **tx)
            .await?;
        alerts::record(
            tx,
            Source::Uptime,
            Some(&agent),
            &format!("{} is down", state.name),
        )
        .await?;
        recorded = true;
    }
    if recovered {
        alerts::record(
            tx,
            Source::Uptime,
            Some(&agent),
            &format!("{} is back up", state.name),
        )
        .await?;
        recorded = true;
    }
    if let Some(days) = expiry.filter(|_| state.certificate_alert_day.is_none()) {
        sqlx::query("UPDATE uptime_probe SET certificate_alert_day=?2 WHERE id=?1")
            .bind(id)
            .bind(today)
            .execute(&mut **tx)
            .await?;
        alerts::record(
            tx,
            Source::Uptime,
            Some(&agent),
            &format!("TLS certificate for {} expires in {days} days", state.name),
        )
        .await?;
        recorded = true;
    }
    if let Some(days) = certificate_recovered {
        alerts::record(
            tx,
            Source::Uptime,
            Some(&agent),
            &format!(
                "TLS certificate for {} is back within limits ({days} days remaining)",
                state.name
            ),
        )
        .await?;
        recorded = true;
    }
    Ok(recorded)
}

pub async fn run(app: App) {
    let mut ticks = tokio::time::interval(Duration::from_secs(1));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut cleanup = Instant::now() - Duration::from_secs(60);
    let mut alert_failure = false;
    let mut operation_failure = false;
    let mut server_alerts = alerts::ServerEvaluator::default();
    loop {
        ticks.tick().await;
        report_poll(
            "Alert evaluation",
            &mut alert_failure,
            &server_alerts
                .evaluate(&app.db, &app.gateway, Utc::now())
                .await,
        );
        report_poll(
            "Docker operation expiry",
            &mut operation_failure,
            &expire_operations(&app).await,
        );
        if cleanup.elapsed() >= Duration::from_secs(60) {
            cleanup = Instant::now();
            if let Err(error) = prune(&app).await {
                log::error!("Monitoring cleanup failed: {error}");
            }
            if let Err(error) = alerts::prune(&app.db).await {
                log::error!("Alert cleanup failed: {error}");
            }
            if let Err(error) = crate::prune::expire(&app.db).await {
                log::error!("Docker prune journal cleanup failed: {error}");
            }
        }
    }
}

fn report_poll<T>(task: &str, failed: &mut bool, result: &Result<T, sqlx::Error>) {
    match result {
        Err(error) if !*failed => log::error!("{task} failed: {error}"),
        Ok(_) if *failed => log::info!("{task} resumed"),
        _ => {}
    }
    *failed = result.is_err();
}

async fn expire_operations(app: &App) -> Result<(), sqlx::Error> {
    let expired = sqlx::query("UPDATE container_operation SET state='unknown',message='Agent did not report a result before the deadline' WHERE state='pending' AND deadline_at <= strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')")
        .execute(&app.db).await?.rows_affected();
    if expired > 0 {
        log::warn!("Marked {expired} Docker operations as unknown after their deadlines");
    }
    Ok(())
}

async fn prune(app: &App) -> Result<(), sqlx::Error> {
    let result = sqlx::raw_sql(
        "DELETE FROM agent WHERE NOT ready AND enrolled_at<=strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-1 day');
         DELETE FROM operator_session WHERE expires_at<=strftime('%Y-%m-%dT%H:%M:%f000Z', 'now');
         DELETE FROM agent_cursor WHERE updated_at<strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-30 days');
         DELETE FROM metrics.telemetry_gap WHERE created_at<strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-30 days');
         DELETE FROM metrics.probe_result WHERE observed_at<strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-30 days');
         DELETE FROM metrics.probe_daily WHERE day<date('now', '-1 year');
         DELETE FROM metrics.probe_event WHERE observed_at<strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-1 year');",
    )
    .execute(&app.db)
    .await?;
    if result.rows_affected() > 0 {
        log::debug!(
            "Removed {} expired records during monitoring cleanup",
            result.rows_affected()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    #[tokio::test]
    async fn online_agents_require_a_ready_enrollment_and_fresh_telemetry() {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let mut connected = Vec::new();
        for (ready, enabled, age_seconds, supports_uptime) in [
            (true, true, 0, true),
            (true, true, 30, true),
            (true, false, 0, true),
            (false, true, 0, true),
            (true, true, 0, false),
        ] {
            let id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO agent (id,name,token_hash,ready,enabled,last_seen_at)
                 VALUES (?1,'Agent',?2,?3,?4,strftime('%Y-%m-%dT%H:%M:%f000Z','now',printf('-%d seconds',?5)))",
            )
            .bind(id.hyphenated())
            .bind(id.as_bytes().as_slice())
            .bind(ready)
            .bind(enabled)
            .bind(age_seconds)
            .execute(&db)
            .await
            .unwrap();
            if supports_uptime {
                connected.push(id);
            }
        }
        assert_eq!(
            online_agents(&db, &connected).await.unwrap(),
            [connected[0]]
        );
        assert!(online_agents(&db, &[]).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn only_assigned_agents_report_and_uptime_alerts_follow_settings() {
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
                 latency_ms INTEGER, message TEXT, pending INTEGER NOT NULL, PRIMARY KEY (probe_id, observed_at)
             );
             CREATE TABLE metrics.probe_daily (
                 probe_id TEXT NOT NULL, day TEXT NOT NULL, checks INTEGER NOT NULL, successes INTEGER NOT NULL,
                 latency_total INTEGER NOT NULL, PRIMARY KEY (probe_id, day)
             );
             CREATE TABLE metrics.probe_event (
                 probe_id TEXT NOT NULL, observed_at TEXT NOT NULL, status TEXT NOT NULL, message TEXT NOT NULL,
                 PRIMARY KEY (probe_id, observed_at)
             );
             INSERT INTO local_instance (id,name,password_hash) VALUES ('id','Operator','unused');",
        )
        .execute(&db)
        .await
        .unwrap();
        let agent = Uuid::new_v4();
        let probe = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO agent (id,name,token_hash,ready) VALUES (?1,'Private agent',X'01',true)",
        )
        .bind(agent.hyphenated())
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO uptime_probe (id,name,target,interval_seconds,agent_id,version)
            VALUES (?1,'Private check','http://localhost',10,?2,1)",
        )
        .bind(probe.hyphenated())
        .bind(agent.hyphenated())
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(
            assignments(&db, agent).await.unwrap()[0].id,
            probe.to_string()
        );
        assert!(assignments(&db, Uuid::new_v4()).await.unwrap().is_empty());

        sqlx::query(
            "UPDATE local_instance SET alert_settings=json_set(alert_settings,'$.uptime',json('false'))",
        )
        .execute(&db)
        .await
        .unwrap();

        let now: DateTime<Utc> = "2026-01-02T00:00:10Z".parse().unwrap();
        let mut result = UptimeResult {
            id: probe.to_string(),
            version: 1,
            observed_millis: (now - chrono::Duration::seconds(15)).timestamp_millis(),
            ..Default::default()
        };
        accept(&db, Uuid::new_v4(), result.clone(), now)
            .await
            .unwrap();
        result.version = 0;
        accept(&db, agent, result.clone(), now).await.unwrap();
        result.version = 1;

        for (latency, offset, alerts) in [
            (Some(1), -16, 0),
            (None, -15, 0),
            (None, -14, 0),
            (None, -14, 0),
            (None, -13, 0),
            (None, -12, 1),
            (None, 0, 1),
            (Some(1), 1, 1),
            (Some(1), 2, 2),
            (Some(1), 2, 2),
            (None, 3, 2),
            (None, 4, 2),
            (None, 5, 3),
            (Some(1), 6, 3),
            (Some(1), 7, 4),
            (Some(1), 8, 4),
            (None, 9, 4),
            (None, 10, 4),
            (None, 11, 4),
            (Some(1), 12, 4),
            (Some(1), 13, 4),
        ] {
            let observed = now + chrono::Duration::seconds(offset);
            result.latency_ms = latency;
            result.observed_millis = observed.timestamp_millis();
            accept(&db, agent, result.clone(), observed).await.unwrap();
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM alert_event")
                    .fetch_one(&db)
                    .await
                    .unwrap(),
                alerts
            );
            if offset == -13 {
                assert_eq!(
                    sqlx::query_scalar::<_, String>(
                        "SELECT status FROM metrics.probe_event ORDER BY observed_at DESC LIMIT 1",
                    )
                    .fetch_one(&db)
                    .await
                    .unwrap(),
                    "down"
                );
                sqlx::query(
                    "UPDATE local_instance SET alert_settings=json_set(alert_settings,'$.uptime',json('true'))",
                )
                .execute(&db)
                .await
                .unwrap();
            }
            if offset == 8 {
                sqlx::query(
                    "UPDATE local_instance SET alert_settings=json_set(alert_settings,'$.uptime',json('false'))",
                )
                .execute(&db)
                .await
                .unwrap();
            }
        }
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT message FROM alert_event WHERE source='UPTIME' AND agent_id=?1 ORDER BY id",
            )
            .bind(agent.hyphenated())
            .fetch_all(&db)
            .await
            .unwrap(),
            [
                "Private check is down",
                "Private check is back up",
                "Private check is down",
                "Private check is back up",
            ]
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT status FROM metrics.probe_event ORDER BY observed_at",
            )
            .fetch_all(&db)
            .await
            .unwrap(),
            ["up", "down", "up", "down", "up", "down", "up"]
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM metrics.probe_result")
                .fetch_one(&db)
                .await
                .unwrap(),
            19
        );

        sqlx::query(
            "UPDATE local_instance SET alert_settings=json_set(alert_settings,'$.uptime',true)",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE uptime_probe SET settings=json_object('certificate_alert_days',7) WHERE id=?1",
        )
        .bind(probe.hyphenated())
        .execute(&db)
        .await
        .unwrap();
        for (offset, days, alerts) in [
            (14, Some(90), 4),
            (15, Some(7), 5),
            (16, Some(6), 5),
            (17, None, 5),
            (18, Some(90), 6),
            (18, Some(90), 6),
            (19, Some(89), 6),
            (20, Some(7), 7),
        ] {
            let observed = now + chrono::Duration::seconds(offset);
            result.observed_millis = observed.timestamp_millis();
            result.certificate_days = days;
            accept(&db, agent, result.clone(), observed).await.unwrap();
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM alert_event")
                    .fetch_one(&db)
                    .await
                    .unwrap(),
                alerts
            );
        }
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT message FROM alert_event WHERE source='UPTIME' AND agent_id=?1 AND message LIKE 'TLS%' ORDER BY id",
            )
            .bind(agent.hyphenated())
            .fetch_all(&db)
            .await
            .unwrap(),
            [
                "TLS certificate for Private check expires in 7 days",
                "TLS certificate for Private check is back within limits (90 days remaining)",
                "TLS certificate for Private check expires in 7 days",
            ]
        );

        sqlx::query(
            "UPDATE local_instance SET alert_settings=json_remove(alert_settings,'$.uptime')",
        )
        .execute(&db)
        .await
        .unwrap();
        for (latency, offset) in [(None, 21), (None, 22), (None, 23)] {
            let observed = now + chrono::Duration::seconds(offset);
            result.latency_ms = latency;
            result.observed_millis = observed.timestamp_millis();
            accept(&db, agent, result.clone(), observed).await.unwrap();
        }
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM alert_event")
                .fetch_one(&db)
                .await
                .unwrap(),
            8
        );
    }
}
