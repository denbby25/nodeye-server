mod views;
mod widget_snapshot;

use nodeye_monitoring::charts::{
    Fields, HISTORY_PROGRESS_CAPABILITY, HISTORY_SERIES_CAPABILITY, HistoryProgress,
};
use nodeye_monitoring::commands::{self, Command, Operation};
use nodeye_monitoring::subscriptions::{LiveView, SocketSubscriptions};
pub(crate) use views::LiveSnapshots;
use views::{View, server_options, snapshot};

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{
        ConnectInfo, FromRequest, MatchedPath, OriginalUri, State, WebSocketUpgrade,
        rejection::JsonRejection,
        ws::{CloseFrame, Message, WebSocket},
    },
    http::{HeaderMap, Method},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

use crate::{
    App, alerts,
    audit::{self, Actor},
    auth::{self, Problem},
    charts, client_ip, docker, enrollment, logging, monitor,
    operations::{self, Action, OperationActor},
    prune, settings,
};

pub fn routes() -> Router<App> {
    Router::new().route("/api/v1/live", get(upgrade))
}

#[derive(Clone)]
struct HttpFailure(String);

pub(crate) struct LoggedJson<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for LoggedJson<T> {
    type Rejection = Response;

    async fn from_request(request: axum::extract::Request, state: &S) -> Result<Self, Response> {
        Json::<T>::from_request(request, state)
            .await
            .map(|Json(value)| Self(value))
            .map_err(|error| {
                // JSON errors can quote field names and values from login or device requests.
                let diagnostic = match &error {
                    JsonRejection::JsonDataError(_) => {
                        "JSON fields do not match the request schema".to_owned()
                    }
                    JsonRejection::JsonSyntaxError(_) => "Malformed JSON request body".to_owned(),
                    _ => logging::cause(&error).to_string(),
                };
                let mut response = error.into_response();
                response.extensions_mut().insert(HttpFailure(diagnostic));
                response
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn json_rejection_diagnostics_do_not_echo_untrusted_fields() {
        let request = axum::http::Request::builder()
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(
                r#"{"private-field":"private-value"}"#,
            ))
            .unwrap();
        let response = LoggedJson::<Request>::from_request(request, &())
            .await
            .err()
            .unwrap();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            response.extensions().get::<HttpFailure>().unwrap().0,
            "JSON fields do not match the request schema"
        );
    }
}

pub(crate) async fn log_http(request: axum::extract::Request, next: Next) -> Response {
    let path = request.uri().path();
    let is_api = path == "/health" || path.starts_with("/api/");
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
    if !is_api && !status.is_server_error() {
        return response;
    }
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
    let elapsed = started.elapsed().as_millis();
    if let Some(problem) = response.extensions().get::<Problem>() {
        log::log!(
            level,
            "HTTP {method} {route} -> {} ({}) in {elapsed} ms: {}",
            status.as_u16(),
            problem.1,
            problem.diagnostic()
        );
    } else if let Some(failure) = response.extensions().get::<HttpFailure>() {
        log::log!(
            level,
            "HTTP {method} {route} -> {} in {elapsed} ms: {}",
            status.as_u16(),
            failure.0
        );
    } else {
        log::log!(
            level,
            "HTTP {method} {route} -> {} in {elapsed} ms",
            status.as_u16()
        );
    }
    response
}

async fn upgrade(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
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
    let mobile = nodeye_monitoring::views::mobile_projection(uri.query());
    Ok(ws
        .protocols(["nodeye.v1"])
        .max_message_size(commands::MAX_COMMAND_BYTES)
        .max_frame_size(commands::MAX_COMMAND_BYTES)
        .max_write_buffer_size(12 * 1024 * 1024)
        .on_failed_upgrade(|error| {
            log::warn!("WebSocket upgrade failed: {}", logging::cause(&error))
        })
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            serve(socket, app, ip, hash, mobile).await;
        }))
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum LocalCommand {
    AuditLog { filters: audit::Filters },
    SaveGeneral { settings: settings::General },
    SaveServerUrl { url: String },
}

type Request = commands::Request<LocalCommand>;

impl LocalCommand {
    fn name(&self) -> &'static str {
        match self {
            Self::AuditLog { .. } => "audit_log",
            Self::SaveGeneral { .. } => "save_general",
            Self::SaveServerUrl { .. } => "save_server_url",
        }
    }
}

struct CommandLog {
    id: Uuid,
    socket_id: Uuid,
    name: &'static str,
    started: Instant,
}

struct Connection {
    view: Option<(Uuid, Arc<LiveView>)>,
    mobile: bool,
    subscriptions: SocketSubscriptions,
}

impl Connection {
    fn chart_fields(&self, selected_series: bool) -> Fields {
        let fields = Fields::for_mobile_view(
            self.view
                .as_ref()
                .and_then(|(_, view)| (view.mobile || selected_series).then_some(&view.view)),
        );
        if self.mobile && fields == Fields::Docker {
            Fields::MobileDocker
        } else {
            fields
        }
    }
}

async fn serve(mut socket: WebSocket, app: App, ip: IpAddr, hash: [u8; 32], mobile: bool) {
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
        mobile,
        subscriptions: SocketSubscriptions::new(app.gateway.clone(), socket_id, sender),
    };
    let mut processes = tokio::task::JoinSet::new();
    let mut storage = tokio::task::JoinSet::new();
    let mut storage_id = None;
    let (storage_chunks, mut storage_events) = mpsc::channel::<Value>(16);
    let mut history = tokio::task::JoinSet::new();
    let mut parallel_history = false;
    let (history_chunks, mut chunks) = mpsc::channel::<Value>(4);
    let (history_view, _) = watch::channel(());
    let mut prunes = tokio::task::JoinSet::new();
    let mut ticks = tokio::time::interval(Duration::from_secs(1));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut budget = 24;
    let mut heartbeat = 0;
    let mut last_received = tokio::time::Instant::now();
    let mut snapshot_failure: Option<(Uuid, &'static str, String)> = None;
    'connection: loop {
        let event = tokio::select! {
            _ = ticks.tick() => {
                heartbeat += 1;
                budget = 24;
                match authorize().await {
                    Ok(Some(_)) => {}
                    Ok(None) => {
                        write(&mut socket, socket_id, "close frame", Message::Close(Some(CloseFrame { code:4401, reason:"Session expired".into() }))).await;
                        break;
                    }
                    Err(error) => {
                        log::error!("WebSocket {socket_id} session check failed: {}", error.diagnostic());
                        break;
                    }
                }
                if heartbeat % 20 == 0 {
                    if last_received.elapsed() > Duration::from_secs(45) {
                        log::warn!("WebSocket {socket_id} closed after more than 45 seconds without a frame");
                        break;
                    }
                    if !write(&mut socket, socket_id, "ping", Message::Ping(Vec::new().into())).await {
                        break;
                    }
                }
                if let Some((id, view)) = &connection.view {
                    match view.refresh(snapshot(&app, &view.view, view.mobile)).await {
                        Ok(data) => {
                            if snapshot_failure.take().is_some_and(|(failed, ..)| failed == *id) {
                                log::info!("WebSocket {socket_id} snapshot delivery resumed for subscription {id}");
                            }
                            let message = format!(r#"{{"type":"snapshot","subscription":"{id}","data":{data}}}"#);
                            if !write(&mut socket, socket_id, "snapshot", Message::Text(message.into())).await {
                                break;
                            }
                            None
                        }
                        Err(error) => {
                            let diagnostic = error.diagnostic().to_string();
                            let failure = (*id, error.1, diagnostic);
                            if snapshot_failure.as_ref() != Some(&failure) {
                                log::log!(error.log_level(), "WebSocket {socket_id} snapshot failed for subscription {id} ({}): {}", error.1, failure.2);
                                snapshot_failure = Some(failure);
                            }
                            Some(json!({"type":"snapshot.error","subscription":id,"code":error.1,"message":error.2}))
                        }
                    }
                } else { None }
            }
            Some(result) = processes.join_next(), if !processes.is_empty() => {
                task_reply(socket_id, "process query", result)
            }
            Some(chunk) = storage_events.recv() => Some(chunk),
            Some(result) = storage.join_next(), if !storage.is_empty() => {
                if let Ok((id, result)) = result && storage_id == Some(id) {
                    storage_id = None;
                    while let Ok(chunk) = storage_events.try_recv() {
                        if !write(&mut socket, socket_id, "storage chunk", Message::Text(chunk.to_string().into())).await {
                            break 'connection;
                        }
                    }
                    task_reply(socket_id, "storage read", Ok((id, result)))
                } else { None }
            }
            Some(chunk) = chunks.recv() => Some(chunk),
            Some(result) = history.join_next(), if !history.is_empty() => {
                // Deliver queued chunks before the reply closes the request on the client.
                for _ in 0..chunks.len() {
                    let Ok(chunk) = chunks.try_recv() else { break };
                    if !write(&mut socket, socket_id, "history chunk", Message::Text(chunk.to_string().into())).await {
                        break 'connection;
                    }
                }
                task_reply(socket_id, "chart history", result)
            }
            Some(result) = prunes.join_next(), if !prunes.is_empty() => {
                task_reply(socket_id, "Docker prune", result)
            }
            Some(event) = events.recv() => {
                connection.subscriptions.receive(&event);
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
                    Some(Ok(Message::Text(text))) => Some(match decode_command(socket_id, &text) {
                        Some(request) => {
                            let id = request.id;
                            let command = CommandLog {
                                id,
                                socket_id,
                                name: match &request.command {
                                    Operation::Monitoring(command) => command.name(),
                                    Operation::Local(command) => command.name(),
                                },
                                started: Instant::now(),
                            };
                            match authorize().await {
                                Ok(Some(name)) => {
                                    if let Operation::Monitoring(Command::Subscribe { view }) = &request.command
                                        && connection.view.as_ref().is_none_or(|(_, current)| &current.view != view)
                                    {
                                        history_view.send_replace(());
                                    }
                                    if let Operation::Monitoring(Command::ChartHistory(query)) = request.command {
                                        let fields = connection.chart_fields(query.chart.is_some());
                                        let limit = if query.chart.is_some() {
                                            app.gateway.history_concurrency(query.agent, fields)
                                        } else {
                                            1
                                        };
                                        if history.is_empty() || (parallel_history && history.len() < limit) {
                                            parallel_history = limit > 1;
                                            let app = app.clone();
                                            let progress = query.progress.then(|| {
                                                let progress = HistoryProgress::new(id, history_chunks.clone());
                                                if query.view_scoped_progress() {
                                                    progress.for_view(history_view.subscribe())
                                                } else {
                                                    progress
                                                }
                                            });
                                            history.spawn(async move {
                                                let result = charts::history(&app, query, fields, progress).await;
                                                command.log(result.as_ref().err());
                                                (id, result)
                                            });
                                            continue;
                                        }
                                        command_reply(command, Err(Problem::LIMITED))
                                    } else if let Operation::Monitoring(Command::ReadStorage { agent, mount, directory }) = request.command {
                                        if storage_id.is_none() {
                                            storage_id = Some(id);
                                            let app = app.clone();
                                            let sender = storage_chunks.clone();
                                            storage.spawn(async move {
                                                let result = crate::gateway::processes::storage(&app, agent, mount, directory, id, sender).await;
                                                command.log(result.as_ref().err());
                                                (id, result)
                                            });
                                            continue;
                                        }
                                        command_reply(command, Err(Problem::LIMITED))
                                    } else if let Operation::Monitoring(Command::CancelStorage { request }) = request.command {
                                        if storage_id == Some(request) {
                                            storage_id = None;
                                            storage.shutdown().await;
                                        }
                                        command_reply(command, Ok(json!({})))
                                    } else if let Operation::Monitoring(Command::ActivityHistory { agent, query }) = request.command {
                                        if processes.is_empty() {
                                            let app = app.clone();
                                            processes.spawn(async move {
                                                let result = crate::gateway::processes::activity(&app, agent, query).await;
                                                command.log(result.as_ref().err());
                                                (id, result)
                                            });
                                            continue;
                                        }
                                        command_reply(command, Err(Problem::LIMITED))
                                    } else if let Operation::Monitoring(Command::HostProcesses { agent, sort, page, refresh, search }) = request.command {
                                        if processes.is_empty() {
                                            let app = app.clone();
                                            processes.spawn(async move {
                                                let result = crate::gateway::processes::list(&app, agent, sort, page, refresh, search).await;
                                                command.log(result.as_ref().err());
                                                (id, result)
                                            });
                                            continue;
                                        }
                                        command_reply(command, Err(Problem::LIMITED))
                                    } else if let Operation::Monitoring(pruning @ (Command::PruneDocker { agent, .. } | Command::PruneAgentData { agent, .. } | Command::ClearAgentData { agent })) = request.command {
                                        if prunes.is_empty() {
                                            let app = app.clone();
                                            prunes.spawn(async move {
                                                let result = prune::run(&app, Actor::new(&name, ip), agent, id, pruning.prune_request(id)).await;
                                                command.log(result.as_ref().err());
                                                (id, result)
                                            });
                                            continue;
                                        }
                                        command_reply(command, Err(Problem::LIMITED))
                                    } else {
                                        command_reply(command, execute(&app, Actor::new(&name, ip), &mut connection, request).await)
                                    }
                                },
                                operator => {
                                    let problem = operator.err().unwrap_or(Problem::UNAUTHORIZED);
                                    command.log(Some(&problem));
                                    write(&mut socket, socket_id, "close frame", Message::Close(Some(CloseFrame { code:4401, reason:"Session expired".into() }))).await;
                                    break;
                                }
                            }
                        }
                        None => commands::invalid_request(),
                    }),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => None,
                    Some(Err(error)) => {
                        log::warn!("WebSocket {socket_id} read failed: {}", logging::cause(&error));
                        break;
                    }
                    _ => break,
                }
            },
        };
        if let Some(event) = event
            && !write(
                &mut socket,
                socket_id,
                "event",
                Message::Text(event.to_string().into()),
            )
            .await
        {
            break;
        }
    }
    prunes.detach_all();
    drop(connection);
    log::debug!("WebSocket {socket_id} closed");
}

impl CommandLog {
    fn log(&self, problem: Option<&Problem>) {
        let Self {
            id,
            socket_id,
            name,
            started,
        } = self;
        let polling = matches!(
            *name,
            "host_processes" | "operation_status" | "chart_history" | "docker_inventory"
        );
        let Some(problem) = problem else {
            if !polling {
                let elapsed = started.elapsed().as_millis();
                log::info!("WebSocket {name} {id} completed in {elapsed} ms");
            }
            return;
        };
        if *name == "chart_history" && matches!(problem.1, "history_busy" | "rate_limited") {
            return;
        }
        let elapsed = started.elapsed().as_millis();
        log::log!(
            problem.log_level(),
            "WebSocket {socket_id} command {name} ({id}) failed ({}) in {elapsed} ms: {}",
            problem.1,
            problem.diagnostic()
        );
    }
}

fn command_reply(command: CommandLog, result: Result<Value, Problem>) -> Value {
    command.log(result.as_ref().err());
    reply(command.id, result)
}

fn reply(id: Uuid, result: Result<Value, Problem>) -> Value {
    commands::reply(id, result.map_err(|error| (error.1, error.2)))
}

fn task_reply(
    socket_id: Uuid,
    task: &str,
    result: Result<(Uuid, Result<Value, Problem>), tokio::task::JoinError>,
) -> Option<Value> {
    match result {
        Ok((id, result)) => Some(reply(id, result)),
        Err(error) => {
            log::error!("WebSocket {socket_id} {task} task failed: {error}");
            None
        }
    }
}

fn decode_command(socket_id: Uuid, text: &str) -> Option<Request> {
    match serde_json::from_str::<Request>(text) {
        Ok(request)
            if matches!(
                request.command,
                Operation::Monitoring(Command::Subscribe { view: View::Plans })
            ) =>
        {
            log::warn!("WebSocket {socket_id} rejected the hosted plans subscription");
            None
        }
        Ok(request) => Some(request),
        Err(error) => {
            // A Serde message can quote fields or values from the request.
            log::warn!(
                "WebSocket {socket_id} rejected an invalid command ({:?} at line {}, column {})",
                error.classify(),
                error.line(),
                error.column()
            );
            None
        }
    }
}

async fn write(socket: &mut WebSocket, socket_id: Uuid, frame: &str, message: Message) -> bool {
    match tokio::time::timeout(Duration::from_secs(3), socket.send(message)).await {
        Ok(Ok(())) => true,
        Ok(Err(error)) => {
            log::warn!(
                "WebSocket {socket_id} could not send {frame}: {}",
                logging::cause(&error)
            );
            false
        }
        Err(error) => {
            log::warn!("WebSocket {socket_id} could not send {frame} within 3 seconds: {error}");
            false
        }
    }
}

async fn execute(
    app: &App,
    actor: Actor<'_>,
    connection: &mut Connection,
    request: Request,
) -> Result<Value, Problem> {
    let command = match request.command {
        Operation::Monitoring(command) => command,
        Operation::Local(command) => {
            return match command {
                LocalCommand::AuditLog { filters } => audit::list(&app.db, filters).await,
                LocalCommand::SaveGeneral { settings } => {
                    settings::save_general(app, actor, settings).await
                }
                LocalCommand::SaveServerUrl { url } => {
                    enrollment::save_server_url(app, actor, &url).await
                }
            };
        }
    };
    match command {
        Command::Subscribe { view } => {
            let entering_alerts = matches!(&view, View::Alerts { .. })
                && !connection
                    .view
                    .as_ref()
                    .is_some_and(|(_, old)| matches!(&old.view, View::Alerts { .. }));
            connection.view = None;
            let mobile = connection.mobile && Fields::for_mobile_view(Some(&view)) != Fields::Full;
            let mut data = snapshot(app, &view, mobile).await?;
            if entering_alerts {
                alerts::mark_seen(&app.db, data["latest_alert_id"].as_i64()).await?;
                data["unread_alerts"] = json!(0);
            }
            if mobile {
                data[HISTORY_PROGRESS_CAPABILITY] = json!(true);
                data[HISTORY_SERIES_CAPABILITY] = json!(true);
                data[commands::INVENTORY_SEARCH_CAPABILITY] = json!(true);
            }
            connection.view = Some((request.id, app.live_snapshots.subscribe(view, mobile)));
            Ok(data)
        }
        Command::AgentDataSnapshot => views::agent_data_snapshot(&app.db, &app.gateway).await,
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
        Command::DockerCredentials => crate::registry_credentials::list(app).await,
        Command::SaveDockerCredential {
            credential,
            replace,
        } => crate::registry_credentials::save(app, actor, credential, replace).await,
        Command::RemoveDockerCredential { registry } => {
            crate::registry_credentials::remove(app, actor, &registry).await
        }
        Command::SaveDockerFavorite { agent, favorite } => {
            settings::save_docker_favorite(&app.db, actor, agent, favorite).await
        }
        Command::ChartHistory(query) => {
            let fields = connection.chart_fields(query.chart.is_some());
            charts::history(app, query, fields, None).await
        }
        Command::ReadStorage { .. } | Command::CancelStorage { .. } => Err(Problem::INVALID),
        Command::ActivityHistory { agent, query } => {
            crate::gateway::processes::activity(app, agent, query).await
        }
        Command::HostProcesses {
            agent,
            sort,
            page,
            refresh,
            search,
        } => crate::gateway::processes::list(app, agent, sort, page, refresh, search).await,
        Command::DockerInventory {
            agent,
            kind,
            search,
            pagination,
            container,
        } => {
            if matches!(kind, docker::Inventory::Containers) {
                return views::docker_container_inventory(
                    app,
                    agent,
                    connection.mobile,
                    search.as_deref(),
                    pagination,
                    container.as_deref(),
                )
                .await;
            }
            docker::inventory(
                app,
                agent,
                kind,
                connection.mobile,
                search.as_deref(),
                pagination,
            )
            .await
        }
        pruning @ (Command::PruneDocker { agent, .. }
        | Command::PruneAgentData { agent, .. }
        | Command::ClearAgentData { agent }) => {
            prune::run(
                app,
                actor,
                agent,
                request.id,
                pruning.prune_request(request.id),
            )
            .await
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
        Command::UptimeEvents { probe, before } => {
            let zone = settings::time_zone(&app.db)
                .await?
                .parse()
                .unwrap_or(chrono_tz::Tz::UTC);
            Ok(json!(
                crate::uptime_history::events(&app.db, probe, zone, before).await?
            ))
        }
        Command::ClearUptimeEvents { probe } => {
            crate::uptime_history::clear(&app.db, actor, probe).await
        }
        Command::RemoveProbe { probe } => monitor::remove(&app.db, actor, probe).await,
        Command::AlertSettings => Ok(json!(alerts::settings(&app.db).await?)),
        Command::SaveAlertSettings { settings } => alerts::save(&app.db, actor, settings).await,
        Command::Vulnerabilities {
            agent,
            scope,
            page,
            target,
            search,
        } if connection.mobile => {
            super::vulnerabilities::read(
                app,
                agent,
                scope,
                page,
                target.as_deref(),
                search.as_deref(),
            )
            .await
        }
        Command::SetVulnerabilityChecks { agent, enabled } if connection.mobile => {
            super::vulnerabilities::set_enabled(app, actor, agent, enabled).await
        }
        Command::ScanVulnerabilities { agent } if connection.mobile => {
            super::vulnerabilities::queue(&app.db, &app.gateway, agent).await
        }
        Command::Vulnerabilities { .. }
        | Command::SetVulnerabilityChecks { .. }
        | Command::ScanVulnerabilities { .. } => Err(Problem::FORBIDDEN),
        Command::TimeZones => Ok(json!(settings::time_zones().collect::<Vec<_>>())),
        Command::SaveAutoUpdates { agent, settings } => {
            settings::save_auto_updates(app, actor, agent, settings).await
        }
        Command::OpenLogs {
            agent,
            container,
            stream,
        } => {
            let mut target = None;
            let value = connection
                .subscriptions
                .open_log(agent, &container, stream, async {
                    target = Some(operations::target(app, &app.db, agent, &container).await?);
                    Ok::<_, Problem>(())
                })
                .await?;
            if let Some((server, container, _)) = target {
                log::info!(
                    "Operator {:?} opened Docker logs for container {container} on server {server} (stream {})",
                    actor.name,
                    value["stream"]
                );
            }
            Ok(value)
        }
        Command::CloseLogs { stream } => {
            connection.subscriptions.close_log(stream);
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
            connection
                .subscriptions
                .watch_operation(operation, operations::watching(app, operation))
                .await?;
            Ok(Value::Null)
        }
        Command::CloseOperation { operation } => {
            connection.subscriptions.close_operation(operation);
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
mod compatibility_tests {
    use super::*;
    use crate::{Config, gateway::Gateway, protocol as wire};
    use chrono_tz::Tz;
    use tokio::sync::{Mutex, Semaphore, watch};

    #[tokio::test]
    async fn older_mobile_requests_keep_their_list_response_formats() {
        let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO local_instance (id,name,password_hash) VALUES ('fixture','Operator','unused')",
        )
        .execute(&db)
        .await
        .unwrap();
        let agent = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO agent (id,name,token_hash,ready,last_seen_at)
             VALUES (?1,'Fixture',X'01',true,strftime('%Y-%m-%dT%H:%M:%f000Z','now'))",
        )
        .bind(agent.hyphenated())
        .execute(&db)
        .await
        .unwrap();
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
            auth_limits: Arc::new(auth::RateLimit::new(8, 45, 60)),
            grpc_limits: Arc::new(auth::RateLimit::new(30, 300, 60)),
            socket_limits: Arc::new(auth::RateLimit::new(30, 300, 60)),
            passwords: Arc::new(Semaphore::new(4)),
            sockets: Arc::new(Semaphore::new(64)),
            gateway: Arc::new(Gateway::default()),
            live_snapshots: Arc::default(),
            log_zone: watch::channel(Tz::UTC).0,
            general_settings: Arc::new(Mutex::new(())),
            registry_changed: Arc::default(),
        };
        let (sender, mut agent_requests) = mpsc::channel(4);
        app.gateway
            .register(
                agent,
                &wire::AgentHello {
                    capabilities: vec![
                        wire::Capability::HostProcesses.into(),
                        wire::Capability::ActivityHistory.into(),
                        wire::Capability::NetworkConnections.into(),
                    ],
                    ..Default::default()
                },
                sender,
                watch::channel(false).0,
                Arc::default(),
            )
            .unwrap();
        app.gateway.record(
            agent,
            json!({
                "docker_available":true,
                "observed_at":chrono::Utc::now(),
                "containers":(1..=40).map(|i| json!({
                    "id":format!("container-{i:02}"),
                    "name":format!("worker-{i:02}"),
                    "host_cpu_percent":i
                })).collect::<Vec<_>>()
            }),
        );
        app.gateway.record_inventory(
            agent,
            wire::InventorySnapshot {
                containers: vec![wire::ContainerRecord {
                    docker_id: "container-01".into(),
                    name: "legacy-container".into(),
                    ..Default::default()
                }],
                resources: Some(wire::DockerResources {
                    images: Some(wire::DockerResourceList {
                        items: (0..30)
                            .map(|id| wire::DockerResource {
                                id: format!("image-{id}"),
                                name: format!("image-{id}:latest"),
                                ..Default::default()
                            })
                            .collect(),
                        limited: false,
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let socket = Uuid::new_v4();
        let mut connection = Connection {
            view: None,
            mobile: true,
            subscriptions: SocketSubscriptions::new(
                app.gateway.clone(),
                socket,
                mpsc::channel(4).0,
            ),
        };
        let actor = Actor::new("Fixture", "127.0.0.1".parse().unwrap());
        let request = |mut input: Value| {
            input["id"] = json!(Uuid::new_v4());
            decode_command(socket, &input.to_string()).unwrap()
        };

        app.gateway.record_connections_revision(agent, Some(29));
        let detail = execute(
            &app,
            actor,
            &mut connection,
            request(json!({
                "op":"subscribe","view":{"page":"servers","agent":agent,"charts":true}
            })),
        )
        .await
        .unwrap();
        assert_eq!(detail["servers"][0]["id"], agent.to_string());
        assert_eq!(detail["connections_revision"], 29);
        let (page, ()) = tokio::join!(
            execute(
                &app,
                actor,
                &mut connection,
                request(json!({
                    "op":"activity_history","agent":agent,"query":{"kind":"network_connections","seconds":300}
                }))
            ),
            async {
                let frame = tokio::time::timeout(Duration::from_secs(3), agent_requests.recv())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap();
                let Some(wire::server_frame::Payload::ReadActivityHistory(read)) = frame.payload
                else {
                    panic!("expected a history request")
                };
                assert!(matches!(
                    read.query,
                    Some(wire::read_activity_history::Query::NetworkConnections(_))
                ));
                app.gateway
                    .finish_activity(
                        agent,
                        wire::ActivityHistory {
                            request_id: read.request_id,
                            result: Some(wire::activity_history::Result::NetworkConnections(
                                wire::NetworkConnections {
                                    collection: wire::ConnectionCollection::PermissionDenied.into(),
                                    ..Default::default()
                                },
                            )),
                        },
                    )
                    .await;
            }
        );
        assert!(
            page.unwrap()["error"]
                .as_str()
                .unwrap()
                .contains("NET_ADMIN")
        );

        let docker = execute(
            &app,
            actor,
            &mut connection,
            request(json!({
                "op":"subscribe", "view":{"page":"docker", "agent":agent}
            })),
        )
        .await
        .unwrap();
        assert_eq!(docker["containers"][0]["name"], "legacy-container");
        assert_eq!(docker[commands::INVENTORY_SEARCH_CAPABILITY], true);
        let live = execute(
            &app,
            actor,
            &mut connection,
            request(json!({
                "op":"chart_history","agent":agent,"range":"live"
            })),
        )
        .await
        .unwrap();
        let chart_rows = live["frames"][0]["containers"].as_array().unwrap();
        assert_eq!(
            chart_rows.len(),
            nodeye_monitoring::charts::DOCKER_CHART_LIMIT
        );
        assert_eq!(
            chart_rows[0],
            json!([
                "container-21",
                "worker-21",
                21.0,
                null,
                null,
                null,
                null,
                null
            ])
        );
        assert_eq!(
            docker["chart"]["containers"],
            live["frames"][0]["containers"]
        );

        let containers = execute(
            &app,
            actor,
            &mut connection,
            request(json!({
                "op":"docker_inventory", "agent":agent, "kind":"containers",
                "pagination":{"page":1}
            })),
        )
        .await
        .unwrap();
        assert_eq!(
            containers["items"][0]["usage"],
            json!({"cpu":1.0,"memory":null})
        );

        let images = execute(
            &app,
            actor,
            &mut connection,
            request(json!({
                "op":"docker_inventory", "agent":agent, "kind":"images"
            })),
        )
        .await
        .unwrap();
        assert_eq!(images["items"].as_array().unwrap().len(), 30);
        assert!(images.get("page").is_none());

        let (processes, ()) = tokio::join!(
            execute(
                &app,
                actor,
                &mut connection,
                request(json!({
                    "op":"host_processes", "agent":agent, "sort":"cpu", "page":2
                }))
            ),
            async {
                let frame = tokio::time::timeout(Duration::from_secs(3), agent_requests.recv())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap();
                let Some(wire::server_frame::Payload::ReadHostProcesses(read)) = frame.payload
                else {
                    panic!("expected a process page request");
                };
                assert!(read.search.is_empty());
                app.gateway.finish_host_processes(
                    agent,
                    wire::HostProcessPage {
                        request_id: read.request_id,
                        page: read.page,
                        page_count: 3,
                        processes: vec![wire::HostProcess {
                            pid: 42,
                            name: "fixture".into(),
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                );
            },
        );
        let processes = processes.unwrap();
        assert_eq!(processes["page"], 2);
        assert_eq!(processes["page_count"], 3);
        assert_eq!(processes["processes"][0]["pid"], 42);
    }
}
