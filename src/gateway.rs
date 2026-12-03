pub(crate) mod processes;
mod service;
mod telemetry;
mod traffic;

use traffic::GrpcTraffic;
pub use traffic::{AgentResponseStream, GrpcTrafficTotals};

pub(crate) use service::service;
use telemetry::{inventory, metric_data, when};

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};

use prost_types::Timestamp;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot, watch};
use tonic::Status;
use uuid::Uuid;

use crate::{
    auth::Problem,
    protocol::{self as wire, ServerFrame, server_frame::Payload as ServerPayload},
};

const MAX_HISTORY_SAMPLES: usize = 120;
const HISTORY_RESPONSE_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Default)]
pub struct Gateway {
    agents: Mutex<HashMap<Uuid, Link>>,
    logs: Mutex<HashMap<(Uuid, Uuid), mpsc::Sender<Value>>>,
    image_checks: Mutex<HashMap<(Uuid, Uuid), oneshot::Sender<wire::ImageCheckResult>>>,
}

struct PendingHistory {
    id: Uuid,
    sender: mpsc::Sender<wire::MetricHistoryChunk>,
    remaining_chunks: usize,
}

struct HistoryRead<'a> {
    gateway: &'a Gateway,
    agent: Uuid,
    id: Uuid,
}

impl Drop for HistoryRead<'_> {
    fn drop(&mut self) {
        self.gateway.finish_history(self.agent, self.id);
    }
}

struct Link {
    commands: mpsc::Sender<Result<ServerFrame, Status>>,
    cancelled: watch::Sender<bool>,
    traffic: Arc<GrpcTraffic>,
    controls: bool,
    recreate: bool,
    remove_containers: bool,
    history: bool,
    history_request: Option<PendingHistory>,
    prune: bool,
    image_checks: bool,
    uptime: bool,
    uptime_push_url: Option<String>,
    host_processes: bool,
    process_name_sort: bool,
    process_reads: Arc<tokio::sync::Mutex<()>>,
    process_request: Option<(Uuid, oneshot::Sender<wire::HostProcessPage>)>,
    active_prune: Option<(Uuid, oneshot::Sender<wire::DockerPruneResult>)>,
    samples: VecDeque<Arc<Value>>,
    inventory: Option<Arc<LiveInventory>>,
}

pub struct LiveInventory {
    pub data: Value,
    pub resource_revision: Uuid,
}

impl Link {
    fn inventory(&self) -> Option<&Arc<LiveInventory>> {
        (self.samples.back()?["docker_available"] == true && !*self.cancelled.borrow())
            .then_some(self.inventory.as_ref())
            .flatten()
    }
}

impl Gateway {
    pub fn grpc_traffic(&self, id: Uuid) -> Option<GrpcTrafficTotals> {
        let agents = self.agents.lock().expect("agent registry");
        let link = agents.get(&id)?;
        (!*link.cancelled.borrow()).then(|| link.traffic.totals())
    }

    pub fn online_agent_traffic(&self, ids: &[Uuid]) -> (i32, GrpcTrafficTotals) {
        let agents = self.agents.lock().expect("agent registry");
        let mut totals = GrpcTrafficTotals::default();
        let mut count = 0;
        for id in ids {
            if let Some(link) = agents.get(id).filter(|link| !*link.cancelled.borrow()) {
                count += 1;
                let traffic = link.traffic.totals();
                totals.received_bytes =
                    totals.received_bytes.saturating_add(traffic.received_bytes);
                totals.sent_bytes = totals.sent_bytes.saturating_add(traffic.sent_bytes);
            }
        }
        (count, totals)
    }

    pub fn uptime_agents(&self) -> Vec<Uuid> {
        self.agents
            .lock()
            .expect("agent registry")
            .iter()
            .filter_map(|(id, link)| (link.uptime && !*link.cancelled.borrow()).then_some(*id))
            .collect()
    }

    pub fn uptime_push_url(&self, id: Uuid) -> Option<String> {
        self.agents
            .lock()
            .expect("agent registry")
            .get(&id)?
            .uptime_push_url
            .clone()
    }

    pub fn inventory(&self, agent: Uuid) -> Option<Arc<LiveInventory>> {
        self.agents
            .lock()
            .expect("agent registry")
            .get(&agent)?
            .inventory()
            .cloned()
    }

    pub fn known_inventory(&self, agent: Uuid) -> Option<Arc<LiveInventory>> {
        let agents = self.agents.lock().expect("agent registry");
        let link = agents.get(&agent)?;
        if *link.cancelled.borrow() {
            return None;
        }
        link.inventory.clone()
    }

    pub fn inventories(&self) -> Vec<(Uuid, Arc<LiveInventory>)> {
        self.agents
            .lock()
            .expect("agent registry")
            .iter()
            .filter_map(|(id, link)| Some((*id, link.inventory()?.clone())))
            .collect()
    }

    // SQL queries join this request parameter with persisted settings and update checks.
    pub fn container_lists(&self, agent: Option<Uuid>) -> String {
        let entries = match agent {
            Some(id) => self
                .inventory(id)
                .map(|value| (id, value))
                .into_iter()
                .collect(),
            None => self.inventories(),
        };
        let lists: HashMap<_, _> = entries
            .iter()
            .map(|(id, inventory)| (id, &inventory.data["containers"]))
            .collect();
        serde_json::to_string(&lists).expect("serializable Docker inventory")
    }

    fn record_inventory(&self, agent: Uuid, snapshot: wire::InventorySnapshot) {
        let data = inventory(snapshot);
        if let Some(link) = self.agents.lock().expect("agent registry").get_mut(&agent) {
            let resource_revision = link
                .inventory
                .as_ref()
                .filter(|last| last.data["resources"] == data["resources"])
                .map_or_else(Uuid::new_v4, |last| last.resource_revision);
            link.inventory = Some(Arc::new(LiveInventory {
                data,
                resource_revision,
            }));
        }
    }

    pub fn samples(&self, agent: Uuid) -> Vec<Arc<Value>> {
        self.agents
            .lock()
            .expect("agent registry")
            .get(&agent)
            .map(|link| link.samples.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn latest(&self, agent: Uuid) -> Option<Arc<Value>> {
        self.agents
            .lock()
            .expect("agent registry")
            .get(&agent)?
            .samples
            .back()
            .cloned()
    }

    pub fn hosts(&self, selection: Option<&[Uuid]>) -> (Vec<Uuid>, Value) {
        let hosts: Vec<_> = {
            let agents = self.agents.lock().expect("agent registry");
            if let Some(ids) = selection {
                ids.iter()
                    .filter_map(|id| Some((*id, agents.get(id)?.samples.back().cloned())))
                    .collect()
            } else {
                agents
                    .iter()
                    .map(|(id, link)| (*id, link.samples.back().cloned()))
                    .collect()
            }
        };
        let online = hosts.iter().map(|(id, _)| *id).collect();
        let metrics = Value::Object(
            hosts
                .into_iter()
                .filter_map(|(id, sample)| Some((id.to_string(), sample?["host"].clone())))
                .collect(),
        );
        (online, metrics)
    }

    pub fn hosts_matching(&self, search: &str) -> Vec<Uuid> {
        self.agents
            .lock()
            .expect("agent registry")
            .iter()
            .filter_map(|(id, link)| {
                let address_matches = link.samples.back().is_some_and(|sample| {
                    sample["host"]["addresses"][0]["address"]
                        .as_str()
                        .is_some_and(|address| address.contains(search))
                });
                let name_matches = link.inventory().is_some_and(|inventory| {
                    inventory.data["docker_host"]["name"]
                        .as_str()
                        .is_some_and(|name| name.to_lowercase().contains(search))
                });
                (address_matches || name_matches).then_some(*id)
            })
            .collect()
    }

    fn record(&self, agent: Uuid, sample: Value) {
        if let Some(link) = self.agents.lock().expect("agent registry").get_mut(&agent) {
            if link.samples.len() == 60 {
                link.samples.pop_front();
            }
            link.samples.push_back(Arc::new(sample));
        }
    }

    pub fn online(&self) -> HashSet<Uuid> {
        self.agents
            .lock()
            .expect("agent registry")
            .keys()
            .copied()
            .collect()
    }

    pub fn controls(&self, id: Uuid) -> bool {
        self.agents
            .lock()
            .expect("agent registry")
            .get(&id)
            .is_some_and(|link| link.controls)
    }

    pub fn recreate(&self, id: Uuid) -> bool {
        self.agents
            .lock()
            .expect("agent registry")
            .get(&id)
            .is_some_and(|link| link.recreate && link.controls)
    }

    pub fn remove_containers(&self, id: Uuid) -> bool {
        self.agents
            .lock()
            .expect("agent registry")
            .get(&id)
            .is_some_and(|link| link.remove_containers && link.controls)
    }

    pub fn can_check_images(&self, id: Uuid) -> bool {
        self.agents
            .lock()
            .expect("agent registry")
            .get(&id)
            .is_some_and(|link| {
                link.image_checks
                    && link
                        .samples
                        .back()
                        .is_some_and(|sample| sample["docker_available"] == true)
            })
    }

    pub async fn check_image(
        &self,
        agent: Uuid,
        docker_id: &str,
    ) -> Option<wire::ImageCheckResult> {
        if !self.can_check_images(agent) {
            return None;
        }
        let id = Uuid::new_v4();
        let (sender, receiver) = oneshot::channel();
        self.image_checks
            .lock()
            .expect("pending image checks")
            .insert((agent, id), sender);
        let request = ServerPayload::CheckImage(wire::CheckImageUpdate {
            request_id: id.to_string(),
            expected_docker_id: docker_id.to_owned(),
            deadline: Some(Timestamp::from(
                std::time::SystemTime::now() + Duration::from_secs(15),
            )),
        });
        let result = if self.send(agent, request).is_ok() {
            tokio::time::timeout(Duration::from_secs(17), receiver)
                .await
                .ok()
                .and_then(Result::ok)
        } else {
            None
        };
        self.image_checks
            .lock()
            .expect("pending image checks")
            .remove(&(agent, id));
        result.filter(|result| result.docker_id == docker_id && result.error.is_none())
    }

    fn finish_image_check(&self, agent: Uuid, result: wire::ImageCheckResult) {
        if let Ok(id) = Uuid::parse_str(&result.request_id)
            && let Some(sender) = self
                .image_checks
                .lock()
                .expect("pending image checks")
                .remove(&(agent, id))
        {
            let _ = sender.send(result);
        }
    }

    pub fn can_prune(&self, agent: Uuid) -> bool {
        self.agents
            .lock()
            .expect("agent registry")
            .get(&agent)
            .is_some_and(|link| link.prune)
    }

    pub(crate) fn start_prune(
        &self,
        agent: Uuid,
        id: Uuid,
        options: wire::DockerPrune,
    ) -> Result<oneshot::Receiver<wire::DockerPruneResult>, Problem> {
        let (sender, receiver) = oneshot::channel();
        {
            use axum::http::StatusCode;
            let mut agents = self.agents.lock().expect("agent registry");
            let link = agents.get_mut(&agent).ok_or(Problem::OFFLINE)?;
            if !link.prune {
                return Err(Problem(
                    StatusCode::CONFLICT,
                    "agent_upgrade_required",
                    "Update the agent to prune Docker.",
                ));
            }
            if link
                .active_prune
                .as_ref()
                .is_some_and(|(_, sender)| !sender.is_closed())
            {
                return Err(Problem(
                    StatusCode::CONFLICT,
                    "prune_in_progress",
                    "Docker pruning is already in progress on this server.",
                ));
            }
            if !link
                .samples
                .back()
                .is_some_and(|sample| sample["docker_available"] == true)
            {
                return Err(Problem(
                    StatusCode::CONFLICT,
                    "docker_unavailable",
                    "Docker inventory is unavailable on this server.",
                ));
            }
            link.commands
                .try_send(Ok(ServerFrame {
                    payload: Some(ServerPayload::PruneDocker(options)),
                }))
                .map_err(|_| Problem::OFFLINE)?;
            link.active_prune = Some((id, sender));
        }
        log::info!("Dispatched Docker prune {id} to agent {agent}");
        Ok(receiver)
    }

    pub(crate) async fn wait_for_prune(
        &self,
        agent: Uuid,
        id: Uuid,
        receiver: oneshot::Receiver<wire::DockerPruneResult>,
    ) -> Result<wire::DockerPruneResult, Problem> {
        if let Ok(Ok(result)) = tokio::time::timeout(Duration::from_secs(95), receiver).await {
            let completed = result.steps.iter().filter(|step| step.completed).count();
            if result.rejection.is_empty() && completed == result.steps.len() && completed > 0 {
                log::info!("Docker prune {id} on agent {agent} completed ({completed} steps)");
            } else {
                log::warn!(
                    "Docker prune {id} on agent {agent} reported {completed} completed steps"
                );
            }
            return Ok(result);
        }
        let mut agents = self.agents.lock().expect("agent registry");
        if let Some(link) = agents.get_mut(&agent)
            && link
                .active_prune
                .as_ref()
                .is_some_and(|pending| pending.0 == id)
        {
            link.active_prune = None;
        }
        drop(agents);
        log::warn!("Docker prune {id} on agent {agent} did not report a result");
        Err(crate::prune::OUTCOME_UNKNOWN)
    }

    fn finish_prune(&self, agent: Uuid, result: wire::DockerPruneResult) {
        let Ok(id) = Uuid::parse_str(&result.request_id) else {
            return;
        };
        let mut agents = self.agents.lock().expect("agent registry");
        if let Some(link) = agents.get_mut(&agent)
            && link
                .active_prune
                .as_ref()
                .is_some_and(|pending| pending.0 == id)
            && let Some((_, sender)) = link.active_prune.take()
        {
            let _ = sender.send(result);
        }
    }

    pub async fn history(
        &self,
        agent: Uuid,
        start: i64,
        end: i64,
        step: u32,
        logical_cpus: Option<u32>,
    ) -> Result<Vec<Value>, Problem> {
        let id = Uuid::new_v4();
        let (sender, mut receiver) = mpsc::channel(8);
        {
            let mut agents = self.agents.lock().expect("agent registry");
            let link = agents
                .get_mut(&agent)
                .filter(|link| !*link.cancelled.borrow())
                .ok_or(Problem::OFFLINE)?;
            if !link.history {
                return Err(Problem(
                    axum::http::StatusCode::CONFLICT,
                    "agent_upgrade_required",
                    "Update the agent to load its stored metrics.",
                ));
            }
            if link.history_request.is_some() {
                return Err(Problem(
                    axum::http::StatusCode::TOO_MANY_REQUESTS,
                    "history_busy",
                    "This agent is already loading history. Try again shortly.",
                ));
            }
            link.commands
                .try_send(Ok(ServerFrame {
                    payload: Some(ServerPayload::ReadMetricHistory(wire::ReadMetricHistory {
                        request_id: id.to_string(),
                        start_millis: start,
                        end_millis: end,
                        step_seconds: step,
                    })),
                }))
                .map_err(|_| Problem::OFFLINE)?;
            link.history_request = Some(PendingHistory {
                id,
                sender,
                remaining_chunks: MAX_HISTORY_SAMPLES + 1,
            });
        }
        let _read = HistoryRead {
            gateway: self,
            agent,
            id,
        };
        let response = tokio::time::timeout(HISTORY_RESPONSE_TIMEOUT, async {
            let mut frames = Vec::new();
            while let Some(chunk) = receiver.recv().await {
                if chunk.failed {
                    break;
                }
                if chunk.done {
                    return Some(frames);
                }
                let sample = chunk.sample?;
                let observed = when(sample.observed_at)?;
                if frames.len() >= MAX_HISTORY_SAMPLES
                    || !(start..end).contains(&observed.timestamp_millis())
                {
                    return None;
                }
                frames.push(crate::charts::frame(
                    &metric_data(sample, observed),
                    logical_cpus,
                ));
            }
            None
        })
        .await;
        if response.is_err() {
            log::warn!("Agent {agent} metric history request {id} timed out for step {step}s");
        }
        response.ok().flatten().ok_or(Problem(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "history_unavailable",
            "The agent could not load its stored metrics. Try again shortly.",
        ))
    }

    fn finish_history(&self, agent: Uuid, id: Uuid) {
        let mut agents = self.agents.lock().expect("agent registry");
        if let Some(link) = agents.get_mut(&agent)
            && link
                .history_request
                .as_ref()
                .is_some_and(|pending| pending.id == id)
        {
            link.history_request = None;
        }
    }

    fn history_sender(
        &self,
        agent: Uuid,
        chunk: &wire::MetricHistoryChunk,
    ) -> Option<(Uuid, mpsc::Sender<wire::MetricHistoryChunk>)> {
        let id = Uuid::parse_str(&chunk.request_id).ok()?;
        let mut agents = self.agents.lock().expect("agent registry");
        let pending = agents.get_mut(&agent)?.history_request.as_mut()?;
        if pending.id != id || pending.remaining_chunks == 0 || pending.sender.is_closed() {
            return None;
        }
        pending.remaining_chunks = if chunk.done || chunk.failed {
            0
        } else {
            pending.remaining_chunks - 1
        };
        Some((id, pending.sender.clone()))
    }

    pub fn disconnect(&self, id: Uuid) {
        if let Some(link) = self.agents.lock().expect("agent registry").get(&id) {
            link.cancelled.send_replace(true);
        }
    }

    pub fn send(&self, id: Uuid, payload: ServerPayload) -> Result<(), Problem> {
        self.agents
            .lock()
            .expect("agent registry")
            .get(&id)
            .ok_or(Problem::OFFLINE)?
            .commands
            .try_send(Ok(ServerFrame {
                payload: Some(payload),
            }))
            .map_err(|_| Problem::OFFLINE)
    }

    pub fn open_logs(
        &self,
        agent: Uuid,
        stream: Uuid,
        docker_id: String,
        events: mpsc::Sender<Value>,
    ) -> Result<(), Problem> {
        self.logs
            .lock()
            .expect("log registry")
            .insert((agent, stream), events);
        if let Err(error) = self.send(
            agent,
            ServerPayload::OpenLogs(wire::OpenContainerLogs {
                stream_id: stream.to_string(),
                expected_docker_id: docker_id,
                tail_lines: 100,
                follow: true,
                resume_after: None,
            }),
        ) {
            self.logs
                .lock()
                .expect("log registry")
                .remove(&(agent, stream));
            return Err(error);
        }
        Ok(())
    }

    pub fn close_logs(&self, agent: Uuid, stream: Uuid) {
        self.logs
            .lock()
            .expect("log registry")
            .remove(&(agent, stream));
        let _ = self.send(
            agent,
            ServerPayload::CloseLogs(wire::CloseContainerLogs {
                stream_id: stream.to_string(),
            }),
        );
    }

    fn log(&self, agent: Uuid, stream: Uuid, event: Value, ended: bool) {
        let mut logs = self.logs.lock().expect("log registry");
        let queued = logs
            .get(&(agent, stream))
            .map(|sender| sender.try_send(event));
        if ended || queued.as_ref().is_some_and(Result::is_err) {
            if queued.is_some() && !ended {
                // End a lagging stream and keep log pressure away from telemetry and control.
                if let Some(sender) = logs.remove(&(agent, stream)) {
                    tokio::spawn(async move {
                        let _ = tokio::time::timeout(Duration::from_secs(5), sender.send(json!({
                            "type":"log.end","stream":stream,"error":"Log consumer fell behind. Reopen logs to continue."
                        }))).await;
                    });
                }
                drop(logs);
                self.close_logs(agent, stream);
            } else {
                logs.remove(&(agent, stream));
            }
        }
    }

    fn remove(&self, agent: Uuid) {
        let mut agents = self.agents.lock().expect("agent registry");
        let mut logs = self.logs.lock().expect("log registry");
        logs.retain(|(id, stream), sender| {
            if *id != agent {
                return true;
            }
            let _ = sender
                .try_send(json!({"type":"log.end","stream":stream,"error":"Agent disconnected."}));
            false
        });
        agents.remove(&agent);
    }
}
