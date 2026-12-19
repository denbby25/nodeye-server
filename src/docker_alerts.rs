use nodeye_monitoring::docker_alerts::{self, PruneReminder, UpdateNotice};
use sqlx::{SqlitePool, types::Json};
use uuid::fmt::Hyphenated;

use crate::alerts::{self, Source};

pub(crate) async fn record_updates(
    db: &SqlitePool,
    updates: &[UpdateNotice],
) -> Result<(), sqlx::Error> {
    if updates.is_empty() {
        return Ok(());
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if !alerts::settings(&mut *tx)
        .await?
        .is_some_and(|settings| settings.docker_updates_enabled())
    {
        return Ok(());
    }
    // Claim each version and enqueue the combined alert in the same transaction.
    let fresh: Vec<(Hyphenated, String, String)> = sqlx::query_as(
        "INSERT INTO container_update_notice (agent_id,container,digest)
         SELECT a.id,u.value->>'container',u.value->>'digest'
         FROM json_each(?1) u JOIN agent a ON a.id=u.value->>'agent_id'
         WHERE a.ready AND a.enabled
         ON CONFLICT DO NOTHING RETURNING agent_id,container,digest",
    )
    .bind(Json(updates))
    .fetch_all(&mut *tx)
    .await?;
    let fresh: Vec<_> = fresh
        .into_iter()
        .map(|(id, name, digest)| (id.into_uuid(), name, digest))
        .collect();
    if let Some((details, message)) = docker_alerts::update_alert(updates, &fresh) {
        let agent = details.target_id.map(|id| id.to_string());
        alerts::record(
            &mut tx,
            Source::Server,
            agent.as_deref(),
            &message,
            Some(details),
        )
        .await?;
        tx.commit().await?;
        log::info!("Recorded Docker updates for {} containers", fresh.len());
    }
    Ok(())
}

pub(super) async fn record_auto_updates(
    db: &SqlitePool,
    agent: Hyphenated,
    names: &[String],
) -> Result<(), sqlx::Error> {
    let Some((details, message)) = docker_alerts::auto_update_alert(agent.into_uuid(), names)
    else {
        return Ok(());
    };
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    alerts::record(
        &mut tx,
        Source::Server,
        Some(&agent.to_string()),
        &message,
        Some(details),
    )
    .await?;
    tx.commit().await
}

pub(crate) async fn record_prune_reminders(
    db: &SqlitePool,
    date: &str,
    reminders: &[PruneReminder],
) -> Result<(), sqlx::Error> {
    if reminders.is_empty() {
        return Ok(());
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if !alerts::settings(&mut *tx)
        .await?
        .is_some_and(|settings| settings.docker_prune_reminder_enabled())
    {
        return Ok(());
    }
    let mut recorded = 0;
    for reminder in reminders {
        let agent = reminder.agent_id;
        let name: Option<String> = sqlx::query_scalar(
            "UPDATE agent SET last_prune_reminder_date=?2
             WHERE id=?1 AND ready AND enabled
               AND last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z','now','-4 seconds')
               AND (last_prune_reminder_date IS NULL OR last_prune_reminder_date<?2)
             RETURNING name",
        )
        .bind(agent.hyphenated())
        .bind(date)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(name) = name {
            let (details, message) = docker_alerts::prune_alert(agent, &name, reminder.unused);
            alerts::record(
                &mut tx,
                Source::Server,
                Some(&agent.to_string()),
                &message,
                Some(details),
            )
            .await?;
            recorded += 1;
        }
    }
    tx.commit().await?;
    if recorded > 0 {
        log::info!("Recorded Docker prune reminders for {recorded} servers");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use uuid::Uuid;

    #[tokio::test]
    async fn docker_notifications_queue_with_persistent_version_and_date_deduplication() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO local_instance (id,name,password_hash) VALUES ('id','Operator','unused')",
        )
        .execute(&db)
        .await
        .unwrap();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        for (agent, token) in [(first, "1"), (second, "2")] {
            sqlx::query(
                "INSERT INTO agent (id,name,token_hash,ready,last_seen_at)
                 VALUES (?1,'Docker host',?2,true,strftime('%Y-%m-%dT%H:%M:%f000Z','now'))",
            )
            .bind(agent.hyphenated())
            .bind(token.as_bytes())
            .execute(&db)
            .await
            .unwrap();
        }

        let mut updates = [
            UpdateNotice {
                agent_id: first,
                container: "redis".into(),
                digest: "v1".into(),
            },
            UpdateNotice {
                agent_id: second,
                container: "postgres".into(),
                digest: "v1".into(),
            },
        ];
        record_updates(&db, &updates).await.unwrap();
        record_updates(&db, &updates).await.unwrap();
        updates[0].digest = "v2".into();
        record_updates(&db, &updates).await.unwrap();

        let reminders = [PruneReminder {
            agent_id: first,
            unused: 5,
        }];
        record_prune_reminders(&db, "2026-12-13", &reminders)
            .await
            .unwrap();
        record_prune_reminders(&db, "2026-12-13", &reminders)
            .await
            .unwrap();
        record_prune_reminders(&db, "2026-12-14", &reminders)
            .await
            .unwrap();

        let notifications: Vec<(String, Json<Value>)> = sqlx::query_as(
            "SELECT a.message,a.details FROM alert_event a
             JOIN notification_outbox q ON q.event_id=a.id ORDER BY a.id",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(notifications.len(), 4);
        assert_eq!(
            notifications[0].0,
            "postgres and 1 other container have updates"
        );
        assert!(notifications[0].1["target_id"].is_null());
        assert_eq!(notifications[1].0, "redis has an update");
        assert_eq!(notifications[1].1["target_id"], first.to_string());
        assert_eq!(
            notifications[2].0,
            "5 unused Docker images can be pruned on Docker host"
        );
        assert_eq!(notifications[2].1["kind"], "container_prune_reminder");
        assert!(
            notifications
                .iter()
                .all(|(_, details)| details["state"] == "info")
        );
    }
}
