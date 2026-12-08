use std::collections::{BTreeMap, HashMap, HashSet};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;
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
const SERVER_CONFIRMATION: TimeDelta = TimeDelta::seconds(60);
const MAX_SAMPLE_GAP: TimeDelta = TimeDelta::seconds(4);
const FAILURE_CHECKS: u8 = 3;
const RECOVERY_CHECKS: u8 = 2;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    uptime: Option<bool>,
    #[serde(default = "default_true")]
    server_offline: bool,
    cpu: Threshold,
    memory: Threshold,
    storage: Threshold,
    swap: Threshold,
    #[serde(default = "default_true")]
    container_unhealthy: bool,
    #[serde(default = "default_true")]
    container_restart: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Threshold {
    #[serde(default = "default_true")]
    enabled: bool,
    threshold: u8,
}

pub async fn settings<'db>(db: impl SqliteExecutor<'db>) -> Result<Option<Settings>, sqlx::Error> {
    let value: Option<Json<Settings>> =
        sqlx::query_scalar("SELECT alert_settings FROM local_instance")
            .fetch_optional(db)
            .await?;
    Ok(value.map(|value| {
        let mut settings = value.0;
        // Uptime alerts are enabled unless the stored settings explicitly opt out.
        settings.uptime.get_or_insert(true);
        settings
    }))
}

pub async fn save(
    db: &SqlitePool,
    actor: Actor<'_>,
    mut value: Settings,
) -> Result<Value, Problem> {
    if [&value.cpu, &value.memory, &value.storage, &value.swap]
        .iter()
        .any(|rule| !(1..=100).contains(&rule.threshold))
    {
        return Err(Problem::INVALID);
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if value.uptime.is_none() {
        // Settings clients that omit this option keep the stored value; an unset
        // value means uptime alerts stay enabled.
        value.uptime = sqlx::query_scalar("SELECT alert_settings->>'uptime' FROM local_instance")
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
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
    Ok(json!(value))
}

#[derive(Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Filters {
    pub(crate) search: Option<String>,
    pub(crate) source: Option<Source>,
    pub(crate) after: Option<String>,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Source {
    Server,
    Uptime,
}

impl Source {
    fn sql(self) -> &'static str {
        match self {
            Self::Server => "SERVER",
            Self::Uptime => "UPTIME",
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Cursor(DateTime<Utc>, i64);

#[derive(Serialize, sqlx::FromRow)]
struct Entry {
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
        "SELECT id, created_at, message, source FROM alert_event WHERE true",
    );
    if let Some(agent) = agent {
        query.push(" AND agent_id=").push_bind(agent.hyphenated());
    }
    if let Some(source) = filters.source {
        query.push(" AND source=").push_bind(source.sql());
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
        "SELECT id,created_at,message,source FROM alert_event
         ORDER BY created_at DESC,id DESC LIMIT 5",
    )
    .fetch_all(db)
    .await?;
    Ok(entries
        .into_iter()
        .map(|entry| entry.for_display(zone))
        .collect())
}

pub async fn record(
    tx: &mut Transaction<'_, Sqlite>,
    source: Source,
    agent: Option<&str>,
    message: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO alert_event (source,agent_id,message) VALUES (?1,?2,?3)")
        .bind(source.sql())
        .bind(agent)
        .bind(message)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[derive(Clone, Copy)]
struct AlertDay {
    date: NaiveDate,
    enabled: bool,
}

impl AlertDay {
    fn due(self, last_alert: &mut Option<NaiveDate>, rule_enabled: bool) -> bool {
        if !self.enabled || !rule_enabled || last_alert.is_some_and(|last| last >= self.date) {
            return false;
        }
        *last_alert = Some(self.date);
        true
    }
}

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
#[serde(from = "StoredCondition")]
struct Condition {
    active: bool,
    // Consecutive checks opposite the confirmed state.
    streak: u8,
    last_alert: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    silenced_day: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_since: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredCondition {
    Current {
        active: bool,
        streak: u8,
        last_alert: Option<NaiveDate>,
        silenced_day: Option<NaiveDate>,
        limit: Option<u8>,
        pending_since: Option<DateTime<Utc>>,
    },
    Legacy(Option<NaiveDate>),
}

impl From<StoredCondition> for Condition {
    fn from(stored: StoredCondition) -> Self {
        match stored {
            StoredCondition::Current {
                active,
                streak,
                last_alert,
                silenced_day,
                limit,
                pending_since,
            } => Self {
                active,
                streak,
                last_alert,
                silenced_day,
                limit,
                pending_since,
            },
            StoredCondition::Legacy(last_alert) => Self {
                active: last_alert.is_some(),
                last_alert,
                ..Self::default()
            },
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ConditionAlert {
    Problem,
    Recovery,
}

impl ConditionAlert {
    fn usage_message(self, subject: std::fmt::Arguments<'_>, value: f64) -> String {
        match self {
            Self::Problem => format!("{subject} is at {value:.1}%"),
            Self::Recovery => format!("{subject} is back to normal ({value:.1}%)"),
        }
    }
}

impl Condition {
    fn observe(
        &mut self,
        day: AlertDay,
        reading: Option<bool>,
        enabled: bool,
    ) -> Option<ConditionAlert> {
        let Some(active) = reading else {
            self.streak = 0;
            return None;
        };
        if active == self.active {
            self.streak = 0;
        } else {
            self.streak += 1;
            let required = if active {
                FAILURE_CHECKS
            } else {
                RECOVERY_CHECKS
            };
            if self.streak >= required {
                self.active = active;
                self.streak = 0;
                if !active {
                    return self.recovered(day, enabled);
                }
            }
        }
        self.problem(day, active, enabled)
    }

    fn recovered(&mut self, day: AlertDay, enabled: bool) -> Option<ConditionAlert> {
        self.silenced_day = None;
        let alerted = self.last_alert.take().is_some();
        (alerted && day.enabled && enabled).then_some(ConditionAlert::Recovery)
    }

    fn problem(&mut self, day: AlertDay, active: bool, enabled: bool) -> Option<ConditionAlert> {
        if active
            && self.active
            && self.last_alert.is_none()
            && self.silenced_day.is_none_or(|date| date < day.date)
            && day.due(&mut self.last_alert, enabled)
        {
            self.silenced_day = None;
            return Some(ConditionAlert::Problem);
        }
        None
    }

    fn threshold(
        &mut self,
        day: AlertDay,
        at: DateTime<Utc>,
        value: Option<f64>,
        rule: &Threshold,
    ) -> Option<(ConditionAlert, f64)> {
        self.streak = 0;
        if self.limit != Some(rule.threshold) {
            self.limit = Some(rule.threshold);
            self.pending_since = None;
        }
        let Some(value) = value else {
            self.pending_since = None;
            return None;
        };
        self.observe_duration(day, at, value >= f64::from(rule.threshold), rule.enabled)
            .map(|alert| (alert, value))
    }

    fn observe_duration(
        &mut self,
        day: AlertDay,
        at: DateTime<Utc>,
        active: bool,
        enabled: bool,
    ) -> Option<ConditionAlert> {
        if active == self.active {
            self.pending_since = None;
        } else if at - *self.pending_since.get_or_insert(at) >= SERVER_CONFIRMATION {
            self.active = active;
            self.pending_since = None;
            if !active {
                return self.recovered(day, enabled);
            }
        }
        self.problem(day, active, enabled)
    }

    fn is_tracked(&self) -> bool {
        self.active || self.streak > 0 || self.pending_since.is_some()
    }
}

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct ServerState {
    offline: Condition,
    cpu: Condition,
    memory: Condition,
    swap: Condition,
    storage: BTreeMap<String, Condition>,
    containers: BTreeMap<String, ContainerState>,
}

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct ContainerState {
    unhealthy: Condition,
    restart_alert: Option<NaiveDate>,
    restarts: Option<u32>,
    started_at: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Server {
    id: Hyphenated,
    name: String,
    last_seen_at: DateTime<Utc>,
    has_state: bool,
    stored_state: Option<Json<ServerState>>,
}

#[derive(Clone, Copy, Default)]
struct ServerObservations {
    online_at: Option<DateTime<Utc>>,
    sample_at: Option<DateTime<Utc>>,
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
    ) -> Result<(), sqlx::Error> {
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        let config: Option<(Json<Settings>, String)> =
            sqlx::query_as("SELECT alert_settings,time_zone FROM local_instance")
                .fetch_optional(&mut *tx)
                .await?;
        let Some((Json(settings), zone)) = config else {
            return Ok(());
        };
        let day = AlertDay {
            date: time_zone::local_date(now, &zone),
            enabled: settings.enabled,
        };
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
            let mut messages = Vec::new();
            let offline = now - server.last_seen_at >= MAX_SAMPLE_GAP;
            let previous_online = seen.online_at;
            if !server.has_state && now - server.last_seen_at >= SERVER_CONFIRMATION {
                // Start tracking existing outages without recording them on the first day.
                baseline.offline.active = true;
                baseline.offline.silenced_day = Some(day.date);
            } else if offline || is_new_observation(&mut seen.online_at, server.last_seen_at) {
                if offline && !baseline.offline.active {
                    baseline.offline.pending_since = Some(server.last_seen_at);
                } else if !offline
                    && previous_online
                        .is_none_or(|last| server.last_seen_at - last >= MAX_SAMPLE_GAP)
                {
                    baseline.offline.pending_since = None;
                }
                let at = if offline { now } else { server.last_seen_at };
                match baseline
                    .offline
                    .observe_duration(day, at, offline, settings.server_offline)
                {
                    Some(ConditionAlert::Problem) => {
                        messages.push(format!("{} is offline", server.name));
                    }
                    Some(ConditionAlert::Recovery) => {
                        messages.push(format!("{} is back online", server.name));
                    }
                    None => {}
                }
            }
            if offline {
                baseline.reset_resource_confirmation();
                baseline.reset_container_streaks();
            } else if let Some(sample) = gateway.latest(id) {
                let previous = seen.sample_at;
                if let Some(at) = observed_at(&sample)
                    && is_new_observation(&mut seen.sample_at, at)
                {
                    if previous.is_none_or(|last| at - last >= MAX_SAMPLE_GAP) {
                        baseline.reset_resource_confirmation();
                    }
                    baseline.host(
                        day,
                        at,
                        &settings,
                        &server.name,
                        &sample["host"],
                        &mut messages,
                    );
                    if sample["docker_available"] == true
                        && let Some(inventory) = gateway.inventory(id)
                        && observed_at(&inventory.data).is_some_and(|observed| observed <= at)
                        && let Some(containers) = inventory.data["containers"].as_array()
                    {
                        // The agent sends inventory on change. Each successful Docker poll confirms it.
                        baseline.docker(day, &settings, &server.name, containers, &mut messages);
                    } else {
                        baseline.reset_container_streaks();
                    }
                }
            } else {
                baseline.reset_resource_confirmation();
                baseline.reset_container_streaks();
            }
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
                let id = id.to_string();
                for message in messages {
                    record(&mut tx, Source::Server, Some(&id), &message).await?;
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

fn observed_at(sample: &Value) -> Option<DateTime<Utc>> {
    sample["observed_at"].as_str()?.parse().ok()
}

fn is_new_observation(previous: &mut Option<DateTime<Utc>>, at: DateTime<Utc>) -> bool {
    if previous.is_some_and(|last| at <= last) {
        return false;
    }
    *previous = Some(at);
    true
}

impl ServerState {
    fn host(
        &mut self,
        day: AlertDay,
        at: DateTime<Utc>,
        settings: &Settings,
        name: &str,
        host: &Value,
        messages: &mut Vec<String>,
    ) {
        for (state, rule, value, label) in [
            (&mut self.cpu, &settings.cpu, host["cpu"].as_f64(), "CPU"),
            (
                &mut self.memory,
                &settings.memory,
                used_percentage(&host["memory"]),
                "memory",
            ),
            (
                &mut self.swap,
                &settings.swap,
                used_percentage(&host["swap"]),
                "swap",
            ),
        ] {
            if let Some((alert, value)) = state.threshold(day, at, value, rule) {
                messages.push(alert.usage_message(format_args!("{name} {label} usage"), value));
            }
        }
        if let Some(filesystems) = host["filesystems"].as_array() {
            let mut previous = std::mem::take(&mut self.storage);
            let mut checked = HashSet::with_capacity(filesystems.len());
            for disk in filesystems {
                let Some(path) = disk["path"].as_str().filter(|path| checked.insert(*path)) else {
                    continue;
                };
                let mut state = previous.remove(path).unwrap_or_default();
                if let Some((alert, value)) =
                    state.threshold(day, at, used_percentage(disk), &settings.storage)
                {
                    messages
                        .push(alert.usage_message(format_args!("{name} storage at {path}"), value));
                }
                if state.is_tracked() {
                    self.storage.insert(path.to_string(), state);
                }
            }
            // A missing mount has no recovery reading. Keep its daily limit without retaining old mounts.
            self.storage
                .extend(previous.into_iter().filter_map(|(path, mut state)| {
                    state.pending_since = None;
                    state
                        .last_alert
                        .filter(|last| *last >= day.date)
                        .map(|_| (path, state))
                }));
        } else {
            for state in self.storage.values_mut() {
                state.pending_since = None;
            }
        }
    }

    fn docker(
        &mut self,
        day: AlertDay,
        settings: &Settings,
        name: &str,
        containers: &[Value],
        messages: &mut Vec<String>,
    ) {
        let mut previous = std::mem::take(&mut self.containers);
        for container in containers {
            let Some(id) = container["id"].as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            let label = container["name"]
                .as_str()
                .filter(|value| !value.is_empty())
                .unwrap_or(id);
            let mut state = previous.remove(id).unwrap_or_default();
            let unhealthy = match container["health"].as_str() {
                Some("unhealthy") => Some(true),
                Some("healthy") => Some(false),
                _ => None,
            };
            match state
                .unhealthy
                .observe(day, unhealthy, settings.container_unhealthy)
            {
                Some(ConditionAlert::Problem) => {
                    messages.push(format!("Container {label} on {name} is unhealthy"));
                }
                Some(ConditionAlert::Recovery) => {
                    messages.push(format!("Container {label} on {name} is healthy again"));
                }
                None => {}
            }
            if let Some(count) = container["restart_count"]
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
            {
                let running = matches!(container["state"].as_str(), Some("running" | "paused"));
                let started_at = container["started_at"].as_str();
                let increased = state.restarts.is_some_and(|last| count > last);
                let completed =
                    running && started_at.is_some() && started_at != state.started_at.as_deref();
                if increased
                    && completed
                    && day.due(&mut state.restart_alert, settings.container_restart)
                {
                    messages.push(format!(
                        "Container {label} on {name} restarted automatically"
                    ));
                }
                // Docker can increment the count before a restart completes.
                if !increased || completed {
                    state.restarts = Some(count);
                    if let Some(started_at) = started_at {
                        state.started_at = Some(started_at.to_string());
                    }
                }
            }
            if state.unhealthy.is_tracked() || state.restarts.is_some() {
                self.containers.insert(id.to_string(), state);
            }
        }
    }

    fn reset_resource_confirmation(&mut self) {
        for state in [&mut self.cpu, &mut self.memory, &mut self.swap]
            .into_iter()
            .chain(self.storage.values_mut())
        {
            state.pending_since = None;
        }
    }

    fn reset_container_streaks(&mut self) {
        for state in self.containers.values_mut() {
            state.unhealthy.streak = 0;
        }
    }
}

fn used_percentage(usage: &Value) -> Option<f64> {
    let capacity = usage["capacity"].as_f64().filter(|value| *value > 0.0)?;
    Some(usage["used"].as_f64()? * 100.0 / capacity)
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
    async fn uptime_alerts_default_to_enabled_and_keep_an_opt_out() {
        let db = database().await;
        let actor = Actor {
            name: "Operator",
            ip_address: None,
        };
        let update = settings(&db).await.unwrap().unwrap();
        assert_eq!(update.uptime, Some(true));

        let mut update = settings(&db).await.unwrap().unwrap();
        update.uptime = None;
        update.server_offline = false;
        save(&db, actor, update).await.unwrap();

        let update = settings(&db).await.unwrap().unwrap();
        assert_eq!(update.uptime, Some(true));
        assert!(!update.server_offline);

        let mut update = settings(&db).await.unwrap().unwrap();
        update.uptime = Some(false);
        save(&db, actor, update).await.unwrap();
        assert_eq!(settings(&db).await.unwrap().unwrap().uptime, Some(false));
    }

    #[tokio::test]
    async fn outbox_tracks_committed_alerts_and_expires_with_them() {
        let db = database().await;
        let mut tx = db.begin().await.unwrap();
        record(&mut tx, Source::Server, None, "Server offline")
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        let mut tx = db.begin().await.unwrap();
        record(&mut tx, Source::Uptime, None, "Check down")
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
            record(&mut tx, Source::Server, Some(&agent_id), "CAFÉ warning")
                .await
                .unwrap();
        }
        for (source, id, message) in [
            (Source::Server, None, "CAFÉ warning"),
            (Source::Uptime, Some(agent_id.as_str()), "CAFÉ warning"),
            (Source::Server, Some(agent_id.as_str()), "Café warning"),
        ] {
            record(&mut tx, source, id, message).await.unwrap();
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
    async fn thresholds_confirm_failures_and_recover_independently() {
        let db = database().await;
        let settings = settings(&db).await.unwrap().unwrap();
        let mut state = ServerState::default();
        let mut messages = Vec::new();
        let day = AlertDay {
            date: "2026-01-01".parse().unwrap(),
            enabled: true,
        };
        let mut host = json!({
            "cpu": 95,
            "memory": {"used": 90, "capacity": 100},
            "swap": {"used": 95, "capacity": 100},
            "filesystems": [
                {"path": "/", "used": 95, "capacity": 100},
                {"path": "/data", "used": 95, "capacity": 100}
            ]
        });
        let start: DateTime<Utc> = "2026-01-01T00:00:00Z".parse().unwrap();
        for second in 0..=60 {
            state.host(
                day,
                start + TimeDelta::seconds(second),
                &settings,
                "Server",
                &host,
                &mut messages,
            );
            assert_eq!(messages.len(), if second == 60 { 5 } else { 0 });
        }
        assert_eq!(
            messages,
            [
                "Server CPU usage is at 95.0%",
                "Server memory usage is at 90.0%",
                "Server swap usage is at 95.0%",
                "Server storage at / is at 95.0%",
                "Server storage at /data is at 95.0%",
            ]
        );
        for second in 61..=244 {
            let value = match second {
                61..=119 | 121..=181 => 94,
                _ => 95,
            };
            host["cpu"] = json!(value);
            host["filesystems"][0]["used"] = json!(value);
            state.host(
                day,
                start + TimeDelta::seconds(second),
                &settings,
                "Server",
                &host,
                &mut messages,
            );
            let expected = match second {
                61..=180 => 5,
                181..=241 => 7,
                _ => 9,
            };
            assert_eq!(messages.len(), expected);
        }
        assert_eq!(messages[5], "Server CPU usage is back to normal (94.0%)");
        assert_eq!(messages[6], "Server storage at / is back to normal (94.0%)");
        assert_eq!(messages[7], "Server CPU usage is at 95.0%");
        assert_eq!(messages[8], "Server storage at / is at 95.0%");
        let next_day = AlertDay {
            date: day.date.succ_opt().unwrap(),
            ..day
        };
        let tomorrow = start + TimeDelta::days(1);
        host["memory"]["used"] = json!(75);
        host["swap"]["used"] = json!(80);
        host["filesystems"][1]["used"] = json!(85);
        for second in 0..=60 {
            state.host(
                next_day,
                tomorrow + TimeDelta::seconds(second),
                &settings,
                "Server",
                &host,
                &mut messages,
            );
            assert_eq!(messages.len(), if second == 60 { 12 } else { 9 });
        }
        assert_eq!(
            messages[9..],
            [
                "Server memory usage is back to normal (75.0%)",
                "Server swap usage is back to normal (80.0%)",
                "Server storage at /data is back to normal (85.0%)",
            ]
        );
    }

    #[tokio::test]
    async fn container_health_requires_fresh_checks_and_confirmed_recovery() {
        let db = database().await;
        let settings = settings(&db).await.unwrap().unwrap();
        let day = AlertDay {
            date: "2026-01-01".parse().unwrap(),
            enabled: true,
        };
        let mut state = ServerState::default();
        let mut messages = Vec::new();
        let mut last_observed = None;
        let start: DateTime<Utc> = "2026-01-01T00:00:00Z".parse().unwrap();
        for (offset, health, expected) in [
            (0, "unhealthy", 0),
            (0, "unhealthy", 0),
            (1, "unhealthy", 0),
            (2, "starting", 0),
            (3, "unhealthy", 0),
            (4, "unhealthy", 0),
            (5, "unhealthy", 1),
            (6, "healthy", 1),
            (6, "healthy", 1),
            (7, "unhealthy", 1),
            (8, "healthy", 1),
            (9, "none", 1),
            (10, "healthy", 1),
            (11, "healthy", 2),
            (12, "healthy", 2),
            (13, "unhealthy", 2),
            (14, "unhealthy", 2),
            (15, "unhealthy", 3),
        ] {
            if is_new_observation(&mut last_observed, start + TimeDelta::seconds(offset)) {
                let container = json!({"id": "container", "name": "worker", "health": health});
                state.docker(day, &settings, "Server", &[container], &mut messages);
            }
            assert_eq!(messages.len(), expected);
        }
        assert_eq!(messages[1], "Container worker on Server is healthy again");
    }

    #[test]
    fn legacy_condition_dates_preserve_the_existing_daily_limit() {
        let mut state: ServerState = serde_json::from_value(json!({
            "offline": null,
            "cpu": "2026-01-01",
            "storage": {"/": "2026-01-01"},
            "containers": {"worker": {"unhealthy": "2026-01-01", "restarts": 1}}
        }))
        .unwrap();
        let day = AlertDay {
            date: "2026-01-01".parse().unwrap(),
            enabled: true,
        };
        assert!(!state.offline.active);
        assert!(state.cpu.active);
        assert_eq!(state.cpu.observe(day, Some(true), true), None);
        assert_eq!(state.storage["/"].last_alert, Some(day.date));
        assert_eq!(
            state.containers["worker"].unhealthy.last_alert,
            Some(day.date)
        );
        assert_eq!(state.containers["worker"].restarts, Some(1));
    }

    #[test]
    fn missing_readings_and_threshold_changes_interrupt_confirmation() {
        let mut state = Condition::default();
        let mut rule = Threshold {
            enabled: true,
            threshold: 95,
        };
        let day = AlertDay {
            date: "2026-01-01".parse().unwrap(),
            enabled: true,
        };
        let start: DateTime<Utc> = "2026-01-01T00:00:00Z".parse().unwrap();
        for second in 0..=180 {
            let reading = match second {
                59 => None,
                120 => {
                    rule.threshold = 96;
                    Some(99.0)
                }
                _ => Some(99.0),
            };
            let expected = (second == 180).then_some((ConditionAlert::Problem, 99.0));
            assert_eq!(
                state.threshold(day, start + TimeDelta::seconds(second), reading, &rule),
                expected
            );
        }
        for second in 181..=302 {
            let reading = (second != 240).then_some(94.0);
            let expected = (second == 301).then_some((ConditionAlert::Recovery, 94.0));
            assert_eq!(
                state.threshold(day, start + TimeDelta::seconds(second), reading, &rule),
                expected
            );
        }
    }

    #[tokio::test]
    async fn restart_requires_an_increased_count_and_a_new_start() {
        let db = database().await;
        let settings = settings(&db).await.unwrap().unwrap();
        let mut state = ServerState::default();
        let mut messages = Vec::new();
        for (state_name, count, started_at, expected) in [
            ("running", Some(4), "2026-01-01T00:00:00Z", 0),
            ("running", Some(0), "2026-01-01T00:00:01Z", 0),
            ("restarting", Some(1), "2026-01-01T00:00:01Z", 0),
            ("running", Some(1), "2026-01-01T00:00:01Z", 0),
            ("running", None, "2026-01-01T00:00:02Z", 0),
            ("running", Some(1), "2026-01-01T00:00:02Z", 1),
            ("running", Some(1), "2026-01-01T00:00:02Z", 1),
            ("running", Some(2), "2026-01-01T00:00:03Z", 1),
            ("running", Some(2), "2026-01-02T00:00:03Z", 1),
            ("running", Some(3), "2026-01-02T00:00:04Z", 2),
        ] {
            let container = json!({
                "id": "container", "name": "worker", "state": state_name,
                "restart_count": count, "started_at": started_at
            });
            let day = AlertDay {
                date: started_at[..10].parse().unwrap(),
                enabled: true,
            };
            state.docker(day, &settings, "Server", &[container], &mut messages);
            assert_eq!(messages.len(), expected);
        }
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
        evaluator.evaluate(&db, &gateway, start).await.unwrap();
        assert!(recent(&db, Tz::UTC).await.unwrap().is_empty());
        for offset in 1..=313 {
            let seen = match offset {
                1..=61 | 122..=180 | 185..=253 => Some(offset),
                _ => None,
            };
            let expected = match offset {
                1..=120 => 0,
                121..=244 => 1,
                245..=312 => 2,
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
                .evaluate(&db, &gateway, start + TimeDelta::seconds(offset))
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
        let reconnected = start + TimeDelta::seconds(314);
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
            .evaluate(&db, &gateway, reconnected)
            .await
            .unwrap();
        let state: Json<ServerState> = sqlx::query_scalar("SELECT state FROM agent_alert_state")
            .fetch_one(&db)
            .await
            .unwrap();
        assert!(!state.offline.active);
        assert_eq!(state.offline.last_alert, None);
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
