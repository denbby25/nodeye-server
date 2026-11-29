use axum::http::StatusCode;
use prost::Message;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::{
    App,
    audit::{self, Actor, Module},
    auth::Problem,
    protocol::{DockerPrune, DockerPruneResult},
};

const RECOVERY_BATCH_SIZE: i64 = 8;
const JOURNAL_RETENTION_SECONDS: i64 = 7 * 24 * 60 * 60;

pub(crate) const OUTCOME_UNKNOWN: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "prune_outcome_unknown",
    "The agent did not confirm the prune result. Check Docker inventory before trying again.",
);

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PruneOptions {
    containers: bool,
    images: bool,
    all_unused_images: bool,
    networks: bool,
    volumes: bool,
    build_cache: bool,
}

pub(crate) async fn run(
    app: &App,
    actor: Actor<'_>,
    agent: Uuid,
    id: Uuid,
    options: PruneOptions,
) -> Result<Value, Problem> {
    if !((options.containers
        || options.images
        || options.networks
        || options.volumes
        || options.build_cache)
        && (options.images || !options.all_unused_images))
    {
        return Err(Problem::INVALID);
    }
    let request = DockerPrune {
        request_id: id.to_string(),
        containers: options.containers,
        images: options.images,
        all_unused_images: options.all_unused_images,
        networks: options.networks,
        volumes: options.volumes,
        build_cache: options.build_cache,
    };
    let bytes = request.encode_to_vec();
    let registered = sqlx::query(
        "INSERT INTO docker_prune (id,agent_id,actor,actor_ip,request)
         SELECT ?1,id,?3,?4,?5 FROM agent WHERE id=?2 AND ready AND enabled
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(id.hyphenated())
    .bind(agent.hyphenated())
    .bind(actor.name)
    .bind(actor.ip_address.map(|ip| ip.to_string()))
    .bind(&bytes)
    .execute(&app.db)
    .await?;
    if registered.rows_affected() == 0 {
        return previous(&app.db, agent, id, &bytes).await;
    }
    let receiver = match app.gateway.start_prune(agent, id, request) {
        Ok(receiver) => receiver,
        Err(problem) => {
            // No frame was queued, so a later request can safely try this ID.
            sqlx::query("DELETE FROM docker_prune WHERE id=? AND result IS NULL")
                .bind(id.hyphenated())
                .execute(&app.db)
                .await?;
            return Err(problem);
        }
    };
    log::info!("Dispatched Docker prune {id} to agent {agent}");
    let result = app.gateway.wait_for_prune(agent, id, receiver).await?;
    Ok(response(result))
}

async fn previous(
    db: &SqlitePool,
    agent: Uuid,
    id: Uuid,
    request: &[u8],
) -> Result<Value, Problem> {
    let prior: Option<(String, Vec<u8>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT agent_id,request,result FROM docker_prune WHERE id=?")
            .bind(id.hyphenated())
            .fetch_optional(db)
            .await?;
    if let Some((prior_agent, prior_request, result)) = prior {
        if prior_agent != agent.to_string() || prior_request != request {
            return Err(Problem(
                StatusCode::CONFLICT,
                "request_conflict",
                "This request ID was used for another operation.",
            ));
        }
        let result = result.ok_or(OUTCOME_UNKNOWN)?;
        let result = DockerPruneResult::decode(result.as_slice())
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
        return Ok(response(result));
    }
    let ready: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent WHERE id=? AND ready)")
        .bind(agent.hyphenated())
        .fetch_one(db)
        .await?;
    Err(if ready {
        Problem::OFFLINE
    } else {
        Problem::MISSING
    })
}

fn response(result: DockerPruneResult) -> Value {
    json!({
        "rejection": (!result.rejection.is_empty()).then_some(result.rejection),
        "steps": result.steps.into_iter().take(5).map(|step| json!({
            "resource":step.resource,"completed":step.completed,"removed":step.removed,
            "reclaimed_bytes":step.reclaimed_bytes,"storage_reduction_bytes":step.storage_reduction_bytes
        })).collect::<Vec<_>>()
    })
}

pub(crate) async fn record_result(
    db: &SqlitePool,
    agent: Uuid,
    result: &DockerPruneResult,
) -> Result<(), sqlx::Error> {
    let Ok(id) = Uuid::parse_str(&result.request_id) else {
        return Ok(());
    };
    let mut tx = db.begin().await?;
    let operation: Option<(String, Option<String>)> = sqlx::query_as(
        "UPDATE docker_prune SET result=?3 WHERE id=?1 AND agent_id=?2 AND result IS NULL
         RETURNING actor,actor_ip",
    )
    .bind(id.hyphenated())
    .bind(agent.hyphenated())
    .bind(result.encode_to_vec())
    .fetch_optional(&mut *tx)
    .await?;
    let recorded = operation.is_some();
    if let Some((name, ip)) = operation
        && result
            .steps
            .iter()
            .any(|step| step.completed && step.removed)
    {
        let actor = Actor {
            name: &name,
            ip_address: ip.and_then(|ip| ip.parse().ok()),
        };
        audit::record(
            &mut tx,
            actor,
            Module::Docker,
            "Pruned Docker",
            &agent.to_string(),
        )
        .await?;
    }
    tx.commit().await?;
    if recorded {
        let completed = result.steps.iter().filter(|step| step.completed).count();
        let total = result.steps.len();
        if result.rejection.is_empty() && completed == total && completed > 0 {
            log::info!(
                "Stored Docker prune {id} result for agent {agent} ({completed} steps completed)"
            );
        } else {
            log::warn!(
                "Stored incomplete Docker prune {id} result for agent {agent} ({completed}/{total} steps completed)"
            );
        }
    }
    Ok(())
}

pub(crate) async fn recoverable(
    db: &SqlitePool,
    agent: Uuid,
    after: &str,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT id FROM docker_prune
         WHERE agent_id=?1 AND result IS NULL AND id>?2 AND created_at BETWEEN unixepoch()-?3 AND unixepoch()-5
         ORDER BY id LIMIT ?4",
    )
    .bind(agent.hyphenated())
    .bind(after)
    .bind(JOURNAL_RETENTION_SECONDS)
    .bind(RECOVERY_BATCH_SIZE)
    .fetch_all(db)
    .await
}

pub(crate) async fn expire(db: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM docker_prune WHERE created_at < unixepoch() - ?")
        .bind(JOURNAL_RETENTION_SECONDS)
        .execute(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::DockerPruneStep;

    #[tokio::test]
    async fn recovered_result_is_scoped_to_its_agent_and_audited_once() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let agent = Uuid::new_v4();
        let id = Uuid::new_v4();
        let request = DockerPrune {
            request_id: id.to_string(),
            images: true,
            ..Default::default()
        }
        .encode_to_vec();
        sqlx::query("INSERT INTO agent (id,name,token_hash,ready) VALUES (?,'Host',X'01',true)")
            .bind(agent.hyphenated())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO docker_prune (id,agent_id,actor,actor_ip,request,created_at)
             VALUES (?1,?2,'Operator','127.0.0.1',?3,unixepoch()-10)",
        )
        .bind(id.hyphenated())
        .bind(agent.hyphenated())
        .bind(&request)
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(recoverable(&db, agent, "").await.unwrap(), [id.to_string()]);
        let result = DockerPruneResult {
            request_id: id.to_string(),
            steps: vec![DockerPruneStep {
                resource: "images".into(),
                completed: true,
                removed: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        record_result(&db, Uuid::new_v4(), &result).await.unwrap();
        assert_eq!(
            previous(&db, agent, id, &request).await.unwrap_err().1,
            "prune_outcome_unknown"
        );
        record_result(&db, agent, &result).await.unwrap();
        record_result(&db, agent, &result).await.unwrap();
        assert!(recoverable(&db, agent, "").await.unwrap().is_empty());
        assert_eq!(
            previous(&db, agent, id, &request).await.unwrap(),
            response(result)
        );
        let audit: Vec<(String, String, String)> =
            sqlx::query_as("SELECT actor,ip_address,action FROM audit_event")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(
            audit,
            [(
                "Operator".into(),
                "127.0.0.1".into(),
                "Pruned Docker".into()
            )]
        );
    }
}
