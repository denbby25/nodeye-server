use nodeye_monitoring::gateway::traffic::{AgentInbound, AgentResponseStream};
use nodeye_monitoring::session::{self, acknowledge, send, watch_telemetry};
use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::extract::ConnectInfo;
use chrono::Utc;
use tokio::sync::{mpsc, watch};
use tonic::{Request, Response, Status, Streaming};
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    App, auth,
    logging::{self, Failure},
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
        let result = async {
            let peer = request
                .extensions()
                .get::<ConnectInfo<SocketAddr>>()
                .ok_or_else(|| Status::internal("missing peer address"))?;
            if !self.0.grpc_limits.allow(peer.0.ip()) {
                return Err(Status::resource_exhausted("connection rate exceeded"));
            }
            accept_session(&self.0, request).await
        };
        result
            .await
            .inspect_err(|error| log_status("gRPC OpenSession failed", error))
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
    let name: Option<String> = sqlx::query_scalar(
        "SELECT name FROM agent WHERE id=?1 AND token_hash=?2 AND ready AND enabled",
    )
    .bind(agent.hyphenated())
    .bind(token_hash.as_slice())
    .fetch_optional(&app.db)
    .await
    .map_err(database("Verify the agent enrollment"))?;
    let name = name.ok_or_else(unauthenticated)?;
    let label = logging::resource(agent, Some(&name));

    let mut inbound = AgentInbound::new(request.into_inner());
    let hello = match inbound.receive(5).await? {
        Some(AgentPayload::Hello(hello)) => Some(hello),
        _ => None,
    };
    let (boot, hello) = session::boot_id(agent, hello)?;
    let identity = SessionIdentity {
        agent,
        boot,
        label,
        token_hash,
    };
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
                .map_err(database("Update the agent version"))?;
                if updated.rows_affected() == 0 {
                    return Err(unauthenticated());
                }
                tokio::select! {
                    result = drive(&app, &identity, inbound, &sender, cancel, recovers_prune) => result,
                    _ = crate::vulnerabilities::run(&app, agent) => Ok(()),
                }
            }
            .await;
        app.gateway.remove(agent);
        let label = &identity.label;
        match result {
            Ok(()) => log::info!("Agent {label} disconnected"),
            Err(error) => {
                if error.code() == tonic::Code::Unauthenticated {
                    log::info!("Agent {label} session revoked");
                } else {
                    log_status(
                        format_args!("Agent {label} session ended (boot {boot})"),
                        &error,
                    );
                }
                if let Err(send_error) = sender.try_send(Err(error)) {
                    log::debug!(
                        "Could not deliver terminal gRPC status to agent {label}: {send_error}"
                    );
                }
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

fn database(action: &'static str) -> impl FnOnce(sqlx::Error) -> Status {
    move |error| {
        let mut status = Status::unavailable("database unavailable");
        status.set_source(Arc::new(Failure::new(action, error)));
        status
    }
}

fn log_status(context: impl std::fmt::Display, status: &Status) {
    use std::error::Error;

    let code = status.code();
    let message = status.message();
    let level = match code {
        tonic::Code::Internal | tonic::Code::Unavailable | tonic::Code::DataLoss => {
            log::Level::Error
        }
        _ => log::Level::Warn,
    };
    if let Some(error) = status.source() {
        log::log!(
            level,
            "{context} ({code:?}): {message}: {}",
            logging::cause(error)
        );
    } else {
        log::log!(level, "{context} ({code:?}): {message}");
    }
}

struct SessionIdentity {
    agent: Uuid,
    boot: Uuid,
    label: String,
    token_hash: [u8; 32],
}

async fn drive(
    app: &App,
    identity: &SessionIdentity,
    mut inbound: AgentInbound,
    sender: &mpsc::Sender<Result<ServerFrame, Status>>,
    mut cancel: watch::Receiver<bool>,
    recovers_prune: bool,
) -> Result<(), Status> {
    let SessionIdentity {
        agent,
        boot,
        label,
        token_hash,
    } = identity;
    let (agent, boot) = (*agent, *boot);
    let mut through = sqlx::query_scalar::<_, i64>(
        "SELECT acknowledged FROM agent_cursor WHERE agent_id=?1 AND boot_id=?2",
    )
    .bind(agent.hyphenated())
    .bind(boot.hyphenated())
    .fetch_optional(&app.db)
    .await
    .map_err(database("Read the telemetry cursor"))?
    .unwrap_or(0);
    let enabled: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent WHERE id=?1 AND ready AND enabled)")
            .bind(agent.hyphenated())
            .fetch_one(&app.db)
            .await
            .map_err(database("Check whether the agent is enabled"))?;
    if !enabled || *cancel.borrow() {
        return Err(unauthenticated());
    }
    let mut log_zone = app.log_zone.subscribe();
    watch_telemetry(sender, log_zone.borrow_and_update().name())?;
    acknowledge(sender, boot, through)?;
    let pending: Vec<Hyphenated> = sqlx::query_scalar("SELECT id FROM container_operation WHERE agent_id=?1 AND state IN ('pending','unknown') ORDER BY created_at DESC LIMIT 15")
        .bind(agent.hyphenated()).fetch_all(&app.db).await.map_err(database("Read pending Docker operations"))?;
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
    log::info!("Agent {label} connected (boot {boot})");
    loop {
        let payload = tokio::select! {
            _ = cancel.changed() => return Err(unauthenticated()),
            _ = sender.closed() => return Ok(()),
            Ok(()) = log_zone.changed() => {
                watch_telemetry(sender, log_zone.borrow_and_update().name())?;
                continue;
            }
            _ = sync_uptime.tick(), if supports_uptime => {
                let monitors = crate::monitor::assignments(&app.db, agent).await.map_err(database("Read uptime assignments"))?;
                if assignments.as_ref() != Some(&monitors) && sender.capacity() >= 4 {
                    send(sender, ServerPayload::UptimeMonitors(wire::UptimeMonitors { monitors: monitors.clone() }))?;
                    assignments = Some(monitors);
                }
                continue;
            }
            _ = recover_prune.tick(), if recovers_prune && sender.capacity() >= 8 => {
                let ids = crate::prune::recoverable(&app.db, agent, &last_prune)
                    .await
                    .map_err(database("Read recoverable Docker prunes"))?;
                if ids.is_empty() {
                    last_prune.clear();
                }
                for request_id in ids {
                    let payload = ServerPayload::ReadDockerPruneResult(wire::ReadDockerPruneResult {
                        request_id: request_id.clone(),
                    });
                    if let Err(error) = send(sender, payload) {
                        log_status(format_args!("Could not queue Docker prune recovery {request_id} for agent {label}"), &error);
                        break;
                    }
                    last_prune = request_id;
                }
                continue;
            }
            result = inbound.receive(4) => result?,
        };
        // Correlated history and storage responses can arrive in bursts.
        let history_sender = match &payload {
            Some(AgentPayload::MetricHistory(chunk)) => app.gateway.history_sender(agent, chunk),
            _ => None,
        };
        let requested_storage = match &payload {
            Some(AgentPayload::ActivityHistory(history)) => {
                app.gateway.requested_storage(agent, history)
            }
            _ => false,
        };
        budget.receive(history_sender.is_some() || requested_storage)?;
        match payload {
            Some(AgentPayload::Metrics(batch)) => {
                let sequence = session::sequence(boot, &batch.boot_id, batch.sequence)
                    .ok_or_else(session::metric_sequence_error)?;
                match session::advance(through, sequence..=sequence) {
                    session::CursorAdvance::Invalid => {
                        log::warn!(
                            "Agent {label} sent telemetry sequence {sequence} after cursor {through} (boot {boot})"
                        );
                        return Err(session::metric_sequence_error());
                    }
                    session::CursorAdvance::Replayed => {}
                    session::CursorAdvance::Advance(_) => {
                        if let Some(sample) =
                            telemetry::accept_metrics(&app.db, agent, boot, sequence, batch)
                                .await
                                .map_err(database("Persist the telemetry sample"))?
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
                    session::CursorAdvance::Invalid => {
                        log::warn!(
                            "Agent {label} reported an invalid telemetry gap {first} to {last} after cursor {through} (boot {boot})"
                        );
                        return Err(session::gap_sequence_error());
                    }
                    session::CursorAdvance::Replayed => {}
                    session::CursorAdvance::Advance(range) => {
                        telemetry::record_gap(&app.db, agent, boot, *range.start(), last)
                            .await
                            .map_err(database("Persist the telemetry gap"))?;
                        log::warn!(
                            "Agent {label} reported a telemetry gap (boot {boot}, sequences {} to {last})",
                            range.start()
                        );
                        through = last;
                    }
                }
                acknowledge(sender, boot, through)?;
            }
            Some(AgentPayload::ActivityHistory(history)) => {
                if history.result.is_none() {
                    log::warn!(
                        "Agent {label} could not read activity history (request {:?})",
                        Uuid::parse_str(&history.request_id).ok()
                    );
                }
                app.gateway.finish_activity(agent, history).await;
            }
            Some(AgentPayload::HostProcessPage(page)) => {
                if page.failed {
                    log::warn!(
                        "Agent {label} could not read host processes page {} (request {:?})",
                        page.page,
                        Uuid::parse_str(&page.request_id).ok()
                    );
                }
                app.gateway.finish_host_processes(agent, page);
            }
            Some(AgentPayload::Inventory(value)) => {
                app.gateway.record_inventory(agent, value);
            }
            Some(AgentPayload::DockerPruneResult(result)) => {
                crate::prune::record_result(&app.db, agent, &result)
                    .await
                    .map_err(database("Store the Docker prune result"))?;
                app.gateway.finish_prune(agent, result);
            }
            Some(AgentPayload::Operation(value)) => {
                crate::operations::record_result(&app.db, &app.gateway, agent, label, value)
                    .await
                    .map_err(database("Store the Docker operation event"))?
            }
            Some(AgentPayload::MetricHistory(chunk)) => {
                if let Some((id, sender)) = history_sender {
                    if chunk.failed {
                        log::warn!("Agent {label} could not read metric history for request {id}");
                    }
                    match tokio::time::timeout(Duration::from_secs(1), sender.send(chunk)).await {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => log::debug!(
                            "Metric history reader closed for agent {label}, request {id}: {error}"
                        ),
                        Err(error) => {
                            // A missing chunk makes the response incomplete.
                            log::warn!(
                                "Metric history queue for agent {label}, request {id} stayed full for 1 second: {error}"
                            );
                            app.gateway.finish_history(agent, id);
                        }
                    }
                }
            }
            Some(AgentPayload::Log(value)) => {
                if let Some(wire::container_log_event::Event::End(end)) = &value.event
                    && let Some(error) = &end.error
                {
                    log::warn!(
                        "Agent {label} ended Docker log stream {:?}: {}",
                        Uuid::parse_str(&value.stream_id).ok(),
                        logging::docker_error(error)
                    );
                }
                app.gateway.accept_log(agent, value);
            }
            Some(AgentPayload::ImageCheck(result)) => {
                if let Some(error) = &result.error {
                    log::warn!(
                        "Docker image check failed on agent {label} for container {} (request {:?}): {}",
                        crate::docker::container_label(&app.gateway, agent, &result.docker_id),
                        Uuid::parse_str(&result.request_id).ok(),
                        logging::docker_error(error)
                    );
                }
                app.gateway.finish_image_check(agent, result);
            }
            Some(AgentPayload::VulnerabilityChunk(chunk)) => {
                app.gateway.accept_vulnerability_chunk(agent, chunk).await;
            }
            Some(AgentPayload::UptimeResult(result)) if supports_uptime && result.sequence > 0 => {
                if result.sequence > uptime_ack {
                    let sequence = result.sequence;
                    crate::monitor::accept(&app.db, agent, result, Utc::now())
                        .await
                        .map_err(database("Store the uptime result"))?;
                    uptime_ack = sequence;
                }
                send(
                    sender,
                    ServerPayload::UptimeAck(wire::UptimeAck {
                        through_sequence: uptime_ack,
                    }),
                )?;
            }
            Some(AgentPayload::Heartbeat(heartbeat)) => {
                app.gateway
                    .record_events_revision(agent, heartbeat.server_events_revision);
                app.gateway
                    .record_connections_revision(agent, heartbeat.connections_revision);
                if let Some(data) = heartbeat.agent_data
                    && data.metrics.is_some()
                    && app.gateway.reports_agent_data(agent)
                {
                    let snapshot = nodeye_monitoring::activity::agent_data_snapshot(data);
                    if let Err(error) =
                        super::cache_agent_data(&app.db, agent, token_hash, snapshot).await
                    {
                        log::warn!("Could not cache data for agent {agent}: {error}");
                    }
                }
                if let Some(notice) = heartbeat.login {
                    crate::alerts::login(&app.db, agent, &notice)
                        .await
                        .map_err(database("Record successful login"))?;
                    send(sender, ServerPayload::LoginAck(notice.id))?;
                }
            }
            Some(_) => return Err(Status::invalid_argument("unsupported frame")),
            None => return Ok(()),
        }
    }
}
