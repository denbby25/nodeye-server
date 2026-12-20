mod alerts;
mod audit;
mod auth;
mod charts;
mod client_ip;
mod cloud;
mod database;
mod docker;
mod docker_alerts;
mod enrollment;
mod gateway;
pub use nodeye_monitoring::gateway::{AgentResponseStream, GrpcTrafficTotals};
mod image_updates;
mod logging;
mod monitor;
mod operations;
mod prune;
mod registry_credentials;
mod settings;
mod time_zone;
mod uptime_heartbeat;
mod uptime_history;
use nodeye_monitoring::uptime_settings;
mod vulnerabilities;
mod web;

pub use nodeye_monitoring::protocol;

use std::{
    env, error::Error, io, net::SocketAddr, path::PathBuf, process::ExitCode, sync::Arc,
    time::Duration,
};

use axum::{Json, Router, http::HeaderValue, routing::get};
use axum_server::{
    accept::Accept,
    tls_rustls::{RustlsAcceptor, RustlsConfig},
};
use chrono_tz::Tz;
use futures_util::{TryFutureExt, future::InspectErr};
use logging::Failure;
use serde_json::json;
use sqlx::SqlitePool;
use tokio::{
    net::TcpStream,
    signal,
    sync::{Mutex, Semaphore, watch},
};
use tower_http::{
    cors::CorsLayer,
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
};
use url::Url;

#[derive(Clone)]
struct App {
    db: SqlitePool,
    registry_key: Arc<registry_credentials::Key>,
    config: Arc<Config>,
    cloud_client: reqwest::Client,
    auth_limits: Arc<auth::RateLimit>,
    grpc_limits: Arc<auth::RateLimit>,
    socket_limits: Arc<auth::RateLimit>,
    passwords: Arc<Semaphore>,
    sockets: Arc<Semaphore>,
    gateway: Arc<gateway::Gateway>,
    storage_cache: Arc<gateway::processes::StorageCache>,
    live_snapshots: Arc<web::LiveSnapshots>,
    log_zone: watch::Sender<Tz>,
    general_settings: Arc<Mutex<()>>,
    registry_changed: Arc<tokio::sync::Notify>,
}

struct Config {
    default_server_url: String,
    cloud_origin: Url,
    cloudflare_ranges: Vec<ipnet::IpNet>,
    addr: SocketAddr,
    tls: Option<(PathBuf, PathBuf)>,
    ui: PathBuf,
}

#[derive(Clone)]
struct LoggedTls(RustlsAcceptor);

impl<S> Accept<TcpStream, S> for LoggedTls {
    type Stream = <RustlsAcceptor as Accept<TcpStream, S>>::Stream;
    type Service = S;
    type Future = InspectErr<<RustlsAcceptor as Accept<TcpStream, S>>::Future, fn(&io::Error)>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        self.0.accept(stream, service).inspect_err(|error| {
            log::warn!("TLS handshake failed: {}", logging::cause(error));
        })
    }
}

impl Config {
    fn load() -> Result<Self, Box<dyn Error + Send + Sync>> {
        let addr = env::var("NODEYE_SERVER_ADDR")
            .unwrap_or_else(|_| "127.0.0.1:4100".into())
            .parse::<SocketAddr>()
            .map_err(|error| Failure::new("Parse NODEYE_SERVER_ADDR as a socket address", error))?;
        let cloud_override = env::var("NODEYE_CLOUD_API_URL").ok();
        let cloud_origin = cloud::origin(cloud_override.as_deref())?;
        let allow_http = match env::var("NODEYE_SERVER_INSECURE_LOCAL").as_deref() {
            Ok("true") => true,
            Err(env::VarError::NotPresent) => addr.ip().is_loopback(),
            _ => false,
        };
        let tls = match (
            env::var("NODEYE_SERVER_TLS_CERT").ok(),
            env::var("NODEYE_SERVER_TLS_KEY").ok(),
        ) {
            (Some(cert), Some(key)) => Some((cert.into(), key.into())),
            (Some(_), None) => {
                return Err("NODEYE_SERVER_TLS_KEY is required with NODEYE_SERVER_TLS_CERT".into());
            }
            (None, Some(_)) => {
                return Err("NODEYE_SERVER_TLS_CERT is required with NODEYE_SERVER_TLS_KEY".into());
            }
            (None, None) if allow_http => None,
            (None, None) => {
                return Err(
                    "HTTP requires NODEYE_SERVER_INSECURE_LOCAL=true or both TLS certificate variables"
                        .into(),
                );
            }
        };
        let default_server_url =
            format!("{}://{addr}", if tls.is_some() { "https" } else { "http" });
        Ok(Self {
            default_server_url,
            cloud_origin,
            cloudflare_ranges: client_ip::cloudflare_ranges()?,
            addr,
            tls,
            ui: env::var("NODEYE_SERVER_UI_DIR")
                .unwrap_or_else(|_| "web/dist".into())
                .into(),
        })
    }
}

pub async fn run_self_hosted() -> ExitCode {
    let log_zone = logging::init(Tz::UTC);
    match run(log_zone).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            log::error!("Server stopped: {}", logging::cause(error.as_ref()));
            ExitCode::FAILURE
        }
    }
}

async fn run(log_zone: watch::Sender<Tz>) -> Result<(), Box<dyn Error + Send + Sync>> {
    let database_paths = database::configured_paths()?;
    match env::args_os().nth(1) {
        Some(command) if command == "--init-db" => {
            let (db, _locks) = database::open(database_paths).await?;
            load_log_zone(&db, &log_zone).await?;
            db.close().await;
            log::info!("Database initialized");
            return Ok(());
        }
        Some(_) => return Err("usage: nodeye-server [--init-db]".into()),
        None => {}
    }
    rustls::crypto::ring::default_provider()
        .install_default()
        .map_err(|_| "could not install TLS provider")?;
    let config = Arc::new(Config::load()?);
    let key_path = database_paths.0.clone();
    let (db, _installation_locks) = database::open(database_paths).await?;
    let registry_key = Arc::new(registry_credentials::Key::load(&key_path)?);
    load_log_zone(&db, &log_zone).await?;
    log::info!("SQLite ready and migrations checked");
    let interrupted = sqlx::query("UPDATE container_operation SET state = 'unknown', message = 'Server restarted before receiving a result' WHERE state = 'pending'")
        .execute(&db).await
        .map_err(|error| Failure::new("Recover pending Docker operations at startup", error))?
        .rows_affected();
    if interrupted > 0 {
        log::warn!("Marked {interrupted} pending Docker operations as unknown after restart");
    }

    let cloud_client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| {
            Failure::new("Initialize the hosted API HTTP client", error.without_url())
        })?;
    let app = App {
        db,
        registry_key,
        config: config.clone(),
        cloud_client: cloud_client.clone(),
        auth_limits: Arc::new(auth::RateLimit::new(8, 45, 60)),
        grpc_limits: Arc::new(auth::RateLimit::new(30, 300, 60)),
        socket_limits: Arc::new(auth::RateLimit::new(30, 300, 60)),
        passwords: Arc::new(Semaphore::new(4)),
        sockets: Arc::new(Semaphore::new(64)),
        gateway: Arc::new(gateway::Gateway::default()),
        storage_cache: Arc::default(),
        live_snapshots: Arc::default(),
        log_zone,
        general_settings: Arc::new(Mutex::new(())),
        registry_changed: Arc::default(),
    };
    let workers = tokio::spawn(monitor::run(app.clone()));
    let audit_retention = tokio::spawn(audit::run_retention(app.db.clone()));
    let image_jobs = tokio::spawn(image_updates::run(app.clone()));
    let index_path = config.ui.join("index.html");
    if let Err(error) = tokio::fs::metadata(&index_path).await {
        log::warn!(
            "Could not read the console entry point metadata at {}: {error}",
            index_path.display()
        );
    }
    let index = ServeFile::new(index_path);
    let mut console = Router::new();
    for path in [
        "/",
        "/overview",
        "/servers",
        "/docker",
        "/servers/{agent}",
        "/containers/{container}/logs",
        "/uptime",
        "/alerts",
        "/audit-log",
        "/audit-logs",
        "/account",
        "/settings",
    ] {
        console = console.route_service(path, index.clone());
    }
    let api = console
        .route("/health", get(|| async { Json(json!({"status":"ok","service":"nodeye-server"})) }))
        .merge(auth::routes())
        .merge(cloud::notifications::routes(cloud_client.clone()))
        .merge(web::routes())
        .with_state(app.clone())
        .layer(SetResponseHeaderLayer::if_not_present(
            axum::http::header::CACHE_CONTROL, HeaderValue::from_static("no-store"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            axum::http::header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            axum::http::header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            axum::http::header::REFERRER_POLICY, HeaderValue::from_static("same-origin"),
        ))
        .layer(CorsLayer::very_permissive());
    let mut router = tonic::service::Routes::new(gateway::service(app.clone()))
        .into_axum_router()
        .merge(api)
        .fallback_service(ServeDir::new(&config.ui))
        .layer(axum::middleware::from_fn(web::log_http));
    if config.tls.is_some() {
        router = router.layer(SetResponseHeaderLayer::if_not_present(
            axum::http::header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        ));
    }

    let handle = axum_server::Handle::new();
    let shutdown = handle.clone();
    tokio::spawn(async move {
        let mut terminate = match signal::unix::signal(signal::unix::SignalKind::terminate()) {
            Ok(signal) => signal,
            Err(error) => {
                log::error!("Could not register SIGTERM handling: {error}");
                shutdown.graceful_shutdown(Some(Duration::from_secs(5)));
                return;
            }
        };
        tokio::select! {
            result = signal::ctrl_c() => {
                if let Err(error) = result {
                    log::error!("Could not listen for Ctrl-C: {error}");
                }
            },
            _ = terminate.recv() => {},
        }
        shutdown.graceful_shutdown(Some(Duration::from_secs(5)));
    });
    let listener = std::net::TcpListener::bind(config.addr)
        .map_err(|error| Failure::new(format!("Bind listener on {}", config.addr), error))?;
    listener
        .set_nonblocking(true)
        .map_err(|error| Failure::new("Configure the server listener as nonblocking", error))?;
    let router = router.into_make_service_with_connect_info::<SocketAddr>();
    let addr = listener.local_addr()?;
    let tls = match &config.tls {
        Some((cert, key)) => Some(RustlsConfig::from_pem_file(cert, key).await.map_err(
            |error| {
                Failure::new(
                    format!(
                        "Load TLS certificate {} and key {}",
                        cert.display(),
                        key.display()
                    ),
                    error,
                )
            },
        )?),
        None => None,
    };
    let alert_relay = tokio::spawn(cloud::notifications::relay(
        app.db.clone(),
        cloud_client.clone(),
        config.cloud_origin.clone(),
    ));
    let cloud_health = tokio::spawn(cloud::report(
        app.clone(),
        cloud_client,
        config.cloud_origin.clone(),
    ));
    if let Some(tls) = tls {
        log::info!("Listening on {addr} with TLS");
        axum_server::from_tcp(listener)?
            .acceptor(LoggedTls(RustlsAcceptor::new(tls)))
            .handle(handle)
            .serve(router)
            .await
            .map_err(|error| Failure::new(format!("Serve TLS connections on {addr}"), error))?;
    } else {
        log::info!("Listening on {addr}");
        axum_server::from_tcp(listener)?
            .handle(handle)
            .serve(router)
            .await
            .map_err(|error| Failure::new(format!("Serve HTTP connections on {addr}"), error))?;
    }
    let workers = [
        ("monitoring", workers),
        ("cloud check-in", cloud_health),
        ("cloud alert relay", alert_relay),
        ("Docker image updates", image_jobs),
        ("audit retention", audit_retention),
    ];
    for (_, worker) in &workers {
        worker.abort();
    }
    for (name, worker) in workers {
        if let Err(error) = worker.await
            && !error.is_cancelled()
        {
            log::error!("The {name} worker failed: {error}");
        }
    }
    log::info!("Server shut down");
    Ok(())
}

async fn load_log_zone(db: &SqlitePool, log_zone: &watch::Sender<Tz>) -> Result<(), Failure> {
    match settings::time_zone(db)
        .await
        .map_err(|error| Failure::new("Read the saved log time zone", error))?
        .parse()
    {
        Ok(zone) => {
            log_zone.send_replace(zone);
        }
        Err(error) => log::warn!("Saved time zone is invalid, using UTC for logs: {error}"),
    }
    Ok(())
}
