use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::Mutex,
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
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};
use uuid::Uuid;

use crate::{
    App,
    audit::{self, Actor, Module},
    client_ip,
};

#[derive(Debug)]
pub struct Problem(pub StatusCode, pub &'static str, pub &'static str);

impl Problem {
    pub const INVALID: Self = Self(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        "Check the request fields.",
    );
    pub const UNAUTHORIZED: Self = Self(
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "Sign in to continue.",
    );
    pub const FORBIDDEN: Self = Self(
        StatusCode::FORBIDDEN,
        "forbidden",
        "This request is not allowed.",
    );
    pub const MISSING: Self = Self(
        StatusCode::NOT_FOUND,
        "not_found",
        "This resource no longer exists.",
    );
    pub const LIMITED: Self = Self(
        StatusCode::TOO_MANY_REQUESTS,
        "rate_limited",
        "Too many requests. Try again shortly.",
    );
    pub const UNAVAILABLE: Self = Self(
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        "The service is temporarily unavailable.",
    );
    pub const OFFLINE: Self = Self(
        StatusCode::CONFLICT,
        "agent_offline",
        "The agent is offline or busy.",
    );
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
        response
    }
}

impl From<sqlx::Error> for Problem {
    fn from(error: sqlx::Error) -> Self {
        log::error!(
            "Database operation failed: {}",
            error
                .as_database_error()
                .and_then(|error| error.code())
                .unwrap_or_default()
        );
        Self::UNAVAILABLE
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

pub fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 80 && !name.chars().any(char::is_control)
}

fn valid_password(password: &str) -> bool {
    password.len() <= 256
        && password.chars().count() >= 8
        && password.chars().any(char::is_uppercase)
        && password.chars().any(|character| character.is_ascii_digit())
}

fn validate_name(name: &str) -> Result<(), Problem> {
    if !valid_name(name) {
        return Err(Problem(
            StatusCode::BAD_REQUEST,
            "invalid_name",
            "Enter your name using 1 to 80 characters.",
        ));
    }
    Ok(())
}

fn validate_new_password(password: &str, repeat_password: &str) -> Result<(), Problem> {
    if !valid_password(password) {
        return Err(Problem(
            StatusCode::BAD_REQUEST,
            "invalid_password",
            "Use at least eight characters, including an uppercase letter and a number, and at most 256 bytes.",
        ));
    }
    if password != repeat_password {
        return Err(Problem(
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
        .map_err(|_| Problem::UNAVAILABLE)
}

fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok()
    })
}

fn origin_allowed(expected: &str, headers: &HeaderMap, allow_redacted_origin: bool) -> bool {
    let fetch_site = headers.get("sec-fetch-site").map(HeaderValue::as_bytes);
    match headers.get(header::ORIGIN).map(HeaderValue::as_bytes) {
        // An exact origin directly identifies the document, even in browsers that
        // classify an embedded window's requests as cross-site.
        Some(origin) if origin == expected.as_bytes() => true,
        // A browser can redact a POST's origin under its referrer policy.
        Some(b"null") => allow_redacted_origin && fetch_site == Some(b"same-origin"),
        Some(_) => false,
        None => matches!(fetch_site, None | Some(b"same-origin" | b"none")),
    }
}

fn untrusted_origin() -> Problem {
    Problem(
        StatusCode::FORBIDDEN,
        "untrusted_origin",
        "This browser request could not be verified. Reload the dashboard before trying again.",
    )
}

const PROOF_LIFETIME_SECONDS: i64 = 300;
const PROOF_PAYLOAD_SIZE: usize = 24;

fn proof_mac(key: &[u8; 32], payload: &[u8], session: Option<&[u8; 32]>) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("fixed-size HMAC key");
    mac.update(payload);
    if let Some(session) = session {
        mac.update(session);
    }
    mac
}

fn issue_proof(key: &[u8; 32], session: Option<&[u8; 32]>, now: i64) -> String {
    let mut signed = Vec::with_capacity(PROOF_PAYLOAD_SIZE + 32);
    signed.extend_from_slice(&now.to_be_bytes());
    signed.extend_from_slice(&rand::random::<[u8; 16]>());
    let mac = proof_mac(key, &signed, session).finalize().into_bytes();
    signed.extend_from_slice(&mac);
    URL_SAFE_NO_PAD.encode(signed)
}

fn valid_proof(key: &[u8; 32], proof: &str, session: Option<&[u8; 32]>, now: i64) -> bool {
    if proof.len() != 75 {
        return false;
    }
    let Ok(signed) = URL_SAFE_NO_PAD.decode(proof) else {
        return false;
    };
    let Some((payload, signature)) = signed.split_at_checked(PROOF_PAYLOAD_SIZE) else {
        return false;
    };
    let Ok(issued_at) = payload[..8].try_into() else {
        return false;
    };
    now.checked_sub(i64::from_be_bytes(issued_at))
        .is_some_and(|age| (0..=PROOF_LIFETIME_SECONDS).contains(&age))
        && proof_mac(key, payload, session)
            .verify_slice(signature)
            .is_ok()
}

pub fn guard_socket(app: &App, headers: &HeaderMap, session: &[u8; 32]) -> Result<(), Problem> {
    let expected = app.config.origin.origin().ascii_serialization();
    let browser_proof = headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .find_map(|value| value.trim().strip_prefix("proof."));
    if origin_allowed(&expected, headers, false)
        || app.config.browser_origin_wildcard
            && browser_proof.is_some_and(|proof| {
                valid_proof(
                    &app.browser_proof_key,
                    proof,
                    Some(session),
                    Utc::now().timestamp(),
                )
            })
    {
        return Ok(());
    }
    Err(untrusted_origin())
}

fn browser_client(headers: &HeaderMap) -> bool {
    headers
        .get("x-nodeye-client")
        .is_some_and(|value| value == "v1")
}

pub(crate) fn guard_write(app: &App, headers: &HeaderMap) -> Result<(), Problem> {
    if !browser_client(headers) {
        return Err(Problem::FORBIDDEN);
    }
    let expected = app.config.origin.origin().ascii_serialization();
    let browser_proof = headers
        .get("x-nodeye-request-proof")
        .and_then(|value| value.to_str().ok());
    if origin_allowed(&expected, headers, true)
        || app.config.browser_origin_wildcard
            && browser_proof.is_some_and(|proof| {
                valid_proof(
                    &app.browser_proof_key,
                    proof,
                    credential(app, headers).as_ref(),
                    Utc::now().timestamp(),
                )
            })
    {
        return Ok(());
    }
    Err(untrusted_origin())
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
    // The custom header forces a cross-origin browser to preflight this request.
    // The API does not opt in to CORS, so another site cannot read the proof.
    let request_proof =
        (app.config.browser_origin_wildcard && browser_client(&headers)).then(|| {
            issue_proof(
                &app.browser_proof_key,
                credential.as_ref(),
                Utc::now().timestamp(),
            )
        });
    Ok(Json(json!({
        "setup_required": setup_required,
        "session": session,
        "request_proof": request_proof,
    })))
}

async fn setup(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(input): Json<Setup>,
) -> Result<Response, Problem> {
    guard_write(&app, &headers)?;
    let ip = client_ip::resolve(peer.ip(), &headers, &app.config.cloudflare_ranges);
    if !app.auth_limits.allow(ip) {
        return Err(Problem::LIMITED);
    }
    if configured(&app.db).await? {
        return Err(Problem(
            StatusCode::CONFLICT,
            "already_configured",
            "Setup has already been completed.",
        ));
    }
    if let Some(expected) = app.setup_hash {
        use argon2::password_hash::Output;
        let setup_key_required = || {
            Problem(
                StatusCode::FORBIDDEN,
                "setup_key_required",
                "Open the initial setup URL from the server logs.",
            )
        };
        let actual = headers
            .get("x-nodeye-setup-key")
            .and_then(|value| value.to_str().ok())
            .filter(|value| valid_secret(value))
            .map(digest)
            .ok_or_else(setup_key_required)?;
        if Output::new(&actual).ok() != Output::new(&expected).ok() {
            return Err(setup_key_required());
        }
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
    .map_err(|_| Problem::UNAVAILABLE)??;
    let name = input.name.trim();
    let id = Uuid::new_v4();
    let mut tx = app.db.begin().await?;
    let response = sqlx::query("INSERT INTO local_instance (id, name, password_hash) VALUES (?1,?2,?3) ON CONFLICT (singleton) DO NOTHING")
        .bind(id.hyphenated()).bind(name).bind(hash).execute(&mut *tx).await?;
    if response.rows_affected() != 1 {
        return Err(Problem(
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
    let session = issue(&app, &mut tx, name.to_owned()).await?;
    tx.commit().await?;
    log::info!("Completed initial installation setup");
    Ok(session)
}

async fn login(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(input): Json<Login>,
) -> Result<Response, Problem> {
    guard_write(&app, &headers)?;
    let ip = client_ip::resolve(peer.ip(), &headers, &app.config.cloudflare_ranges);
    if !app.auth_limits.allow(ip) {
        return Err(Problem::LIMITED);
    }
    let invalid = || {
        Problem(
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
        verify_password(&input.password, &hash).then_some(hash)
    })
    .await
    .map_err(|_| Problem::UNAVAILABLE)?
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
    let session = issue(&app, &mut tx, name).await?;
    tx.commit().await?;
    log::info!("Signed in operator");
    Ok(session)
}

async fn update_name(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(input): Json<DisplayName>,
) -> Result<Json<Operator>, Problem> {
    guard_write(&app, &headers)?;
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

async fn update_password(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(input): Json<ChangePassword>,
) -> Result<StatusCode, Problem> {
    guard_write(&app, &headers)?;
    let ip = client_ip::resolve(peer.ip(), &headers, &app.config.cloudflare_ranges);
    let session = credential(&app, &headers).ok_or(Problem::UNAUTHORIZED)?;
    operator(&app.db, &session)
        .await?
        .ok_or(Problem::UNAUTHORIZED)?;
    if !app.auth_limits.allow(ip) {
        return Err(Problem::LIMITED);
    }
    validate_new_password(&input.password, &input.repeat_password)?;
    let incorrect = Problem(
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
        if !verify_password(&input.current_password, &old_hash) {
            return Err(incorrect);
        }
        if input.current_password == input.password {
            return Err(Problem(
                StatusCode::BAD_REQUEST,
                "password_unchanged",
                "Choose a password different from your current password.",
            ));
        }
        Ok((old_hash, hash_password(&input.password)?))
    })
    .await
    .map_err(|_| Problem::UNAVAILABLE)??;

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
    .ok_or(Problem(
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
    log::info!("Changed operator password and revoked other sessions");
    Ok(StatusCode::NO_CONTENT)
}

async fn issue(
    app: &App,
    connection: &mut SqliteConnection,
    name: String,
) -> Result<Response, Problem> {
    let token = secret();
    let expires_at = sqlx::query_scalar(
        "INSERT INTO operator_session (token_hash) VALUES (?1) RETURNING expires_at",
    )
    .bind(digest(&token).as_slice())
    .fetch_one(connection)
    .await?;
    Ok((
        [(header::SET_COOKIE, cookie(app, &token, 2_592_000))],
        Json(Operator { name, expires_at }),
    )
        .into_response())
}

async fn logout(State(app): State<App>, headers: HeaderMap) -> Result<impl IntoResponse, Problem> {
    guard_write(&app, &headers)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_proof_expires_and_is_bound_to_the_session_and_server() {
        let key = [1; 32];
        let session = [2; 32];
        let other_session = [3; 32];
        let now = 1_000;
        let proof = issue_proof(&key, Some(&session), now);
        assert!(valid_proof(&key, &proof, Some(&session), now + 300));
        assert!(!valid_proof(&key, &proof, Some(&session), now + 301));
        assert!(!valid_proof(&key, &proof, Some(&session), now - 1));
        assert!(!valid_proof(&key, &proof, Some(&other_session), now));
        assert!(!valid_proof(&key, &proof, None, now));
        assert!(!valid_proof(&[4; 32], &proof, Some(&session), now));

        let anonymous = issue_proof(&key, None, now);
        assert!(valid_proof(&key, &anonymous, None, now));
        assert!(!valid_proof(&key, &anonymous, Some(&session), now));
    }

    #[test]
    fn exact_origin_takes_precedence_over_fetch_metadata() {
        let origin = "http://127.0.0.1:4100";
        let mut headers = HeaderMap::new();
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:4100"),
        );
        headers.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        assert!(origin_allowed(origin, &headers, false));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://other.example"),
        );
        headers.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
        assert!(!origin_allowed(origin, &headers, true));
    }

    #[test]
    fn redacted_origin_requires_same_origin_metadata_on_rest_writes() {
        let origin = "http://127.0.0.1:4100";
        let mut headers = HeaderMap::new();
        assert!(origin_allowed(origin, &headers, true));
        headers.insert(header::ORIGIN, HeaderValue::from_static("null"));
        assert!(!origin_allowed(origin, &headers, true));
        headers.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
        assert!(origin_allowed(origin, &headers, true));
        assert!(!origin_allowed(origin, &headers, false));
        headers.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        assert!(!origin_allowed(origin, &headers, true));
        headers.remove(header::ORIGIN);
        assert!(!origin_allowed(origin, &headers, true));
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
