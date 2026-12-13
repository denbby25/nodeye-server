pub(crate) mod notifications;

use std::{error::Error, time::Duration};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use reqwest::{Client, Response, StatusCode};
use ring::{
    digest::{SHA256, digest},
    signature::{Ed25519KeyPair, KeyPair},
};
use serde::Serialize;
use sqlx::SqlitePool;
use tokio::time::sleep;
use url::Url;
use uuid::{Uuid, fmt::Hyphenated};

use crate::{
    App,
    logging::{self, Failure},
};

const CLOUD_ORIGIN: &str = "https://api.nodeye.app";

pub fn origin(override_url: Option<&str>) -> Result<Url, Box<dyn Error + Send + Sync>> {
    let url = Url::parse(override_url.unwrap_or(CLOUD_ORIGIN))
        .map_err(|error| Failure::new("Parse NODEYE_CLOUD_API_URL", error))?;
    let bare_origin = url.path() == "/"
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none();
    let production = url.origin().ascii_serialization() == CLOUD_ORIGIN;
    let development = cfg!(feature = "development-cloud")
        && matches!(url.scheme(), "http" | "https")
        && matches!(
            url.host_str(),
            Some("localhost" | "127.0.0.1" | "[::1]" | "host.docker.internal")
        );
    if bare_origin && (production || development) {
        Ok(url)
    } else {
        Err("NODEYE_CLOUD_API_URL must be https://api.nodeye.app (local origins require the development-cloud build feature)".into())
    }
}

pub(crate) async fn report(app: App, client: Client, origin: Url) {
    let db = &app.db;
    let identity = loop {
        match load_identity(db, origin.as_str()).await {
            Ok(Some(identity)) => break identity,
            Ok(None) => sleep(Duration::from_secs(5)).await,
            Err(error) => {
                log::warn!(
                    "Could not load the local cloud identity: {}",
                    logging::cause(&error)
                );
                sleep(Duration::from_secs(60)).await;
            }
        }
    };
    let key = match Ed25519KeyPair::from_seed_unchecked(&identity.seed) {
        Ok(key) => key,
        Err(error) => {
            log::error!("Could not initialize the installation's cloud signing key: {error}");
            return;
        }
    };
    let id = identity.instance_id.into_uuid();
    let mut failure = None;
    let mut retry_seconds = 15;
    loop {
        let delay = match send_check_in(&app, &client, &origin, id, &key).await {
            Ok(response) if response.status().is_success() => {
                if failure.take().is_some() {
                    log::info!("Cloud check-ins resumed for instance {id}");
                }
                retry_seconds = 15;
                60
            }
            Ok(response) if response.status() == StatusCode::GONE => {
                log::warn!("Cloud reporting was revoked for instance {id}");
                return;
            }
            response => {
                let diagnostic = match &response {
                    Ok(response) => format!(
                        "{} returned HTTP {}",
                        response.url().path(),
                        response.status()
                    ),
                    Err(error) => logging::cause(error).to_string(),
                };
                if failure.as_ref() != Some(&diagnostic) {
                    log::warn!("Cloud check-in failed for instance {id}: {diagnostic}");
                    failure = Some(diagnostic);
                }
                let retry_after = response
                    .ok()
                    .and_then(|response| {
                        response
                            .headers()
                            .get(reqwest::header::RETRY_AFTER)?
                            .to_str()
                            .ok()?
                            .parse::<u64>()
                            .ok()
                    })
                    .unwrap_or_default();
                let delay = retry_seconds.max(retry_after.min(300));
                retry_seconds = (retry_seconds * 2).min(300);
                delay
            }
        };
        sleep(Duration::from_secs(delay + rand::random_range(0..=10))).await;
    }
}

async fn send_check_in(
    app: &App,
    client: &Client,
    origin: &Url,
    id: Uuid,
    key: &Ed25519KeyPair,
) -> Result<Response, Failure> {
    let (display_name, sqlx::types::Json(agents)): (String, sqlx::types::Json<Vec<Uuid>>) =
        sqlx::query_as(
            "SELECT name, (SELECT json_group_array(id) FROM agent WHERE ready AND enabled
            AND last_seen_at>strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '-4 seconds'))
         FROM local_instance WHERE id = ?1",
        )
        .bind(id.hyphenated())
        .fetch_one(&app.db)
        .await
        .map_err(|error| Failure::new("Read the local installation for cloud check-in", error))?;
    let (online_agent_count, traffic) = app.gateway.online_agent_traffic(&agents);
    let received = i64::try_from(traffic.received_bytes).unwrap_or(i64::MAX);
    let sent = i64::try_from(traffic.sent_bytes).unwrap_or(i64::MAX);
    let timestamp = Utc::now().timestamp();
    let message = format!(
        "nodeye-instance-check-in-v4\n{id}\n{timestamp}\n{display_name}\n{online_agent_count}\n{received}\n{sent}"
    );
    let mut payload = CheckIn {
        id,
        timestamp,
        display_name: &display_name,
        online_agent_count: Some(online_agent_count),
        grpc_received_bytes: Some(received),
        grpc_sent_bytes: Some(sent),
        signature: signature(key, &message),
    };
    let endpoint = origin
        .join("/api/instances/check-in")
        .map_err(|error| Failure::new("Build the cloud check-in URL", error))?;
    let request = |payload: &CheckIn<'_>| client.post(endpoint.clone()).json(payload).send();
    let mut response = request(&payload)
        .await
        .map_err(|error| Failure::new("Send cloud check-in", error.without_url()))?;
    if response.status() == StatusCode::BAD_REQUEST {
        // Older APIs reject the extra field before authenticating the check-in.
        let legacy = format!("nodeye-instance-check-in-v2\n{id}\n{timestamp}\n{display_name}");
        payload.online_agent_count = None;
        payload.grpc_received_bytes = None;
        payload.grpc_sent_bytes = None;
        payload.signature = signature(key, &legacy);
        response = request(&payload).await.map_err(|error| {
            Failure::new(
                "Send legacy cloud check-in after HTTP 400",
                error.without_url(),
            )
        })?;
    }
    if response.status() == StatusCode::NOT_FOUND {
        return register(client, origin, id, key, &display_name).await;
    }
    Ok(response)
}

async fn register(
    client: &Client,
    origin: &Url,
    id: Uuid,
    key: &Ed25519KeyPair,
    display_name: &str,
) -> Result<Response, Failure> {
    let identity = PublicIdentity {
        id,
        public_key: URL_SAFE_NO_PAD.encode(key.public_key().as_ref()),
    };
    let mut response = client
        .post(
            origin
                .join("/api/instances/registration-challenge")
                .map_err(|error| {
                    Failure::new("Build the cloud registration challenge URL", error)
                })?,
        )
        .json(&identity)
        .send()
        .await
        .map_err(|error| {
            Failure::new(
                "Request a cloud registration challenge",
                error.without_url(),
            )
        })?;
    if response.status() != StatusCode::OK {
        return Ok(response);
    }
    let mut body = Vec::with_capacity(43);
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        Failure::new("Read the cloud registration challenge", error.without_url())
    })? {
        if body.len() + chunk.len() > 43 {
            return Err(Failure::new(
                "Invalid registration challenge",
                "Response exceeded 43 bytes",
            ));
        }
        body.extend_from_slice(&chunk);
    }
    let challenge = String::from_utf8(body).map_err(|error| {
        Failure::new(
            "Decode the cloud registration challenge",
            error.utf8_error(),
        )
    })?;
    if !crate::auth::valid_secret(&challenge) {
        return Err(Failure::new(
            "Invalid registration challenge",
            "Expected a 43-character base64url value",
        ));
    }
    let (challenge, work) = tokio::task::spawn_blocking(move || {
        let work = solve_challenge(&challenge);
        (challenge, work)
    })
    .await
    .map_err(|error| Failure::new("Run the cloud registration challenge task", error))?;
    let work = work.ok_or_else(|| {
        Failure::new(
            "Solve the cloud registration challenge",
            "Exceeded the work budget",
        )
    })?;
    let timestamp = Utc::now().timestamp();
    let message = format!(
        "nodeye-instance-register-v2\n{id}\n{timestamp}\n{challenge}\n{work}\n{display_name}"
    );
    let registration = Registration {
        identity,
        display_name,
        timestamp,
        challenge,
        work,
        signature: signature(key, &message),
    };
    let response = client
        .post(
            origin
                .join("/api/instances/register")
                .map_err(|error| Failure::new("Build the cloud registration URL", error))?,
        )
        .json(&registration)
        .send()
        .await
        .map_err(|error| {
            Failure::new(
                "Register this installation with the hosted API",
                error.without_url(),
            )
        })?;
    if response.status() == StatusCode::NO_CONTENT {
        log::info!("Registered self-hosted instance {id} with the hosted API");
    }
    Ok(response)
}

fn solve_challenge(challenge: &str) -> Option<u32> {
    let mut input = [0; 47];
    input[..43].copy_from_slice(challenge.as_bytes());
    // Each challenge requires 18 leading zero bits. Bound work on slower hosts.
    (0_u32..(1 << 22)).find(|work| {
        input[43..].copy_from_slice(&work.to_be_bytes());
        let hash = digest(&SHA256, &input);
        let hash = hash.as_ref();
        hash[0] == 0 && hash[1] == 0 && hash[2] < 64
    })
}

fn signature(key: &Ed25519KeyPair, message: &str) -> String {
    URL_SAFE_NO_PAD.encode(key.sign(message.as_bytes()).as_ref())
}

#[derive(sqlx::FromRow)]
struct Identity {
    instance_id: Hyphenated,
    seed: Vec<u8>,
}

async fn load_identity(db: &SqlitePool, origin: &str) -> Result<Option<Identity>, sqlx::Error> {
    if !crate::auth::configured(db).await? {
        return Ok(None);
    }
    // Identity generation waits for the local setup transaction to commit.
    sqlx::query(
        "INSERT INTO cloud_identity (origin, seed, instance_id)
         SELECT ?1, ?2, id FROM local_instance WHERE singleton = 1
         ON CONFLICT (origin) DO NOTHING",
    )
    .bind(origin)
    .bind(rand::random::<[u8; 32]>().as_slice())
    .execute(db)
    .await?;
    sqlx::query_as("SELECT instance_id, seed FROM cloud_identity WHERE origin = ?1")
        .bind(origin)
        .fetch_optional(db)
        .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CheckIn<'a> {
    id: Uuid,
    display_name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    online_agent_count: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grpc_received_bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grpc_sent_bytes: Option<i64>,
    timestamp: i64,
    signature: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublicIdentity {
    id: Uuid,
    public_key: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Registration<'a> {
    #[serde(flatten)]
    identity: PublicIdentity,
    display_name: &'a str,
    timestamp: i64,
    challenge: String,
    work: u32,
    signature: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_the_cloud_origin_and_rejects_alternate_origins_in_release_builds() {
        assert_eq!(origin(None).unwrap().as_str(), "https://api.nodeye.app/");
        for url in [
            "https://cloud.nodeye.app",
            "https://api.nodeye.app.other.test",
            "https://api.nodeye.app:8443",
            "http://api.nodeye.app",
            "https://user@api.nodeye.app",
            "https://api.nodeye.app/path",
            "https://api.nodeye.app?x=1",
            "https://api.nodeye.app#fragment",
        ] {
            assert!(origin(Some(url)).is_err(), "{url}");
        }
        for url in ["http://127.0.0.1:4000", "http://host.docker.internal:4000"] {
            assert_eq!(
                origin(Some(url)).is_ok(),
                cfg!(feature = "development-cloud")
            );
        }
    }
}
