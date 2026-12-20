use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::auth::Problem;
use nodeye_monitoring::activity::{self, STORAGE_CACHE_SECONDS, StorageSnapshot};
use nodeye_monitoring::docker::ProcessSort as Sort;
use nodeye_monitoring::docker::{MAX_PROCESS_SEARCH_BYTES, process_page};
use serde_json::{Value, json};
use uuid::Uuid;

pub(crate) async fn list(
    app: &crate::App,
    agent: Uuid,
    sort: Sort,
    page: u32,
    refresh: bool,
    search: Option<String>,
) -> Result<Value, Problem> {
    if page == 0
        || search
            .as_deref()
            .is_some_and(|search| search.trim().len() > MAX_PROCESS_SEARCH_BYTES)
    {
        return Err(Problem::INVALID);
    }
    require_enabled(app, agent).await?;
    let (page, name_sort_available) = app
        .gateway
        .read_host_processes(agent, sort, page, refresh, search)
        .await?;
    Ok(process_page(page, name_sort_available))
}

pub(crate) async fn activity(
    app: &crate::App,
    agent: Uuid,
    query: nodeye_monitoring::activity::Query,
) -> Result<Value, Problem> {
    require_enabled(app, agent).await?;
    Ok(nodeye_monitoring::activity::read(&app.gateway, agent, query).await?)
}

async fn require_enabled(app: &crate::App, agent: Uuid) -> Result<(), Problem> {
    let enabled = sqlx::query_scalar::<_, bool>("SELECT enabled FROM agent WHERE id=?1 AND ready")
        .bind(agent.hyphenated())
        .fetch_optional(&app.db)
        .await?
        .ok_or(Problem::MISSING)?;
    if !enabled {
        return Err(Problem::OFFLINE);
    }
    Ok(())
}

type StorageKey = (Uuid, String, String);

struct CachedStorage {
    snapshot: Arc<StorageSnapshot>,
    expires_at: Instant,
}

/// The installation's cache is shared by its connected consoles.
#[derive(Default)]
pub(crate) struct StorageCache {
    entries: Mutex<HashMap<StorageKey, CachedStorage>>,
}

impl StorageCache {
    fn get(&self, key: &StorageKey) -> Option<Arc<StorageSnapshot>> {
        let mut entries = self.entries.lock().expect("storage cache");
        let entry = entries.get(key)?;
        if entry.expires_at > Instant::now() {
            Some(Arc::clone(&entry.snapshot))
        } else {
            entries.remove(key);
            None
        }
    }

    fn put(&self, key: StorageKey, snapshot: StorageSnapshot) {
        let mut entries = self.entries.lock().expect("storage cache");
        let now = Instant::now();
        // A concurrent completed read may already have populated this key.
        if entries
            .get(&key)
            .is_none_or(|entry| entry.expires_at <= now)
        {
            entries.insert(
                key,
                CachedStorage {
                    snapshot: Arc::new(snapshot),
                    expires_at: now + Duration::from_secs(STORAGE_CACHE_SECONDS),
                },
            );
        }
    }

    pub(crate) fn expire(&self) {
        let now = Instant::now();
        self.entries
            .lock()
            .expect("storage cache")
            .retain(|_, entry| entry.expires_at > now);
    }
}

pub(crate) async fn storage(
    app: &crate::App,
    agent: Uuid,
    mount: String,
    directory: String,
    id: Uuid,
    sender: tokio::sync::mpsc::Sender<Value>,
) -> Result<Value, Problem> {
    require_enabled(app, agent).await?;
    activity::validate_storage_path(&mount, &directory)?;
    app.gateway.require_storage_agent(agent)?;
    let key = (agent, mount.clone(), directory.clone());
    if let Some(snapshot) = app.storage_cache.get(&key) {
        snapshot.replay(id, &sender).await?;
        return Ok(json!({"partial":false}));
    }
    let scan = activity::stream_storage(&app.gateway, agent, mount, directory, id, sender).await?;
    if let Some(snapshot) = scan.snapshot {
        app.storage_cache.put(key, snapshot);
    }
    Ok(json!({"partial":scan.partial}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_cache_is_scoped_and_expires_after_five_minutes() {
        let cache = StorageCache::default();
        let agent = Uuid::new_v4();
        let key = (agent, "/".into(), "data".into());
        let snapshot = || {
            serde_json::from_value::<StorageSnapshot>(json!({"rows": [
                {"name":"small","bytes":4096,"directory":true}
            ]}))
            .unwrap()
        };
        let before = Instant::now();
        cache.put(key.clone(), snapshot());
        assert!(cache.get(&key).is_some());
        assert!(
            cache
                .get(&(Uuid::new_v4(), "/".into(), "data".into()))
                .is_none()
        );
        assert!(cache.get(&(agent, "/mnt".into(), "data".into())).is_none());
        assert!(cache.get(&(agent, "/".into(), "other".into())).is_none());
        let expires_at = cache.entries.lock().unwrap().get(&key).unwrap().expires_at;
        assert!(expires_at >= before + Duration::from_secs(300));
        assert!(expires_at <= Instant::now() + Duration::from_secs(300));
        cache.put(key.clone(), snapshot());
        assert_eq!(
            cache.entries.lock().unwrap().get(&key).unwrap().expires_at,
            expires_at
        );
        cache
            .entries
            .lock()
            .unwrap()
            .get_mut(&key)
            .unwrap()
            .expires_at = Instant::now();
        assert!(cache.get(&key).is_none());
        cache.put(key.clone(), snapshot());
        cache
            .entries
            .lock()
            .unwrap()
            .get_mut(&key)
            .unwrap()
            .expires_at = Instant::now();
        cache.expire();
        assert!(cache.entries.lock().unwrap().is_empty());
    }
}
