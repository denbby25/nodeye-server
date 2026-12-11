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
    Router,
    extract::{
        ConnectInfo, MatchedPath, OriginalUri, State, WebSocketUpgrade,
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
    charts, client_ip, docker, enrollment, monitor,
    operations::{self, Action, OperationActor},
    prune, settings,
};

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
    name: &'static str,
    started: Instant,
}

struct Connection {
    view: Option<(Uuid, Arc<LiveView>)>,
    mobile: bool,
    subscriptions: SocketSubscriptions,
}

impl Connection {
    fn chart_fields(&self) -> Fields {
        Fields::for_mobile_view(
            self.view
                .as_ref()
                .and_then(|(_, view)| view.mobile.then_some(&view.view)),
        )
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
    let mut history = tokio::task::JoinSet::new();
    let mut parallel_history = false;
    let (history_chunks, mut chunks) = mpsc::channel::<Value>(4);
    let mut prunes = tokio::task::JoinSet::new();
    let mut ticks = tokio::time::interval(Duration::from_secs(1));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut budget = 24;
    let mut heartbeat = 0;
    let mut last_received = tokio::time::Instant::now();
    'connection: loop {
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
                    match view.refresh(snapshot(&app, &view.view, view.mobile)).await {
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
            Some(chunk) = chunks.recv() => Some(chunk),
            Some(Ok((id, result))) = history.join_next(), if !history.is_empty() => {
                // Deliver queued chunks before the reply closes the request on the client.
                while let Ok(chunk) = chunks.try_recv() {
                    if write(&mut socket, Message::Text(chunk.to_string().into())).await.is_err() {
                        break 'connection;
                    }
                }
                Some(reply(id, result))
            }
            Some(Ok((id, result))) = prunes.join_next(), if !prunes.is_empty() => {
                Some(reply(id, result))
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
                    Some(Ok(Message::Text(text))) => Some(match serde_json::from_str::<Request>(&text).ok().filter(|request| {
                        !matches!(request.command, Operation::Monitoring(Command::Subscribe { view: View::Plans }))
                    }) {
                        Some(request) => {
                            let id = request.id;
                            let command = CommandLog {
                                id,
                                name: match &request.command {
                                    Operation::Monitoring(command) => command.name(),
                                    Operation::Local(command) => command.name(),
                                },
                                started: Instant::now(),
                            };
                            match authorize().await {
                                Ok(Some(name)) => {
                                    if let Operation::Monitoring(Command::ChartHistory(query)) = request.command {
                                        let fields = connection.chart_fields();
                                        let limit = if fields == Fields::Host && query.chart.is_some() {
                                            app.gateway.history_concurrency(query.agent)
                                        } else {
                                            1
                                        };
                                        if history.is_empty() || (parallel_history && history.len() < limit) {
                                            parallel_history = limit > 1;
                                            let app = app.clone();
                                            let progress = query.progress.then(|| HistoryProgress::new(id, history_chunks.clone()));
                                            history.spawn(async move {
                                                let result = charts::history(&app, query, fields, progress).await;
                                                command.log(result.as_ref().err());
                                                (id, result)
                                            });
                                            continue;
                                        }
                                        command_reply(command, Err(Problem::LIMITED))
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
                                    } else if let Operation::Monitoring(Command::HostProcesses { agent, sort, page, refresh }) = request.command {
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
                                    } else if let Operation::Monitoring(Command::PruneDocker { agent, options }) = request.command {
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
                                        command_reply(command, execute(&app, Actor::new(&name, ip), &mut connection, request).await)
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
                        None => {
                            log::debug!("WebSocket {socket_id} received an invalid command");
                            commands::invalid_request()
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
    drop(connection);
    log::debug!("WebSocket {socket_id} closed");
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
    commands::reply(id, result.map_err(|error| (error.1, error.2)))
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
            }
            connection.view = Some((request.id, app.live_snapshots.subscribe(view, mobile)));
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
        Command::ChartHistory(query) => {
            charts::history(app, query, connection.chart_fields(), None).await
        }
        Command::ActivityHistory { agent, query } => {
            crate::gateway::processes::activity(app, agent, query).await
        }
        Command::HostProcesses {
            agent,
            sort,
            page,
            refresh,
        } => crate::gateway::processes::list(app, agent, sort, page, refresh).await,
        Command::DockerInventory { agent, kind } => {
            docker::inventory(app, agent, kind, connection.mobile).await
        }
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
        Command::TimeZones => Ok(json!(settings::time_zones().collect::<Vec<_>>())),
        Command::SaveAutoUpdates { agent, settings } => {
            settings::save_auto_updates(app, actor, agent, settings).await
        }
        Command::OpenLogs {
            agent,
            container,
            stream,
        } => {
            connection
                .subscriptions
                .open_log(
                    agent,
                    &container,
                    stream,
                    operations::target(app, &app.db, agent, &container),
                )
                .await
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
