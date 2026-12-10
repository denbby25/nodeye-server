use std::{net::SocketAddr, time::Duration};

use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    routing::put,
};
use chrono::Utc;
use reqwest::Client;
use ring::signature::Ed25519KeyPair;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use url::Url;
use uuid::Uuid;

use crate::{
    App,
    auth::{self, Problem},
    client_ip,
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
    Json(input): Json<DeviceInput>,
) -> Result<(StatusCode, HeaderMap), Problem> {
    set_device(&app, &client, peer, &headers, input, true).await
}

async fn remove(
    State(app): State<App>,
    axum::Extension(client): axum::Extension<Client>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(input): Json<DeviceInput>,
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
    auth::operator(&app.db, &session)
        .await?
        .ok_or(Problem::UNAUTHORIZED)?;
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
        .ok_or(Problem::UNAVAILABLE)?;
    let key =
        Ed25519KeyPair::from_seed_unchecked(&identity.seed).map_err(|_| Problem::UNAVAILABLE)?;
    let id = identity.instance_id.into_uuid();
    let timestamp = Utc::now().timestamp();
    let nonce = Uuid::new_v4();
    let token = input.token;
    let message =
        format!("nodeye-instance-push-device-v1\n{id}\n{timestamp}\n{nonce}\n{enabled}\n{token}");
    let endpoint = origin
        .join("/api/instances/notification-devices")
        .map_err(|_| Problem::UNAVAILABLE)?;
    let response = client
        .post(endpoint)
        .json(&serde_json::json!({
            "id": id, "timestamp": timestamp, "nonce": nonce, "enabled": enabled,
            "token": token, "signature": signature(&key, &message)
        }))
        .send()
        .await
        .map_err(|_| Problem::UNAVAILABLE)?;
    match response.status() {
        StatusCode::NO_CONTENT => {
            let mut headers = HeaderMap::new();
            if enabled {
                headers.insert(
                    "x-nodeye-notification-scope",
                    HeaderValue::try_from(id.to_string()).map_err(|_| Problem::UNAVAILABLE)?,
                );
            }
            Ok((StatusCode::NO_CONTENT, headers))
        }
        StatusCode::TOO_MANY_REQUESTS => Err(Problem::LIMITED),
        StatusCode::GONE => Err(Problem::FORBIDDEN),
        StatusCode::CONFLICT => Err(Problem(
            StatusCode::CONFLICT,
            "device_limit",
            "This server has reached its push device limit.",
        )),
        _ => Err(Problem::UNAVAILABLE),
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
        Err(_) => return,
    };
    let (id, key) = loop {
        match load_identity(&db, origin.as_str()).await {
            Ok(Some(identity)) => match Ed25519KeyPair::from_seed_unchecked(&identity.seed) {
                Ok(key) => break (identity.instance_id.into_uuid(), key),
                Err(_) => {
                    log::error!("Could not initialize the alert relay signing key");
                    return;
                }
            },
            Ok(None) => {}
            Err(_) => log::warn!("Could not load the alert relay identity"),
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    };
    let mut delay = 3;
    loop {
        match relay_batch(&db, &client, &endpoint, id, &key).await {
            Ok(count) => {
                if delay > 3 {
                    log::info!("Cloud alert relay resumed for instance {id}");
                }
                if count > 0 {
                    log::debug!("Relayed {count} queued alerts for instance {id}");
                }
                delay = 3;
            }
            Err(Some(StatusCode::GONE)) => {
                log::warn!("Cloud alert relay was revoked for instance {id}");
                return;
            }
            Err(status) => {
                if delay == 3 {
                    log::warn!("Could not relay queued alerts for instance {id} ({status:?})");
                }
                delay = (delay * 2).min(60);
            }
        }
        tokio::time::sleep(Duration::from_secs(delay)).await;
    }
}

async fn relay_batch(
    db: &SqlitePool,
    client: &Client,
    endpoint: &Url,
    id: Uuid,
    key: &Ed25519KeyPair,
) -> Result<usize, Option<StatusCode>> {
    let mut alerts: Vec<Alert> = sqlx::query_as(
        "SELECT q.event_id AS id, q.source, a.details,
                CASE WHEN length(CAST(a.message AS BLOB)) BETWEEN 1 AND 1024 THEN a.message END AS message
         FROM notification_outbox q JOIN alert_event a ON a.id = q.event_id
         ORDER BY q.event_id LIMIT 25",
    )
    .fetch_all(db)
    .await
    .map_err(|_| None)?;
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
    let batch = serde_json::to_string(&alerts).map_err(|_| None)?;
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
        .map_err(|_| None)?
        .status();
    if status != StatusCode::NO_CONTENT {
        return Err(Some(status));
    }
    // Alert IDs increase and only this worker removes acknowledged rows.
    sqlx::query("DELETE FROM notification_outbox WHERE event_id <= ?1")
        .bind(last.id)
        .execute(db)
        .await
        .map_err(|_| None)?;
    Ok(alerts.len())
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use axum::{extract::State, routing::post};
    use serde_json::{Value, json};
    use tokio::net::TcpListener;

    use super::*;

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
        assert_eq!(
            relay_batch(&db, &client, &endpoint, instance, &key).await,
            Err(Some(StatusCode::SERVICE_UNAVAILABLE))
        );
        assert_eq!(
            relay_batch(&db, &client, &endpoint, instance, &key).await,
            Ok(1)
        );
        assert_eq!(
            relay_batch(&db, &client, &endpoint, instance, &key).await,
            Ok(0)
        );
        mock.abort();
    }
}
