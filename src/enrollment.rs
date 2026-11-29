use serde_json::{Value, json};
use sqlx::{SqliteExecutor, SqlitePool};
use url::Url;
use uuid::Uuid;

use crate::{
    App,
    audit::{self, Actor, Module},
    auth::{self, Problem},
};

pub(crate) async fn save_server_url(
    app: &App,
    actor: Actor<'_>,
    url: &str,
) -> Result<Value, Problem> {
    let url = url.trim();
    Url::parse(url).map_err(|_| {
        Problem(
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

pub(crate) async fn create(
    db: &SqlitePool,
    default_url: &str,
    actor: Actor<'_>,
    id: Uuid,
    name: Option<&str>,
    cloud: Option<&crate::CloudEnrollment>,
) -> Result<Value, Problem> {
    if name.is_some_and(|name| !auth::valid_name(name)) {
        return Err(Problem::INVALID);
    }
    let ready = name.is_some();
    let token = token(id, cloud);
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if ready {
        require_server_slot(&mut tx).await?;
    } else if sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent WHERE NOT ready")
        .fetch_one(&mut *tx)
        .await?
        >= 64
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
        return Err(Problem(
            axum::http::StatusCode::CONFLICT,
            "token_already_issued",
            "This request already issued an enrollment token.",
        ));
    }
    if ready {
        audit::record(
            &mut tx,
            actor,
            Module::Servers,
            "Added server",
            &id.to_string(),
        )
        .await?;
    }
    let origin = server_url(&mut *tx, default_url).await?;
    tx.commit().await?;
    if ready {
        log::info!("Enrolled server {id}");
    }
    Ok(json!({"agent":id,"token":token,"origin":origin}))
}

async fn require_server_slot(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), Problem> {
    let limit: Option<i32> = sqlx::query_scalar("SELECT server_count FROM current_entitlement")
        .fetch_one(&mut **tx)
        .await?;
    if let Some(limit) = limit {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM agent WHERE ready")
            .fetch_one(&mut **tx)
            .await?;
        if count >= i64::from(limit) {
            return Err(Problem(
                axum::http::StatusCode::CONFLICT,
                "plan_server_limit",
                "This plan’s server limit has been reached.",
            ));
        }
    }
    Ok(())
}

fn token(agent: Uuid, cloud: Option<&crate::CloudEnrollment>) -> String {
    let credential = format!("{agent}.{}", auth::secret());
    match cloud {
        Some(cloud) => cloud.sign(&credential),
        None => credential,
    }
}

pub(crate) async fn replace_enrollment_token(
    app: &App,
    actor: Actor<'_>,
    agent: Uuid,
) -> Result<Value, Problem> {
    let token = token(agent, app.cloud_enrollment.as_deref());
    let mut tx = app.db.begin().await?;
    let updated = sqlx::query("UPDATE agent SET token_hash=?2 WHERE id=?1 AND ready")
        .bind(agent.hyphenated())
        .bind(auth::digest(&token).as_slice())
        .execute(&mut *tx)
        .await?;
    if updated.rows_affected() == 0 {
        return Err(Problem::MISSING);
    }
    audit::record(
        &mut tx,
        actor,
        Module::Servers,
        "Replaced agent enrollment token",
        &agent.to_string(),
    )
    .await?;
    let origin = server_url(&mut *tx, &app.config.default_server_url).await?;
    tx.commit().await?;
    app.gateway.disconnect(agent);
    log::info!("Replaced enrollment token for server {agent}");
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
    let (ready, saved_name): (bool, String) = sqlx::query_as(
        "SELECT ready,name FROM agent WHERE id=?1 AND
            (ready OR enrolled_at>strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-1 day'))",
    )
    .bind(agent.hyphenated())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Problem(
        axum::http::StatusCode::GONE,
        "enrollment_expired",
        "This enrollment expired. Open Add server again to generate a new token.",
    ))?;
    if ready {
        return if saved_name == name {
            Ok(Value::Null)
        } else {
            Err(Problem(
                axum::http::StatusCode::CONFLICT,
                "server_already_saved",
                "This server is already saved. Use Edit server to change its name.",
            ))
        };
    }
    require_server_slot(&mut tx).await?;
    sqlx::query("UPDATE agent SET name=?2,ready=1 WHERE id=?1 AND NOT ready")
        .bind(agent.hyphenated())
        .bind(name)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        actor,
        Module::Servers,
        "Added server",
        &agent.to_string(),
    )
    .await?;
    tx.commit().await?;
    log::info!("Enrolled server {agent}");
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
        audit::record(
            &mut tx,
            actor,
            Module::Servers,
            "Updated server",
            &agent.to_string(),
        )
        .await?;
    }
    tx.commit().await?;
    if !enabled {
        app.gateway.disconnect(agent);
    }
    if changed.rows_affected() > 0 {
        log::info!("Updated server {agent} (enabled: {enabled})");
    }
    Ok(Value::Null)
}

pub(crate) async fn remove(app: &App, actor: Actor<'_>, agent: Uuid) -> Result<Value, Problem> {
    let mut tx = app.db.begin().await?;
    let changed = sqlx::query("DELETE FROM agent WHERE id=?1 AND ready")
        .bind(agent.hyphenated())
        .execute(&mut *tx)
        .await?;
    if changed.rows_affected() != 1 {
        return Err(Problem::MISSING);
    }
    sqlx::query("DELETE FROM metrics.telemetry_gap WHERE agent_id=?1")
        .bind(agent.hyphenated())
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        actor,
        Module::Servers,
        "Removed server",
        &agent.to_string(),
    )
    .await?;
    tx.commit().await?;
    app.gateway.disconnect(agent);
    log::info!("Removed server {agent}");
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
        let enrollment = create(&db, origin, actor, id, None, None).await.unwrap();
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
        create(&db, origin, actor, expired, None, None)
            .await
            .unwrap();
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
    async fn activation_enforces_current_entitlement_and_falls_back_after_expiry() {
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
            create(&db, origin, actor, Uuid::new_v4(), Some(name), None)
                .await
                .unwrap();
        }
        let id = Uuid::new_v4();
        create(&db, origin, actor, id, None, None).await.unwrap();
        assert_eq!(
            activate(&db, actor, id, "Four").await.unwrap_err().1,
            "plan_server_limit"
        );
        sqlx::query("INSERT INTO cloud_entitlement VALUES (1,'LIFETIME','Lifetime',NULL,TRUE,unixepoch()+3600)")
            .execute(&db).await.unwrap();
        activate(&db, actor, id, "Four").await.unwrap();
        sqlx::query("UPDATE cloud_entitlement SET valid_until=unixepoch()")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(
            create(&db, origin, actor, Uuid::new_v4(), Some("Five"), None)
                .await
                .unwrap_err()
                .1,
            "plan_server_limit"
        );
    }
}
