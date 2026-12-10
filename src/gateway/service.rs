use nodeye_monitoring::gateway::traffic::{AgentInbound, AgentResponseStream};
use nodeye_monitoring::session::{self, acknowledge, send, watch_telemetry};
use std::{net::SocketAddr, time::Duration};

use axum::extract::ConnectInfo;
use chrono::Utc;
use tokio::sync::{mpsc, watch};
use tonic::{Request, Response, Status, Streaming};
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    App,
    auth::{self, Problem},
    protocol::{
        self as wire, AgentFrame, ServerFrame,
        agent_frame::Payload as AgentPayload,
        agent_gateway_server::{AgentGateway, AgentGatewayServer},
        server_frame::Payload as ServerPayload,
    },
};

use super::telemetry;

const MAX_FRAME: usize = 512 * 1024;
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
        accept_session(&self.0, request).await.inspect_err(|error| {
            log::warn!("gRPC OpenSession failed ({:?})", error.code());
        })
    }
}

async fn accept_session(
    app: &App,
    request: Request<Streaming<AgentFrame>>,
) -> Result<Response<AgentResponseStream>, Status> {
    let (agent, token) = request
        .metadata()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .and_then(parse_token)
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
    let hello = match inbound.receive(5).await? {
        Some(AgentPayload::Hello(hello)) => Some(hello),
        _ => None,
    };
    let (boot, hello) = session::boot_id(agent, hello)?;
    let (sender, receiver) = mpsc::channel(session::COMMAND_CAPACITY);
    let (cancelled, cancel) = watch::channel(false);
    let traffic = inbound.traffic.clone();
    app.gateway
        .register(agent, &hello, sender.clone(), cancelled, traffic.clone())?;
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
                drive(&app, agent, boot, inbound, &sender, cancel, recovers_prune).await
            }
            .await;
        app.gateway.remove(agent);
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
    Ok(Response::new(AgentResponseStream::new(
        receiver, traffic, None,
    )))
}

fn parse_token(token: &str) -> Option<(Uuid, &str)> {
    let (id, secret) = token.split_once('.')?;
    if !auth::valid_secret(secret) {
        return None;
    }
    Some((Uuid::parse_str(id).ok()?, token))
}

fn unauthenticated() -> Status {
    Status::unauthenticated("invalid or disabled agent credential")
}

fn database(error: sqlx::Error) -> Status {
    let _ = Problem::from(error);
    Status::unavailable("database unavailable")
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
    let pending: Vec<Hyphenated> = sqlx::query_scalar("SELECT id FROM container_operation WHERE agent_id=?1 AND state IN ('pending','unknown') ORDER BY created_at DESC LIMIT 15")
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
    let mut budget = session::FrameBudget::default();
    let supports_uptime = app.gateway.uptime_agents().contains(&agent);
    let mut sync_uptime = tokio::time::interval(Duration::from_secs(1));
    sync_uptime.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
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
        // A requested history response can send all 120 samples and its terminator at once.
        let history_sender = match &payload {
            Some(AgentPayload::MetricHistory(chunk)) => app.gateway.history_sender(agent, chunk),
            _ => None,
        };
        budget.receive(history_sender.is_some())?;
        match payload {
            Some(AgentPayload::Metrics(batch)) => {
                let sequence = session::sequence(boot, &batch.boot_id, batch.sequence)
                    .ok_or_else(session::metric_sequence_error)?;
                match session::advance(through, sequence..=sequence) {
                    session::CursorAdvance::Invalid => return Err(session::metric_sequence_error()),
                    session::CursorAdvance::Replayed => {}
                    session::CursorAdvance::Advance(_) => {
                        if let Some(sample) =
                            telemetry::accept_metrics(&app.db, agent, boot, sequence, batch)
                                .await
                                .map_err(database)?
                        {
                            app.gateway.record(agent, sample);
                        }
                        through = sequence;
                    }
                }
                acknowledge(sender, boot, through)?;
            }
            Some(AgentPayload::TelemetryGap(gap)) => {
                let first = session::sequence(boot, &gap.boot_id, gap.first_unavailable_sequence)
                    .ok_or_else(session::gap_sequence_error)?;
                let last = session::sequence(boot, &gap.boot_id, gap.last_unavailable_sequence)
                    .ok_or_else(session::gap_sequence_error)?;
                match session::advance(through, first..=last) {
                    session::CursorAdvance::Invalid => return Err(session::gap_sequence_error()),
                    session::CursorAdvance::Replayed => {}
                    session::CursorAdvance::Advance(range) => {
                        telemetry::record_gap(&app.db, agent, boot, *range.start(), last)
                            .await
                            .map_err(database)?;
                        log::warn!(
                            "Agent {agent} reported a telemetry gap (boot {boot}, sequences {} to {last})",
                            range.start()
                        );
                        through = last;
                    }
                }
                acknowledge(sender, boot, through)?;
            }
            Some(AgentPayload::ActivityHistory(history)) => {
                app.gateway.finish_activity(agent, history);
            }
            Some(AgentPayload::HostProcessPage(page)) => {
                app.gateway.finish_host_processes(agent, page);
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
                crate::operations::record_result(&app.db, &app.gateway, agent, value)
                    .await
                    .map_err(database)?
            }
            Some(AgentPayload::MetricHistory(chunk)) => {
                if let Some((id, sender)) = history_sender
                    && tokio::time::timeout(Duration::from_secs(1), sender.send(chunk))
                        .await
                        .is_err()
                {
                    // A missing chunk makes the response incomplete.
                    app.gateway.finish_history(agent, id);
                }
            }
            Some(AgentPayload::Log(value)) => app.gateway.accept_log(agent, value),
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
