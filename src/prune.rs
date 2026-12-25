use axum::http::StatusCode;
use nodeye_monitoring::gateway::OUTCOME_UNKNOWN;
use prost::Message;
use serde_json::Value;
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::{
    App,
    audit::{self, Actor, Module},
    auth::Problem,
    enrollment, logging,
    protocol::DockerPruneResult,
};

const RECOVERY_BATCH_SIZE: i64 = 8;
const JOURNAL_RETENTION_SECONDS: i64 = 7 * 24 * 60 * 60;

use nodeye_monitoring::docker::{prune_removed_resources, prune_response};

pub(crate) async fn run(
    app: &App,
    actor: Actor<'_>,
    agent: Uuid,
    id: Uuid,
    request: Option<nodeye_monitoring::protocol::DockerPrune>,
) -> Result<Value, Problem> {
    let request = request.ok_or(Problem::INVALID)?;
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
    let server = enrollment::label(&app.db, agent).await;
    let receiver = match app.gateway.start_prune(agent, id, request) {
        Ok(receiver) => receiver,
        Err(problem) => {
            log::warn!(
                "Could not dispatch prune {id} by {:?} on server {server}: {}",
                actor.name,
                problem.2
            );
            // No frame was queued, so a later request can safely try this ID.
            sqlx::query("DELETE FROM docker_prune WHERE id=? AND result IS NULL")
                .bind(id.hyphenated())
                .execute(&app.db)
                .await?;
            return Err(problem.into());
        }
    };
    log::info!(
        "Operator {:?} dispatched prune {id} on server {server}",
        actor.name
    );
    let result = app
        .gateway
        .wait_for_prune(agent, id, receiver)
        .await
        .map_err(|problem| {
            let message = problem.2;
            Problem::from(problem)
                .with_cause(format!("Wait for prune {id} on server {server}"), message)
        })?;
    Ok(prune_response(result))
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
            return Err(Problem::new(
                StatusCode::CONFLICT,
                "request_conflict",
                "This request ID was used for another operation.",
            ));
        }
        let result = result.ok_or(OUTCOME_UNKNOWN)?;
        let result = DockerPruneResult::decode(result.as_slice())
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
        return Ok(prune_response(result));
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

pub(crate) async fn record_result(
    db: &SqlitePool,
    agent: Uuid,
    result: &DockerPruneResult,
) -> Result<(), sqlx::Error> {
    let Ok(id) = Uuid::parse_str(&result.request_id) else {
        log::warn!("Agent {agent} sent a Docker prune result with an invalid request ID");
        return Ok(());
    };
    let mut tx = db.begin().await?;
    let operation: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "UPDATE docker_prune SET result=?3 WHERE id=?1 AND agent_id=?2 AND result IS NULL
         RETURNING actor,actor_ip,(SELECT name FROM agent WHERE id=?2)",
    )
    .bind(id.hyphenated())
    .bind(agent.hyphenated())
    .bind(result.encode_to_vec())
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((name, ip, server_name)) = &operation
        && prune_removed_resources(result)
    {
        let actor = Actor {
            name,
            ip_address: ip.as_deref().and_then(|ip| ip.parse().ok()),
        };
        audit::record_with_details(
            &mut tx,
            actor,
            if result.history_rows_removed.is_some() {
                Module::Servers
            } else {
                Module::Docker
            },
            if result.history_rows_removed.is_some() {
                "Pruned agent history"
            } else {
                "Pruned Docker"
            },
            &agent.to_string(),
            server_name.as_deref(),
        )
        .await?;
    }
    tx.commit().await?;
    if let Some((actor, _, server_name)) = operation {
        let server = logging::resource(agent, server_name.as_deref());
        if let Some(rows) = result.history_rows_removed {
            if result.rejection.is_empty() {
                log::info!("Agent history prune {id} on {agent} removed {rows} rows");
            } else {
                log::warn!("Agent history prune {id} on {agent} stopped after {rows} rows");
            }
            return Ok(());
        }
        let completed = result.steps.iter().filter(|step| step.completed).count();
        let total = result.steps.len();
        if result.rejection.is_empty() && completed == total && completed > 0 {
            log::info!(
                "Docker prune {id} by {actor:?} on server {server} completed ({completed} steps)"
            );
        } else if !result.rejection.is_empty() {
            let reason = crate::logging::docker_diagnostic(&result.rejection);
            log::warn!("Server {server} rejected Docker prune {id} by {actor:?}: {reason}");
        } else if let Some(step) = result.steps.iter().find(|step| !step.completed) {
            let resource = match step.resource.as_str() {
                "containers" | "networks" | "images" | "build_cache" | "volumes" => &step.resource,
                _ => "unknown resource",
            };
            log::warn!(
                "Server {server} did not complete the {resource} step of Docker prune {id} by {actor:?} ({completed}/{total} steps completed)"
            );
        } else {
            log::warn!(
                "Server {server} returned an empty result for Docker prune {id} by {actor:?}"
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
    use crate::protocol::{DockerPrune, DockerPruneStep};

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
            prune_response(result)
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

    #[tokio::test]
    async fn history_prune_audits_only_committed_removals_once() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let agent = Uuid::new_v4();
        sqlx::query("INSERT INTO agent (id,name,token_hash,ready) VALUES (?,'Host',X'02',true)")
            .bind(agent.hyphenated())
            .execute(&db)
            .await
            .unwrap();
        for (rows, rejection) in [(0, ""), (0, "failed"), (23, "interrupted"), (50, "")] {
            let id = Uuid::new_v4();
            let request = crate::protocol::DockerPrune {
                request_id: id.to_string(),
                history_keep_days: rejection.is_empty().then_some(7),
                clear_agent_data: !rejection.is_empty(),
                ..Default::default()
            }
            .encode_to_vec();
            sqlx::query(
                "INSERT INTO docker_prune (id,agent_id,actor,request)
                VALUES (?,?,'Operator',?)",
            )
            .bind(id.hyphenated())
            .bind(agent.hyphenated())
            .bind(request)
            .execute(&db)
            .await
            .unwrap();
            let result = DockerPruneResult {
                request_id: id.to_string(),
                history_rows_removed: Some(rows),
                rejection: rejection.into(),
                ..Default::default()
            };
            record_result(&db, agent, &result).await.unwrap();
            record_result(&db, agent, &result).await.unwrap();
        }
        let entries: Vec<(String, String)> =
            sqlx::query_as("SELECT module,action FROM audit_event")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(
            entries,
            vec![("SERVERS".into(), "Pruned agent history".into()); 2]
        );
    }
}
