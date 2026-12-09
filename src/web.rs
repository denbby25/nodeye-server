mod views;
mod widget_snapshot;

pub(crate) use views::LiveSnapshots;
use views::{LiveView, View, server_options, snapshot};

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Router,
    extract::{
        ConnectInfo, MatchedPath, State, WebSocketUpgrade,
        ws::{CloseFrame, Message, WebSocket},
    },
    http::{HeaderMap, Method},
    middleware::Next,
    response::Response,
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::{
    App, alerts,
    audit::{self, Actor},
    auth::{self, Problem},
    charts::{self, Range},
    client_ip, docker, enrollment, monitor,
    operations::{self, Action, OperationActor},
    prune, settings,
};

const MAX_COMMAND_BYTES: usize = 160 * 1024;

pub fn routes() -> Router<App> {
    Router::new().route("/api/v1/live", get(upgrade))
}

pub(crate) async fn log_http(request: axum::extract::Request, next: Next) -> Response {
    let path = request.uri().path();
    if path != "/health" && !path.starts_with("/api/") {
        return next.run(request).await;
    }
    let started = Instant::now();
    let method = match *request.method() {
        Method::GET => "GET",
        Method::HEAD => "HEAD",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::PATCH => "PATCH",
        Method::DELETE => "DELETE",
        _ => "OTHER",
    };
    let route = request.extensions().get::<MatchedPath>().cloned();
    let route = route.as_ref().map_or("<unmatched>", MatchedPath::as_str);
    let response = next.run(request).await;
    let status = response.status();
    let level = if status.is_server_error() {
        log::Level::Error
    } else if status.is_client_error() {
        log::Level::Warn
    } else if route == "/health" {
        return response;
    } else if route == "/api/v1/session" && method == "GET" {
        log::Level::Debug
    } else {
        log::Level::Info
    };
    log::log!(
        level,
        "HTTP {method} {route} -> {} in {} ms",
        status.as_u16(),
        started.elapsed().as_millis()
    );
    response
}

async fn upgrade(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, Problem> {
    let ip = client_ip::resolve(peer.ip(), &headers, &app.config.cloudflare_ranges);
    if !app.socket_limits.allow(ip) {
        return Err(Problem::LIMITED);
    }
    let hash = auth::credential(&app, &headers).ok_or(Problem::UNAUTHORIZED)?;
    auth::operator(&app.db, &hash)
        .await?
        .ok_or(Problem::UNAUTHORIZED)?;
    let permit = app
        .sockets
        .clone()
        .try_acquire_owned()
        .map_err(|_| Problem::LIMITED)?;
    Ok(ws
        .protocols(["nodeye.v1"])
        .max_message_size(MAX_COMMAND_BYTES)
        .max_frame_size(MAX_COMMAND_BYTES)
        .max_write_buffer_size(12 * 1024 * 1024)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            serve(socket, app, ip, hash).await;
        }))
}

#[derive(Deserialize)]
struct Request {
    id: Uuid,
    #[serde(flatten)]
    command: Command,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Subscribe {
        view: View,
    },
    WidgetSnapshot,
    AlertNotifications {
        after: Option<String>,
        agent: Option<Uuid>,
        search: Option<String>,
        source: Option<alerts::Source>,
        #[serde(default)]
        mark_seen: bool,
        include_servers: Option<bool>,
    },
    SaveDockerFavorite {
        agent: Uuid,
        favorite: bool,
    },
    ChartHistory {
        agent: Uuid,
        range: Range,
        probe: Option<Uuid>,
    },
    HostProcesses {
        agent: Uuid,
        sort: crate::gateway::processes::Sort,
        page: u32,
        #[serde(default)]
        refresh: bool,
    },
    DockerInventory {
        agent: Uuid,
        kind: docker::Inventory,
    },
    PruneDocker {
        agent: Uuid,
        options: prune::PruneOptions,
    },
    PrepareServer,
    AddServer {
        name: String,
    },
    SaveServer {
        agent: Uuid,
        name: String,
    },
    ReplaceEnrollmentToken {
        agent: Uuid,
    },
    UpdateServer {
        agent: Uuid,
        name: String,
        enabled: bool,
        priority: Option<i32>,
    },
    RemoveServer {
        agent: Uuid,
    },
    SaveProbe(Box<monitor::Edit>),
    SetProbeEnabled {
        probe: Uuid,
        enabled: bool,
    },
    SetProbesEnabled {
        probes: Vec<Uuid>,
        enabled: bool,
    },
    UptimeDockerTargets {
        agent: Uuid,
    },
    UptimeChart {
        probe: Uuid,
        range: crate::uptime_history::Range,
    },
    ClearUptimeEvents {
        probe: Option<Uuid>,
    },
    RemoveProbe {
        probe: Uuid,
    },
    AlertSettings,
    SaveAlertSettings {
        settings: alerts::Settings,
    },
    TimeZones,
    AuditLog {
        filters: audit::Filters,
    },
    SaveGeneral {
        settings: settings::General,
    },
    SaveAutoUpdates {
        agent: Uuid,
        settings: settings::AutoUpdates,
    },
    SaveServerUrl {
        url: String,
    },
    OpenLogs {
        agent: Uuid,
        container: String,
        stream: Uuid,
    },
    CloseLogs {
        stream: Uuid,
    },
    PullImage {
        agent: Uuid,
        image: String,
        tag: String,
    },
    OperationStatus {
        ids: Vec<Uuid>,
    },
    WatchOperation {
        operation: Uuid,
    },
    CloseOperation {
        operation: Uuid,
    },
    ContainerAction {
        agent: Uuid,
        container: String,
        action: Action,
    },
}

impl Command {
    fn name(&self) -> &'static str {
        match self {
            Self::Subscribe { .. } => "subscribe",
            Self::WidgetSnapshot => "widget_snapshot",
            Self::AlertNotifications { .. } => "alert_notifications",
            Self::SaveDockerFavorite { .. } => "save_docker_favorite",
            Self::ChartHistory { .. } => "chart_history",
            Self::HostProcesses { .. } => "host_processes",
            Self::DockerInventory { .. } => "docker_inventory",
            Self::PruneDocker { .. } => "prune_docker",
            Self::PrepareServer => "prepare_server",
            Self::AddServer { .. } => "add_server",
            Self::SaveServer { .. } => "save_server",
            Self::ReplaceEnrollmentToken { .. } => "replace_enrollment_token",
            Self::UpdateServer { .. } => "update_server",
            Self::RemoveServer { .. } => "remove_server",
            Self::SaveProbe(_) => "save_probe",
            Self::SetProbeEnabled { .. } => "set_probe_enabled",
            Self::SetProbesEnabled { .. } => "set_probes_enabled",
            Self::UptimeDockerTargets { .. } => "uptime_docker_targets",
            Self::UptimeChart { .. } => "uptime_chart",
            Self::ClearUptimeEvents { .. } => "clear_uptime_events",
            Self::RemoveProbe { .. } => "remove_probe",
            Self::AlertSettings => "alert_settings",
            Self::SaveAlertSettings { .. } => "save_alert_settings",
            Self::TimeZones => "time_zones",
            Self::AuditLog { .. } => "audit_log",
            Self::SaveGeneral { .. } => "save_general",
            Self::SaveAutoUpdates { .. } => "save_auto_updates",
            Self::SaveServerUrl { .. } => "save_server_url",
            Self::OpenLogs { .. } => "open_logs",
            Self::CloseLogs { .. } => "close_logs",
            Self::PullImage { .. } => "pull_image",
            Self::OperationStatus { .. } => "operation_status",
            Self::WatchOperation { .. } => "watch_operation",
            Self::CloseOperation { .. } => "close_operation",
            Self::ContainerAction { .. } => "container_action",
        }
    }
}

struct CommandLog {
    id: Uuid,
    name: &'static str,
    started: Instant,
}

struct Connection {
    view: Option<(Uuid, Arc<LiveView>)>,
    logs: Vec<LogSubscription>,
    operations: Vec<Uuid>,
    events: mpsc::Sender<Value>,
}

struct LogSubscription {
    agent: Uuid,
    stream: Uuid,
    requested: Uuid,
}

impl LogSubscription {
    fn matches(&self, id: Uuid) -> bool {
        self.stream == id || self.requested == id
    }
}

async fn serve(mut socket: WebSocket, app: App, ip: IpAddr, hash: [u8; 32]) {
    let authorize = || async {
        auth::operator(&app.db, &hash)
            .await
            .map(|operator| operator.map(|operator| operator.name))
    };
    let socket_id = Uuid::new_v4();
    log::debug!("WebSocket {socket_id} opened");
    let (sender, mut events) = mpsc::channel(64);
    let mut connection = Connection {
        view: None,
        logs: Vec::new(),
        operations: Vec::new(),
        events: sender,
    };
    let mut processes = tokio::task::JoinSet::new();
    let mut history = tokio::task::JoinSet::new();
    let mut prunes = tokio::task::JoinSet::new();
    let mut ticks = tokio::time::interval(Duration::from_secs(1));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut budget = 24;
    let mut heartbeat = 0;
    let mut last_received = tokio::time::Instant::now();
    loop {
        let event = tokio::select! {
            _ = ticks.tick() => {
                heartbeat += 1;
                budget = 24;
                match authorize().await {
                    Ok(Some(_)) => {}
                    Ok(None) => {
                        let _ = write(&mut socket, Message::Close(Some(CloseFrame { code:4401, reason:"Session expired".into() }))).await;
                        break;
                    }
                    Err(_) => break,
                }
                if heartbeat % 20 == 0
                    && (last_received.elapsed() > Duration::from_secs(45)
                        || write(&mut socket, Message::Ping(Vec::new().into())).await.is_err())
                {
                    break;
                }
                if let Some((id, view)) = &connection.view {
                    match view.refresh(&app).await {
                        Ok(data) => {
                            let message = format!(r#"{{"type":"snapshot","subscription":"{id}","data":{data}}}"#);
                            if write(&mut socket, Message::Text(message.into())).await.is_err() {
                                log::debug!("WebSocket {socket_id} write failed or timed out");
                                break;
                            }
                            None
                        }
                        Err(error) => Some(json!({"type":"snapshot.error","subscription":id,"code":error.1,"message":error.2})),
                    }
                } else { None }
            }
            Some(Ok((id, result))) = processes.join_next(), if !processes.is_empty() => {
                Some(reply(id, result))
            }
            Some(Ok((id, result))) = history.join_next(), if !history.is_empty() => {
                Some(reply(id, result))
            }
            Some(Ok((id, result))) = prunes.join_next(), if !prunes.is_empty() => {
                Some(reply(id, result))
            }
            Some(event) = events.recv() => {
                if event["type"] == "log.end"
                    && let Some(id) = event["stream"].as_str().and_then(|id| Uuid::parse_str(id).ok())
                {
                    connection.logs.retain(|log| log.stream != id);
                }
                release_operation(&mut connection.operations, &event);
                Some(event)
            }
            message = socket.recv() => {
                last_received = tokio::time::Instant::now();
                if budget == 0 {
                    log::warn!("WebSocket {socket_id} exceeded its message rate");
                    break;
                }
                budget -= 1;
                match message {
                    Some(Ok(Message::Text(text))) => Some(match serde_json::from_str::<Request>(&text) {
                        Ok(request) => {
                            let id = request.id;
                            let command = CommandLog {
                                id,
                                name: request.command.name(),
                                started: Instant::now(),
                            };
                            match authorize().await {
                                Ok(Some(name)) => {
                                    if let Command::ChartHistory { agent, range, probe } = request.command {
                                        if history.is_empty() {
                                            let app = app.clone();
                                            history.spawn(async move {
                                                let result = charts::history(&app, agent, range, probe).await;
                                                command.log(result.as_ref().err());
                                                (id, result)
                                            });
                                            continue;
                                        }
                                        command_reply(command, Err(Problem::LIMITED))
                                    } else if let Command::HostProcesses { agent, sort, page, refresh } = request.command {
                                        if processes.is_empty() {
                                            let app = app.clone();
                                            processes.spawn(async move {
                                                let result = crate::gateway::processes::list(&app, agent, sort, page, refresh).await;
                                                command.log(result.as_ref().err());
                                                (id, result)
                                            });
                                            continue;
                                        }
                                        command_reply(command, Err(Problem::LIMITED))
                                    } else if let Command::PruneDocker { agent, options } = request.command {
                                        if prunes.is_empty() {
                                            let app = app.clone();
                                            prunes.spawn(async move {
                                                let result = prune::run(&app, Actor::new(&name, ip), agent, id, options).await;
                                                command.log(result.as_ref().err());
                                                (id, result)
                                            });
                                            continue;
                                        }
                                        command_reply(command, Err(Problem::LIMITED))
                                    } else {
                                        command_reply(command, execute(&app, Actor::new(&name, ip), &mut connection, socket_id, request).await)
                                    }
                                },
                                operator => {
                                    let problem = operator.err().unwrap_or(Problem::UNAUTHORIZED);
                                    command.log(Some(&problem));
                                    let _ = write(&mut socket, Message::Close(Some(CloseFrame { code:4401, reason:"Session expired".into() }))).await;
                                    break;
                                }
                            }
                        }
                        Err(_) => {
                            log::debug!("WebSocket {socket_id} received an invalid command");
                            json!({"type":"error","code":"invalid_request","message":"Expected a request with a UUID and a valid operation."})
                        }
                    }),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => None,
                    Some(Err(_)) => {
                        log::debug!("WebSocket {socket_id} read failed");
                        break;
                    }
                    _ => break,
                }
            },
        };
        if let Some(event) = event
            && write(&mut socket, Message::Text(event.to_string().into()))
                .await
                .is_err()
        {
            log::debug!("WebSocket {socket_id} write failed or timed out");
            break;
        }
    }
    prunes.detach_all();
    for log in connection.logs {
        app.gateway.close_logs(log.agent, log.stream);
    }
    for operation in connection.operations {
        app.gateway.close_operation(operation, socket_id);
    }
    log::debug!("WebSocket {socket_id} closed");
}

fn release_operation(operations: &mut Vec<Uuid>, event: &Value) {
    if event["type"] != "operation.end" {
        return;
    }
    if let Some(id) = event["operation"]
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
    {
        operations.retain(|operation| *operation != id);
    }
}

impl CommandLog {
    fn log(&self, problem: Option<&Problem>) {
        let Self { id, name, started } = self;
        let elapsed = started.elapsed().as_millis();
        if let Some(problem) = problem {
            let level = if problem.0.is_server_error() {
                log::Level::Error
            } else {
                log::Level::Warn
            };
            log::log!(
                level,
                "WebSocket {name} {id} failed ({}) in {elapsed} ms",
                problem.1
            );
        } else if *name == "operation_status" {
            log::debug!("WebSocket {name} {id} completed in {elapsed} ms");
        } else {
            log::info!("WebSocket {name} {id} completed in {elapsed} ms");
        }
    }
}

fn command_reply(command: CommandLog, result: Result<Value, Problem>) -> Value {
    command.log(result.as_ref().err());
    reply(command.id, result)
}

fn reply(id: Uuid, result: Result<Value, Problem>) -> Value {
    match result {
        Ok(data) => json!({"type":"reply","id":id,"ok":true,"data":data}),
        Err(error) => json!({"type":"reply","id":id,"ok":false,"code":error.1,"message":error.2}),
    }
}

async fn write(socket: &mut WebSocket, message: Message) -> Result<(), ()> {
    tokio::time::timeout(Duration::from_secs(3), socket.send(message))
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
}

async fn execute(
    app: &App,
    actor: Actor<'_>,
    connection: &mut Connection,
    socket_id: Uuid,
    request: Request,
) -> Result<Value, Problem> {
    match request.command {
        Command::Subscribe { view } => {
            let entering_alerts = matches!(&view, View::Alerts { .. })
                && !connection
                    .view
                    .as_ref()
                    .is_some_and(|(_, old)| matches!(&old.view, View::Alerts { .. }));
            connection.view = None;
            let mut data = snapshot(app, &view).await?;
            if entering_alerts {
                alerts::mark_seen(&app.db, data["latest_alert_id"].as_i64()).await?;
                data["unread_alerts"] = json!(0);
            }
            connection.view = Some((request.id, app.live_snapshots.subscribe(view)));
            Ok(data)
        }
        Command::WidgetSnapshot => widget_snapshot::read(app).await,
        Command::AlertNotifications {
            after,
            agent,
            search,
            source,
            mark_seen,
            include_servers,
        } => {
            let servers = if include_servers.unwrap_or(after.is_none()) {
                Some(server_options(app, None).await?)
            } else {
                None
            };
            let filters = alerts::Filters {
                search,
                source,
                after,
            };
            let mut page = alerts::notifications(&app.db, agent, &filters, mark_seen).await?;
            if let Some(servers) = servers {
                page["server_options"] = json!(servers);
            }
            Ok(page)
        }
        Command::SaveDockerFavorite { agent, favorite } => {
            settings::save_docker_favorite(&app.db, actor, agent, favorite).await
        }
        Command::ChartHistory {
            agent,
            range,
            probe,
        } => charts::history(app, agent, range, probe).await,
        Command::HostProcesses {
            agent,
            sort,
            page,
            refresh,
        } => crate::gateway::processes::list(app, agent, sort, page, refresh).await,
        Command::DockerInventory { agent, kind } => docker::inventory(app, agent, kind).await,
        Command::PruneDocker { agent, options } => {
            prune::run(app, actor, agent, request.id, options).await
        }
        Command::PrepareServer => {
            enrollment::create(
                &app.db,
                &app.config.default_server_url,
                actor,
                request.id,
                None,
            )
            .await
        }
        Command::AddServer { name } => {
            enrollment::create(
                &app.db,
                &app.config.default_server_url,
                actor,
                request.id,
                Some(&name),
            )
            .await
        }
        Command::SaveServer { agent, name } => {
            enrollment::activate(&app.db, actor, agent, &name).await
        }
        Command::ReplaceEnrollmentToken { agent } => {
            enrollment::replace_enrollment_token(app, actor, agent).await
        }
        Command::UpdateServer {
            agent,
            name,
            enabled,
            priority,
        } => enrollment::update(app, actor, agent, &name, enabled, priority).await,
        Command::RemoveServer { agent } => enrollment::remove(app, actor, agent).await,
        Command::SaveProbe(edit) => monitor::save(app, actor, request.id, *edit).await,
        Command::SetProbeEnabled { probe, enabled } => {
            monitor::set_enabled(app, actor, &[probe], enabled).await
        }
        Command::SetProbesEnabled { probes, enabled } => {
            monitor::set_enabled(app, actor, &probes, enabled).await
        }
        Command::UptimeDockerTargets { agent } => Ok(json!(monitor::docker_targets(app, agent)?)),
        Command::UptimeChart { probe, range } => {
            crate::uptime_history::chart(&app.db, probe, range).await
        }
        Command::ClearUptimeEvents { probe } => {
            crate::uptime_history::clear(&app.db, actor, probe).await
        }
        Command::RemoveProbe { probe } => monitor::remove(&app.db, actor, probe).await,
        Command::AlertSettings => Ok(json!(alerts::settings(&app.db).await?)),
        Command::SaveAlertSettings { settings } => alerts::save(&app.db, actor, settings).await,
        Command::AuditLog { filters } => audit::list(&app.db, filters).await,
        Command::TimeZones => Ok(json!(settings::time_zones().collect::<Vec<_>>())),
        Command::SaveGeneral { settings } => settings::save_general(app, actor, settings).await,
        Command::SaveAutoUpdates { agent, settings } => {
            settings::save_auto_updates(app, actor, agent, settings).await
        }
        Command::SaveServerUrl { url } => enrollment::save_server_url(app, actor, &url).await,
        Command::OpenLogs {
            agent,
            container,
            stream,
        } => {
            if connection.logs.len() >= 2 || connection.logs.iter().any(|log| log.matches(stream)) {
                return Err(Problem::LIMITED);
            }
            operations::target(app, &app.db, agent, &container).await?;
            let stream_id = Uuid::new_v4();
            // The server chooses the actual stream ID to isolate logs between sockets.
            app.gateway
                .open_logs(agent, stream_id, container, connection.events.clone())?;
            connection.logs.push(LogSubscription {
                agent,
                stream: stream_id,
                requested: stream,
            });
            Ok(json!({"stream":stream_id}))
        }
        Command::CloseLogs { stream } => {
            // The client can cancel before receiving the server-assigned stream ID.
            if let Some(index) = connection.logs.iter().position(|log| log.matches(stream)) {
                let log = connection.logs.swap_remove(index);
                app.gateway.close_logs(log.agent, log.stream);
            }
            Ok(Value::Null)
        }
        Command::PullImage { agent, image, tag } => {
            let (target, reference) = docker::image_update_target(app, agent, &image, &tag).await?;
            operations::operation(
                app,
                OperationActor::Operator(actor),
                request.id,
                agent,
                target,
                Action::PullImage(reference),
            )
            .await
        }
        Command::OperationStatus { ids } => operations::operation_status(app, ids).await,
        Command::WatchOperation { operation } => {
            if !connection.operations.contains(&operation) {
                if connection.operations.len() >= 8 {
                    return Err(Problem::LIMITED);
                }
                operations::watching(app, operation).await?;
                if !app
                    .gateway
                    .watch_operation(operation, socket_id, connection.events.clone())
                {
                    return Err(Problem::LIMITED);
                }
                connection.operations.push(operation);
            }
            Ok(Value::Null)
        }
        Command::CloseOperation { operation } => {
            connection.operations.retain(|id| *id != operation);
            app.gateway.close_operation(operation, socket_id);
            Ok(Value::Null)
        }
        Command::ContainerAction {
            agent,
            container,
            action,
        } => {
            operations::operation(
                app,
                OperationActor::Operator(actor),
                request.id,
                agent,
                container,
                action,
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn operation_end_releases_the_subscription() {
        let id = Uuid::new_v4();
        let mut operations = vec![id];
        release_operation(
            &mut operations,
            &json!({"type":"operation.chunk","operation":id,"text":"line"}),
        );
        assert_eq!(operations, vec![id]);
        release_operation(
            &mut operations,
            &json!({"type":"operation.end","operation":id,"state":"succeeded","message":null}),
        );
        assert!(operations.is_empty());
    }
}
