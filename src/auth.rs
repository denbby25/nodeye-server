use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{SaltString, rand_core::OsRng},
};
use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, patch, put},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};
use uuid::Uuid;

use crate::{
    App,
    audit::{self, Actor, Module},
    client_ip,
    logging::{self, Failure},
    settings,
    web::LoggedJson,
};

#[derive(Clone, Debug)]
pub struct Problem(
    pub StatusCode,
    pub &'static str,
    pub &'static str,
    Option<Arc<Failure>>,
);

impl Problem {
    pub const INVALID: Self = Self::new(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        "Check the request fields.",
    );
    pub const UNAUTHORIZED: Self = Self::new(
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "Sign in to continue.",
    );
    pub const FORBIDDEN: Self = Self::new(
        StatusCode::FORBIDDEN,
        "forbidden",
        "This request is not allowed.",
    );
    pub const MISSING: Self = Self::new(
        StatusCode::NOT_FOUND,
        "not_found",
        "This resource no longer exists.",
    );
    pub const LIMITED: Self = Self::new(
        StatusCode::TOO_MANY_REQUESTS,
        "rate_limited",
        "Too many requests. Try again shortly.",
    );
    pub const UNAVAILABLE: Self = Self::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        "The service is temporarily unavailable.",
    );
    pub const OFFLINE: Self = Self::new(
        StatusCode::CONFLICT,
        "agent_offline",
        "The agent is offline or busy.",
    );

    pub(crate) const fn new(status: StatusCode, code: &'static str, message: &'static str) -> Self {
        Self(status, code, message, None)
    }

    pub(crate) fn with_cause(
        mut self,
        action: impl Into<String>,
        error: impl Into<Box<dyn std::error::Error + Send + Sync>>,
    ) -> Self {
        self.3 = Some(Arc::new(Failure::new(action, error)));
        self
    }

    pub(crate) fn diagnostic(&self) -> std::borrow::Cow<'static, str> {
        match self.3.as_deref() {
            Some(error) => logging::cause(error).to_string().into(),
            None => self.2.into(),
        }
    }

    pub(crate) fn log_level(&self) -> log::Level {
        if self.0.is_server_error() {
            log::Level::Error
        } else {
            log::Level::Warn
        }
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let retry = self.0 == StatusCode::TOO_MANY_REQUESTS;
        let mut response = (self.0, Json(json!({"code":self.1,"message":self.2}))).into_response();
        if retry {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        }
        response.extensions_mut().insert(self);
        response
    }
}

impl From<sqlx::Error> for Problem {
    fn from(error: sqlx::Error) -> Self {
        Self::UNAVAILABLE.with_cause("SQLite operation failed", error)
    }
}

struct Window {
    expires: Instant,
    total: u32,
    peers: HashMap<IpAddr, u32>,
}

pub struct RateLimit {
    state: Mutex<Window>,
    per_peer: u32,
    global: u32,
    duration: Duration,
}

impl RateLimit {
    pub fn new(per_peer: u32, global: u32, seconds: u64) -> Self {
        Self {
            state: Mutex::new(Window {
                expires: Instant::now(),
                total: 0,
                peers: HashMap::new(),
            }),
            per_peer,
            global,
            duration: Duration::from_secs(seconds),
        }
    }

    pub fn allow(&self, address: IpAddr) -> bool {
        let mut window = self.state.lock().expect("rate limiter lock");
        let now = Instant::now();
        if now >= window.expires {
            window.expires = now + self.duration;
            window.peers.clear();
            window.total = 0;
        }
        if window.total >= self.global {
            return false;
        }
        let hits = window.peers.entry(address.to_canonical()).or_default();
        if *hits >= self.per_peer {
            return false;
        }
        *hits += 1;
        window.total += 1;
        true
    }
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Operator {
    pub name: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Setup {
    name: String,
    password: String,
    repeat_password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DisplayName {
    name: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AccountTimeZone {
    time_zone: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangePassword {
    current_password: String,
    password: String,
    repeat_password: String,
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/session", get(status).post(login).delete(logout))
        .route("/api/v1/setup", axum::routing::post(setup))
        .route("/api/v1/account", patch(update_name))
        .route("/api/v1/account/password", put(update_password))
        .route(
            "/api/v1/account/time-zone",
            get(account_time_zone).put(update_time_zone),
        )
        .layer(DefaultBodyLimit::max(4096))
}

pub fn secret() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

pub fn digest(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

pub fn valid_secret(secret: &str) -> bool {
    secret.len() == 43
        && secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

pub use nodeye_monitoring::enrollment::valid_name;

fn valid_password(password: &str) -> bool {
    password.len() <= 256
        && password.chars().count() >= 8
        && password.chars().any(char::is_uppercase)
        && password.chars().any(|character| character.is_ascii_digit())
}

fn validate_name(name: &str) -> Result<(), Problem> {
    if !valid_name(name) {
        return Err(Problem::new(
            StatusCode::BAD_REQUEST,
            "invalid_name",
            "Enter your name using 1 to 80 characters.",
        ));
    }
    Ok(())
}

fn validate_new_password(password: &str, repeat_password: &str) -> Result<(), Problem> {
    if !valid_password(password) {
        return Err(Problem::new(
            StatusCode::BAD_REQUEST,
            "invalid_password",
            "Use at least eight characters, including an uppercase letter and a number, and at most 256 bytes.",
        ));
    }
    if password != repeat_password {
        return Err(Problem::new(
            StatusCode::BAD_REQUEST,
            "password_mismatch",
            "Passwords do not match.",
        ));
    }
    Ok(())
}

fn hash_password(password: &str) -> Result<String, Problem> {
    Argon2::default()
        .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))
        .map(|hash| hash.to_string())
        .map_err(|error| Problem::UNAVAILABLE.with_cause("Could not hash operator password", error))
}

fn verify_password(password: &str, hash: &str) -> Result<bool, Problem> {
    let unavailable = |error| {
        Problem::UNAVAILABLE.with_cause("Could not verify the stored operator password hash", error)
    };
    let hash = PasswordHash::new(hash).map_err(unavailable)?;
    match Argon2::default().verify_password(password.as_bytes(), &hash) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::Password) => Ok(false),
        Err(error) => Err(unavailable(error)),
    }
}

fn cookie_name(app: &App) -> &'static str {
    if app.config.tls.is_some() {
        "__Host-nodeye_session"
    } else {
        "nodeye_session"
    }
}

pub fn credential(app: &App, headers: &HeaderMap) -> Option<[u8; 32]> {
    let value = headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|cookie| cookie.trim().split_once('='))
        .find_map(|(key, value)| (key == cookie_name(app)).then_some(value))?;
    valid_secret(value).then(|| digest(value))
}

fn cookie(app: &App, token: &str, max_age: u32) -> HeaderValue {
    let secure = if app.config.tls.is_some() {
        "; Secure"
    } else {
        ""
    };
    HeaderValue::from_str(&format!(
        "{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}",
        cookie_name(app)
    ))
    .expect("valid session cookie")
}

pub async fn operator<'e>(
    db: impl SqliteExecutor<'e>,
    hash: &[u8; 32],
) -> Result<Option<Operator>, Problem> {
    Ok(sqlx::query_as(
        "SELECT name, expires_at FROM operator_session CROSS JOIN local_instance
         WHERE token_hash = ?1 AND expires_at > strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
    )
    .bind(hash.as_slice())
    .fetch_optional(db)
    .await?)
}

pub async fn configured(db: &SqlitePool) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM local_instance)")
        .fetch_one(db)
        .await
}

async fn status(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Problem> {
    let setup_required = !configured(&app.db).await?;
    let credential = credential(&app, &headers);
    let session = match credential.as_ref() {
        Some(token) => operator(&app.db, token).await?,
        None => None,
    };
    Ok(Json(json!({
        "setup_required": setup_required,
        "session": session,
    })))
}

async fn setup(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    LoggedJson(input): LoggedJson<Setup>,
) -> Result<Response, Problem> {
    let ip = client_ip::resolve(peer.ip(), &headers, &app.config.cloudflare_ranges);
    if !app.auth_limits.allow(ip) {
        return Err(Problem::LIMITED);
    }
    if configured(&app.db).await? {
        return Err(Problem::new(
            StatusCode::CONFLICT,
            "already_configured",
            "Setup has already been completed.",
        ));
    }
    validate_name(&input.name)?;
    validate_new_password(&input.password, &input.repeat_password)?;
    let permit = app
        .passwords
        .clone()
        .try_acquire_owned()
        .map_err(|_| Problem::LIMITED)?;
    let hash = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        hash_password(&input.password)
    })
    .await
    .map_err(|error| Problem::UNAVAILABLE.with_cause("Password setup task failed", error))??;
    let name = input.name.trim();
    let id = Uuid::new_v4();
    let mut tx = app.db.begin().await?;
    let response = sqlx::query("INSERT INTO local_instance (id, name, password_hash) VALUES (?1,?2,?3) ON CONFLICT (singleton) DO NOTHING")
        .bind(id.hyphenated()).bind(name).bind(hash).execute(&mut *tx).await?;
    if response.rows_affected() != 1 {
        return Err(Problem::new(
            StatusCode::CONFLICT,
            "already_configured",
            "Setup has already been completed.",
        ));
    }
    audit::record(
        &mut tx,
        Actor::new(name, ip),
        Module::Authentication,
        "Completed setup",
        &id.to_string(),
    )
    .await?;
    let session = issue(&app, &mut tx, name.to_owned(), &headers).await?;
    tx.commit().await?;
    log::info!("Operator {name:?} completed initial installation setup");
    Ok(session)
}

async fn login(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    LoggedJson(input): LoggedJson<Login>,
) -> Result<Response, Problem> {
    let ip = client_ip::resolve(peer.ip(), &headers, &app.config.cloudflare_ranges);
    if !app.auth_limits.allow(ip) {
        return Err(Problem::LIMITED);
    }
    let invalid = || {
        Problem::new(
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
            "The password is incorrect.",
        )
    };
    if input.password.is_empty() || input.password.len() > 256 {
        return Err(invalid());
    }
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM local_instance")
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(invalid)?;
    let permit = app
        .passwords
        .clone()
        .try_acquire_owned()
        .map_err(|_| Problem::LIMITED)?;
    let hash = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        verify_password(&input.password, &hash).map(|verified| verified.then_some(hash))
    })
    .await
    .map_err(|error| Problem::UNAVAILABLE.with_cause("Sign-in password task failed", error))??
    .ok_or_else(invalid)?;
    // Serialize issuance with password changes so a stale hash cannot grant a session.
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let name: String =
        sqlx::query_scalar("SELECT name FROM local_instance WHERE password_hash = ?1")
            .bind(hash)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(invalid)?;
    if let Some(hash) = credential(&app, &headers) {
        sqlx::query("DELETE FROM operator_session WHERE token_hash = ?1")
            .bind(hash.as_slice())
            .execute(&mut *tx)
            .await?;
    }
    audit::record(
        &mut tx,
        Actor::new(&name, ip),
        Module::Authentication,
        "Logged in",
        "installation",
    )
    .await?;
    let session = issue(&app, &mut tx, name.clone(), &headers).await?;
    tx.commit().await?;
    log::info!("Operator {name:?} signed in");
    Ok(session)
}

async fn update_name(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    LoggedJson(input): LoggedJson<DisplayName>,
) -> Result<Json<Operator>, Problem> {
    let ip = client_ip::resolve(peer.ip(), &headers, &app.config.cloudflare_ranges);
    let session = credential(&app, &headers).ok_or(Problem::UNAUTHORIZED)?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let mut profile = operator(&mut *tx, &session)
        .await?
        .ok_or(Problem::UNAUTHORIZED)?;
    if !app.auth_limits.allow(ip) {
        return Err(Problem::LIMITED);
    }
    validate_name(&input.name)?;
    let name = input.name.trim();
    if profile.name != name {
        let id: String = sqlx::query_scalar("UPDATE local_instance SET name = ?1 RETURNING id")
            .bind(name)
            .fetch_one(&mut *tx)
            .await?;
        audit::record(
            &mut tx,
            Actor::new(&profile.name, ip),
            Module::Account,
            "Updated display name",
            &id,
        )
        .await?;
        profile.name = name.to_owned();
    }
    tx.commit().await?;
    Ok(Json(profile))
}

async fn account_time_zone(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Problem> {
    let session = credential(&app, &headers).ok_or(Problem::UNAUTHORIZED)?;
    operator(&app.db, &session)
        .await?
        .ok_or(Problem::UNAUTHORIZED)?;
    let time_zone = settings::time_zone(&app.db).await?;
    let time_zones: Vec<_> = settings::time_zones().collect();
    Ok(Json(
        json!({"time_zone": time_zone, "time_zones": time_zones}),
    ))
}

async fn update_time_zone(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    LoggedJson(input): LoggedJson<AccountTimeZone>,
) -> Result<Json<AccountTimeZone>, Problem> {
    let session = credential(&app, &headers).ok_or(Problem::UNAUTHORIZED)?;
    let profile = operator(&app.db, &session)
        .await?
        .ok_or(Problem::UNAUTHORIZED)?;
    let zone = input.time_zone.parse().map_err(|_| {
        Problem::new(
            StatusCode::BAD_REQUEST,
            "invalid_time_zone",
            "Choose a valid IANA time zone.",
        )
    })?;
    let ip = client_ip::resolve(peer.ip(), &headers, &app.config.cloudflare_ranges);
    settings::set_time_zone(&app, Actor::new(&profile.name, ip), zone).await?;
    Ok(Json(input))
}

async fn update_password(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    LoggedJson(input): LoggedJson<ChangePassword>,
) -> Result<StatusCode, Problem> {
    let ip = client_ip::resolve(peer.ip(), &headers, &app.config.cloudflare_ranges);
    let session = credential(&app, &headers).ok_or(Problem::UNAUTHORIZED)?;
    operator(&app.db, &session)
        .await?
        .ok_or(Problem::UNAUTHORIZED)?;
    if !app.auth_limits.allow(ip) {
        return Err(Problem::LIMITED);
    }
    validate_new_password(&input.password, &input.repeat_password)?;
    let incorrect = Problem::new(
        StatusCode::BAD_REQUEST,
        "invalid_current_password",
        "The current password is incorrect.",
    );
    if input.current_password.is_empty() || input.current_password.len() > 256 {
        return Err(incorrect);
    }
    let old_hash: String = sqlx::query_scalar("SELECT password_hash FROM local_instance")
        .fetch_one(&app.db)
        .await?;
    let permit = app
        .passwords
        .clone()
        .try_acquire_owned()
        .map_err(|_| Problem::LIMITED)?;
    let (old_hash, new_hash) = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if !verify_password(&input.current_password, &old_hash)? {
            return Err(incorrect);
        }
        if input.current_password == input.password {
            return Err(Problem::new(
                StatusCode::BAD_REQUEST,
                "password_unchanged",
                "Choose a password different from your current password.",
            ));
        }
        Ok((old_hash, hash_password(&input.password)?))
    })
    .await
    .map_err(|error| Problem::UNAVAILABLE.with_cause("Password change task failed", error))??;

    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let profile = operator(&mut *tx, &session)
        .await?
        .ok_or(Problem::UNAUTHORIZED)?;
    let id: String = sqlx::query_scalar(
        "UPDATE local_instance SET password_hash = ?1 WHERE password_hash = ?2 RETURNING id",
    )
    .bind(new_hash)
    .bind(old_hash)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Problem::new(
        StatusCode::CONFLICT,
        "password_changed",
        "The password changed while you were editing it. Try again with the current password.",
    ))?;
    sqlx::query("DELETE FROM operator_session WHERE token_hash != ?1")
        .bind(session.as_slice())
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        Actor::new(&profile.name, ip),
        Module::Account,
        "Changed password",
        &id,
    )
    .await?;
    tx.commit().await?;
    log::info!(
        "Operator {:?} changed their password and revoked other sessions",
        profile.name
    );
    Ok(StatusCode::NO_CONTENT)
}

async fn issue(
    app: &App,
    connection: &mut SqliteConnection,
    name: String,
    headers: &HeaderMap,
) -> Result<Response, Problem> {
    let (duration, max_age) = if headers
        .get("x-nodeye-session")
        .is_some_and(|value| value == "mobile")
    {
        ("+7 days", 604_800)
    } else {
        ("+30 days", 2_592_000)
    };
    let token = secret();
    let expires_at = sqlx::query_scalar(
        "INSERT INTO operator_session (token_hash, expires_at)
         VALUES (?1, strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', ?2)) RETURNING expires_at",
    )
    .bind(digest(&token).as_slice())
    .bind(duration)
    .fetch_one(connection)
    .await?;
    Ok((
        [(header::SET_COOKIE, cookie(app, &token, max_age))],
        Json(Operator { name, expires_at }),
    )
        .into_response())
}

async fn logout(State(app): State<App>, headers: HeaderMap) -> Result<impl IntoResponse, Problem> {
    if let Some(hash) = credential(&app, &headers) {
        sqlx::query("DELETE FROM operator_session WHERE token_hash = ?1")
            .bind(hash.as_slice())
            .execute(&app.db)
            .await?;
    }
    Ok((
        [(header::SET_COOKIE, cookie(&app, "", 0))],
        StatusCode::NO_CONTENT,
    ))
}

impl From<nodeye_monitoring::gateway::Problem> for Problem {
    fn from(error: nodeye_monitoring::gateway::Problem) -> Self {
        Self::new(error.0, error.1, error.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn database_failure_keeps_its_cause_in_the_response_extension() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        let error = sqlx::query("SELECT * FROM missing_table")
            .execute(&db)
            .await
            .unwrap_err();
        let response = Problem::from(error).into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            response
                .extensions()
                .get::<Problem>()
                .unwrap()
                .diagnostic()
                .contains("no such table: missing_table")
        );
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            json!({"code": "unavailable", "message": "The service is temporarily unavailable."})
        );
    }

    #[test]
    fn distinguishes_password_mismatch_from_a_corrupt_stored_hash() {
        let hash = hash_password("Test1234").unwrap();
        assert!(verify_password("Test1234", &hash).unwrap());
        assert!(!verify_password("Wrong1234", &hash).unwrap());
        let problem = verify_password("Test1234", "invalid_hash").unwrap_err();
        assert!(
            problem
                .diagnostic()
                .contains("Could not verify the stored operator password hash")
        );
        assert!(!problem.diagnostic().contains("invalid_hash"));
    }

    #[test]
    fn password_requires_length_uppercase_and_digit() {
        assert!(valid_password("Abcdefg1"));
        for password in ["Abcdef1", "abcdefg1", "Abcdefgh", "12345678"] {
            assert!(!valid_password(password));
        }
    }

    #[test]
    fn throttles_each_peer_and_the_whole_service() {
        let limit = RateLimit::new(1, 2, 60);
        let peer = |suffix| IpAddr::from([192, 0, 2, suffix]);
        assert!(limit.allow(peer(1)));
        assert!(!limit.allow(peer(1)));
        assert!(limit.allow(peer(2)));
        assert!(!limit.allow(peer(3)));
    }
}
