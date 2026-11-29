use std::{
    env,
    error::Error,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};

pub fn configured_paths() -> Result<(PathBuf, PathBuf), String> {
    let path = configured_path("NODEYE_SERVER_DATABASE_PATH")?
        .unwrap_or_else(|| "nodeye-server.sqlite3".into());
    let metrics = configured_path("NODEYE_SERVER_METRICS_DATABASE_PATH")?
        .unwrap_or_else(|| path.with_extension("metrics.sqlite3"));
    Ok((path, metrics))
}

fn configured_path(key: &str) -> Result<Option<PathBuf>, String> {
    match env::var_os(key) {
        Some(path) if path.is_empty() => Err(format!("{key} must be nonempty")),
        Some(path) => Ok(Some(path.into())),
        None => Ok(None),
    }
}

pub async fn open(
    paths: (PathBuf, PathBuf),
) -> Result<(SqlitePool, [File; 2]), Box<dyn Error + Send + Sync>> {
    open_with_limits(paths, false).await
}

pub(crate) async fn open_with_limits(
    paths: (PathBuf, PathBuf),
    hosted: bool,
) -> Result<(SqlitePool, [File; 2]), Box<dyn Error + Send + Sync>> {
    let ((path, state_lock), (metrics, metrics_lock)) = tokio::task::spawn_blocking(move || {
        let state = prepare(&paths.0)?;
        let metrics = prepare(&paths.1)?;
        let state_file = fs::metadata(&state.0)?;
        let metrics_file = fs::metadata(&metrics.0)?;
        if (state_file.dev(), state_file.ino()) == (metrics_file.dev(), metrics_file.ino()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "system and metrics databases must be different files",
            ));
        }
        Ok((state, metrics))
    })
    .await??;
    let metrics_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options(&metrics))
        .await?;
    if hosted {
        sqlx::query("PRAGMA max_page_count = 65536")
            .execute(&metrics_pool)
            .await?;
    }
    sqlx::migrate!("./metrics-migrations")
        .run(&metrics_pool)
        .await?;
    metrics_pool.close().await;

    // Attach the metrics file on every connection for scoped joins and cleanup.
    let metrics: Arc<str> = metrics
        .into_os_string()
        .into_string()
        .map_err(|_| "metrics database path must be valid UTF-8")?
        .into();
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(3))
        .after_connect(move |conn, _| {
            let metrics = metrics.clone();
            Box::pin(async move {
                sqlx::query("ATTACH DATABASE ?1 AS metrics")
                    .bind(metrics.as_ref())
                    .execute(&mut *conn)
                    .await?;
                if hosted {
                    sqlx::query("PRAGMA main.max_page_count = 32768")
                        .execute(&mut *conn)
                        .await?;
                    sqlx::query("PRAGMA metrics.max_page_count = 65536")
                        .execute(conn)
                        .await?;
                }
                Ok(())
            })
        })
        .connect_with(options(&path))
        .await?;
    sqlx::migrate!().run(&pool).await?;
    if !hosted {
        crate::audit::backfill_search(&pool).await?;
    }
    Ok((pool, [state_lock, metrics_lock]))
}

fn options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(2))
}

fn prepare(path: &Path) -> io::Result<(PathBuf, File)> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let private_file = || {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).mode(0o600);
        options
    };
    private_file().open(path)?;
    let path = path.canonicalize()?;
    // Use a separate lock so only one server owns the monitoring state and dispatches commands.
    let mut lock_path = path.as_os_str().to_os_string();
    lock_path.push(".lock");
    let lock = private_file().open(lock_path)?;
    lock.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => io::Error::new(
            io::ErrorKind::WouldBlock,
            "another nodeye-server process owns this database",
        ),
        TryLockError::Error(error) => error,
    })?;
    Ok((path, lock))
}
