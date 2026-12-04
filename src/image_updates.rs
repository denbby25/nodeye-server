use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use chrono::Utc;
use chrono_tz::Tz;
use serde_json::Value;
use sqlx::{SqlitePool, types::Json};
use tokio::{
    sync::{Mutex, Semaphore},
    task::JoinSet,
    time::{self, Instant, MissedTickBehavior},
};
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    App,
    gateway::LiveInventory,
    monitor, operations,
    settings::{self, AutoUpdates},
};

const CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);
pub(crate) const RESULT_TTL_SECONDS: i64 = CHECK_INTERVAL.as_secs() as i64 + 10 * 60;
const REQUEST_SPACING: Duration = Duration::from_millis(500);
const MAX_CHECKS: usize = 8;

struct Checks {
    references: Mutex<HashMap<String, Arc<Mutex<Instant>>>>,
    slots: Semaphore,
}

struct Candidate {
    agent: Hyphenated,
    docker_id: String,
    reference: String,
}

impl Candidate {
    fn from_container(agent: Uuid, item: &Value) -> Option<Self> {
        let reference = item["image"].as_str()?;
        if reference.is_empty() || (reference.len() > 512 && reference.chars().count() > 512) {
            return None;
        }
        Some(Self {
            agent: agent.hyphenated(),
            docker_id: item["id"].as_str()?.to_owned(),
            reference: reference.to_owned(),
        })
    }
}

pub async fn run(app: App) {
    let checks = Arc::new(Checks {
        references: Mutex::default(),
        slots: Semaphore::new(MAX_CHECKS),
    });
    let mut scans = JoinSet::new();
    let mut updates = JoinSet::new();
    let mut updating = HashSet::new();
    let mut scan_ticks =
        time::interval_at(Instant::now() + Duration::from_secs(10), CHECK_INTERVAL);
    let mut schedule_ticks = time::interval(Duration::from_secs(5));
    scan_ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    schedule_ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut schedule_failed = false;
    loop {
        tokio::select! {
            _ = scan_ticks.tick() => {
                if scans.is_empty() {
                    let app = app.clone();
                    let checks = checks.clone();
                    scans.spawn(async move {
                        if let Err(error) = scan(&app, &checks).await {
                            log::error!("Image update scan failed: {error}");
                        }
                    });
                }
            }
            _ = schedule_ticks.tick() => {
                let result = schedule(&app, &checks, &mut updates, &mut updating).await;
                match &result {
                    Err(error) if !schedule_failed => log::error!("Automatic Docker update scheduler failed: {error}"),
                    Ok(()) if schedule_failed => log::info!("Automatic Docker update scheduler resumed"),
                    _ => {}
                }
                schedule_failed = result.is_err();
            }
            _ = scans.join_next(), if !scans.is_empty() => {},
            Some(Ok(agent)) = updates.join_next(), if !updates.is_empty() => {
                updating.remove(&agent);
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
    for candidate in scan_candidates(&app.db, &inventories).await? {
        if !app.gateway.can_check_images(candidate.agent.into_uuid())
            || candidate.reference.contains('@')
            || candidate.reference.starts_with("sha256:")
        {
            continue;
        }
        if tasks.len() == MAX_CHECKS {
            let _ = tasks.join_next().await;
        }
        let app = app.clone();
        let checks = checks.clone();
        tasks.spawn(async move {
            if let Err(error) = check(&app, &checks, &candidate).await {
                log::error!(
                    "Could not store image check for agent {} and container {}: {error}",
                    candidate.agent,
                    candidate.docker_id
                );
            }
        });
    }
    while tasks.join_next().await.is_some() {}
    Ok(())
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
    let mut candidates: Vec<_> = inventories
        .iter()
        .filter(|(id, _)| online.contains(id))
        .flat_map(|(id, inventory)| {
            inventory.data["containers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| Candidate::from_container(*id, item))
        })
        .collect();
    candidates.sort_unstable_by(|left, right| {
        (left.agent.into_uuid(), &left.docker_id).cmp(&(right.agent.into_uuid(), &right.docker_id))
    });
    candidates
        .dedup_by(|left, right| left.agent == right.agent && left.docker_id == right.docker_id);
    Ok(candidates)
}

async fn check(app: &App, checks: &Checks, candidate: &Candidate) -> Result<bool, sqlx::Error> {
    let agent = candidate.agent.into_uuid();
    if !app.gateway.can_check_images(agent)
        || candidate.reference.contains('@')
        || candidate.reference.starts_with("sha256:")
    {
        return Ok(false);
    }
    let reference = {
        let mut references = checks.references.lock().await;
        let now = Instant::now();
        references.retain(|_, next| {
            Arc::strong_count(next) > 1 || next.try_lock().is_ok_and(|next| *next > now)
        });
        references
            .entry(reference_key(&candidate.reference))
            .or_insert_with(|| Arc::new(Mutex::new(now)))
            .clone()
    };
    // Keep the same tag serialized across agents. Cooldown starts after the reply so
    // local image inspection latency cannot bunch registry requests together.
    let mut next = reference.lock().await;
    time::sleep_until(*next).await;
    let _permit = checks.slots.acquire().await.expect("image check slots");
    let checked = app.gateway.check_image(agent, &candidate.docker_id).await;
    *next = Instant::now() + REQUEST_SPACING;
    let Some(available) = checked
        .filter(|result| {
            result.image_reference == candidate.reference
                || reference_key(&result.image_reference) == reference_key(&candidate.reference)
        })
        .and_then(|result| result.update_available)
    else {
        log::debug!(
            "No image check result for agent {agent} and container {}",
            candidate.docker_id
        );
        return Ok(false);
    };
    // The reply must still correspond to a current container on this enrollment.
    let Some(inventory) = app.gateway.inventory(agent) else {
        return Ok(false);
    };
    let current = inventory.data["containers"]
        .as_array()
        .is_some_and(|items| {
            items.iter().any(|item| {
                item["id"] == candidate.docker_id && item["image"] == candidate.reference
            })
        });
    if !current {
        return Ok(false);
    }
    let mut tx = app.db.begin().await?;
    let checked_at: Option<i64> = sqlx::query_scalar(
        "UPDATE agent SET last_image_check_at=unixepoch()
         WHERE id=?1 AND ready AND enabled RETURNING last_image_check_at",
    )
    .bind(candidate.agent)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(checked_at) = checked_at else {
        return Ok(false);
    };
    if available {
        sqlx::query(
            "INSERT INTO image_update (agent_id,docker_id,reference,checked_at) VALUES (?1,?2,?3,?4)
             ON CONFLICT(agent_id,docker_id) DO UPDATE
             SET reference=excluded.reference,checked_at=excluded.checked_at",
        )
        .bind(candidate.agent)
        .bind(&candidate.docker_id)
        .bind(&candidate.reference)
        .bind(checked_at)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query("DELETE FROM image_update WHERE agent_id=?1 AND docker_id=?2 AND reference=?3")
            .bind(candidate.agent)
            .bind(&candidate.docker_id)
            .bind(&candidate.reference)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(available)
}

pub(crate) fn reference_key(reference: &str) -> String {
    let (registry, path) = match reference.split_once('/') {
        Some(("index.docker.io", path)) => ("docker.io", path),
        Some((registry, path)) if registry.contains(['.', ':']) || registry == "localhost" => {
            (registry, path)
        }
        _ => ("docker.io", reference),
    };
    let mut key = if registry == "docker.io" && !path.contains('/') {
        format!("{registry}/library/{path}")
    } else {
        format!("{registry}/{path}")
    };
    if !path
        .rsplit('/')
        .next()
        .is_some_and(|name| name.contains(':'))
    {
        key.push_str(":latest");
    }
    key
}

async fn schedule(
    app: &App,
    checks: &Arc<Checks>,
    jobs: &mut JoinSet<Hyphenated>,
    updating: &mut HashSet<Hyphenated>,
) -> Result<(), sqlx::Error> {
    let zone = settings::time_zone(&app.db)
        .await?
        .parse::<Tz>()
        .unwrap_or(Tz::UTC);
    let local = Utc::now().with_timezone(&zone);
    let date = local.format("%F").to_string();
    let minute = local.format("%H:%M").to_string();
    let due: Vec<(Hyphenated, Json<AutoUpdates>)> = sqlx::query_as(
        "SELECT id,auto_updates FROM agent
         WHERE ready AND enabled AND last_auto_update_date IS NOT ?1
           AND last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z','now','-4 seconds')
           AND auto_updates->>'enabled'=true AND auto_updates->>'scheduled_at'=?2
         ORDER BY id",
    )
    .bind(&date)
    .bind(&minute)
    .fetch_all(&app.db)
    .await?;
    for (agent, Json(config)) in due {
        if updating.contains(&agent)
            || !app.gateway.can_check_images(agent.into_uuid())
            || !app.gateway.recreate(agent.into_uuid())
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
        updating.insert(agent);
        jobs.spawn(async move {
            log::info!("Running scheduled Docker image updates for agent {agent}");
            if let Err(error) = update_server(&app, &checks, agent, config).await {
                log::error!("Scheduled Docker image updates failed for agent {agent}: {error}");
            }
            agent
        });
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
    let mut items: Vec<_> = inventory.data["containers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| {
            matches!(
                item["state"].as_str(),
                Some("running" | "created" | "exited")
            ) && config.containers.as_ref().is_none_or(|names| {
                item["name"]
                    .as_str()
                    .is_some_and(|name| names.iter().any(|value| value == name))
            })
        })
        .collect();
    items.sort_unstable_by(|a, b| {
        (a["name"].as_str(), a["id"].as_str()).cmp(&(b["name"].as_str(), b["id"].as_str()))
    });
    for candidate in items
        .into_iter()
        .filter_map(|item| Candidate::from_container(agent.into_uuid(), item))
    {
        let unchanged: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM agent WHERE id=?1 AND enabled AND ready AND auto_updates=json(?2))",
        )
        .bind(agent).bind(Json(&config)).fetch_one(&app.db).await?;
        if !unchanged {
            break;
        }
        if check(app, checks, &candidate).await? {
            let id = Uuid::new_v4();
            match operations::auto_update(app, id, agent.into_uuid(), candidate.docker_id, &config)
                .await
            {
                Ok(_) => wait_for_operation(app, id).await?,
                Err(error) => log::debug!(
                    "Scheduled Docker operation {id} on agent {agent} could not start ({})",
                    error.1
                ),
            }
        }
    }
    Ok(())
}

async fn wait_for_operation(app: &App, id: Uuid) -> Result<(), sqlx::Error> {
    let deadline = Instant::now() + Duration::from_secs(305);
    loop {
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM container_operation WHERE id=?1 AND state='pending')",
        )
        .bind(id.hyphenated())
        .fetch_one(&app.db)
        .await?;
        if !pending {
            break;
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
            break;
        }
        time::sleep(Duration::from_secs(2)).await;
    }
    Ok(())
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
        assert!(candidates[..129].iter().all(|item| item.agent == first));
        assert_eq!(candidates[0].docker_id, "container-000");
        assert_eq!(candidates[128].docker_id, "container-128");
        assert_eq!(candidates[129].agent, second);
        assert_eq!(candidates[129].reference, "postgres:18");
    }

    #[test]
    fn same_tag_aliases_share_the_rate_limit() {
        let name = reference_key("redis");
        assert_eq!(name, reference_key("index.docker.io/redis:latest"));
        assert_eq!(name, reference_key("docker.io/library/redis"));
        assert_ne!(name, reference_key("redis:stable"));
        assert_eq!(
            reference_key("localhost:5000/redis"),
            "localhost:5000/redis:latest"
        );
    }
}
