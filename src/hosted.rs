use std::{error::Error, fs::File, future::Future, net::IpAddr, path::Path, sync::Arc};

use axum::{
    extract::ws::{WebSocket, WebSocketUpgrade},
    response::Response,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono_tz::Tz;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use tokio::{
    sync::{Mutex, OwnedSemaphorePermit, Semaphore, watch},
    task::JoinSet,
};
use tonic::{Request, Status, Streaming};
use url::Url;
use uuid::Uuid;

use crate::{
    App, Config, audit, auth, database, gateway, image_updates, monitor, protocol::AgentFrame, web,
};

pub const AGENT_ORIGIN: &str = "https://api.nodeye.app";

/// Signs the routing portion of an enrollment before the hosted gateway opens a workspace.
pub struct CloudEnrollment {
    id: Uuid,
    key: [u8; 32],
}

impl CloudEnrollment {
    pub fn new(id: Uuid, key: [u8; 32]) -> Self {
        Self { id, key }
    }

    pub(crate) fn sign(&self, credential: &str) -> String {
        let payload = format!("{credential}.{}", self.id);
        let mut mac = self.mac();
        mac.update(payload.as_bytes());
        let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        format!("{payload}.{signature}")
    }

    pub fn route(token: &str) -> Option<Uuid> {
        let (_, workspace, _, _) = Self::parts(token)?;
        Some(workspace)
    }

    pub fn verify(&self, token: &str) -> Option<Uuid> {
        let (agent, workspace, payload, signature) = Self::parts(token)?;
        if workspace != self.id {
            return None;
        }
        let decoded = URL_SAFE_NO_PAD.decode(signature).ok()?;
        let mut mac = self.mac();
        mac.update(payload.as_bytes());
        mac.verify_slice(&decoded).ok()?;
        Some(agent)
    }

    fn parts(token: &str) -> Option<(Uuid, Uuid, &str, &str)> {
        let (payload, signature) = token.rsplit_once('.')?;
        let (credential, workspace) = payload.rsplit_once('.')?;
        let (agent, secret) = credential.split_once('.')?;
        if agent.len() != 36
            || workspace.len() != 36
            || !auth::valid_secret(signature)
            || !auth::valid_secret(secret)
        {
            return None;
        }
        Some((
            Uuid::parse_str(agent).ok()?,
            Uuid::parse_str(workspace).ok()?,
            payload,
            signature,
        ))
    }

    fn mac(&self) -> Hmac<Sha256> {
        Hmac::new_from_slice(&self.key).expect("HMAC accepts every key length")
    }
}

pub(crate) struct HostedAgent {
    pub(crate) stop: watch::Receiver<bool>,
    _workspace: Arc<CloudWorkspace>,
    _permit: OwnedSemaphorePermit,
}

/// A hosted account's isolated monitoring state, live agent registry and maintenance jobs.
pub struct CloudWorkspace {
    app: App,
    workers: JoinSet<()>,
    _locks: [File; 2],
}

impl CloudWorkspace {
    pub async fn open(
        root: &Path,
        enrollment: CloudEnrollment,
    ) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let directory = root.join(enrollment.id.to_string());
        let origin = Url::parse(AGENT_ORIGIN)?;
        let config = Arc::new(Config {
            origin: origin.clone(),
            default_server_url: AGENT_ORIGIN.into(),
            cloud_origin: origin,
            browser_origin_wildcard: false,
            cloudflare_ranges: Vec::new(),
            addr: ([127, 0, 0, 1], 0).into(),
            tls: None,
            ui: Default::default(),
        });
        let (db, locks) = database::open_with_limits(
            (
                directory.join("workspace.sqlite3"),
                directory.join("metrics.sqlite3"),
            ),
            true,
        )
        .await?;
        sqlx::query(
            "INSERT INTO local_instance (singleton,id,name,password_hash) VALUES (1,?1,'Cloud','')
             ON CONFLICT (singleton) DO NOTHING",
        )
        .bind(enrollment.id.hyphenated())
        .execute(&db)
        .await?;

        let (log_zone, _) = watch::channel(Tz::UTC);
        crate::load_log_zone(&db, &log_zone).await?;
        let app = App {
            db,
            config,
            auth_limits: Arc::new(auth::RateLimit::new(8, 45, 60)),
            grpc_limits: Arc::new(auth::RateLimit::new(30, 300, 60)),
            socket_limits: Arc::new(auth::RateLimit::new(30, 300, 60)),
            passwords: Arc::new(Semaphore::new(1)),
            sockets: Arc::new(Semaphore::new(8)),
            gateway: Arc::new(gateway::Gateway::default()),
            log_zone,
            general_settings: Arc::new(Mutex::new(())),
            setup_hash: None,
            browser_proof_key: rand::random(),
            cloud_enrollment: Some(Arc::new(enrollment)),
        };
        let mut workers = JoinSet::new();
        workers.spawn(monitor::run(app.clone()));
        workers.spawn(audit::run_retention(app.db.clone()));
        workers.spawn(image_updates::run(app.clone()));
        Ok(Self {
            app,
            workers,
            _locks: locks,
        })
    }

    /// Finish maintenance and release the exclusive database locks before reopening.
    pub async fn close(mut self) {
        self.workers.shutdown().await;
        self.app.db.close().await;
    }

    pub fn browser_upgrade<Auth>(
        self: Arc<Self>,
        upgrade: WebSocketUpgrade,
        ip: IpAddr,
        mut stop: watch::Receiver<bool>,
        authorize: impl Fn() -> Auth + Send + 'static,
    ) -> Option<Response>
    where
        Auth: Future<Output = Option<String>> + Send,
    {
        let permit = self.app.sockets.clone().try_acquire_owned().ok()?;
        Some(
            upgrade
                .protocols(["nodeye.v1"])
                .max_message_size(web::MAX_COMMAND_BYTES)
                .max_frame_size(web::MAX_COMMAND_BYTES)
                .max_write_buffer_size(1024 * 1024)
                .on_upgrade(move |socket: WebSocket| async move {
                    let shutdown = async {
                        let _ = stop.wait_for(|stop| *stop).await;
                    };
                    web::serve(socket, self.app.clone(), ip, shutdown, move || {
                        let check = authorize();
                        async move { Ok(check.await) }
                    })
                    .await;
                    drop(permit);
                    drop(self);
                }),
        )
    }

    pub async fn agent_connect(
        self: Arc<Self>,
        request: Request<Streaming<AgentFrame>>,
        stop: watch::Receiver<bool>,
        permit: OwnedSemaphorePermit,
    ) -> Result<tonic::Response<gateway::AgentResponseStream>, Status> {
        let hosted = HostedAgent {
            stop,
            _workspace: self.clone(),
            _permit: permit,
        };
        gateway::accept_session(&self.app, request, Some(hosted)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reopening_a_cloud_workspace_preserves_its_server_and_settings() {
        let root = std::env::temp_dir().join(format!("nodeye-workspace-{}", Uuid::new_v4()));
        let id = Uuid::new_v4();
        let workspace = CloudWorkspace::open(&root, CloudEnrollment::new(id, [7; 32]))
            .await
            .unwrap();
        let agent = Uuid::new_v4();
        crate::enrollment::create(
            &workspace.app.db,
            AGENT_ORIGIN,
            audit::Actor::new("Operator", [127, 0, 0, 1].into()),
            agent,
            Some("Private NAS"),
            workspace.app.cloud_enrollment.as_deref(),
        )
        .await
        .unwrap();
        sqlx::query("UPDATE local_instance SET time_zone='Asia/Manila' WHERE singleton=1")
            .execute(&workspace.app.db)
            .await
            .unwrap();
        workspace.close().await;

        let reopened = CloudWorkspace::open(&root, CloudEnrollment::new(id, [7; 32]))
            .await
            .unwrap();
        let name: String = sqlx::query_scalar("SELECT name FROM agent WHERE id=?1 AND ready")
            .bind(agent.hyphenated())
            .fetch_one(&reopened.app.db)
            .await
            .unwrap();
        assert_eq!(name, "Private NAS");
        assert_eq!(
            crate::settings::time_zone(&reopened.app.db).await.unwrap(),
            "Asia/Manila"
        );
        reopened.close().await;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cloud_credentials_bind_the_agent_and_workspace_to_the_signature() {
        let workspace = Uuid::new_v4();
        let agent = Uuid::new_v4();
        let enrollment = CloudEnrollment::new(workspace, [7; 32]);
        let token = enrollment.sign(&format!("{agent}.{}", auth::secret()));
        assert_eq!(CloudEnrollment::route(&token), Some(workspace));
        assert_eq!(enrollment.verify(&token), Some(agent));
        assert_eq!(
            enrollment.verify(&token.replacen(&agent.to_string(), &Uuid::new_v4().to_string(), 1)),
            None
        );
        assert_eq!(
            CloudEnrollment::new(workspace, [8; 32]).verify(&token),
            None
        );
        assert_eq!(
            CloudEnrollment::new(Uuid::new_v4(), [7; 32]).verify(&token),
            None
        );
    }
}
