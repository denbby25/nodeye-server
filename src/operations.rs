use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{SqliteExecutor, SqlitePool};
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    App,
    audit::{self, Actor, Module},
    auth::Problem,
    gateway::{Gateway, operation_stream},
    protocol::{self as wire, ContainerAction, ExecuteContainerOperation, server_frame::Payload},
    settings,
};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    Start,
    Stop,
    Restart,
    Recreate,
    Remove,
    #[serde(skip)]
    PullImage(String),
}

impl Action {
    fn names(&self) -> (&'static str, ContainerAction) {
        match self {
            Self::Start => ("start", ContainerAction::Start),
            Self::Stop => ("stop", ContainerAction::Stop),
            Self::Restart => ("restart", ContainerAction::Restart),
            Self::Recreate => ("recreate", ContainerAction::PullAndRecreateRunning),
            Self::PullImage(_) => ("pull_image", ContainerAction::PullImage),
            Self::Remove => ("remove", ContainerAction::Remove),
        }
    }
}

pub(crate) fn exact_docker_id(container: &str) -> bool {
    container.len() == 64 && container.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) async fn target<'db>(
    app: &App,
    db: impl SqliteExecutor<'db>,
    agent: Uuid,
    container: &str,
) -> Result<(), Problem> {
    if !exact_docker_id(container) {
        return Err(Problem::INVALID);
    }
    let current: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent
        WHERE id=?1 AND ready AND enabled AND last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-4 seconds'))")
        .bind(agent.hyphenated()).fetch_one(db).await?;
    if !current
        || !app.gateway.inventory(agent).is_some_and(|inventory| {
            inventory.data["containers"]
                .as_array()
                .is_some_and(|containers| containers.iter().any(|item| item["id"] == container))
        })
    {
        return Err(Problem::OFFLINE);
    }
    Ok(())
}

pub(crate) enum OperationActor<'a> {
    Operator(Actor<'a>),
    Scheduled(&'a settings::AutoUpdates),
}

pub(crate) async fn operation(
    app: &App,
    actor: OperationActor<'_>,
    id: Uuid,
    agent: Uuid,
    container: String,
    action: Action,
) -> Result<Value, Problem> {
    let (name, wire_action) = action.names();
    let reference = if let Action::PullImage(reference) = action {
        Some(reference)
    } else {
        None
    };
    let action = wire_action;
    let automatic = matches!(actor, OperationActor::Scheduled(_));
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    if let Some((prior_agent, prior_container, prior_action)) =
        sqlx::query_as::<_, (Hyphenated, String, String)>(
            "SELECT agent_id,docker_id,action FROM container_operation WHERE id=?1",
        )
        .bind(id.hyphenated())
        .fetch_optional(&mut *tx)
        .await?
    {
        if prior_agent.into_uuid() == agent && prior_container == container && prior_action == name
        {
            return Ok(json!({"id":id}));
        }
        return Err(Problem(
            axum::http::StatusCode::CONFLICT,
            "request_conflict",
            "This request ID was used for another operation.",
        ));
    }
    let (actor, actor_ip) = match actor {
        OperationActor::Operator(actor) => (actor.name, actor.ip_address.map(|ip| ip.to_string())),
        OperationActor::Scheduled(policy) => {
            let allowed: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM agent WHERE id=?1 AND auto_updates=json(?2))",
            )
            .bind(agent.hyphenated())
            .bind(sqlx::types::Json(policy))
            .fetch_one(&mut *tx)
            .await?;
            if !allowed {
                return Err(Problem::FORBIDDEN);
            }
            ("Automatic updates", None)
        }
    };
    target(app, &mut *tx, agent, &container).await?;
    if !app.gateway.controls(agent) {
        return Err(Problem::FORBIDDEN);
    }
    if action == ContainerAction::Remove && !app.gateway.remove_containers(agent) {
        return Err(Problem(
            axum::http::StatusCode::CONFLICT,
            "agent_upgrade_required",
            "Update the agent to remove containers.",
        ));
    }
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM container_operation WHERE agent_id=?1 AND docker_id=?2 AND state='pending')")
        .bind(agent.hyphenated()).bind(&container).fetch_one(&mut *tx).await? {
        return Err(Problem(axum::http::StatusCode::CONFLICT, "operation_pending", "Wait for the current action to complete."));
    }
    let lifetime = if action == ContainerAction::PullAndRecreateRunning {
        if !app.gateway.recreate(agent) {
            return Err(Problem(
                axum::http::StatusCode::CONFLICT,
                "agent_upgrade_required",
                "Update the agent to recreate containers.",
            ));
        }
        "+300 seconds"
    } else if action == ContainerAction::PullImage {
        "+300 seconds"
    } else {
        "+45 seconds"
    };
    let deadline: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO container_operation (id,agent_id,docker_id,actor,action,state,deadline_at,automatic,actor_ip)
         VALUES (?1,?2,?3,?4,?5,'pending',strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', ?6),?7,?8)
         RETURNING deadline_at",
    )
    .bind(id.hyphenated())
    .bind(agent.hyphenated())
    .bind(&container)
    .bind(actor)
    .bind(name)
    .bind(lifetime)
    .bind(automatic)
    .bind(actor_ip)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let command = ExecuteContainerOperation {
        operation_id: id.to_string(),
        expected_docker_id: container,
        action: action as i32,
        image_reference: reference,
        automatic,
        deadline: Some(prost_types::Timestamp {
            seconds: deadline.timestamp(),
            nanos: deadline.timestamp_subsec_nanos() as i32,
        }),
    };
    if app.gateway.send(agent, Payload::Execute(command)).is_err() {
        sqlx::query("UPDATE container_operation SET state='rejected',message='Agent disconnected before dispatch' WHERE id=?1")
            .bind(id.hyphenated()).execute(&app.db).await?;
        log::warn!("Could not dispatch Docker operation {id} ({name}) to agent {agent}");
        return Err(Problem::OFFLINE);
    }
    log::info!(
        "Dispatched Docker operation {id} ({name}, automatic: {automatic}) to agent {agent}"
    );
    Ok(json!({"id":id}))
}

pub async fn auto_update(
    app: &App,
    id: Uuid,
    agent: Uuid,
    docker_id: String,
    config: &settings::AutoUpdates,
) -> Result<Value, Problem> {
    operation(
        app,
        OperationActor::Scheduled(config),
        id,
        agent,
        docker_id,
        Action::Recreate,
    )
    .await
}

pub(crate) async fn operation_status(app: &App, ids: Vec<Uuid>) -> Result<Value, Problem> {
    if ids.len() > 24 {
        return Err(Problem::INVALID);
    }
    let mut statuses: Vec<(Value, Hyphenated, String, String, bool, bool)> = sqlx::query_as(
        "SELECT json_object('id',o.id,'state',o.state,'progress',o.progress,'message',o.message),
            o.agent_id,o.action,
            CASE WHEN o.action IN ('stop','remove') THEN o.docker_id ELSE coalesce(o.replacement_id,o.docker_id) END,
            o.automatic,
            coalesce(a.last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z','now','-4 seconds'),false)
         FROM container_operation o JOIN agent a ON a.id=o.agent_id
         WHERE a.ready AND o.id IN (SELECT value FROM json_each(?1))",
    )
    .bind(json!(ids))
    .fetch_all(&app.db)
    .await?;
    for (status, agent, action, container, automatic, fresh) in &mut statuses {
        let confirmed = *fresh
            && status["state"] == "succeeded"
            && app
                .gateway
                .inventory(agent.into_uuid())
                .is_some_and(|inventory| {
                    let items = inventory.data["containers"]
                        .as_array()
                        .map_or(&[][..], Vec::as_slice);
                    let mut matching = items.iter().filter(|item| item["id"] == container.as_str());
                    match action.as_str() {
                        "pull_image" => true,
                        "stop" => !matching.any(|item| {
                            matches!(
                                item["state"].as_str(),
                                Some("running" | "paused" | "restarting" | "starting")
                            )
                        }),
                        "remove" => matching.next().is_none(),
                        _ => matching.any(|item| *automatic || item["state"] == "running"),
                    }
                });
        status["confirmed"] = json!(confirmed);
    }
    Ok(Value::Array(
        statuses.into_iter().map(|(status, ..)| status).collect(),
    ))
}

pub(crate) async fn record_result(
    db: &SqlitePool,
    gateway: &Gateway,
    agent: Uuid,
    value: wire::ContainerOperationEvent,
) -> Result<(), sqlx::Error> {
    use wire::container_operation_event::Event;
    let (Ok(id), Some(event), Ok(sequence)) = (
        Uuid::parse_str(&value.operation_id),
        value.event,
        i64::try_from(value.sequence),
    ) else {
        return Ok(());
    };
    if let Some(stream) = stream_event(&event) {
        gateway.record_operation(id, value.sequence, stream);
    }
    match event {
        Event::Progress(progress) => {
            sqlx::query(
                "UPDATE container_operation SET progress=?3,progress_sequence=?4
                WHERE agent_id=?1 AND id=?2 AND state='pending' AND progress_sequence<?4",
            )
            .bind(agent.hyphenated())
            .bind(id.hyphenated())
            .bind(progress.message.chars().take(160).collect::<String>())
            .bind(sequence)
            .execute(db)
            .await?;
        }
        Event::Result(result) => {
            let state = outcome_state(result.outcome);
            let replacement = result
                .replacement_docker_id
                .filter(|id| exact_docker_id(id));
            let mut tx = db.begin().await?;
            let updated: Option<(String, String, String, bool, Option<String>)> = sqlx::query_as(
                "UPDATE container_operation SET state=?3,message=?4,replacement_id=?5
                 WHERE agent_id=?1 AND id=?2 AND state IN ('pending','unknown')
                 RETURNING actor,action,docker_id,automatic,actor_ip",
            )
            .bind(agent.hyphenated())
            .bind(id.hyphenated())
            .bind(state)
            .bind(
                result
                    .error
                    .map(|error| error.message.chars().take(512).collect::<String>()),
            )
            .bind(replacement)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some((actor, action, target, false, ip)) =
                updated.as_ref().filter(|_| state == "succeeded")
            {
                let description = match action.as_str() {
                    "start" => "Started container",
                    "stop" => "Stopped container",
                    "restart" => "Restarted container",
                    "remove" => "Removed container",
                    "pull_image" => "Pulled Docker image",
                    _ => "Recreated container",
                };
                let actor = Actor {
                    name: actor,
                    ip_address: ip.as_deref().and_then(|value| value.parse().ok()),
                };
                audit::record(&mut tx, actor, Module::Docker, description, target).await?;
            }
            tx.commit().await?;
            if let Some((_, action, _, automatic, _)) = updated {
                let level = if state == "succeeded" {
                    log::Level::Info
                } else {
                    log::Level::Warn
                };
                log::log!(
                    level,
                    "Docker operation {id} ({action}, automatic: {automatic}) on agent {agent}: {state}"
                );
            }
        }
        Event::Output(_) => {}
    }
    Ok(())
}

fn outcome_state(outcome: i32) -> &'static str {
    match wire::OperationOutcome::try_from(outcome).unwrap_or_default() {
        wire::OperationOutcome::Succeeded => "succeeded",
        wire::OperationOutcome::Rejected => "rejected",
        wire::OperationOutcome::Failed => "failed",
        _ => "unknown",
    }
}

pub(crate) fn stream_event(
    event: &wire::container_operation_event::Event,
) -> Option<operation_stream::Event> {
    use wire::container_operation_event::Event;
    Some(match event {
        Event::Output(chunk) => {
            let bytes = &chunk.data[..chunk.data.len().min(4096)];
            operation_stream::Event::Output(String::from_utf8_lossy(bytes).into_owned())
        }
        Event::Progress(progress) => operation_stream::Event::Progress(progress.message.clone()),
        Event::Result(result) => operation_stream::Event::End {
            state: outcome_state(result.outcome).into(),
            message: result.error.as_ref().map(|error| error.message.clone()),
        },
    })
}

pub(crate) async fn watching(app: &App, id: Uuid) -> Result<(), Problem> {
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM container_operation WHERE id=?1)")
            .bind(id.hyphenated())
            .fetch_one(&app.db)
            .await?;
    if exists {
        Ok(())
    } else {
        Err(Problem(
            axum::http::StatusCode::NOT_FOUND,
            "operation_not_found",
            "The operation could not be found.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_events_map_to_stream_output() {
        use wire::container_operation_event::Event;
        let event = Event::Output(wire::ConsoleChunk {
            channel: 0,
            data: b"line\n".to_vec(),
        });
        assert_eq!(
            stream_event(&event),
            Some(operation_stream::Event::Output("line\n".into()))
        );
        let result = Event::Result(wire::OperationResult {
            outcome: wire::OperationOutcome::Succeeded as i32,
            ..Default::default()
        });
        assert_eq!(
            stream_event(&result),
            Some(operation_stream::Event::End {
                state: "succeeded".into(),
                message: None,
            })
        );
    }
}
