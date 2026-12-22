use std::collections::HashMap;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
pub(crate) use nodeye_monitoring::alerts::{Details, Filters, Settings, Source};
use nodeye_monitoring::alerts::{
    SUCCESSFUL_LOGIN_COOLDOWN, ServerObservations, ServerReading, ServerState, is_offline,
    notification_message,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{QueryBuilder, Sqlite, SqliteExecutor, SqlitePool, Transaction, types::Json};
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    audit::{self, Actor, Module},
    auth::Problem,
    gateway::Gateway,
    time_zone,
};

const PAGE_SIZE: usize = 25;

pub async fn settings<'db>(db: impl SqliteExecutor<'db>) -> Result<Option<Settings>, sqlx::Error> {
    let value: Option<Json<Settings>> =
        sqlx::query_scalar("SELECT alert_settings FROM local_instance")
            .fetch_optional(db)
            .await?;
    Ok(value.map(|value| {
        let mut settings = value.0;
        // Uptime alerts are enabled unless the stored settings explicitly opt out.
        settings.normalize();
        settings
    }))
}

pub async fn save(
    db: &SqlitePool,
    actor: Actor<'_>,
    mut value: Settings,
) -> Result<Value, Problem> {
    if !value.thresholds_valid() {
        return Err(Problem::INVALID);
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if value.has_omitted_switches()
        && let Some(Json(stored)) =
            sqlx::query_scalar::<_, Json<Settings>>("SELECT alert_settings FROM local_instance")
                .fetch_optional(&mut *tx)
                .await?
    {
        value.preserve_omitted(stored);
    }
    let encoded = Json(&value);
    let changed =
        sqlx::query("UPDATE local_instance SET alert_settings=?1 WHERE alert_settings<>?1")
            .bind(encoded)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            > 0;
    if changed {
        audit::record(
            &mut tx,
            actor,
            Module::Alerts,
            "Updated alert settings",
            "installation",
        )
        .await?;
    }
    tx.commit().await?;
    if changed {
        log::info!("Updated alert settings");
    }
    value.normalize();
    Ok(json!(value))
}

#[derive(Deserialize, Serialize)]
struct Cursor(DateTime<Utc>, i64);

#[derive(Serialize, sqlx::FromRow)]
struct Entry {
    details: Option<Json<Value>>,
    id: i64,
    created_at: DateTime<Utc>,
    message: String,
    source: String,
}

#[derive(Serialize)]
pub struct DisplayEntry {
    #[serde(flatten)]
    entry: Entry,
    timestamp: String,
}

impl Entry {
    fn for_display(self, zone: Tz) -> DisplayEntry {
        DisplayEntry {
            timestamp: time_zone::display(self.created_at, zone),
            entry: self,
        }
    }
}

pub async fn status(db: &SqlitePool) -> Result<(i64, Option<i64>), sqlx::Error> {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM alert_event
                 WHERE id>(SELECT alerts_seen_through FROM local_instance)),
                (SELECT max(id) FROM alert_event)",
    )
    .fetch_one(db)
    .await
}

pub async fn mark_seen(db: &SqlitePool, through: Option<i64>) -> Result<(), sqlx::Error> {
    let Some(through) = through else {
        return Ok(());
    };
    sqlx::query("UPDATE local_instance SET alerts_seen_through=?1 WHERE alerts_seen_through<?1")
        .bind(through)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn notifications(
    db: &SqlitePool,
    agent: Option<Uuid>,
    filters: &Filters,
    mark_seen: bool,
) -> Result<Value, Problem> {
    if mark_seen && filters.after.is_some() {
        return Err(Problem::INVALID);
    }
    let (previously_seen, latest): (i64, Option<i64>) = sqlx::query_as(
        "SELECT alerts_seen_through,(SELECT max(id) FROM alert_event) FROM local_instance",
    )
    .fetch_one(db)
    .await?;
    let zone = crate::settings::time_zone(db)
        .await?
        .parse()
        .unwrap_or(Tz::UTC);
    let mut page = list(db, agent, filters, zone).await?;
    let mut seen = previously_seen;
    if mark_seen {
        self::mark_seen(db, latest).await?;
        seen = seen.max(latest.unwrap_or_default());
        page["previously_seen_through"] = json!(previously_seen);
    }
    page["seen_through"] = json!(seen);
    Ok(page)
}

pub async fn list(
    db: &SqlitePool,
    agent: Option<Uuid>,
    filters: &Filters,
    zone: Tz,
) -> Result<Value, Problem> {
    let search = filters.search.as_deref().unwrap_or_default().trim();
    if search.chars().count() > 256 {
        return Err(Problem::INVALID);
    }
    let mut query = QueryBuilder::<Sqlite>::new(
        "SELECT id, created_at, message, source, details FROM alert_event WHERE true",
    );
    if let Some(agent) = agent {
        query.push(" AND agent_id=").push_bind(agent.hyphenated());
    }
    if let Some(source) = filters.source {
        query.push(" AND source=").push_bind(source.as_str());
    }
    if !search.is_empty() {
        query
            .push(" AND instr(lower(message),lower(")
            .push_bind(search)
            .push("))>0");
    }
    if let Some(after) = &filters.after {
        if after.len() > 128 {
            return Err(Problem::INVALID);
        }
        let cursor = URL_SAFE_NO_PAD
            .decode(after)
            .map_err(|_| Problem::INVALID)?;
        let Cursor(at, id) = serde_json::from_slice(&cursor).map_err(|_| Problem::INVALID)?;
        query
            .push(" AND (created_at,id)<(")
            .push_bind(time_zone::sqlite_instant(at))
            .push(",")
            .push_bind(id)
            .push(")");
    }
    let mut entries = query
        .push(" ORDER BY created_at DESC,id DESC LIMIT ")
        .push_bind(PAGE_SIZE as i64 + 1)
        .build_query_as::<Entry>()
        .fetch_all(db)
        .await?;
    let mut next_cursor = None;
    if entries.len() > PAGE_SIZE {
        entries.truncate(PAGE_SIZE);
        let last = &entries[PAGE_SIZE - 1];
        let cursor = serde_json::to_vec(&Cursor(last.created_at, last.id))
            .expect("serializable alert cursor");
        next_cursor = Some(URL_SAFE_NO_PAD.encode(cursor));
    }
    let alerts: Vec<_> = entries
        .into_iter()
        .map(|entry| entry.for_display(zone))
        .collect();
    Ok(json!({"alerts": alerts, "next_cursor": next_cursor}))
}

pub async fn recent(db: &SqlitePool, zone: Tz) -> Result<Vec<DisplayEntry>, sqlx::Error> {
    let entries: Vec<Entry> = sqlx::query_as(
        "SELECT id,created_at,message,source, details FROM alert_event
         ORDER BY created_at DESC,id DESC LIMIT 5",
    )
    .fetch_all(db)
    .await?;
    Ok(entries
        .into_iter()
        .map(|entry| entry.for_display(zone))
        .collect())
}

// Only the oldest pending notice is in flight. Commit its ID and the push
// outbox entry together so a lost acknowledgement is safe.
pub(crate) async fn login(
    db: &SqlitePool,
    agent: Uuid,
    notice: &nodeye_monitoring::protocol::LoginNotice,
) -> Result<(), sqlx::Error> {
    if Uuid::parse_str(&notice.id).is_err() {
        return Ok(());
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let name: Option<String> = sqlx::query_scalar(
        "UPDATE agent SET last_login_notice=?2 WHERE id=?1 AND ready AND enabled
         AND last_login_notice IS NOT ?2 RETURNING name",
    )
    .bind(agent.hyphenated())
    .bind(&notice.id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(name) = name
        && let Some((message, details)) =
            nodeye_monitoring::alerts::login_alert(agent, &name, notice)
        && settings(&mut *tx)
            .await?
            .is_some_and(|s| s.successful_login_enabled())
    {
        // The transaction serializes login notices and acknowledges even suppressed notices.
        let recently_notified: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM alert_event WHERE agent_id=?1 AND source='SERVER'
             AND created_at>?2 AND message=?3 AND json_extract(details,'$.kind')='successful_login')",
        )
        .bind(agent.hyphenated())
        .bind(time_zone::sqlite_instant(Utc::now() - SUCCESSFUL_LOGIN_COOLDOWN))
        .bind(notification_message(&message))
        .fetch_one(&mut *tx)
        .await?;
        if !recently_notified {
            record(
                &mut tx,
                Source::Server,
                Some(&agent.to_string()),
                &message,
                Some(details),
            )
            .await?;
        }
    }
    tx.commit().await
}

pub(crate) async fn record(
    tx: &mut Transaction<'_, Sqlite>,
    source: Source,
    agent: Option<&str>,
    message: &str,
    details: Option<Details<'_>>,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO alert_event (source,agent_id,message,details) VALUES (?1,?2,?3,?4)")
        .bind(source.as_str())
        .bind(agent)
        .bind(notification_message(message))
        .bind(details.map(Json))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Server {
    id: Hyphenated,
    name: String,
    last_seen_at: DateTime<Utc>,
    has_state: bool,
    stored_state: Option<Json<ServerState>>,
}

struct TrackedServer {
    state: ServerState,
    observations: ServerObservations,
}

#[derive(Default)]
pub struct ServerEvaluator {
    servers: HashMap<Uuid, TrackedServer>,
}

impl ServerEvaluator {
    pub async fn evaluate(
        &mut self,
        db: &SqlitePool,
        gateway: &Gateway,
        now: DateTime<Utc>,
        check_connection: bool,
    ) -> Result<(), sqlx::Error> {
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        let config: Option<(Json<Settings>, String)> =
            sqlx::query_as("SELECT alert_settings,time_zone FROM local_instance")
                .fetch_optional(&mut *tx)
                .await?;
        let Some((Json(settings), zone)) = config else {
            return Ok(());
        };
        let date = time_zone::local_date(now, &zone);
        let cached: Vec<_> = self.servers.keys().copied().collect();
        // The evaluator owns these rows. A missing row invalidates a cached agent
        // after enrollment is deleted, even if its ID was reused before this poll.
        let servers: Vec<Server> = sqlx::query_as(
            "SELECT a.id,a.name,a.last_seen_at,s.agent_id IS NOT NULL AS has_state,
                CASE WHEN a.id IN (SELECT value FROM json_each(?1)) THEN NULL ELSE s.state END AS stored_state
             FROM agent a LEFT JOIN agent_alert_state s ON s.agent_id=a.id
             WHERE a.ready AND a.enabled AND a.last_seen_at IS NOT NULL",
        )
        .bind(Json(&cached))
        .fetch_all(&mut *tx)
        .await?;
        let mut recorded = 0;
        let mut tracked = HashMap::with_capacity(servers.len());
        for server in servers {
            let id = server.id.into_uuid();
            let previous = self.servers.get(&id).filter(|_| server.has_state);
            let mut seen = previous
                .map(|server| server.observations)
                .unwrap_or_default();
            let before = previous
                .map(|server| &server.state)
                .or(server.stored_state.as_deref());
            let mut baseline = before.cloned().unwrap_or_default();
            let telemetry = if is_offline(now, server.last_seen_at) {
                None
            } else {
                gateway.latest_with_inventory(id)
            };
            let sample = telemetry.as_ref().map(|(sample, _)| sample.as_ref());
            let inventory = telemetry
                .as_ref()
                .and_then(|(_, inventory)| inventory.as_deref());
            let messages = baseline.evaluate(
                &mut seen,
                &settings,
                date,
                now,
                ServerReading {
                    name: &server.name,
                    last_seen_at: server.last_seen_at,
                    sample,
                    inventory: inventory.map(|inventory| &inventory.data),
                },
                check_connection,
            );
            if before != Some(&baseline) {
                sqlx::query(
                    "INSERT INTO agent_alert_state (agent_id,state) VALUES (?1,?2)
                 ON CONFLICT (agent_id) DO UPDATE SET state=excluded.state",
                )
                .bind(server.id)
                .bind(Json(&baseline))
                .execute(&mut *tx)
                .await?;
            }
            tracked.insert(
                id,
                TrackedServer {
                    state: baseline,
                    observations: seen,
                },
            );
            if !messages.is_empty() {
                let agent = id.to_string();
                for alert in messages {
                    record(
                        &mut tx,
                        Source::Server,
                        Some(&agent),
                        &alert.message,
                        Some(Details {
                            kind: alert.kind,
                            state: alert.state,
                            target_id: Some(id),
                            monitor_kind: None,
                        }),
                    )
                    .await?;
                    recorded += 1;
                }
            }
        }
        tx.commit().await?;
        // Publish the cached states and observations only after their alerts commit.
        self.servers = tracked;
        if recorded > 0 {
            log::info!("Recorded {recorded} server alerts");
        }
        Ok(())
    }
}

pub async fn prune(db: &SqlitePool) -> Result<(), sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let value: Option<(String, u32)> =
        sqlx::query_as("SELECT time_zone,alert_retention_days FROM local_instance")
            .fetch_optional(&mut *tx)
            .await?;
    let Some((zone, days)) = value else {
        return Ok(());
    };
    let cutoff = time_zone::retention_cutoff(Utc::now(), &zone, days)?;
    let removed = sqlx::query("DELETE FROM alert_event WHERE created_at<=?1")
        .bind(time_zone::sqlite_instant(cutoff))
        .execute(&mut *tx)
        .await?
        .rows_affected();
    tx.commit().await?;
    if removed > 0 {
        log::info!("Removed {removed} expired alerts");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;

    async fn database() -> SqlitePool {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO local_instance (id,name,password_hash) VALUES ('id','Operator','unused')",
        )
        .execute(&db)
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn omitted_alert_switches_default_to_enabled_and_keep_opt_outs() {
        let db = database().await;
        let actor = Actor {
            name: "Operator",
            ip_address: None,
        };
        let update = settings(&db).await.unwrap().unwrap();
        assert_eq!(update.uptime, Some(true));
        assert!(update.successful_login_enabled());
        assert!(update.docker_updates_enabled());
        assert!(update.docker_prune_reminder_enabled());

        let mut update = json!(settings(&db).await.unwrap().unwrap());
        update.as_object_mut().unwrap().remove("uptime");
        update["server_offline"] = json!(false);
        let update = serde_json::from_value(update).unwrap();
        save(&db, actor, update).await.unwrap();

        let update = settings(&db).await.unwrap().unwrap();
        assert_eq!(update.uptime, Some(true));
        assert_eq!(json!(update)["server_offline"], false);

        let mut update = settings(&db).await.unwrap().unwrap();
        update.uptime = Some(false);
        save(&db, actor, update).await.unwrap();
        assert_eq!(settings(&db).await.unwrap().unwrap().uptime, Some(false));

        let mut update = json!(settings(&db).await.unwrap().unwrap());
        update["successful_login"] = json!(false);
        update["container_updates"] = json!(false);
        update["container_prune_reminder"] = json!(false);
        save(&db, actor, serde_json::from_value(update).unwrap())
            .await
            .unwrap();
        let mut update = json!(settings(&db).await.unwrap().unwrap());
        update.as_object_mut().unwrap().remove("successful_login");
        update.as_object_mut().unwrap().remove("container_updates");
        update
            .as_object_mut()
            .unwrap()
            .remove("container_prune_reminder");
        save(&db, actor, serde_json::from_value(update).unwrap())
            .await
            .unwrap();
        let update = settings(&db).await.unwrap().unwrap();
        assert!(!update.successful_login_enabled());
        assert!(!update.docker_updates_enabled());
        assert!(!update.docker_prune_reminder_enabled());
    }

    #[tokio::test]
    async fn login_replay_cooldown_and_opt_out_do_not_queue_extra_pushes() {
        let db = database().await;
        let agent = Uuid::new_v4();
        sqlx::query("INSERT INTO agent (id,name,token_hash,ready) VALUES (?,'Test',X'11',true)")
            .bind(agent.hyphenated())
            .execute(&db)
            .await
            .unwrap();
        let mut notice = nodeye_monitoring::protocol::LoginNotice {
            id: Uuid::new_v4().to_string(),
            user: "ana".into(),
            ip: "192.0.2.1".into(),
            observed_at_millis: Utc::now().timestamp_millis(),
        };
        login(&db, agent, &notice).await.unwrap();
        login(&db, agent, &notice).await.unwrap();
        notice.id = Uuid::new_v4().to_string();
        login(&db, agent, &notice).await.unwrap();
        let last: String = sqlx::query_scalar("SELECT last_login_notice FROM agent WHERE id=?")
            .bind(agent.hyphenated())
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(last, notice.id);
        notice.id = Uuid::new_v4().to_string();
        notice.ip = "192.0.2.2".into();
        login(&db, agent, &notice).await.unwrap();
        notice.id = Uuid::new_v4().to_string();
        notice.user = "bob".into();
        login(&db, agent, &notice).await.unwrap();
        sqlx::query("UPDATE alert_event SET created_at=?")
            .bind(time_zone::sqlite_instant(
                Utc::now() - SUCCESSFUL_LOGIN_COOLDOWN - chrono::TimeDelta::seconds(1),
            ))
            .execute(&db)
            .await
            .unwrap();
        notice.id = Uuid::new_v4().to_string();
        login(&db, agent, &notice).await.unwrap();
        sqlx::query("UPDATE local_instance SET alert_settings=json_set(alert_settings,'$.successful_login',json('false'))").execute(&db).await.unwrap();
        notice.id = Uuid::new_v4().to_string();
        notice.user = "charlie".into();
        login(&db, agent, &notice).await.unwrap();
        let messages: Vec<String> = sqlx::query_scalar(
            "SELECT message FROM alert_event JOIN notification_outbox ON event_id=alert_event.id ORDER BY alert_event.id",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            messages,
            [
                "ana logged in to Test from 192.0.2.1.",
                "ana logged in to Test from 192.0.2.2.",
                "bob logged in to Test from 192.0.2.2.",
                "bob logged in to Test from 192.0.2.2.",
            ]
        );
    }

    #[tokio::test]
    async fn outbox_tracks_committed_alerts_and_expires_with_them() {
        let db = database().await;
        let mut tx = db.begin().await.unwrap();
        record(&mut tx, Source::Server, None, "Server offline", None)
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        let mut tx = db.begin().await.unwrap();
        record(&mut tx, Source::Uptime, None, "Check down", None)
            .await
            .unwrap();
        tx.commit().await.unwrap();

        let outbox: Vec<(i64, String)> =
            sqlx::query_as("SELECT event_id, source FROM notification_outbox")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(outbox, vec![(1, "UPTIME".into())]);

        sqlx::query("DELETE FROM alert_event WHERE id = 1")
            .execute(&db)
            .await
            .unwrap();
        let queued: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notification_outbox")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(queued, 0);
    }

    #[tokio::test]
    async fn reading_alerts_advances_the_marker_and_preserves_history() {
        let db = database().await;
        mark_seen(&db, status(&db).await.unwrap().1).await.unwrap();
        sqlx::query("INSERT INTO alert_event (message,source) VALUES ('Server offline','SERVER'),('Check down','UPTIME')")
            .execute(&db)
            .await
            .unwrap();
        let preview = notifications(&db, None, &Filters::default(), false)
            .await
            .unwrap();
        assert_eq!(preview["alerts"].as_array().unwrap().len(), 2);
        assert_eq!(status(&db).await.unwrap().0, 2);

        let opened = notifications(&db, None, &Filters::default(), true)
            .await
            .unwrap();
        assert_eq!(opened["alerts"], preview["alerts"]);
        assert_eq!(opened["previously_seen_through"], 0);
        let seen = opened["seen_through"].as_i64();
        assert_eq!(status(&db).await.unwrap().0, 0);
        assert_eq!(recent(&db, Tz::UTC).await.unwrap().len(), 2);

        sqlx::query("INSERT INTO alert_event (message,source) VALUES ('High memory use','SERVER')")
            .execute(&db)
            .await
            .unwrap();
        mark_seen(&db, seen).await.unwrap();
        assert_eq!(status(&db).await.unwrap().0, 1);
        assert_eq!(recent(&db, Tz::UTC).await.unwrap().len(), 3);
        let reopened = notifications(&db, None, &Filters::default(), true)
            .await
            .unwrap();
        assert_eq!(reopened["previously_seen_through"].as_i64(), seen);
    }

    #[tokio::test]
    async fn notification_filters_and_cursors_share_read_state() {
        let db = database().await;
        let agent = Uuid::new_v4();
        let agent_id = agent.to_string();
        let mut tx = db.begin().await.unwrap();
        for _ in 0..=PAGE_SIZE {
            record(
                &mut tx,
                Source::Server,
                Some(&agent_id),
                "CAFÉ warning",
                None,
            )
            .await
            .unwrap();
        }
        for (source, id, message) in [
            (Source::Server, None, "CAFÉ warning"),
            (Source::Uptime, Some(agent_id.as_str()), "CAFÉ warning"),
            (Source::Server, Some(agent_id.as_str()), "Café warning"),
        ] {
            record(&mut tx, source, id, message, None).await.unwrap();
        }
        tx.commit().await.unwrap();

        let mut filters = Filters {
            search: Some("  cafÉ  ".to_owned()),
            source: Some(Source::Server),
            ..Filters::default()
        };
        let (_, latest) = status(&db).await.unwrap();
        let first = notifications(&db, Some(agent), &filters, true)
            .await
            .unwrap();
        let entries = first["alerts"].as_array().unwrap();
        assert_eq!(entries.len(), PAGE_SIZE);
        assert!(
            entries
                .iter()
                .all(|entry| entry["message"] == "CAFÉ warning")
        );
        assert_eq!(first["previously_seen_through"], 0);
        assert_eq!(first["seen_through"], json!(latest));
        assert_eq!(status(&db).await.unwrap().0, 0);

        filters.after = first["next_cursor"].as_str().map(str::to_owned);
        assert!(filters.after.is_some());
        let next = notifications(&db, Some(agent), &filters, false)
            .await
            .unwrap();
        assert_eq!(next["alerts"].as_array().unwrap().len(), 1);
        assert_eq!(next["alerts"][0]["id"], 1);
        assert_eq!(next["alerts"][0]["message"], "CAFÉ warning");
        assert_eq!(next["seen_through"], json!(latest));
        assert!(next["next_cursor"].is_null());
        assert!(next.get("previously_seen_through").is_none());
        assert_eq!(
            notifications(&db, Some(agent), &filters, true)
                .await
                .unwrap_err()
                .1,
            Problem::INVALID.1
        );
    }

    #[tokio::test]
    async fn offline_alerts_require_recovery_before_notifying_again() {
        let db = database().await;
        let agent = Uuid::new_v4().hyphenated();
        sqlx::query(
            "INSERT INTO agent (id,name,token_hash,ready,last_seen_at)
             VALUES (?1,'Server',X'11',true,'2020-01-01T00:00:00.000000Z')",
        )
        .bind(agent)
        .execute(&db)
        .await
        .unwrap();
        let gateway = Gateway::default();
        sqlx::query("UPDATE local_instance SET time_zone='Asia/Manila'")
            .execute(&db)
            .await
            .unwrap();
        let start: DateTime<Utc> = "2026-01-01T15:58:00Z".parse().unwrap();
        let mut evaluator = ServerEvaluator::default();
        evaluator
            .evaluate(&db, &gateway, start, false)
            .await
            .unwrap();
        assert!(recent(&db, Tz::UTC).await.unwrap().is_empty());
        for offset in 1..=540 {
            let seen = match offset {
                1..=60 | 241..=360 => Some(offset),
                _ => None,
            };
            let expected = match offset {
                1..=239 => 0,
                240..=359 => 1,
                360..=539 => 2,
                _ => 3,
            };
            if let Some(seen) = seen {
                sqlx::query("UPDATE agent SET last_seen_at=?1 WHERE id=?2")
                    .bind(time_zone::sqlite_instant(start + TimeDelta::seconds(seen)))
                    .bind(agent)
                    .execute(&db)
                    .await
                    .unwrap();
            }
            evaluator
                .evaluate(
                    &db,
                    &gateway,
                    start + TimeDelta::seconds(offset),
                    offset % nodeye_monitoring::alerts::CONNECTION_CHECK_INTERVAL.as_secs() as i64
                        == 0,
                )
                .await
                .unwrap();
            let history = recent(&db, Tz::UTC).await.unwrap();
            assert_eq!(history.len(), expected, "second {offset}");
            assert!(history.iter().all(|item| item.entry.source == "SERVER"));
        }
        let history = recent(&db, Tz::UTC).await.unwrap();
        let messages: Vec<_> = history
            .iter()
            .map(|item| item.entry.message.as_str())
            .collect();
        assert_eq!(
            messages,
            [
                "Server is offline",
                "Server is back online",
                "Server is offline"
            ]
        );

        sqlx::query("DELETE FROM agent WHERE id=?1")
            .bind(agent)
            .execute(&db)
            .await
            .unwrap();
        let reconnected = start + TimeDelta::seconds(541);
        sqlx::query(
            "INSERT INTO agent (id,name,token_hash,ready,last_seen_at)
             VALUES (?1,'New enrollment',X'22',true,?2)",
        )
        .bind(agent)
        .bind(time_zone::sqlite_instant(reconnected))
        .execute(&db)
        .await
        .unwrap();
        evaluator
            .evaluate(&db, &gateway, reconnected, true)
            .await
            .unwrap();
        let state: Json<Value> = sqlx::query_scalar("SELECT state FROM agent_alert_state")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(state["offline"]["active"], false);
        assert!(state["offline"]["last_alert"].is_null());
    }

    #[tokio::test]
    async fn cursor_preserves_tied_timestamps_when_newer_alerts_arrive() {
        let db = database().await;
        sqlx::query(
            "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<26)
             INSERT INTO alert_event (created_at, message, source)
             SELECT '2026-01-01T00:00:00.100000Z', 'Usage exceeded', 'SERVER' FROM n",
        )
        .execute(&db)
        .await
        .unwrap();
        let first = list(&db, None, &Filters::default(), chrono_tz::Asia::Manila)
            .await
            .unwrap();
        assert_eq!(first["alerts"].as_array().unwrap().len(), PAGE_SIZE);
        assert_eq!(first["alerts"][24]["id"], 2);
        assert_eq!(first["alerts"][0]["timestamp"], "2026-01-01 08:00:00");
        let overview = recent(&db, chrono_tz::Asia::Manila).await.unwrap();
        assert_eq!(overview[0].timestamp, "2026-01-01 08:00:00");
        sqlx::query("INSERT INTO alert_event (message, source) VALUES ('Check down', 'UPTIME')")
            .execute(&db)
            .await
            .unwrap();
        let second = list(
            &db,
            None,
            &Filters {
                after: first["next_cursor"].as_str().map(str::to_owned),
                ..Filters::default()
            },
            chrono_tz::Asia::Manila,
        )
        .await
        .unwrap();
        assert_eq!(second["alerts"].as_array().unwrap().len(), 1);
        assert_eq!(second["alerts"][0]["id"], 1);
        assert!(second["next_cursor"].is_null());
    }
}
