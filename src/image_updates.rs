use nodeye_monitoring::docker::{checkable_reference, schedule_slot, scheduled_containers};
use nodeye_monitoring::docker_alerts::{PRUNE_REMINDER_TIME, UpdateNotice, prune_reminders};
use nodeye_monitoring::gateway::LiveInventory;
pub(crate) use nodeye_monitoring::image_checks::RESULT_TTL_SECONDS;
use nodeye_monitoring::image_checks::{
    self, CHECK_INTERVAL, Candidate, Checks, ImageStatus, MAX_CHECKS,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use chrono::Utc;
use chrono_tz::Tz;
use sqlx::{SqlitePool, types::Json};
use tokio::{
    task::{Id, JoinError, JoinSet},
    time::{self, Instant, MissedTickBehavior},
};
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    App, docker, docker_alerts, enrollment, logging, monitor, operations,
    settings::{self, AutoUpdates},
};

pub async fn run(app: App) {
    let checks = Arc::new(Checks::default());
    let mut scans = JoinSet::new();
    let mut updates = JoinSet::new();
    let mut updating = HashMap::new();
    let mut scan_ticks =
        time::interval_at(Instant::now() + Duration::from_secs(10), CHECK_INTERVAL);
    let mut schedule_ticks = time::interval(Duration::from_secs(5));
    scan_ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    schedule_ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut schedule_failed = false;
    loop {
        let idle = scans.is_empty();
        tokio::select! {
            _ = async {
                tokio::select! {
                    _ = scan_ticks.tick() => {}
                    _ = app.registry_changed.notified(), if idle => {}
                }
            } => {
                if scans.is_empty() {
                    let app = app.clone();
                    let checks = checks.clone();
                    scans.spawn(async move {
                        if let Err(error) = scan(&app, &checks).await {
                            log::error!("Image update scan failed: {}", logging::cause(&error));
                        }
                    });
                }
            }
            _ = schedule_ticks.tick() => {
                let result = schedule(&app, &checks, &mut updates, &mut updating).await;
                match &result {
                    Err(error) if !schedule_failed => log::error!("Automatic Docker update scheduler failed: {}", logging::cause(error)),
                    Ok(()) if schedule_failed => log::info!("Automatic Docker update scheduler resumed"),
                    _ => {}
                }
                schedule_failed = result.is_err();
            }
            result = scans.join_next(), if !scans.is_empty() => {
                if let Some(Err(error)) = result {
                    log::error!("Docker image scan task failed: {error}");
                }
            },
            Some(result) = updates.join_next(), if !updates.is_empty() => {
                match result {
                    Ok(agent) => { updating.remove(&agent); }
                    Err(error) => {
                        updating.retain(|agent, task| {
                            if *task != error.id() {
                                return true;
                            }
                            log::error!("Scheduled Docker update task for agent {agent} failed: {error}");
                            false
                        });
                    }
                }
            }
        }
    }
}

async fn scan(app: &App, checks: &Arc<Checks>) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM image_update WHERE checked_at<unixepoch()-?1")
        .bind(RESULT_TTL_SECONDS)
        .execute(&app.db)
        .await?;
    let inventories = app.gateway.inventories();
    let mut tasks = JoinSet::new();
    let mut updates = Vec::new();
    for candidate in scan_candidates(&app.db, &inventories).await? {
        if !app.gateway.can_check_images(candidate.agent)
            || !checkable_reference(&candidate.reference)
        {
            continue;
        }
        if tasks.len() == MAX_CHECKS {
            updates.extend(scan_notice(tasks.join_next().await));
        }
        let app = app.clone();
        let checks = checks.clone();
        tasks.spawn(async move {
            match check(&app, &checks, &candidate).await {
                Ok(status) => status
                    .filter(|status| status.available && status.registry_digest.is_some())
                    .map(|status| (candidate, status)),
                Err(error) => {
                    let server = enrollment::label(&app.db, candidate.agent).await;
                    let container = docker::container_label(&app.gateway, candidate.agent, &candidate.docker_id);
                    log::error!(
                        "Could not store image check for container {container} on server {server}: {}",
                        logging::cause(&error)
                    );
                    None
                }
            }
        });
    }
    while let Some(result) = tasks.join_next().await {
        updates.extend(scan_notice(Some(result)));
    }
    let notices: Vec<_> = updates
        .into_iter()
        .filter_map(|(candidate, status)| UpdateNotice::from_scan(&app.gateway, candidate, status))
        .collect();
    docker_alerts::record_updates(&app.db, &notices).await
}

fn scan_notice(
    result: Option<Result<Option<(Candidate, ImageStatus)>, JoinError>>,
) -> Option<(Candidate, ImageStatus)> {
    match result? {
        Ok(update) => update,
        Err(error) => {
            log::error!("Docker image scan task failed: {error}");
            None
        }
    }
}

async fn scan_candidates(
    db: &SqlitePool,
    inventories: &[(Uuid, Arc<LiveInventory>)],
) -> Result<Vec<Candidate>, sqlx::Error> {
    if inventories.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<_> = inventories.iter().map(|(id, _)| *id).collect();
    let online: HashSet<_> = monitor::online_agents(db, &ids)
        .await?
        .into_iter()
        .collect();
    let candidates = image_checks::scan_candidates(inventories, &online);
    Ok(candidates)
}

async fn check(
    app: &App,
    checks: &Checks,
    candidate: &Candidate,
) -> Result<Option<ImageStatus>, sqlx::Error> {
    let agent = candidate.agent;
    if !app.gateway.can_check_images(agent) || !checkable_reference(&candidate.reference) {
        return Ok(None);
    }
    let credential =
        match crate::registry_credentials::for_image(app, &app.db, &candidate.reference).await {
            Ok(credential) => credential,
            Err(_) => {
                log::warn!(
                    "Could not load saved Docker credentials for an image check on agent {agent}"
                );
                return Ok(None);
            }
        };
    let Some(checked) = checks.available(&app.gateway, candidate, credential).await else {
        if log::log_enabled!(log::Level::Debug) {
            let server = enrollment::label(&app.db, agent).await;
            let container = docker::container_label(&app.gateway, agent, &candidate.docker_id);
            log::debug!("No image check result for container {container} on server {server}");
        }
        return Ok(None);
    };
    // The reply must still correspond to a current container on this enrollment.
    let Some(inventory) = app.gateway.inventory(agent) else {
        return Ok(None);
    };
    if !candidate.in_inventory(&inventory) {
        return Ok(None);
    }
    let mut tx = app.db.begin().await?;
    let checked_at: Option<i64> = sqlx::query_scalar(
        "UPDATE agent SET last_image_check_at=unixepoch()
         WHERE id=?1 AND ready AND enabled RETURNING last_image_check_at",
    )
    .bind(candidate.agent.hyphenated())
    .fetch_optional(&mut *tx)
    .await?;
    let Some(checked_at) = checked_at else {
        return Ok(None);
    };
    if checked.status.available {
        sqlx::query(
            "INSERT INTO image_update (agent_id,docker_id,reference,checked_at) VALUES (?1,?2,?3,?4)
             ON CONFLICT(agent_id,docker_id) DO UPDATE
             SET reference=excluded.reference,checked_at=excluded.checked_at",
        )
        .bind(candidate.agent.hyphenated())
        .bind(&candidate.docker_id)
        .bind(&candidate.reference)
        .bind(checked_at)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query("DELETE FROM image_update WHERE agent_id=?1 AND docker_id=?2 AND reference=?3")
            .bind(candidate.agent.hyphenated())
            .bind(&candidate.docker_id)
            .bind(&candidate.reference)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(Some(checked.status))
}

async fn schedule(
    app: &App,
    checks: &Arc<Checks>,
    jobs: &mut JoinSet<Hyphenated>,
    updating: &mut HashMap<Hyphenated, Id>,
) -> Result<(), sqlx::Error> {
    let zone = settings::time_zone(&app.db)
        .await?
        .parse::<Tz>()
        .unwrap_or(Tz::UTC);
    let (date, minute) = schedule_slot(Utc::now(), zone);
    let due: Vec<(Hyphenated, String, Json<AutoUpdates>)> = sqlx::query_as(
        "SELECT id,name,auto_updates FROM agent
         WHERE ready AND enabled AND last_auto_update_date IS NOT ?1
           AND last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z','now','-4 seconds')
           AND auto_updates->>'enabled'=true AND auto_updates->>'scheduled_at'=?2
         ORDER BY id",
    )
    .bind(&date)
    .bind(&minute)
    .fetch_all(&app.db)
    .await?;
    for (agent, name, Json(config)) in due {
        if updating.contains_key(&agent)
            || !app.gateway.can_check_images(agent.into_uuid())
            || !app.gateway.recreate(agent.into_uuid())
            || app.gateway.inventory(agent.into_uuid()).is_none()
        {
            continue;
        }
        let claimed = sqlx::query(
            "UPDATE agent SET last_auto_update_date=?2
            WHERE id=?1 AND ready AND enabled AND last_auto_update_date IS NOT ?2
              AND auto_updates=json(?3)",
        )
        .bind(agent)
        .bind(&date)
        .bind(Json(&config))
        .execute(&app.db)
        .await?;
        if claimed.rows_affected() == 0 {
            continue;
        }
        let app = app.clone();
        let checks = checks.clone();
        let task = jobs.spawn(async move {
            let server = logging::resource(agent, Some(&name));
            log::info!("Running scheduled Docker image updates for server {server}");
            if let Err(error) = update_server(&app, &checks, agent, config).await {
                log::error!(
                    "Scheduled Docker image updates failed for server {server}: {}",
                    logging::cause(&error)
                );
            }
            agent
        });
        updating.insert(agent, task.id());
    }
    if minute == PRUNE_REMINDER_TIME {
        docker_alerts::record_prune_reminders(&app.db, &date, &prune_reminders(&app.gateway))
            .await?;
    }
    Ok(())
}

async fn update_server(
    app: &App,
    checks: &Checks,
    agent: Hyphenated,
    config: AutoUpdates,
) -> Result<(), sqlx::Error> {
    let Some(inventory) = app.gateway.inventory(agent.into_uuid()) else {
        return Ok(());
    };
    let mut updated = Vec::new();
    for item in scheduled_containers(&inventory.data, &config) {
        let Some(candidate) = Candidate::from_container(agent.into_uuid(), item) else {
            continue;
        };
        let name = item["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or(&candidate.docker_id);
        let unchanged: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM agent WHERE id=?1 AND enabled AND ready AND auto_updates=json(?2))",
        )
        .bind(agent).bind(Json(&config)).fetch_one(&app.db).await?;
        if !unchanged {
            break;
        }
        if check(app, checks, &candidate)
            .await?
            .is_some_and(|image| image.available)
        {
            let id = Uuid::new_v4();
            match operations::auto_update(
                app,
                id,
                agent.into_uuid(),
                candidate.docker_id.clone(),
                &config,
            )
            .await
            {
                Ok(_) => {
                    if wait_for_operation(app, id).await? {
                        updated.push(name.to_owned());
                    }
                }
                Err(error) => log::log!(
                    error.log_level(),
                    "Scheduled Docker operation {id} on agent {agent} could not start ({}): {}",
                    error.1,
                    error.diagnostic()
                ),
            }
        }
    }
    docker_alerts::record_auto_updates(&app.db, agent, &updated).await
}

async fn wait_for_operation(app: &App, id: Uuid) -> Result<bool, sqlx::Error> {
    let deadline = Instant::now() + Duration::from_secs(305);
    loop {
        let operation: Option<(String, bool)> =
            sqlx::query_as("SELECT state, COALESCE(replacement_id <> docker_id, false) FROM container_operation WHERE id=?1")
                .bind(id.hyphenated())
                .fetch_optional(&app.db)
                .await?;
        match operation
            .as_ref()
            .map(|(state, replaced)| (state.as_str(), *replaced))
        {
            Some(("succeeded", replaced)) => return Ok(replaced),
            Some(("pending" | "unknown", _)) => {}
            _ => return Ok(false),
        }
        if Instant::now() >= deadline {
            let updated = sqlx::query(
                "UPDATE container_operation SET state='unknown',
                message='The agent did not report a result' WHERE id=?1 AND state='pending'",
            )
            .bind(id.hyphenated())
            .execute(&app.db)
            .await?;
            if updated.rows_affected() > 0 {
                log::warn!(
                    "Scheduled Docker operation {id} did not report a result before the deadline"
                );
            }
            return Ok(false);
        }
        time::sleep(Duration::from_secs(2)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn scan_live_enrolled_agents() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let first = Uuid::nil().hyphenated();
        let second = Uuid::from_u128(1).hyphenated();
        let draft = Uuid::from_u128(2).hyphenated();
        sqlx::query(
            "WITH current(time) AS (SELECT strftime('%Y-%m-%dT%H:%M:%f000Z','now'))
             INSERT INTO agent (id,name,token_hash,ready,last_seen_at) VALUES
             (?1,'First',x'01',true,(SELECT time FROM current)),
             (?2,'Second',x'02',true,(SELECT time FROM current)),
             (?3,'Draft',x'03',false,(SELECT time FROM current))",
        )
        .bind(first)
        .bind(second)
        .bind(draft)
        .execute(&db)
        .await
        .unwrap();

        let first_containers: Vec<_> = (0..129)
            .map(|index| json!({"id":format!("container-{index:03}"),"image":"redis:8"}))
            .collect();
        let inventory = |items| {
            Arc::new(LiveInventory {
                data: json!({"containers":items}),
                resource_revision: Uuid::nil(),
            })
        };
        let inventories = [
            (
                second.into_uuid(),
                inventory(json!([{"id":"container-000","image":"postgres:18"}])),
            ),
            (
                draft.into_uuid(),
                inventory(json!([{"id":"container-000","image":"redis:8"}])),
            ),
            (first.into_uuid(), inventory(json!(first_containers))),
        ];
        let candidates = scan_candidates(&db, &inventories).await.unwrap();
        assert_eq!(candidates.len(), 130);
        assert!(
            candidates[..129]
                .iter()
                .all(|item| item.agent == first.into_uuid())
        );
        assert_eq!(candidates[0].docker_id, "container-000");
        assert_eq!(candidates[128].docker_id, "container-128");
        assert_eq!(candidates[129].agent, second.into_uuid());
        assert_eq!(candidates[129].reference, "postgres:18");
    }
}
