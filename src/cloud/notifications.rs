use std::{net::SocketAddr, time::Duration};

use axum::{
    Router,
    extract::{ConnectInfo, DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    routing::put,
};
use chrono::{DateTime, Utc};
use reqwest::Client;
use ring::signature::Ed25519KeyPair;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use url::Url;
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    App,
    auth::{self, Problem},
    client_ip,
    logging::{self, Failure},
    web::LoggedJson,
};

use super::{load_identity, signature};

pub(crate) fn routes(client: Client) -> Router<App> {
    Router::new()
        .route("/api/v1/notification-devices", put(add).delete(remove))
        .layer(DefaultBodyLimit::max(2048))
        .layer(axum::Extension(client))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceInput {
    token: String,
}

async fn add(
    State(app): State<App>,
    axum::Extension(client): axum::Extension<Client>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    LoggedJson(input): LoggedJson<DeviceInput>,
) -> Result<(StatusCode, HeaderMap), Problem> {
    set_device(&app, &client, peer, &headers, input, true).await
}

async fn remove(
    State(app): State<App>,
    axum::Extension(client): axum::Extension<Client>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    LoggedJson(input): LoggedJson<DeviceInput>,
) -> Result<(StatusCode, HeaderMap), Problem> {
    set_device(&app, &client, peer, &headers, input, false).await
}

async fn set_device(
    app: &App,
    client: &Client,
    peer: SocketAddr,
    headers: &HeaderMap,
    input: DeviceInput,
    enabled: bool,
) -> Result<(StatusCode, HeaderMap), Problem> {
    let session = auth::credential(app, headers).ok_or(Problem::UNAUTHORIZED)?;
    let ip = client_ip::resolve(peer.ip(), headers, &app.config.cloudflare_ranges);
    if !app.auth_limits.allow(ip) {
        return Err(Problem::LIMITED);
    }
    if !(1..=1024).contains(&input.token.len())
        || !input.token.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(Problem::INVALID);
    }
    let origin = &app.config.cloud_origin;
    let identity = load_identity(&app.db, origin.as_str())
        .await?
        .ok_or_else(|| {
            Problem::UNAVAILABLE.with_cause(
                "Look up the local cloud identity for push registration",
                "Cloud identity is not initialized",
            )
        })?;
    let key = Ed25519KeyPair::from_seed_unchecked(&identity.seed).map_err(|error| {
        Problem::UNAVAILABLE.with_cause("Initialize the push device signing key", error.to_string())
    })?;
    let id = identity.instance_id.into_uuid();
    let session: PushSession = sqlx::query_as(
        "UPDATE operator_session SET push_session_id = coalesce(push_session_id, ?2)
         WHERE token_hash = ?1 AND expires_at > strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')
         RETURNING push_session_id AS session_id, expires_at",
    )
    .bind(session.as_slice())
    .bind(Uuid::new_v4().hyphenated())
    .fetch_optional(&app.db)
    .await?
    .ok_or(Problem::UNAUTHORIZED)?;
    let status = session
        .send(client, origin, id, &key, Some(&input.token), enabled)
        .await
        .map_err(|error| Problem::UNAVAILABLE.with_cause("Update the hosted push device", error))?;
    match status {
        StatusCode::NO_CONTENT => {
            let mut headers = HeaderMap::new();
            if enabled {
                headers.insert(
                    "x-nodeye-notification-scope",
                    HeaderValue::try_from(id.to_string()).map_err(|error| {
                        Problem::UNAVAILABLE
                            .with_cause("Build the push notification scope header", error)
                    })?,
                );
            }
            Ok((StatusCode::NO_CONTENT, headers))
        }
        StatusCode::TOO_MANY_REQUESTS => {
            Err(Problem::LIMITED.with_cause("Hosted push device update", status.to_string()))
        }
        StatusCode::UNAUTHORIZED => Err(Problem::UNAUTHORIZED),
        StatusCode::GONE => {
            Err(Problem::FORBIDDEN.with_cause("Hosted push device update", status.to_string()))
        }
        StatusCode::CONFLICT => Err(Problem::new(
            StatusCode::CONFLICT,
            "device_limit",
            "This server has reached its push device limit.",
        )
        .with_cause("Hosted push device update", status.to_string())),
        _ => Err(Problem::UNAVAILABLE.with_cause("Hosted push device update", status.to_string())),
    }
}

#[derive(sqlx::FromRow)]
struct PushSession {
    session_id: Hyphenated,
    expires_at: DateTime<Utc>,
}

pub(crate) async fn end_session(app: &App, hash: &[u8; 32]) -> Result<(), Problem> {
    let deleted: Option<(Option<Hyphenated>, DateTime<Utc>)> = sqlx::query_as(
        "DELETE FROM operator_session WHERE token_hash = ?1 RETURNING push_session_id, expires_at",
    )
    .bind(hash.as_slice())
    .fetch_optional(&app.db)
    .await?;
    if let Some((Some(session_id), expires_at)) = deleted
        && expires_at > Utc::now()
    {
        // The delete has already queued the revocation. Try once before replying to
        // logout and let the relay retry when the hosted API cannot be reached.
        let session = PushSession {
            session_id,
            expires_at,
        };
        let origin = &app.config.cloud_origin;
        let send = async {
            let Some(identity) =
                load_identity(&app.db, origin.as_str())
                    .await
                    .map_err(|error| {
                        RelayError::Local(Failure::new("Read the push relay identity", error))
                    })?
            else {
                return Ok(());
            };
            let key = Ed25519KeyPair::from_seed_unchecked(&identity.seed).map_err(|error| {
                RelayError::Local(Failure::new(
                    "Initialize the push device signing key",
                    error.to_string(),
                ))
            })?;
            session
                .revoke(
                    &app.db,
                    &app.cloud_client,
                    origin,
                    identity.instance_id.into_uuid(),
                    &key,
                )
                .await
        };
        match tokio::time::timeout(Duration::from_secs(3), send).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => log::debug!("Push logout revocation will retry: {error:?}"),
            Err(_) => log::debug!("Push logout revocation timed out and will retry"),
        }
    }
    Ok(())
}

impl PushSession {
    async fn send(
        &self,
        client: &Client,
        origin: &Url,
        id: Uuid,
        key: &Ed25519KeyPair,
        token: Option<&str>,
        enabled: bool,
    ) -> Result<StatusCode, Failure> {
        let session_id = self.session_id;
        let expires_at = self.expires_at.timestamp_millis();
        let timestamp = Utc::now().timestamp();
        let nonce = Uuid::new_v4();
        let message = format!(
            "nodeye-instance-push-device-v2\n{id}\n{timestamp}\n{nonce}\n{session_id}\n{expires_at}\n{enabled}\n{}",
            token.unwrap_or_default()
        );
        let endpoint = origin
            .join("/api/instances/notification-devices")
            .map_err(|error| Failure::new("Build the hosted push device URL", error))?;
        let response = client
            .post(endpoint)
            .json(&serde_json::json!({
                "id": id, "timestamp": timestamp, "nonce": nonce, "enabled": enabled,
                "token": token, "sessionId": session_id, "expiresAt": expires_at,
                "signature": signature(key, &message)
            }))
            .send()
            .await
            .map_err(|error| {
                Failure::new(
                    "Send push device update to the hosted API",
                    error.without_url(),
                )
            })?;
        Ok(response.status())
    }

    async fn revoke(
        &self,
        db: &SqlitePool,
        client: &Client,
        origin: &Url,
        id: Uuid,
        key: &Ed25519KeyPair,
    ) -> Result<(), RelayError> {
        let status = self
            .send(client, origin, id, key, None, false)
            .await
            .map_err(RelayError::Local)?;
        if status != StatusCode::NO_CONTENT {
            return Err(RelayError::Status(status));
        }
        sqlx::query("DELETE FROM push_session_revocation WHERE session_id = ?1")
            .bind(self.session_id)
            .execute(db)
            .await
            .map_err(|error| {
                RelayError::Local(Failure::new(
                    "Remove an acknowledged push revocation",
                    error,
                ))
            })?;
        Ok(())
    }
}

#[derive(Serialize, sqlx::FromRow)]
struct Alert {
    id: i64,
    source: String,
    message: Option<String>,
    details: Option<sqlx::types::Json<serde_json::Value>>,
}

#[derive(Serialize)]
struct Report<'a> {
    version: u8,
    id: Uuid,
    timestamp: i64,
    signature: String,
    alerts: &'a [Alert],
}

pub(crate) async fn relay(db: SqlitePool, client: Client, origin: Url) {
    let endpoint = match origin.join("/api/instances/alerts") {
        Ok(endpoint) => endpoint,
        Err(error) => {
            log::error!("Could not build the hosted alert relay URL: {error}");
            return;
        }
    };
    let mut identity_failure = None;
    let (id, key) = loop {
        match load_identity(&db, origin.as_str()).await {
            Ok(Some(identity)) => match Ed25519KeyPair::from_seed_unchecked(&identity.seed) {
                Ok(key) => break (identity.instance_id.into_uuid(), key),
                Err(error) => {
                    log::error!("Could not initialize the alert relay signing key: {error}");
                    return;
                }
            },
            Ok(None) => {}
            Err(error) => {
                let diagnostic = logging::cause(&error).to_string();
                if identity_failure.as_ref() != Some(&diagnostic) {
                    log::warn!("Could not load the alert relay identity: {diagnostic}");
                    identity_failure = Some(diagnostic);
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    };
    let mut delay = 3;
    let mut failure = None;
    loop {
        match relay_pending(&db, &client, &origin, &endpoint, id, &key).await {
            Ok(count) => {
                if failure.take().is_some() {
                    log::info!("Cloud alert relay resumed for instance {id}");
                }
                if count > 0 {
                    log::debug!("Relayed {count} queued alerts for instance {id}");
                }
                delay = 3;
            }
            Err(RelayError::Status(StatusCode::GONE)) => {
                log::warn!("Cloud alert relay was revoked for instance {id}");
                return;
            }
            Err(error) => {
                let diagnostic = match error {
                    RelayError::Status(status) => {
                        format!("Hosted notification relay returned HTTP {status}")
                    }
                    RelayError::Local(error) => logging::cause(&error).to_string(),
                };
                if failure.as_ref() != Some(&diagnostic) {
                    log::warn!("Could not relay queued alerts for instance {id}: {diagnostic}");
                    failure = Some(diagnostic);
                }
                delay = (delay * 2).min(60);
            }
        }
        tokio::time::sleep(Duration::from_secs(delay)).await;
    }
}

#[derive(Debug)]
enum RelayError {
    Status(StatusCode),
    Local(Failure),
}

async fn relay_pending(
    db: &SqlitePool,
    client: &Client,
    origin: &Url,
    alerts_endpoint: &Url,
    id: Uuid,
    key: &Ed25519KeyPair,
) -> Result<usize, RelayError> {
    sqlx::query(
        "DELETE FROM push_session_revocation WHERE expires_at <= strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
    )
    .execute(db)
    .await
    .map_err(|error| RelayError::Local(Failure::new("Remove expired push revocations", error)))?;
    let sessions: Vec<PushSession> = sqlx::query_as(
        "SELECT session_id, expires_at FROM push_session_revocation ORDER BY rowid LIMIT 25",
    )
    .fetch_all(db)
    .await
    .map_err(|error| RelayError::Local(Failure::new("Read pending push revocations", error)))?;
    for session in &sessions {
        session.revoke(db, client, origin, id, key).await?;
    }
    if sessions.len() == 25 {
        return Ok(0);
    }
    relay_batch(db, client, alerts_endpoint, id, key).await
}

async fn relay_batch(
    db: &SqlitePool,
    client: &Client,
    endpoint: &Url,
    id: Uuid,
    key: &Ed25519KeyPair,
) -> Result<usize, RelayError> {
    let mut alerts: Vec<Alert> = sqlx::query_as(
        "SELECT q.event_id AS id, q.source, a.details,
                CASE WHEN length(CAST(a.message AS BLOB)) BETWEEN 1 AND 1024 THEN a.message END AS message
         FROM notification_outbox q JOIN alert_event a ON a.id = q.event_id
         ORDER BY q.event_id LIMIT 25",
    )
    .fetch_all(db)
    .await
    .map_err(|error| RelayError::Local(Failure::new("Read pending alerts from the outbox", error)))?;
    // Legacy alert rows can contain control characters. An old message must not block the outbox.
    for alert in &mut alerts {
        alert
            .message
            .take_if(|message| message.chars().any(char::is_control));
        if let Some(details) = &mut alert.details {
            details.0.sort_all_objects();
        }
    }
    let Some(last) = alerts.last() else {
        return Ok(0);
    };
    let timestamp = Utc::now().timestamp();
    let batch = serde_json::to_string(&alerts)
        .map_err(|error| RelayError::Local(Failure::new("Encode the queued alert batch", error)))?;
    let message = format!("nodeye-instance-alerts-v2\n{id}\n{timestamp}\n{batch}");
    let status = client
        .post(endpoint.clone())
        .json(&Report {
            version: 2,
            id,
            timestamp,
            signature: signature(key, &message),
            alerts: &alerts,
        })
        .send()
        .await
        .map_err(|error| {
            RelayError::Local(Failure::new(
                "Send the queued alerts to the hosted API",
                error.without_url(),
            ))
        })?
        .status();
    if status != StatusCode::NO_CONTENT {
        return Err(RelayError::Status(status));
    }
    // Alert IDs increase and only this worker removes acknowledged rows.
    sqlx::query("DELETE FROM notification_outbox WHERE event_id <= ?1")
        .bind(last.id)
        .execute(db)
        .await
        .map_err(|error| {
            RelayError::Local(Failure::new(
                "Remove acknowledged alerts from the outbox",
                error,
            ))
        })?;
    Ok(alerts.len())
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use axum::{Json, extract::State, routing::post};
    use serde_json::{Value, json};
    use tokio::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn deleted_sessions_relay_revocation_until_acknowledged() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let session = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO operator_session (token_hash, push_session_id) VALUES (X'01', ?1)",
        )
        .bind(session.hyphenated())
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("DELETE FROM operator_session WHERE token_hash = X'01'")
            .execute(&db)
            .await
            .unwrap();

        let instance = Uuid::new_v4();
        let key = Arc::new(Ed25519KeyPair::from_seed_unchecked(&[24; 32]).unwrap());
        let state = (key.clone(), Arc::new(AtomicBool::new(false)));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let alerts_endpoint = origin.join("/api/instances/alerts").unwrap();
        let api = Router::new()
            .route(
                "/api/instances/notification-devices",
                post(
                    move |State((key, accepted)): State<(Arc<Ed25519KeyPair>, Arc<AtomicBool>)>,
                          Json(body): Json<Value>| async move {
                        assert_eq!(body["id"], instance.to_string());
                        assert_eq!(body["sessionId"], session.to_string());
                        assert!(body["token"].is_null());
                        assert_eq!(body["enabled"], false);
                        let timestamp = body["timestamp"].as_i64().unwrap();
                        let expires_at = body["expiresAt"].as_i64().unwrap();
                        let nonce = body["nonce"].as_str().unwrap();
                        let message = format!(
                            "nodeye-instance-push-device-v2\n{instance}\n{timestamp}\n{nonce}\n{session}\n{expires_at}\nfalse\n"
                        );
                        assert_eq!(body["signature"], signature(&key, &message));
                        if accepted.swap(true, Ordering::Relaxed) {
                            StatusCode::NO_CONTENT
                        } else {
                            StatusCode::SERVICE_UNAVAILABLE
                        }
                    },
                ),
            )
            .with_state(state);
        let mock = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
        let client = Client::new();
        assert!(matches!(
            relay_pending(&db, &client, &origin, &alerts_endpoint, instance, &key).await,
            Err(RelayError::Status(StatusCode::SERVICE_UNAVAILABLE))
        ));
        assert!(
            relay_pending(&db, &client, &origin, &alerts_endpoint, instance, &key)
                .await
                .is_ok()
        );
        let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM push_session_revocation")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(pending, 0);
        mock.abort();
    }

    #[tokio::test]
    async fn relay_keeps_alerts_until_the_hosted_api_acknowledges_the_batch() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO alert_event (message, source) VALUES ('Private host name', 'SERVER')",
        )
        .execute(&db)
        .await
        .unwrap();

        let instance = Uuid::new_v4();
        let key = Arc::new(Ed25519KeyPair::from_seed_unchecked(&[23; 32]).unwrap());
        let state = (key.clone(), Arc::new(AtomicBool::new(false)));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = Url::parse(&format!(
            "http://{}/api/instances/alerts",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let api = Router::new()
            .route(
                "/api/instances/alerts",
                post(
                    move |State((key, accepted)): State<(Arc<Ed25519KeyPair>, Arc<AtomicBool>)>,
                          Json(body): Json<Value>| async move {
                        assert_eq!(body["id"], instance.to_string());
                        let alerts = [Alert {
                            id: 1,
                            source: "SERVER".to_string(),
                            message: Some("Private host name".to_string()),
                            details: None,
                        }];
                        assert_eq!(body["version"], 2);
                        assert_eq!(body["alerts"], json!(alerts));
                        let timestamp = body["timestamp"].as_i64().unwrap();
                        let batch = serde_json::to_string(&alerts).unwrap();
                        let message =
                            format!("nodeye-instance-alerts-v2\n{instance}\n{timestamp}\n{batch}");
                        assert_eq!(body["signature"], signature(&key, &message));
                        if accepted.swap(true, Ordering::Relaxed) {
                            StatusCode::NO_CONTENT
                        } else {
                            StatusCode::SERVICE_UNAVAILABLE
                        }
                    },
                ),
            )
            .with_state(state);
        let mock = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
        let client = Client::new();
        assert!(matches!(
            relay_batch(&db, &client, &endpoint, instance, &key).await,
            Err(RelayError::Status(StatusCode::SERVICE_UNAVAILABLE))
        ));
        assert_eq!(
            relay_batch(&db, &client, &endpoint, instance, &key)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            relay_batch(&db, &client, &endpoint, instance, &key)
                .await
                .unwrap(),
            0
        );
        mock.abort();
    }
}
