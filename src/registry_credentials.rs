use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::STANDARD};
use nodeye_monitoring::{
    protocol::RegistryCredential,
    registry_credentials::{
        CredentialInput, MAX_CREDENTIALS, normalize_registry, reference_registry,
    },
};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use serde_json::{Value, json};

use crate::{
    App,
    audit::{self, Actor, Module},
    auth::Problem,
};

const UNAVAILABLE: Problem = Problem::new(
    StatusCode::SERVICE_UNAVAILABLE,
    "credential_unavailable",
    "Docker credentials could not be decrypted. Save the password again.",
);

pub(crate) struct Key(LessSafeKey);

impl Key {
    pub(crate) fn new(bytes: &[u8; 32]) -> Self {
        Self(LessSafeKey::new(
            UnboundKey::new(&aead::AES_256_GCM, bytes).expect("32-byte AES key"),
        ))
    }

    /// The installation lock is held when this file is opened or created.
    pub(crate) fn load(database: &Path) -> io::Result<Self> {
        let mut path = database.canonicalize()?.into_os_string();
        path.push(".registry-key");
        let path = Path::new(&path);
        match fs::symlink_metadata(path) {
            Ok(metadata) => {
                if !metadata.is_file()
                    || metadata.permissions().mode() & 0o077 != 0
                    || metadata.len() != 32
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Docker credential key must be a private 32-byte file",
                    ));
                }
                let bytes: [u8; 32] = fs::read(path)?
                    .try_into()
                    .map_err(|_| io::ErrorKind::InvalidData)?;
                Ok(Self::new(&bytes))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // Publish the key only after successfully writing it. A partial write
                // or a process exit cannot leave an unusable installation key.
                let temporary =
                    path.with_extension(format!("registry-key.{}.tmp", uuid::Uuid::new_v4()));
                let bytes = rand::random::<[u8; 32]>();
                let result = (|| {
                    let mut file = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&temporary)?;
                    file.write_all(&bytes)?;
                    file.sync_all()?;
                    fs::rename(&temporary, path)
                })();
                if let Err(error) = result {
                    let _ = fs::remove_file(temporary);
                    return Err(error);
                }
                Ok(Self::new(&bytes))
            }
            Err(error) => Err(error),
        }
    }

    fn encrypt(&self, row: &RegistryCredential) -> Result<String, Problem> {
        let nonce = rand::random::<[u8; 12]>();
        let mut bytes = row.password.as_bytes().to_vec();
        self.0
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(binding(&row.registry, &row.username)),
                &mut bytes,
            )
            .map_err(|_| UNAVAILABLE)?;
        Ok(STANDARD.encode([nonce.as_slice(), &bytes].concat()))
    }

    fn decrypt(&self, registry: &str, username: &str, value: &str) -> Result<String, Problem> {
        let mut bytes = STANDARD.decode(value).map_err(|_| UNAVAILABLE)?;
        let (nonce, ciphertext) = bytes.split_at_mut_checked(12).ok_or(UNAVAILABLE)?;
        let nonce: [u8; 12] = nonce.try_into().map_err(|_| UNAVAILABLE)?;
        let data = self
            .0
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(binding(registry, username)),
                ciphertext,
            )
            .map_err(|_| UNAVAILABLE)?;
        String::from_utf8(data.to_vec()).map_err(|_| UNAVAILABLE)
    }
}

fn binding(registry: &str, username: &str) -> String {
    format!("docker-credential\0{registry}\0{username}")
}

pub(crate) async fn list(app: &App) -> Result<Value, Problem> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT registry, username FROM docker_credential ORDER BY registry LIMIT ?1",
    )
    .bind(MAX_CREDENTIALS)
    .fetch_all(&app.db)
    .await?;
    Ok(json!(
        rows.into_iter()
            .map(|(registry, username)| json!({"registry": registry, "username": username}))
            .collect::<Vec<_>>()
    ))
}

pub(crate) async fn save(
    app: &App,
    actor: Actor<'_>,
    input: CredentialInput,
    replace: bool,
) -> Result<Value, Problem> {
    let credential = input.validate().map_err(invalid)?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let existing: Option<(String, String)> = sqlx::query_as(
        "SELECT username, encrypted_password FROM docker_credential WHERE registry=?1",
    )
    .bind(&credential.registry)
    .fetch_optional(&mut *tx)
    .await?;
    if existing.is_some() != replace {
        return Err(if replace {
            Problem::MISSING
        } else {
            Problem::new(
                StatusCode::CONFLICT,
                "registry_exists",
                "Credentials for this registry already exist.",
            )
        });
    }
    if let Some((username, encrypted)) = &existing {
        if username == &credential.username
            && app
                .registry_key
                .decrypt(&credential.registry, username, encrypted)
                .is_ok_and(|secret| secret == credential.password)
        {
            return Ok(json!({"registry": credential.registry, "username": credential.username}));
        }
    } else if sqlx::query_scalar::<_, i64>("SELECT count(*) FROM docker_credential")
        .fetch_one(&mut *tx)
        .await?
        >= MAX_CREDENTIALS
    {
        return Err(Problem::new(
            StatusCode::CONFLICT,
            "registry_limit_reached",
            "Remove a Docker credential before adding another. The limit is 100.",
        ));
    }
    let encrypted = app.registry_key.encrypt(&credential)?;
    sqlx::query("INSERT INTO docker_credential(registry,username,encrypted_password) VALUES (?1,?2,?3) ON CONFLICT(registry) DO UPDATE SET username=excluded.username, encrypted_password=excluded.encrypted_password")
        .bind(&credential.registry).bind(&credential.username).bind(encrypted).execute(&mut *tx).await?;
    audit::record(
        &mut tx,
        actor,
        Module::Docker,
        if replace {
            "Updated Docker credential"
        } else {
            "Added Docker credential"
        },
        &credential.registry,
    )
    .await?;
    tx.commit().await?;
    app.registry_changed.notify_one();
    log::info!(
        "Saved Docker credential for registry {}",
        credential.registry
    );
    Ok(json!({"registry": credential.registry, "username": credential.username}))
}

pub(crate) async fn remove(app: &App, actor: Actor<'_>, registry: &str) -> Result<Value, Problem> {
    let registry = normalize_registry(registry).ok_or_else(|| invalid("invalid_registry"))?;
    let mut tx = app.db.begin().await?;
    if sqlx::query("DELETE FROM docker_credential WHERE registry=?1")
        .bind(&registry)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        == 0
    {
        return Err(Problem::MISSING);
    }
    audit::record(
        &mut tx,
        actor,
        Module::Docker,
        "Removed Docker credential",
        &registry,
    )
    .await?;
    tx.commit().await?;
    app.registry_changed.notify_one();
    log::info!("Removed Docker credential for registry {registry}");
    Ok(json!(null))
}

pub(crate) async fn for_image<'db>(
    app: &App,
    db: impl sqlx::SqliteExecutor<'db>,
    reference: &str,
) -> Result<Option<RegistryCredential>, Problem> {
    let Some(registry) = reference_registry(reference) else {
        return Ok(None);
    };
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT username, encrypted_password FROM docker_credential WHERE registry=?1",
    )
    .bind(&registry)
    .fetch_optional(db)
    .await?;
    row.map(|(username, encrypted)| {
        let password = app.registry_key.decrypt(&registry, &username, &encrypted)?;
        Ok(RegistryCredential {
            registry,
            username,
            password,
        })
    })
    .transpose()
}

fn invalid(code: &'static str) -> Problem {
    let message = match code {
        "invalid_registry" => "Enter a valid registry hostname and optional port.",
        "invalid_registry_username" => "Enter a valid registry username.",
        _ => "Enter a valid password or access token.",
    };
    Problem::new(StatusCode::BAD_REQUEST, code, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn stored_credentials_and_private_key_survive_reopening() {
        let directory =
            std::env::temp_dir().join(format!("nodeye-registry-key-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let database = directory.join("state.sqlite3");
        let paths = (database.clone(), directory.join("metrics.sqlite3"));
        let credential = RegistryCredential {
            registry: "registry.example".into(),
            username: "robot".into(),
            password: "private-token".into(),
        };
        let encrypted = {
            let (db, _locks) = crate::database::open(paths.clone()).await.unwrap();
            let key = Key::load(&database).unwrap();
            let encrypted = key.encrypt(&credential).unwrap();
            sqlx::query("INSERT INTO docker_credential(registry,username,encrypted_password) VALUES (?1,?2,?3)")
                .bind(&credential.registry)
                .bind(&credential.username)
                .bind(&encrypted)
                .execute(&db)
                .await
                .unwrap();
            db.close().await;
            encrypted
        };

        // Reopen both persistent files as a new server process would after recreation.
        let (db, locks) = crate::database::open(paths).await.unwrap();
        let reopened = Key::load(&database).unwrap();
        let (registry, username, stored): (String, String, String) =
            sqlx::query_as("SELECT registry,username,encrypted_password FROM docker_credential")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(registry, credential.registry);
        assert_eq!(username, credential.username);
        assert_eq!(stored, encrypted);
        let key_path = directory.join("state.sqlite3.registry-key");
        assert_eq!(
            fs::metadata(key_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            reopened.decrypt(&registry, &username, &stored).unwrap(),
            "private-token"
        );
        db.close().await;
        drop(locks);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn encrypts_and_binds_password_to_registry_and_username() {
        let key = Key::new(&[1; 32]);
        let credential = RegistryCredential {
            registry: "registry.example".into(),
            username: "user".into(),
            password: "secret-token".into(),
        };
        let first = key.encrypt(&credential).unwrap();
        assert_ne!(first, key.encrypt(&credential).unwrap());
        assert_eq!(
            key.decrypt(&credential.registry, &credential.username, &first)
                .unwrap(),
            "secret-token"
        );
        assert!(
            key.decrypt("other.example", &credential.username, &first)
                .is_err()
        );
        assert!(
            Key::new(&[2; 32])
                .decrypt(&credential.registry, &credential.username, &first)
                .is_err()
        );
    }
}
