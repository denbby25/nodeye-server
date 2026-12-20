use crate::auth::Problem;
use nodeye_monitoring::activity;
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

pub(crate) async fn storage(
    app: &crate::App,
    agent: Uuid,
    mount: String,
    directory: String,
    id: Uuid,
    sender: tokio::sync::mpsc::Sender<Value>,
) -> Result<Value, Problem> {
    require_enabled(app, agent).await?;
    let partial =
        activity::stream_storage_uncached(&app.gateway, agent, mount, directory, id, sender)
            .await?;
    Ok(json!({"partial":partial}))
}
