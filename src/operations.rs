use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::{SqliteExecutor, SqlitePool};
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    App,
    audit::{self, Actor, Module},
    auth::Problem,
    docker,
    gateway::Gateway,
    logging,
    protocol::{self as wire, ContainerAction, ExecuteContainerOperation, server_frame::Payload},
    settings,
};

pub(crate) use nodeye_monitoring::docker::{Action, exact_docker_id};
use nodeye_monitoring::docker::{operation_description, outcome_state, stream_event};

pub(crate) async fn target<'db>(
    app: &App,
    db: impl SqliteExecutor<'db>,
    agent: Uuid,
    container: &str,
) -> Result<(String, String, String), Problem> {
    if !exact_docker_id(container) {
        return Err(Problem::INVALID);
    }
    let row: Option<(String, bool)> = sqlx::query_as(
        "SELECT name, enabled AND coalesce(
        last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z','now','-4 seconds'),false)
        FROM agent WHERE id=?1 AND ready",
    )
    .bind(agent.hyphenated())
    .fetch_optional(db)
    .await?;
    let (server_name, current) = row.ok_or(Problem::OFFLINE)?;
    let server = logging::resource(agent, Some(&server_name));
    let container_label = docker::container_label(&app.gateway, agent, container);
    let inventory = app.gateway.inventory(agent);
    let item = inventory
        .as_ref()
        .and_then(|inventory| inventory.data["containers"].as_array())
        .and_then(|items| items.iter().find(|item| item["id"] == container));
    let Some(item) = item.filter(|_| current) else {
        return Err(Problem::OFFLINE.with_cause(
            format!("Check container {container_label} on server {server}"),
            "Server or live Docker inventory is unavailable for the requested container",
        ));
    };
    let name = item["name"]
        .as_str()
        .filter(|name| !name.is_empty())
        .unwrap_or(container);
    Ok((server, container_label, format!("{name} on {server_name}")))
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
    let skip_pull = action == ContainerAction::RecreateLocal;
    let automatic = matches!(actor, OperationActor::Scheduled(_));
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    if let Some((prior_agent, prior_container, prior_action, prior_skip_pull)) =
        sqlx::query_as::<_, (Hyphenated, String, String, bool)>(
            "SELECT agent_id,docker_id,action,skip_pull FROM container_operation WHERE id=?1",
        )
        .bind(id.hyphenated())
        .fetch_optional(&mut *tx)
        .await?
    {
        if prior_agent.into_uuid() == agent
            && prior_container == container
            && prior_action == name
            && prior_skip_pull == skip_pull
        {
            return Ok(json!({"id":id}));
        }
        return Err(Problem::new(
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
    let (server, container_label, label) = target(app, &mut *tx, agent, &container).await?;
    let details = (!automatic).then(|| match &reference {
        Some(image) => format!("{image} via {label}"),
        None => label,
    });
    if app.gateway.inventory(agent).is_some_and(|inventory| {
        nodeye_monitoring::docker::protects_agent(action, &inventory.data, &container)
    }) {
        return Err(Problem::new(
            axum::http::StatusCode::FORBIDDEN,
            "protected_agent",
            "Nodeye agent containers cannot be stopped or removed.",
        ));
    }
    if !app.gateway.controls(agent) {
        return Err(Problem::FORBIDDEN);
    }
    if action == ContainerAction::Remove && !app.gateway.remove_containers(agent) {
        return Err(Problem::new(
            axum::http::StatusCode::CONFLICT,
            "agent_upgrade_required",
            "Update the agent to remove containers.",
        ));
    }
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM container_operation WHERE agent_id=?1 AND docker_id=?2 AND state='pending')")
        .bind(agent.hyphenated()).bind(&container).fetch_one(&mut *tx).await? {
        return Err(Problem::new(axum::http::StatusCode::CONFLICT, "operation_pending", "Wait for the current action to complete."));
    }
    let lifetime = if matches!(
        action,
        ContainerAction::PullAndRecreateRunning | ContainerAction::RecreateLocal
    ) {
        if !app.gateway.recreate(agent) || (skip_pull && !app.gateway.recreate_local(agent)) {
            return Err(Problem::new(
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
    let inventory = app.gateway.inventory(agent);
    let registry_reference = if action == ContainerAction::PullImage {
        reference.as_deref()
    } else if action == ContainerAction::PullAndRecreateRunning {
        inventory.as_ref().and_then(|inventory| {
            nodeye_monitoring::registry_credentials::operation_reference(
                &inventory.data,
                &container,
            )
        })
    } else {
        None
    };
    let registry_credential = match registry_reference {
        Some(reference) => crate::registry_credentials::for_image(app, &mut *tx, reference).await?,
        None => None,
    };
    let deadline: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO container_operation (id,agent_id,docker_id,actor,action,state,deadline_at,automatic,actor_ip,skip_pull,audit_details)
         VALUES (?1,?2,?3,?4,?5,'pending',strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', ?6),?7,?8,?9,?10)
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
    .bind(skip_pull)
    .bind(details)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let command = ExecuteContainerOperation {
        operation_id: id.to_string(),
        expected_docker_id: container,
        action: action as i32,
        image_reference: reference,
        registry_credential,
        automatic,
        deadline: Some(prost_types::Timestamp {
            seconds: deadline.timestamp(),
            nanos: deadline.timestamp_subsec_nanos() as i32,
        }),
    };
    if let Err(error) = app.gateway.send(agent, Payload::Execute(command)) {
        log::warn!(
            "Could not dispatch Docker operation {id} ({name}) by {actor:?} for container {container_label} on server {server}: {}",
            error.2
        );
        sqlx::query("UPDATE container_operation SET state='rejected',message=?2 WHERE id=?1")
            .bind(id.hyphenated())
            .bind(if error.1 == "registry_credentials_unavailable" {
                error.2
            } else {
                "Agent disconnected before dispatch"
            })
            .execute(&app.db)
            .await?;
        return Err(error.into());
    }
    log::info!(
        "Dispatched Docker operation {id} ({name}) by {actor:?} for container {container_label} on server {server}"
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

#[derive(sqlx::FromRow)]
struct CompletedOperation {
    actor: String,
    action: String,
    docker_id: String,
    automatic: bool,
    actor_ip: Option<String>,
    audit_details: Option<String>,
}

pub(crate) async fn record_result(
    db: &SqlitePool,
    gateway: &Gateway,
    agent: Uuid,
    server: &str,
    value: wire::ContainerOperationEvent,
) -> Result<(), sqlx::Error> {
    use wire::container_operation_event::Event;
    let (Ok(id), Some(event), Ok(sequence)) = (
        Uuid::parse_str(&value.operation_id),
        value.event,
        i64::try_from(value.sequence),
    ) else {
        log::warn!(
            "Server {server} sent a Docker operation event with an invalid ID, sequence, or missing event"
        );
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
            let updated: Option<CompletedOperation> = sqlx::query_as(
                "UPDATE container_operation SET state=?3,message=?4,replacement_id=?5
                 WHERE agent_id=?1 AND id=?2 AND state IN ('pending','unknown')
                 RETURNING actor,action,docker_id,automatic,actor_ip,audit_details",
            )
            .bind(agent.hyphenated())
            .bind(id.hyphenated())
            .bind(state)
            .bind(
                result
                    .error
                    .as_ref()
                    .map(|error| error.message.chars().take(512).collect::<String>()),
            )
            .bind(&replacement)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(op) = &updated
                && state == "succeeded"
                && !op.automatic
            {
                let actor = Actor {
                    name: &op.actor,
                    ip_address: op.actor_ip.as_deref().and_then(|value| value.parse().ok()),
                };
                audit::record_with_details(
                    &mut tx,
                    actor,
                    Module::Docker,
                    operation_description(&op.action),
                    &op.docker_id,
                    op.audit_details.as_deref(),
                )
                .await?;
            }
            // Refresh only the replacement container's image after updating it.
            if let (Some(replacement), Some(op)) = (&replacement, &updated)
                && state == "succeeded"
                && op.action == "recreate"
            {
                let previous = &op.docker_id;
                sqlx::query(
                    "INSERT INTO vulnerability_refresh (agent_id, container_id, previous_id)
                     SELECT agent_id, ?2, COALESCE((SELECT previous_id FROM vulnerability_refresh
                         WHERE agent_id=?1 AND container_id=?3), ?3)
                     FROM vulnerability_scan WHERE agent_id=?1 AND enabled
                     ON CONFLICT DO NOTHING",
                )
                .bind(agent.hyphenated())
                .bind(replacement)
                .bind(previous)
                .execute(&mut *tx)
                .await?;
                sqlx::query("DELETE FROM vulnerability_refresh WHERE agent_id=?1 AND container_id=?2 AND container_id<>?3")
                    .bind(agent.hyphenated()).bind(previous).bind(replacement)
                    .execute(&mut *tx).await?;
            }
            tx.commit().await?;
            if let Some(CompletedOperation {
                actor,
                action,
                docker_id: target,
                ..
            }) = updated
            {
                let container = docker::container_label(gateway, agent, &target);
                if state == "succeeded" {
                    log::info!(
                        "Docker operation {id} ({action}) by {actor:?} for container {container} on server {server} completed"
                    );
                } else {
                    let reason = result
                        .error
                        .as_ref()
                        .map(crate::logging::docker_error)
                        .unwrap_or_else(|| {
                            format!(
                                "Agent reported outcome {} without error details",
                                result.outcome
                            )
                        });
                    log::warn!(
                        "Docker operation {id} ({action}) by {actor:?} for container {container} on server {server} {state}: {reason}"
                    );
                }
            }
        }
        Event::Output(_) => {}
    }
    Ok(())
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
        Err(Problem::new(
            axum::http::StatusCode::NOT_FOUND,
            "operation_not_found",
            "The operation could not be found.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;
    use chrono_tz::Tz;
    use std::sync::Arc;
    use tokio::sync::{Mutex, Semaphore, mpsc, watch};

    #[tokio::test]
    async fn cached_recreate_is_dispatched_and_cannot_reuse_the_id_for_a_pull() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let app = App {
            registry_key: Arc::new(crate::registry_credentials::Key::new(&[7; 32])),
            db,
            config: Arc::new(Config {
                default_server_url: "http://127.0.0.1:4100".into(),
                cloud_origin: "http://127.0.0.1:4000".parse().unwrap(),
                cloudflare_ranges: Vec::new(),
                addr: "127.0.0.1:4100".parse().unwrap(),
                tls: None,
                ui: Default::default(),
            }),
            cloud_client: reqwest::Client::new(),
            auth_limits: Arc::new(crate::auth::RateLimit::new(8, 45, 60)),
            grpc_limits: Arc::new(crate::auth::RateLimit::new(30, 300, 60)),
            socket_limits: Arc::new(crate::auth::RateLimit::new(30, 300, 60)),
            passwords: Arc::new(Semaphore::new(4)),
            sockets: Arc::new(Semaphore::new(64)),
            gateway: Arc::new(Gateway::default()),
            live_snapshots: Arc::default(),
            log_zone: watch::channel(Tz::UTC).0,
            general_settings: Arc::new(Mutex::new(())),
            registry_changed: Arc::default(),
        };
        let agent = Uuid::new_v4();
        let target = "a".repeat(64);
        sqlx::query(
            "INSERT INTO agent (id,name,token_hash,ready,last_seen_at)
             VALUES (?1,'Fixture',X'01',true,strftime('%Y-%m-%dT%H:%M:%f000Z','now'))",
        )
        .bind(agent.hyphenated())
        .execute(&app.db)
        .await
        .unwrap();
        let (sender, mut commands) = mpsc::channel(4);
        app.gateway
            .register(
                agent,
                &wire::AgentHello {
                    capabilities: vec![
                        wire::Capability::ContainerLifecycle.into(),
                        wire::Capability::ContainerRecreate.into(),
                        wire::Capability::ContainerRecreateLocal.into(),
                        wire::Capability::RegistryCredentials.into(),
                    ],
                    ..Default::default()
                },
                sender,
                watch::channel(false).0,
                Arc::default(),
            )
            .unwrap();
        app.gateway.record(agent, json!({"docker_available": true}));
        app.gateway.record_inventory(
            agent,
            wire::InventorySnapshot {
                containers: vec![wire::ContainerRecord {
                    docker_id: target.clone(),
                    name: "checkout".into(),
                    image_reference: "registry.example/team/image:latest".into(),
                    state: wire::ContainerState::Running.into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        let credential_actor = Actor {
            name: "Operator",
            ip_address: None,
        };
        let saved = crate::registry_credentials::save(
            &app,
            credential_actor,
            nodeye_monitoring::registry_credentials::CredentialInput {
                registry: "registry.example".into(),
                username: "robot".into(),
                password: "private-token".into(),
            },
            false,
        )
        .await
        .unwrap();
        assert_eq!(
            saved,
            json!({"registry":"registry.example","username":"robot"})
        );
        let encrypted: String =
            sqlx::query_scalar("SELECT encrypted_password FROM docker_credential")
                .fetch_one(&app.db)
                .await
                .unwrap();
        assert!(!encrypted.contains("private-token"));
        assert_eq!(
            crate::registry_credentials::list(&app).await.unwrap(),
            json!([saved])
        );
        let id = Uuid::new_v4();
        let actor = || {
            OperationActor::Operator(Actor {
                name: "Operator",
                ip_address: None,
            })
        };
        operation(
            &app,
            actor(),
            id,
            agent,
            target.clone(),
            Action::RecreateLocal,
        )
        .await
        .unwrap();
        assert!(matches!(
            commands.try_recv().unwrap().unwrap().payload,
            Some(Payload::Execute(command)) if command.action() == ContainerAction::RecreateLocal
                && command.expected_docker_id == target && command.registry_credential.is_none()
        ));
        let stored: (String, bool) =
            sqlx::query_as("SELECT action,skip_pull FROM container_operation WHERE id=?1")
                .bind(id.hyphenated())
                .fetch_one(&app.db)
                .await
                .unwrap();
        assert_eq!(stored, ("recreate".into(), true));
        let error = operation(&app, actor(), id, agent, target.clone(), Action::Recreate)
            .await
            .unwrap_err();
        assert_eq!(error.1, "request_conflict");
        // The old container has already disappeared when the result arrives.
        app.gateway
            .record_inventory(agent, wire::InventorySnapshot::default());
        let result = wire::ContainerOperationEvent {
            operation_id: id.to_string(),
            sequence: 1,
            event: Some(wire::container_operation_event::Event::Result(
                wire::OperationResult {
                    outcome: wire::OperationOutcome::Succeeded.into(),
                    ..Default::default()
                },
            )),
            ..Default::default()
        };
        for _ in 0..2 {
            record_result(&app.db, &app.gateway, agent, "Fixture", result.clone())
                .await
                .unwrap();
        }
        let events: Vec<(String, String)> = sqlx::query_as(
            "SELECT target, details FROM audit_event WHERE action='Recreated container'",
        )
        .fetch_all(&app.db)
        .await
        .unwrap();
        assert_eq!(events, [(target.clone(), "checkout on Fixture".into())]);
        app.gateway.record_inventory(
            agent,
            wire::InventorySnapshot {
                containers: vec![wire::ContainerRecord {
                    docker_id: target.clone(),
                    name: "checkout".into(),
                    image_reference: "registry.example/team/image:latest".into(),
                    state: wire::ContainerState::Running.into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        operation(
            &app,
            actor(),
            Uuid::new_v4(),
            agent,
            target,
            Action::Recreate,
        )
        .await
        .unwrap();
        let Some(Payload::Execute(command)) = commands.try_recv().unwrap().unwrap().payload else {
            panic!("expected operation");
        };
        assert_eq!(
            command.registry_credential.unwrap().password,
            "private-token"
        );
        crate::registry_credentials::remove(&app, credential_actor, "registry.example")
            .await
            .unwrap();
        assert_eq!(
            crate::registry_credentials::list(&app).await.unwrap(),
            json!([])
        );
        let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_event WHERE action IN ('Added Docker credential','Removed Docker credential')").fetch_one(&app.db).await.unwrap();
        assert_eq!(audits, 2);
    }
}
