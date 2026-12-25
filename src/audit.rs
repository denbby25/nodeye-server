use std::{net::IpAddr, ops::Range, time::Duration};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, LocalResult, NaiveDateTime, TimeDelta, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{QueryBuilder, Sqlite, SqlitePool, Transaction};

use crate::{auth::Problem, settings, time_zone};

const PAGE_SIZE: usize = 25;

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Module {
    Authentication,
    Account,
    Settings,
    Servers,
    Uptime,
    Alerts,
    Docker,
    Legacy,
}

impl Module {
    const ALL: [Self; 8] = [
        Self::Account,
        Self::Alerts,
        Self::Authentication,
        Self::Docker,
        Self::Legacy,
        Self::Servers,
        Self::Settings,
        Self::Uptime,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Authentication => "AUTHENTICATION",
            Self::Account => "ACCOUNT",
            Self::Settings => "SETTINGS",
            Self::Servers => "SERVERS",
            Self::Uptime => "UPTIME",
            Self::Alerts => "ALERTS",
            Self::Docker => "DOCKER",
            Self::Legacy => "LEGACY",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Actor<'a> {
    pub name: &'a str,
    pub ip_address: Option<IpAddr>,
}

impl<'a> Actor<'a> {
    pub fn new(name: &'a str, ip_address: IpAddr) -> Self {
        Self {
            name,
            ip_address: Some(ip_address),
        }
    }
}

pub async fn record(
    tx: &mut Transaction<'_, Sqlite>,
    actor: Actor<'_>,
    module: Module,
    action: &str,
    target: &str,
) -> Result<(), sqlx::Error> {
    record_with_details(tx, actor, module, action, target, None).await
}

pub(crate) async fn record_with_details(
    tx: &mut Transaction<'_, Sqlite>,
    actor: Actor<'_>,
    module: Module,
    action: &str,
    target: &str,
    details: Option<&str>,
) -> Result<(), sqlx::Error> {
    let ip = actor.ip_address.map(|ip| ip.to_string());
    let mut search = searchable(actor.name, action, module.name(), ip.as_deref());
    if let Some(details) = details {
        search.push('\n');
        search.push_str(&details.to_lowercase());
    }
    sqlx::query(
        "INSERT INTO audit_event (actor, action, target, module, ip_address, search_text, details)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(actor.name)
    .bind(action)
    .bind(target)
    .bind(module.name())
    .bind(ip)
    .bind(search)
    .bind(details)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn searchable(actor: &str, action: &str, module: &str, ip: Option<&str>) -> String {
    format!("{actor} {action}\n{module}\n{}", ip.unwrap_or_default()).to_lowercase()
}

pub async fn backfill_search(db: &SqlitePool) -> Result<(), sqlx::Error> {
    loop {
        let rows: Vec<(i64, String, String, String, Option<String>)> = sqlx::query_as(
            "SELECT id, actor, action, module, ip_address FROM audit_event
             WHERE search_text IS NULL ORDER BY id LIMIT 500",
        )
        .fetch_all(db)
        .await?;
        if rows.is_empty() {
            return Ok(());
        }
        let mut tx = db.begin().await?;
        for (id, actor, action, module, ip) in rows {
            sqlx::query("UPDATE audit_event SET search_text=?2 WHERE id=?1")
                .bind(id)
                .bind(searchable(&actor, &action, &module, ip.as_deref()))
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filters {
    search: Option<String>,
    module: Option<Module>,
    from: Option<String>,
    to: Option<String>,
    after: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Cursor(DateTime<Utc>, i64);

#[derive(sqlx::FromRow)]
struct Entry {
    id: i64,
    created_at: DateTime<Utc>,
    action: String,
    actor: String,
    target: String,
    details: Option<String>,
    module: String,
    ip_address: Option<String>,
}

pub async fn list(db: &SqlitePool, filters: Filters) -> Result<Value, Problem> {
    let zone = settings::time_zone(db).await?;
    let parsed_zone = zone.parse().unwrap_or(Tz::UTC);
    let from = filters
        .from
        .as_deref()
        .map(|date| date_bound(date, parsed_zone, false))
        .transpose()?;
    let to = filters
        .to
        .as_deref()
        .map(|date| date_bound(date, parsed_zone, true))
        .transpose()?;
    if filters
        .from
        .as_ref()
        .zip(filters.to.as_ref())
        .is_some_and(|(from, to)| from > to)
        || from
            .as_ref()
            .zip(to.as_ref())
            .is_some_and(|(from, to)| from.instant >= to.instant)
    {
        return Err(Problem::new(
            axum::http::StatusCode::BAD_REQUEST,
            "invalid_audit_range",
            "Date and time to must be at or after date and time from.",
        ));
    }
    let search = filters.search.as_deref().unwrap_or_default().trim();
    if search.chars().count() > 256 {
        return Err(Problem::INVALID);
    }
    let cursor = filters.after.as_deref().map(decode_cursor).transpose()?;
    let mut query = QueryBuilder::<Sqlite>::new(
        "SELECT id, created_at, action, module, ip_address, actor, target, details FROM audit_event WHERE 1=1",
    );
    if let Some(module) = filters.module {
        query.push(" AND module=").push_bind(module.name());
    }
    if let Some(from) = &from {
        query
            .push(" AND created_at>=")
            .push_bind(time_zone::sqlite_instant(from.instant));
    }
    if let Some(to) = &to {
        query
            .push(" AND created_at<")
            .push_bind(time_zone::sqlite_instant(to.instant));
    }
    for fold in [from, to]
        .into_iter()
        .flatten()
        .filter_map(|bound| bound.excluded)
    {
        query
            .push(" AND (created_at<")
            .push_bind(time_zone::sqlite_instant(fold.start))
            .push(" OR created_at>=")
            .push_bind(time_zone::sqlite_instant(fold.end))
            .push(")");
    }
    if let Some(Cursor(at, id)) = cursor {
        query
            .push(" AND (created_at,id)<(")
            .push_bind(time_zone::sqlite_instant(at))
            .push(",")
            .push_bind(id)
            .push(")");
    }
    if !search.is_empty() {
        let search = search.to_lowercase();
        query
            .push(" AND (instr(search_text,")
            .push_bind(&search)
            .push(")>0 OR instr(lower(target),")
            .push_bind(search)
            .push(")>0)");
    }
    query
        .push(" ORDER BY created_at DESC,id DESC LIMIT ")
        .push_bind((PAGE_SIZE + 1) as i64);
    let mut rows = query.build_query_as::<Entry>().fetch_all(db).await?;
    let next = (rows.len() > PAGE_SIZE).then(|| {
        rows.truncate(PAGE_SIZE);
        let last = &rows[PAGE_SIZE - 1];
        URL_SAFE_NO_PAD.encode(json!(Cursor(last.created_at, last.id)).to_string())
    });
    let entries: Vec<_> = rows
        .into_iter()
        .map(|entry| {
            json!({
                "id": entry.id.to_string(),
                "created_at": entry.created_at,
                "timestamp": time_zone::display(entry.created_at, parsed_zone),
                "action": entry.action,
                "actor": entry.actor,
                "target": entry.target,
                "details": entry.details,
                "module": entry.module,
                "ip_address": entry.ip_address,
            })
        })
        .collect();
    Ok(
        json!({"entries":entries,"next_cursor":next,"modules":Module::ALL,"time_zone":parsed_zone.name(),"local_date":Utc::now().with_timezone(&parsed_zone).date_naive()}),
    )
}

fn decode_cursor(value: &str) -> Result<Cursor, Problem> {
    if value.len() > 128 {
        return Err(Problem::INVALID);
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| Problem::INVALID)?;
    serde_json::from_slice(&bytes).map_err(|_| Problem::INVALID)
}

struct DateBound {
    instant: DateTime<Utc>,
    excluded: Option<Range<DateTime<Utc>>>,
}

fn date_bound(value: &str, zone: Tz, upper: bool) -> Result<DateBound, Problem> {
    const FORMAT: &str = "%Y-%m-%dT%H:%M";
    let local = NaiveDateTime::parse_from_str(value, FORMAT).map_err(|_| Problem::INVALID)?;
    if value.len() != 16 || local.format(FORMAT).to_string() != value {
        return Err(Problem::INVALID);
    }
    let (instant, excluded) = match time_zone::local_instants(local, zone) {
        LocalResult::Single(instant) => (instant, None),
        LocalResult::Ambiguous(first, second) => {
            // Include both copies of a repeated minute while excluding wall times
            // outside the selected bounds on either side of the clock change.
            let transition = time_zone::backward_transition(first, second, zone);
            if upper {
                (second, Some((first + TimeDelta::minutes(1))..transition))
            } else {
                (first, Some(transition..second))
            }
        }
        LocalResult::None => {
            return Err(Problem::new(
                axum::http::StatusCode::BAD_REQUEST,
                "invalid_audit_time",
                "The selected time does not exist in the settings time zone. Choose another time.",
            ));
        }
    };
    Ok(DateBound {
        instant: if upper {
            instant + TimeDelta::minutes(1)
        } else {
            instant
        },
        excluded,
    })
}

pub async fn run_retention(db: SqlitePool) {
    let mut ticks = tokio::time::interval(Duration::from_secs(60));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        ticks.tick().await;
        match prune(&db, Utc::now()).await {
            Ok(removed) if removed > 0 => log::info!("Removed {removed} expired audit records"),
            Err(error) => log::error!("Audit log cleanup failed: {error}"),
            _ => {}
        }
    }
}

async fn prune(db: &SqlitePool, now: DateTime<Utc>) -> Result<u64, sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let value: Option<(String, u32)> =
        sqlx::query_as("SELECT time_zone, audit_retention_days FROM local_instance")
            .fetch_optional(&mut *tx)
            .await?;
    let Some((zone, days)) = value else {
        return Ok(0);
    };
    let cutoff = time_zone::retention_cutoff(now, &zone, days)?;
    let removed = sqlx::query("DELETE FROM audit_event WHERE created_at<=?1")
        .bind(time_zone::sqlite_instant(cutoff))
        .execute(&mut *tx)
        .await?
        .rows_affected();
    tx.commit().await?;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn database(zone: &str) -> SqlitePool {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO local_instance (id,name,password_hash,time_zone,audit_retention_days)
             VALUES ('id','Administrator','unused',?1,1)",
        )
        .bind(zone)
        .execute(&db)
        .await
        .unwrap();
        db
    }

    fn filters(value: Value) -> Filters {
        serde_json::from_value(value).unwrap()
    }

    #[tokio::test]
    async fn pages_tied_instants_and_combines_timezone_module_and_search_filters() {
        let db = database("Asia/Manila").await;
        let mut tx = db.begin().await.unwrap();
        let operator = Actor::new("Élodie", "2001:db8::2".parse().unwrap());
        for _ in 0..=PAGE_SIZE {
            record(
                &mut tx,
                operator,
                Module::Authentication,
                "Logged in",
                "installation",
            )
            .await
            .unwrap();
        }
        record(
            &mut tx,
            operator,
            Module::Settings,
            "Updated general settings",
            "installation",
        )
        .await
        .unwrap();
        sqlx::query("UPDATE audit_event SET created_at='2026-11-24T09:00:59.500000Z'")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();

        let mut filter = json!({
            "search": "ÉLODIE LOGGED",
            "module": "AUTHENTICATION",
            "from": "2026-11-24T17:00",
            "to": "2026-11-24T17:00",
        });
        let first = list(&db, filters(filter.clone())).await.unwrap();
        assert_eq!(first["time_zone"], "Asia/Manila");
        let entries = first["entries"].as_array().unwrap();
        assert_eq!(entries.len(), PAGE_SIZE);
        assert_eq!(entries[0]["timestamp"], "2026-11-24 17:00:59");
        assert_eq!(entries[0]["action"], "Logged in");
        assert_eq!(entries[0]["ip_address"], "2001:db8::2");
        assert_eq!(entries[0]["created_at"], "2026-11-24T09:00:59.500Z");

        filter["after"] = first["next_cursor"].clone();
        let second = list(&db, filters(filter)).await.unwrap();
        assert_eq!(second["entries"].as_array().unwrap().len(), 1);
        assert_eq!(second["entries"][0]["id"], "1");
        assert!(second["next_cursor"].is_null());
        let later = list(&db, filters(json!({"from": "2026-11-24T17:01"})))
            .await
            .unwrap();
        assert_eq!(later["entries"], json!([]));
        assert!(
            list(&db, filters(json!({"after": "invalid"})))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn rolls_back_audit_and_mutation_and_prunes_at_the_local_calendar_cutoff() {
        let db = database("America/New_York").await;
        let mut tx = db.begin().await.unwrap();
        sqlx::query("UPDATE local_instance SET name='Changed'")
            .execute(&mut *tx)
            .await
            .unwrap();
        record(
            &mut tx,
            Actor::new("Administrator", "127.0.0.1".parse().unwrap()),
            Module::Account,
            "Updated display name",
            "id",
        )
        .await
        .unwrap();
        tx.rollback().await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT name FROM local_instance")
                .fetch_one(&db)
                .await
                .unwrap(),
            "Administrator"
        );
        assert_eq!(
            list(&db, filters(json!({}))).await.unwrap()["entries"],
            json!([])
        );

        // When the clocks move forward, one local calendar day can be 23 hours long.
        sqlx::query(
            "INSERT INTO audit_event (actor,action,target,created_at) VALUES
            ('Élodie','Older record','installation','2026-03-07T17:00:00.000000Z'),
            ('Élodie','Newer record','installation','2026-03-07T17:00:00.000001Z')",
        )
        .execute(&db)
        .await
        .unwrap();
        backfill_search(&db).await.unwrap();
        let now = "2026-03-08T16:00:00Z".parse().unwrap();
        assert_eq!(prune(&db, now).await.unwrap(), 1);
        let result = list(&db, filters(json!({"search":"ÉLODIE", "module":"LEGACY"})))
            .await
            .unwrap();
        assert_eq!(result["entries"].as_array().unwrap().len(), 1);
        assert_eq!(result["entries"][0]["action"], "Newer record");
        assert!(result["entries"][0]["ip_address"].is_null());
    }

    #[tokio::test]
    async fn filters_both_occurrences_of_repeated_minutes_and_rejects_skipped_times() {
        let db = database("America/New_York").await;
        sqlx::query(
            "INSERT INTO audit_event (actor,action,target,created_at) VALUES
            ('Administrator','First occurrence','installation','2026-11-01T05:30:30.000000Z'),
            ('Administrator','Too late','installation','2026-11-01T05:31:00.000000Z'),
            ('Administrator','Too early','installation','2026-11-01T06:01:00.000000Z'),
            ('Administrator','Second occurrence','installation','2026-11-01T06:30:30.000000Z')",
        )
        .execute(&db)
        .await
        .unwrap();

        let result = list(
            &db,
            filters(json!({
                "from": "2026-11-01T01:30",
                "to": "2026-11-01T01:30",
            })),
        )
        .await
        .unwrap();
        let entries = result["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["action"], "Second occurrence");
        assert_eq!(entries[1]["action"], "First occurrence");

        let skipped = list(&db, filters(json!({"from": "2026-03-08T02:30"})))
            .await
            .unwrap_err();
        assert_eq!(skipped.1, "invalid_audit_time");
    }
}
