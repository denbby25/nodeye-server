use std::{collections::VecDeque, net::SocketAddr, time::Duration};

use axum::extract::ConnectInfo;
use chrono::Utc;
use serde_json::json;
use tokio::sync::{mpsc, watch};
use tonic::{Request, Response, Status, Streaming};
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    App,
    auth::{self, Problem},
    hosted::HostedAgent,
    protocol::{
        self as wire, AgentFrame, ServerFrame,
        agent_frame::Payload as AgentPayload,
        agent_gateway_server::{AgentGateway, AgentGatewayServer},
        server_frame::Payload as ServerPayload,
    },
};

use super::{
    Link,
    telemetry::{self, when},
    traffic::{AgentInbound, AgentResponseStream},
};

const MAX_FRAME: usize = 512 * 1024;
const AGENT_FRAMES_PER_SECOND: usize = 300;

#[derive(Clone)]
pub(crate) struct AgentService(App);

pub(crate) fn service(app: App) -> AgentGatewayServer<AgentService> {
    AgentGatewayServer::new(AgentService(app))
        .max_decoding_message_size(MAX_FRAME)
        .max_encoding_message_size(MAX_FRAME)
}

#[tonic::async_trait]
impl AgentGateway for AgentService {
    type OpenSessionStream = AgentResponseStream;

    async fn open_session(
        &self,
        request: Request<Streaming<AgentFrame>>,
    ) -> Result<Response<Self::OpenSessionStream>, Status> {
        let peer = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .ok_or_else(|| Status::internal("missing peer address"))?;
        if !self.0.grpc_limits.allow(peer.0.ip()) {
            return Err(Status::resource_exhausted("connection rate exceeded"));
        }
        accept_session(&self.0, request, None)
            .await
            .inspect_err(|error| {
                log::warn!("gRPC OpenSession failed ({:?})", error.code());
            })
    }
}

pub(crate) async fn accept_session(
    app: &App,
    request: Request<Streaming<AgentFrame>>,
    mut hosted: Option<HostedAgent>,
) -> Result<Response<AgentResponseStream>, Status> {
    let (agent, token) = request
        .metadata()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .and_then(|token| match &app.cloud_enrollment {
            Some(enrollment) => enrollment.verify(token).map(|agent| (agent, token)),
            None => parse_token(token),
        })
        .ok_or_else(unauthenticated)?;
    let token_hash = auth::digest(token);
    let enrolled: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM agent WHERE id=?1 AND token_hash=?2 AND ready AND enabled)",
    )
    .bind(agent.hyphenated())
    .bind(token_hash.as_slice())
    .fetch_one(&app.db)
    .await
    .map_err(database)?;
    if !enrolled {
        return Err(unauthenticated());
    }

    let mut inbound = AgentInbound::new(request.into_inner());
    enforce_plan(app, agent).await?;
    let hello = match inbound.receive(5).await? {
        Some(AgentPayload::Hello(hello))
            if hello.agent_id == agent.to_string() && hello.poll_interval_ms == 1_000 =>
        {
            hello
        }
        _ => return Err(Status::invalid_argument("valid agent hello required")),
    };
    let boot =
        Uuid::parse_str(&hello.boot_id).map_err(|_| Status::invalid_argument("invalid boot ID"))?;
    let (sender, receiver) = mpsc::channel(32);
    let (cancelled, cancel) = watch::channel(false);
    let traffic = inbound.traffic.clone();
    {
        let mut agents = app.gateway.agents.lock().expect("agent registry");
        if agents.contains_key(&agent) {
            return Err(Status::already_exists(
                "this enrollment already has an active connection",
            ));
        }
        agents.insert(
            agent,
            Link {
                commands: sender.clone(),
                cancelled,
                traffic: traffic.clone(),
                controls: hello
                    .capabilities
                    .contains(&(wire::Capability::ContainerLifecycle as i32)),
                recreate: hello
                    .capabilities
                    .contains(&(wire::Capability::ContainerRecreate as i32)),
                remove_containers: hello
                    .capabilities
                    .contains(&(wire::Capability::ContainerRemove as i32)),
                history: hello
                    .capabilities
                    .contains(&(wire::Capability::MetricHistory as i32)),
                prune: hello
                    .capabilities
                    .contains(&(wire::Capability::DockerPrune as i32)),
                image_checks: hello
                    .capabilities
                    .contains(&(wire::Capability::ImageUpdateCheck as i32)),
                uptime: hello
                    .capabilities
                    .contains(&(wire::Capability::Uptime as i32)),
                uptime_push_url: hello
                    .uptime_push_url
                    .filter(|url| crate::uptime_settings::valid_push_url(url)),
                active_prune: None,
                samples: VecDeque::with_capacity(60),
                inventory: None,
            },
        );
    }
    let recovers_prune = hello
        .capabilities
        .contains(&(wire::Capability::DockerPruneJournal as i32));
    let app = app.clone();
    tokio::spawn(async move {
        let result = async {
                let version = hello.agent_version.trim();
                let version = (!version.is_empty() && version.len() <= 128).then_some(version);
                // Recheck the credential after registering the link in case it changed during hello.
                let updated = sqlx::query(
                    "UPDATE agent SET agent_version=?3 WHERE id=?1 AND token_hash=?2 AND ready AND enabled",
                )
                .bind(agent.hyphenated())
                .bind(token_hash.as_slice())
                .bind(version)
                .execute(&app.db)
                .await
                .map_err(database)?;
                if updated.rows_affected() == 0 {
                    return Err(unauthenticated());
                }
                if let Some(hosted) = &mut hosted {
                    tokio::select! {
                        result = drive(&app, agent, boot, inbound, &sender, cancel, recovers_prune) => result,
                        _ = hosted.stop.wait_for(|stop| *stop) => Ok(()),
                    }
                } else {
                    drive(&app, agent, boot, inbound, &sender, cancel, recovers_prune).await
                }
            }
            .await;
        app.gateway.remove(agent);
        drop(hosted);
        match result {
            Ok(()) => log::info!("Agent {agent} disconnected"),
            Err(error) => {
                if error.code() == tonic::Code::Unauthenticated {
                    log::info!("Agent {agent} session revoked");
                } else {
                    log::warn!("Agent {agent} session ended ({:?})", error.code());
                }
                let _ = sender.try_send(Err(error));
            }
        }
    });
    Ok(Response::new(AgentResponseStream::new(receiver, traffic)))
}

fn parse_token(token: &str) -> Option<(Uuid, &str)> {
    let (id, secret) = token.split_once('.')?;
    if !auth::valid_secret(secret) {
        return None;
    }
    Some((Uuid::parse_str(id).ok()?, token))
}

async fn enforce_plan(app: &App, agent: Uuid) -> Result<(), Status> {
    let allowed: bool = sqlx::query_scalar(
        "SELECT id IN (
            SELECT id FROM agent WHERE ready AND enabled
            ORDER BY priority DESC, enrolled_at, id
            LIMIT (SELECT coalesce(server_count, -1) FROM current_entitlement)
         ) FROM agent WHERE id=?1 AND ready AND enabled",
    )
    .bind(agent.hyphenated())
    .fetch_optional(&app.db)
    .await
    .map_err(database)?
    .ok_or_else(unauthenticated)?;
    if !allowed {
        return Err(Status::resource_exhausted(
            "this enrollment is outside the current plan’s server limit",
        ));
    }
    Ok(())
}

fn unauthenticated() -> Status {
    Status::unauthenticated("invalid or disabled agent credential")
}

fn database(error: sqlx::Error) -> Status {
    let _ = Problem::from(error);
    Status::unavailable("database unavailable")
}

fn send(
    sender: &mpsc::Sender<Result<ServerFrame, Status>>,
    payload: ServerPayload,
) -> Result<(), Status> {
    sender
        .try_send(Ok(ServerFrame {
            payload: Some(payload),
        }))
        .map_err(|_| Status::resource_exhausted("agent receive queue is full"))
}

async fn drive(
    app: &App,
    agent: Uuid,
    boot: Uuid,
    mut inbound: AgentInbound,
    sender: &mpsc::Sender<Result<ServerFrame, Status>>,
    mut cancel: watch::Receiver<bool>,
    recovers_prune: bool,
) -> Result<(), Status> {
    let mut through = sqlx::query_scalar::<_, i64>(
        "SELECT acknowledged FROM agent_cursor WHERE agent_id=?1 AND boot_id=?2",
    )
    .bind(agent.hyphenated())
    .bind(boot.hyphenated())
    .fetch_optional(&app.db)
    .await
    .map_err(database)?
    .unwrap_or(0);
    let enabled: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent WHERE id=?1 AND ready AND enabled)")
            .bind(agent.hyphenated())
            .fetch_one(&app.db)
            .await
            .map_err(database)?;
    if !enabled || *cancel.borrow() {
        return Err(unauthenticated());
    }
    let mut log_zone = app.log_zone.subscribe();
    watch_telemetry(sender, log_zone.borrow_and_update().name())?;
    acknowledge(sender, boot, through)?;
    let pending: Vec<Hyphenated> = sqlx::query_scalar("SELECT id FROM container_operation WHERE agent_id=?1 AND state='pending' ORDER BY created_at DESC LIMIT 15")
        .bind(agent.hyphenated()).fetch_all(&app.db).await.map_err(database)?;
    for id in pending {
        send(
            sender,
            ServerPayload::WatchOperation(wire::WatchContainerOperation {
                operation_id: id.to_string(),
                after_sequence: 0,
            }),
        )?;
    }
    let mut last_metric = tokio::time::Instant::now();
    let mut budget = AGENT_FRAMES_PER_SECOND;
    let supports_uptime = app.gateway.uptime_agents().contains(&agent);
    let mut sync_uptime = tokio::time::interval(Duration::from_secs(1));
    sync_uptime.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let plan_interval = Duration::from_secs(10);
    let mut recheck_plan =
        tokio::time::interval_at(tokio::time::Instant::now() + plan_interval, plan_interval);
    recheck_plan.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut recover_prune = tokio::time::interval(Duration::from_secs(5));
    recover_prune.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_prune = String::new();
    let mut assignments = None;
    let mut uptime_ack = 0;
    log::info!("Agent {agent} connected (boot {boot})");
    loop {
        let payload = tokio::select! {
            _ = cancel.changed() => return Err(unauthenticated()),
            _ = sender.closed() => return Ok(()),
            Ok(()) = log_zone.changed() => {
                watch_telemetry(sender, log_zone.borrow_and_update().name())?;
                continue;
            }
            _ = recheck_plan.tick() => {
                enforce_plan(app, agent).await?;
                continue;
            }
            _ = sync_uptime.tick(), if supports_uptime => {
                let monitors = crate::monitor::assignments(&app.db, agent).await.map_err(database)?;
                if assignments.as_ref() != Some(&monitors) && sender.capacity() >= 4 {
                    send(sender, ServerPayload::UptimeMonitors(wire::UptimeMonitors { monitors: monitors.clone() }))?;
                    assignments = Some(monitors);
                }
                continue;
            }
            _ = recover_prune.tick(), if recovers_prune && sender.capacity() >= 8 => {
                let ids = crate::prune::recoverable(&app.db, agent, &last_prune)
                    .await
                    .map_err(database)?;
                if ids.is_empty() {
                    last_prune.clear();
                }
                for request_id in ids {
                    let payload = ServerPayload::ReadDockerPruneResult(wire::ReadDockerPruneResult {
                        request_id: request_id.clone(),
                    });
                    if send(sender, payload).is_err() {
                        break;
                    }
                    last_prune = request_id;
                }
                continue;
            }
            result = inbound.receive(4) => result?,
        };
        if last_metric.elapsed() >= Duration::from_secs(1) {
            budget = AGENT_FRAMES_PER_SECOND;
            last_metric = tokio::time::Instant::now();
        }
        // A requested history response can send all 120 samples and its terminator at once.
        let history_sender = match &payload {
            Some(AgentPayload::MetricHistory(chunk)) => app.gateway.history_sender(agent, chunk),
            _ => None,
        };
        if history_sender.is_none() {
            if budget == 0 {
                return Err(Status::resource_exhausted("frame rate exceeded"));
            }
            budget -= 1;
        }
        match payload {
            Some(AgentPayload::Metrics(batch)) => {
                let sequence = i64::try_from(batch.sequence).unwrap_or(-1);
                if batch.boot_id != boot.to_string()
                    || sequence <= 0
                    || sequence > through.saturating_add(1)
                {
                    return Err(Status::invalid_argument("noncontiguous metric sequence"));
                }
                if sequence > through {
                    if let Some(sample) =
                        telemetry::accept_metrics(&app.db, agent, boot, sequence, batch)
                            .await
                            .map_err(database)?
                    {
                        app.gateway.record(agent, sample);
                    }
                    through = sequence;
                }
                acknowledge(sender, boot, through)?;
            }
            Some(AgentPayload::TelemetryGap(gap)) => {
                let last = i64::try_from(gap.last_unavailable_sequence).unwrap_or(-1);
                if gap.boot_id != boot.to_string()
                    || gap.first_unavailable_sequence == 0
                    || gap.first_unavailable_sequence > through as u64 + 1
                    || gap.first_unavailable_sequence > gap.last_unavailable_sequence
                    || last < 0
                {
                    return Err(Status::invalid_argument("invalid telemetry gap"));
                }
                if last > through {
                    telemetry::record_gap(&app.db, agent, boot, through + 1, last)
                        .await
                        .map_err(database)?;
                    log::warn!(
                        "Agent {agent} reported a telemetry gap (boot {boot}, sequences {} to {last})",
                        through + 1
                    );
                    through = last;
                }
                acknowledge(sender, boot, through)?;
            }
            Some(AgentPayload::Inventory(value)) => {
                app.gateway.record_inventory(agent, value);
            }
            Some(AgentPayload::DockerPruneResult(result)) => {
                crate::prune::record_result(&app.db, agent, &result)
                    .await
                    .map_err(database)?;
                app.gateway.finish_prune(agent, result);
            }
            Some(AgentPayload::Operation(value)) => {
                crate::operations::record_result(&app.db, agent, value)
                    .await
                    .map_err(database)?
            }
            Some(AgentPayload::MetricHistory(chunk)) => {
                if let Some(sender) = history_sender {
                    let _ = tokio::time::timeout(Duration::from_secs(1), sender.send(chunk)).await;
                }
            }
            Some(AgentPayload::Log(value)) => {
                if let (Ok(id), Some(event)) = (Uuid::parse_str(&value.stream_id), value.event) {
                    match event {
                        wire::container_log_event::Event::Chunk(chunk) => {
                            if let Some(output) = chunk.output {
                                let bytes = &output.data[..output.data.len().min(8192)];
                                app.gateway.log(agent, id, json!({
                                    "type":"log.chunk","stream":id,"time":when(chunk.observed_at),
                                    "channel":output.channel,"text":String::from_utf8_lossy(bytes)
                                }), false);
                            }
                        }
                        wire::container_log_event::Event::End(end) => app.gateway.log(agent, id,
                            json!({"type":"log.end","stream":id,"error":end.error.map(|error|error.message)}), true),
                    }
                }
            }
            Some(AgentPayload::ImageCheck(result)) => app.gateway.finish_image_check(agent, result),
            Some(AgentPayload::UptimeResult(result)) if supports_uptime && result.sequence > 0 => {
                if result.sequence > uptime_ack {
                    let sequence = result.sequence;
                    crate::monitor::accept(&app.db, agent, result, Utc::now())
                        .await
                        .map_err(database)?;
                    uptime_ack = sequence;
                }
                send(
                    sender,
                    ServerPayload::UptimeAck(wire::UptimeAck {
                        through_sequence: uptime_ack,
                    }),
                )?;
            }
            Some(AgentPayload::Heartbeat(_)) => {}
            Some(_) => return Err(Status::invalid_argument("unsupported frame")),
            None => return Ok(()),
        }
    }
}

fn watch_telemetry(
    sender: &mpsc::Sender<Result<ServerFrame, Status>>,
    zone: &str,
) -> Result<(), Status> {
    send(
        sender,
        ServerPayload::WatchTelemetry(wire::WatchTelemetry {
            interval_ms: 1_000,
            time_zone: zone.to_owned(),
        }),
    )
}

fn acknowledge(
    sender: &mpsc::Sender<Result<ServerFrame, Status>>,
    boot: Uuid,
    through: i64,
) -> Result<(), Status> {
    send(
        sender,
        ServerPayload::TelemetryAck(wire::TelemetryAck {
            boot_id: boot.to_string(),
            through_sequence: through as u64,
        }),
    )
}
