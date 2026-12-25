use chrono::{DateTime, Utc};
use nodeye_monitoring::enrollment::{Activation, MAX_PREPARED_ENROLLMENTS, activation};
use serde_json::{Value, json};
use sqlx::{SqliteExecutor, SqlitePool};
use url::Url;
use uuid::Uuid;

use crate::{
    App,
    audit::{self, Actor, Module},
    auth::{self, Problem},
    logging,
};

pub(crate) async fn save_server_url(
    app: &App,
    actor: Actor<'_>,
    url: &str,
) -> Result<Value, Problem> {
    let url = url.trim();
    Url::parse(url).map_err(|_| {
        Problem::new(
            axum::http::StatusCode::BAD_REQUEST,
            "invalid_server_url",
            "Enter a valid URL.",
        )
    })?;
    let mut tx = app.db.begin().await?;
    let changed =
        sqlx::query("UPDATE local_instance SET server_url=?1 WHERE COALESCE(server_url, ?2)<>?1")
            .bind(url)
            .bind(&app.config.default_server_url)
            .execute(&mut *tx)
            .await?;
    if changed.rows_affected() > 0 {
        audit::record(
            &mut tx,
            actor,
            Module::Settings,
            "Updated server URL",
            "installation",
        )
        .await?;
    }
    tx.commit().await?;
    if changed.rows_affected() > 0 {
        log::info!("Updated the server URL used for enrollment");
    }
    Ok(Value::Null)
}

pub(crate) async fn server_url<'db>(
    db: impl SqliteExecutor<'db>,
    default_url: &str,
) -> Result<String, sqlx::Error> {
    sqlx::query_scalar("SELECT COALESCE(server_url, ?1) FROM local_instance")
        .bind(default_url)
        .fetch_one(db)
        .await
}

pub(crate) async fn label(db: &SqlitePool, agent: Uuid) -> String {
    let name = sqlx::query_scalar::<_, String>("SELECT name FROM agent WHERE id=?1 AND ready")
        .bind(agent.hyphenated())
        .fetch_optional(db)
        .await;
    match name {
        Ok(name) => logging::resource(agent, name.as_deref()),
        Err(error) => {
            log::warn!(
                "Could not read the name of server {agent}: {}",
                logging::cause(&error)
            );
            agent.to_string()
        }
    }
}

pub(crate) async fn create(
    db: &SqlitePool,
    default_url: &str,
    actor: Actor<'_>,
    id: Uuid,
    name: Option<&str>,
) -> Result<Value, Problem> {
    if name.is_some_and(|name| !auth::valid_name(name)) {
        return Err(Problem::INVALID);
    }
    let ready = name.is_some();
    let token = token(id);
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if !ready
        && sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent WHERE NOT ready")
            .fetch_one(&mut *tx)
            .await?
            >= MAX_PREPARED_ENROLLMENTS
    {
        return Err(Problem::LIMITED);
    }
    let inserted = sqlx::query(
        "INSERT INTO agent (id,name,token_hash,ready) VALUES (?1,?2,?3,?4) ON CONFLICT DO NOTHING",
    )
    .bind(id.hyphenated())
    .bind(name.map(str::trim).unwrap_or_default())
    .bind(auth::digest(&token).as_slice())
    .bind(ready)
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() != 1 {
        return Err(Problem::new(
            axum::http::StatusCode::CONFLICT,
            "token_already_issued",
            "This request already issued an enrollment token.",
        ));
    }
    if let Some(name) = name {
        audit::record_with_details(
            &mut tx,
            actor,
            Module::Servers,
            "Added server",
            &id.to_string(),
            Some(name.trim()),
        )
        .await?;
    }
    let origin = server_url(&mut *tx, default_url).await?;
    tx.commit().await?;
    if let Some(name) = name {
        log::info!(
            "Operator {:?} enrolled server {}",
            actor.name,
            logging::resource(id, Some(name.trim()))
        );
    }
    Ok(json!({"agent":id,"token":token,"origin":origin}))
}

fn token(agent: Uuid) -> String {
    format!("{agent}.{}", auth::secret())
}

pub(crate) async fn replace_enrollment_token(
    app: &App,
    actor: Actor<'_>,
    agent: Uuid,
) -> Result<Value, Problem> {
    let token = token(agent);
    let mut tx = app.db.begin().await?;
    let name: String =
        sqlx::query_scalar("UPDATE agent SET token_hash=?2 WHERE id=?1 AND ready RETURNING name")
            .bind(agent.hyphenated())
            .bind(auth::digest(&token).as_slice())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Problem::MISSING)?;
    audit::record_with_details(
        &mut tx,
        actor,
        Module::Servers,
        "Replaced agent enrollment token",
        &agent.to_string(),
        Some(&name),
    )
    .await?;
    let origin = server_url(&mut *tx, &app.config.default_server_url).await?;
    tx.commit().await?;
    app.gateway.disconnect(agent);
    log::info!(
        "Operator {:?} replaced the enrollment token for server {}",
        actor.name,
        logging::resource(agent, Some(&name))
    );
    Ok(json!({"agent":agent,"token":token,"origin":origin}))
}

pub(crate) async fn activate(
    db: &SqlitePool,
    actor: Actor<'_>,
    agent: Uuid,
    name: &str,
) -> Result<Value, Problem> {
    if !auth::valid_name(name) {
        return Err(Problem::INVALID);
    }
    let name = name.trim();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let enrollment: Option<(bool, String, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT ready,name,strftime('%Y-%m-%dT%H:%M:%f000Z',enrolled_at) FROM agent WHERE id=?1",
    )
    .bind(agent.hyphenated())
    .fetch_optional(&mut *tx)
    .await?;
    match activation(
        enrollment.as_ref().map(|(ready, name, at)| {
            (
                *ready,
                name.as_str(),
                at.unwrap_or(DateTime::<Utc>::MIN_UTC),
            )
        }),
        name,
        Utc::now(),
    ) {
        Activation::Activate => {}
        Activation::AlreadySaved => return Ok(Value::Null),
        Activation::Expired => {
            return Err(Problem::new(
                axum::http::StatusCode::GONE,
                "enrollment_expired",
                "This enrollment expired. Open Add server again to generate a new token.",
            ));
        }
        Activation::NameConflict => {
            return Err(Problem::new(
                axum::http::StatusCode::CONFLICT,
                "server_already_saved",
                "This server is already saved. Use Edit server to change its name.",
            ));
        }
    }
    sqlx::query("UPDATE agent SET name=?2,ready=1 WHERE id=?1 AND NOT ready")
        .bind(agent.hyphenated())
        .bind(name)
        .execute(&mut *tx)
        .await?;
    audit::record_with_details(
        &mut tx,
        actor,
        Module::Servers,
        "Added server",
        &agent.to_string(),
        Some(name),
    )
    .await?;
    tx.commit().await?;
    log::info!(
        "Operator {:?} enrolled server {}",
        actor.name,
        logging::resource(agent, Some(name))
    );
    Ok(Value::Null)
}

pub(crate) async fn update(
    app: &App,
    actor: Actor<'_>,
    agent: Uuid,
    name: &str,
    enabled: bool,
    priority: Option<i32>,
) -> Result<Value, Problem> {
    if !auth::valid_name(name) || priority.is_some_and(|value| !(-100..=100).contains(&value)) {
        return Err(Problem::INVALID);
    }
    let mut tx = app.db.begin().await?;
    let changed = sqlx::query(
        "UPDATE agent SET name=?2,enabled=?3,priority=coalesce(?4,priority)
        WHERE id=?1 AND ready AND (name,enabled,priority)
            IS DISTINCT FROM (?2,?3,coalesce(?4,priority))",
    )
    .bind(agent.hyphenated())
    .bind(name.trim())
    .bind(enabled)
    .bind(priority)
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() > 0 {
        audit::record_with_details(
            &mut tx,
            actor,
            Module::Servers,
            "Updated server",
            &agent.to_string(),
            Some(&format!(
                "{} · {}",
                name.trim(),
                if enabled { "Enabled" } else { "Disabled" }
            )),
        )
        .await?;
    }
    tx.commit().await?;
    if !enabled {
        app.gateway.disconnect(agent);
    }
    if changed.rows_affected() > 0 {
        log::info!(
            "Operator {:?} updated server {} (enabled: {enabled})",
            actor.name,
            logging::resource(agent, Some(name.trim()))
        );
    }
    Ok(Value::Null)
}

pub(crate) async fn remove(app: &App, actor: Actor<'_>, agent: Uuid) -> Result<Value, Problem> {
    let mut tx = app.db.begin().await?;
    let name: String = sqlx::query_scalar("DELETE FROM agent WHERE id=?1 AND ready RETURNING name")
        .bind(agent.hyphenated())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Problem::MISSING)?;
    sqlx::query("DELETE FROM metrics.telemetry_gap WHERE agent_id=?1")
        .bind(agent.hyphenated())
        .execute(&mut *tx)
        .await?;
    audit::record_with_details(
        &mut tx,
        actor,
        Module::Servers,
        "Removed server",
        &agent.to_string(),
        Some(&name),
    )
    .await?;
    tx.commit().await?;
    app.gateway.disconnect(agent);
    log::info!(
        "Operator {:?} removed server {}",
        actor.name,
        logging::resource(agent, Some(&name))
    );
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn activation_audits_once_and_rejects_expired_preparations() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO local_instance (id,name,password_hash) VALUES ('id','Operator','unused')",
        )
        .execute(&db)
        .await
        .unwrap();
        let actor = Actor::new("Operator", "127.0.0.1".parse().unwrap());
        let id = Uuid::new_v4();
        let origin = "https://nodeye.example";
        let enrollment = create(&db, origin, actor, id, None).await.unwrap();
        let token = enrollment["token"].as_str().unwrap();
        let (ready, token_hash): (bool, Vec<u8>) =
            sqlx::query_as("SELECT ready,token_hash FROM agent WHERE id=?")
                .bind(id.hyphenated())
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(!ready);
        assert_eq!(token_hash, auth::digest(token));
        let events = "SELECT action FROM audit_event ORDER BY id";
        assert!(
            sqlx::query_scalar::<_, String>(events)
                .fetch_all(&db)
                .await
                .unwrap()
                .is_empty()
        );

        assert!(activate(&db, actor, id, " ").await.is_err());
        activate(&db, actor, id, "Host").await.unwrap();
        activate(&db, actor, id, "Host").await.unwrap();
        let expired = Uuid::new_v4();
        create(&db, origin, actor, expired, None).await.unwrap();
        sqlx::query("UPDATE agent SET enrolled_at='2000-01-01' WHERE id=?")
            .bind(expired.hyphenated())
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(
            activate(&db, actor, expired, "Expired")
                .await
                .unwrap_err()
                .1,
            "enrollment_expired"
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT name FROM agent WHERE ready")
                .fetch_all(&db)
                .await
                .unwrap(),
            ["Host"]
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>(events)
                .fetch_all(&db)
                .await
                .unwrap(),
            ["Added server"]
        );
    }
    #[tokio::test]
    async fn enrollment_and_activation_allow_more_than_three_servers() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO local_instance (id,name,password_hash) VALUES ('id','Operator','unused')",
        )
        .execute(&db)
        .await
        .unwrap();
        let actor = Actor::new("Operator", "127.0.0.1".parse().unwrap());
        let origin = "https://nodeye.example";
        for name in ["One", "Two", "Three"] {
            create(&db, origin, actor, Uuid::new_v4(), Some(name))
                .await
                .unwrap();
        }
        let id = Uuid::new_v4();
        create(&db, origin, actor, id, None).await.unwrap();
        activate(&db, actor, id, "Four").await.unwrap();
        create(&db, origin, actor, Uuid::new_v4(), Some("Five"))
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent WHERE ready")
                .fetch_one(&db)
                .await
                .unwrap(),
            5
        );
    }
}
