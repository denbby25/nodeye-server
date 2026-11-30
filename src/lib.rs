mod alerts;
mod audit;
mod auth;
mod charts;
mod client_ip;
mod cloud;
mod database;
mod docker;
mod enrollment;
mod gateway;
pub use gateway::{AgentResponseStream, GrpcTrafficTotals};
mod image_updates;
mod logging;
mod monitor;
mod operations;
mod prune;
mod settings;
mod time_zone;
mod uptime_history;
mod uptime_settings;
mod web;

pub mod protocol {
    tonic::include_proto!("nodeye.agent.v1");
}

use std::{
    env, error::Error, net::SocketAddr, path::PathBuf, process::ExitCode, sync::Arc, time::Duration,
};

use axum::{Json, Router, http::HeaderValue, routing::get};
use axum_server::tls_rustls::RustlsConfig;
use chrono_tz::Tz;
use serde_json::json;
use sqlx::SqlitePool;
use tokio::{
    signal,
    sync::{Mutex, Semaphore, watch},
};
use tower_http::{
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
};
use url::Url;

#[derive(Clone)]
struct App {
    db: SqlitePool,
    config: Arc<Config>,
    auth_limits: Arc<auth::RateLimit>,
    grpc_limits: Arc<auth::RateLimit>,
    socket_limits: Arc<auth::RateLimit>,
    passwords: Arc<Semaphore>,
    sockets: Arc<Semaphore>,
    gateway: Arc<gateway::Gateway>,
    log_zone: watch::Sender<Tz>,
    general_settings: Arc<Mutex<()>>,
    setup_hash: Option<[u8; 32]>,
    browser_proof_key: [u8; 32],
}

struct Config {
    origin: Url,
    default_server_url: String,
    cloud_origin: Url,
    browser_origin_wildcard: bool,
    cloudflare_ranges: Vec<ipnet::IpNet>,
    addr: SocketAddr,
    tls: Option<(PathBuf, PathBuf)>,
    ui: PathBuf,
}

impl Config {
    fn load() -> Result<Self, Box<dyn Error>> {
        let addr = env::var("NODEYE_SERVER_ADDR")
            .unwrap_or_else(|_| "127.0.0.1:4100".into())
            .parse::<SocketAddr>()?;
        let configured_origin = env::var("NODEYE_SERVER_ORIGIN")
            .ok()
            .filter(|value| !matches!(value.as_str(), "" | "*"))
            .map(|value| Url::parse(&value))
            .transpose()?;
        let origin = match &configured_origin {
            Some(origin) => origin.clone(),
            None => Url::parse(&format!("http://127.0.0.1:{}", addr.port()))?,
        };
        let default_server_url = configured_origin
            .as_ref()
            .map(|origin| origin.origin().ascii_serialization())
            .unwrap_or_else(|| format!("http://{addr}"));
        let cloud_override = env::var("NODEYE_CLOUD_API_URL").ok();
        let cloud_origin = cloud::origin(cloud_override.as_deref())?;
        let browser_origin_wildcard = match env::var("NODEYE_SERVER_ALLOWED_ORIGINS").as_deref() {
            Ok("*") | Err(env::VarError::NotPresent) => true,
            Ok("") => false,
            _ => return Err("NODEYE_SERVER_ALLOWED_ORIGINS must be empty or *".into()),
        };
        if origin.host().is_none()
            || !origin.username().is_empty()
            || origin.password().is_some()
            || origin.path() != "/"
            || origin.query().is_some()
            || origin.fragment().is_some()
        {
            return Err("NODEYE_SERVER_ORIGIN must be a bare HTTP(S) origin".into());
        }
        let allow_http = match env::var("NODEYE_SERVER_INSECURE_LOCAL").as_deref() {
            Ok("true") => true,
            Err(env::VarError::NotPresent) => addr.ip().is_loopback(),
            _ => false,
        };
        let tls = match origin.scheme() {
            "https" => Some((
                env::var("NODEYE_SERVER_TLS_CERT")?.into(),
                env::var("NODEYE_SERVER_TLS_KEY")?.into(),
            )),
            "http" if allow_http => None,
            "http" => {
                return Err("HTTP requires NODEYE_SERVER_INSECURE_LOCAL=true".into());
            }
            _ => return Err("NODEYE_SERVER_ORIGIN must be an HTTP or HTTPS origin".into()),
        };
        Ok(Self {
            origin,
            default_server_url,
            cloud_origin,
            browser_origin_wildcard,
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
            log::error!("Server stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(log_zone: watch::Sender<Tz>) -> Result<(), Box<dyn Error>> {
    let database_paths = database::configured_paths()?;
    match env::args_os().nth(1) {
        Some(command) if command == "--init-db" => {
            let (db, _locks) = database::open(database_paths)
                .await
                .map_err(|error| -> Box<dyn Error> { error })?;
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
    let (db, _installation_locks) = database::open(database_paths)
        .await
        .map_err(|error| -> Box<dyn Error> { error })?;
    load_log_zone(&db, &log_zone).await?;
    log::info!("SQLite ready and migrations checked");
    let interrupted = sqlx::query("UPDATE container_operation SET state = 'unknown', message = 'Server restarted before receiving a result' WHERE state = 'pending'")
        .execute(&db).await?.rows_affected();
    if interrupted > 0 {
        log::warn!("Marked {interrupted} pending Docker operations as unknown after restart");
    }

    let setup_hash = if config.tls.is_some() && !auth::configured(&db).await? {
        let key = auth::secret();
        // The setup URL is bootstrap output and contains a one-time credential.
        println!(
            "{}",
            logging::format_line(
                chrono::Utc::now(),
                *log_zone.borrow(),
                log::Level::Info,
                module_path!(),
                format_args!("Initial setup URL: {}#setup={key}", config.origin),
            )
        );
        Some(auth::digest(&key))
    } else {
        None
    };
    let cloud_client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let app = App {
        db,
        config: config.clone(),
        auth_limits: Arc::new(auth::RateLimit::new(8, 45, 60)),
        grpc_limits: Arc::new(auth::RateLimit::new(30, 300, 60)),
        socket_limits: Arc::new(auth::RateLimit::new(30, 300, 60)),
        passwords: Arc::new(Semaphore::new(4)),
        sockets: Arc::new(Semaphore::new(64)),
        gateway: Arc::new(gateway::Gateway::default()),
        log_zone,
        general_settings: Arc::new(Mutex::new(())),
        setup_hash,
        browser_proof_key: rand::random(),
    };
    let workers = tokio::spawn(monitor::run(app.clone()));
    let audit_retention = tokio::spawn(audit::run_retention(app.db.clone()));
    let image_jobs = tokio::spawn(image_updates::run(app.clone()));
    let index = ServeFile::new(config.ui.join("index.html"));
    let mut console = Router::new();
    for path in [
        "/",
        "/overview",
        "/servers",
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
        ));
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
        let mut terminate =
            signal::unix::signal(signal::unix::SignalKind::terminate()).expect("register SIGTERM");
        tokio::select! {
            _ = signal::ctrl_c() => {},
            _ = terminate.recv() => {},
        }
        shutdown.graceful_shutdown(Some(Duration::from_secs(5)));
    });
    let listener = std::net::TcpListener::bind(config.addr)?;
    listener.set_nonblocking(true)?;
    let router = router.into_make_service_with_connect_info::<SocketAddr>();
    let addr = listener.local_addr()?;
    let tls = match &config.tls {
        Some((cert, key)) => Some(RustlsConfig::from_pem_file(cert, key).await?),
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
        axum_server::from_tcp_rustls(listener, tls)?
            .handle(handle)
            .serve(router)
            .await?;
    } else {
        log::info!("Listening on {addr}");
        axum_server::from_tcp(listener)?
            .handle(handle)
            .serve(router)
            .await?;
    }
    workers.abort();
    cloud_health.abort();
    alert_relay.abort();
    image_jobs.abort();
    audit_retention.abort();
    let _ = workers.await;
    let _ = cloud_health.await;
    let _ = alert_relay.await;
    let _ = image_jobs.await;
    let _ = audit_retention.await;
    log::info!("Server shut down");
    Ok(())
}

async fn load_log_zone(db: &SqlitePool, log_zone: &watch::Sender<Tz>) -> Result<(), sqlx::Error> {
    match settings::time_zone(db).await?.parse() {
        Ok(zone) => {
            log_zone.send_replace(zone);
        }
        Err(_) => log::warn!("Saved time zone is invalid; using UTC for logs"),
    }
    Ok(())
}
