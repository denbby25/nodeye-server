use std::collections::HashSet;

use chrono::NaiveTime;
use chrono_tz::{TZ_VARIANTS, Tz};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{SqliteExecutor, SqlitePool};
use uuid::Uuid;

use crate::{
    App,
    audit::{self, Actor, Module},
    auth::Problem,
};

#[derive(Deserialize, Serialize, sqlx::FromRow)]
#[serde(deny_unknown_fields)]
pub struct General {
    pub time_zone: String,
    image_update_checker: bool,
    audit_retention_days: i32,
    alert_retention_days: i32,
}

pub async fn general(db: &SqlitePool) -> Result<General, sqlx::Error> {
    sqlx::query_as("SELECT time_zone,image_update_checker,audit_retention_days,alert_retention_days FROM local_instance")
        .fetch_one(db)
        .await
}

pub async fn checker_enabled(db: &SqlitePool) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT coalesce((SELECT image_update_checker FROM local_instance), false)")
        .fetch_one(db)
        .await
}

pub async fn time_zone(db: &SqlitePool) -> Result<String, sqlx::Error> {
    Ok(sqlx::query_scalar("SELECT time_zone FROM local_instance")
        .fetch_optional(db)
        .await?
        .unwrap_or_else(|| "UTC".into()))
}

pub async fn docker_favorite(db: &SqlitePool) -> Result<Option<Uuid>, sqlx::Error> {
    let favorite: Option<uuid::fmt::Hyphenated> =
        sqlx::query_scalar("SELECT favorite_docker_agent_id FROM local_instance")
            .fetch_one(db)
            .await?;
    Ok(favorite.map(uuid::fmt::Hyphenated::into_uuid))
}

pub async fn save_docker_favorite(
    db: &SqlitePool,
    actor: Actor<'_>,
    agent: Uuid,
    favorite: bool,
) -> Result<Value, Problem> {
    let mut tx = db.begin().await?;
    let changed = sqlx::query(
        "UPDATE local_instance SET favorite_docker_agent_id=CASE WHEN ?2 THEN ?1 ELSE NULL END
         WHERE (CASE WHEN ?2 THEN favorite_docker_agent_id IS NOT ?1
                     ELSE favorite_docker_agent_id=?1 END)
           AND EXISTS (SELECT 1 FROM agent WHERE id=?1 AND ready)",
    )
    .bind(agent.hyphenated())
    .bind(favorite)
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM agent WHERE id=?1 AND ready)")
                .bind(agent.hyphenated())
                .fetch_one(&mut *tx)
                .await?;
        if !exists {
            return Err(Problem::MISSING);
        }
    }
    if changed.rows_affected() > 0 {
        audit::record(
            &mut tx,
            actor,
            Module::Settings,
            if favorite {
                "Set favorite Docker server"
            } else {
                "Cleared favorite Docker server"
            },
            &agent.to_string(),
        )
        .await?;
    }
    tx.commit().await?;
    if changed.rows_affected() > 0 {
        log::info!("Updated Docker favorite (agent {agent}, favorite: {favorite})");
    }
    Ok(json!({"favorite":favorite}))
}

pub fn time_zones() -> impl Iterator<Item = &'static str> {
    TZ_VARIANTS.iter().copied().map(Tz::name)
}

pub async fn save_general(app: &App, actor: Actor<'_>, value: General) -> Result<Value, Problem> {
    let zone = value
        .time_zone
        .parse::<Tz>()
        .map_err(|_| Problem::INVALID)?;
    if !(1..=36500).contains(&value.audit_retention_days)
        || !(1..=36500).contains(&value.alert_retention_days)
    {
        return Err(Problem::INVALID);
    }
    let _update = app.general_settings.lock().await;
    persist_general(app, actor, zone, &value).await?;
    Ok(json!(value))
}

pub(crate) async fn set_time_zone(
    app: &App,
    actor: Actor<'_>,
    zone: Tz,
) -> Result<(), sqlx::Error> {
    let _update = app.general_settings.lock().await;
    let mut value = general(&app.db).await?;
    value.time_zone = zone.name().to_owned();
    persist_general(app, actor, zone, &value).await
}

// Call with the settings lock held so live observers see changes in commit order.
async fn persist_general(
    app: &App,
    actor: Actor<'_>,
    zone: Tz,
    value: &General,
) -> Result<(), sqlx::Error> {
    let mut tx = app.db.begin().await?;
    let changed = sqlx::query("UPDATE local_instance SET time_zone=?1,image_update_checker=?2,
        audit_retention_days=?3,alert_retention_days=?4
        WHERE (time_zone,image_update_checker,audit_retention_days,alert_retention_days) IS NOT (?1,?2,?3,?4)")
        .bind(&value.time_zone).bind(value.image_update_checker)
        .bind(value.audit_retention_days).bind(value.alert_retention_days)
        .execute(&mut *tx).await?;
    if changed.rows_affected() > 0 {
        audit::record(
            &mut tx,
            actor,
            Module::Settings,
            "Updated general settings",
            "installation",
        )
        .await?;
    }
    tx.commit().await?;
    if changed.rows_affected() > 0 {
        let zone_changed = *app.log_zone.borrow() != zone;
        if zone_changed {
            app.log_zone.send_replace(zone);
        }
        log::info!(
            "Updated general settings (time zone: {zone}, image checker: {}, audit retention days: {}, alert retention days: {})",
            value.image_update_checker,
            value.audit_retention_days,
            value.alert_retention_days
        );
    }
    Ok(())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AutoUpdates {
    pub enabled: bool,
    pub scheduled_at: String,
    pub containers: Option<Vec<String>>,
}

pub async fn auto_updates<'db>(
    db: impl SqliteExecutor<'db>,
    agent: Uuid,
) -> Result<Option<AutoUpdates>, sqlx::Error> {
    let settings: Option<sqlx::types::Json<AutoUpdates>> =
        sqlx::query_scalar("SELECT auto_updates FROM agent WHERE id=?1 AND ready")
            .bind(agent.hyphenated())
            .fetch_optional(db)
            .await?;
    Ok(settings.map(|value| value.0))
}

pub async fn save_auto_updates(
    app: &App,
    actor: Actor<'_>,
    agent: Uuid,
    mut value: AutoUpdates,
) -> Result<Value, Problem> {
    let time =
        NaiveTime::parse_from_str(&value.scheduled_at, "%H:%M").map_err(|_| Problem::INVALID)?;
    if time.format("%H:%M").to_string() != value.scheduled_at
        || value.containers.as_ref().is_some_and(|names| {
            names.len() > 500
                || (value.enabled && names.is_empty())
                || names.iter().any(|name| {
                    name.is_empty()
                        || name.len() > 255
                        || !name
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
                })
        })
    {
        return Err(Problem::INVALID);
    }
    if let Some(names) = &mut value.containers {
        names.sort_unstable();
        names.dedup();
    }
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(names) = &value.containers {
        // Keep preselected names when the container is temporarily absent from inventory.
        let previous = auto_updates(&mut *tx, agent)
            .await?
            .ok_or(Problem::MISSING)?;
        let previous: HashSet<_> = previous.containers.into_iter().flatten().collect();
        let inventory = app.gateway.inventory(agent);
        let available: HashSet<_> = inventory
            .as_ref()
            .and_then(|value| value.data["containers"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|item| item["name"].as_str())
            .collect();
        if names
            .iter()
            .any(|name| !available.contains(name.as_str()) && !previous.contains(name))
        {
            return Err(Problem::INVALID);
        }
    } else if auto_updates(&mut *tx, agent).await?.is_none() {
        return Err(Problem::MISSING);
    }
    let changed =
        sqlx::query("UPDATE agent SET auto_updates=?2 WHERE id=?1 AND ready AND auto_updates<>?2")
            .bind(agent.hyphenated())
            .bind(sqlx::types::Json(&value))
            .execute(&mut *tx)
            .await?;
    if changed.rows_affected() > 0 {
        audit::record(
            &mut tx,
            actor,
            Module::Servers,
            "Updated server settings",
            &agent.to_string(),
        )
        .await?;
    }
    tx.commit().await?;
    if changed.rows_affected() > 0 {
        log::info!(
            "Updated automatic Docker updates for server {agent} (enabled: {})",
            value.enabled
        );
    }
    Ok(json!(value))
}
