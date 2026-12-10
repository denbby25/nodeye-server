use crate::auth::Problem;
use nodeye_monitoring::docker::ProcessSort as Sort;
use nodeye_monitoring::docker::process_page;
use serde_json::Value;
use uuid::Uuid;

pub(crate) async fn list(
    app: &crate::App,
    agent: Uuid,
    sort: Sort,
    page: u32,
    refresh: bool,
) -> Result<Value, Problem> {
    if page == 0 {
        return Err(Problem::INVALID);
    }
    let enabled = sqlx::query_scalar::<_, bool>("SELECT enabled FROM agent WHERE id=?1 AND ready")
        .bind(agent.hyphenated())
        .fetch_optional(&app.db)
        .await?
        .ok_or(Problem::MISSING)?;
    if !enabled {
        return Err(Problem::OFFLINE);
    }
    let (page, name_sort_available) = app
        .gateway
        .read_host_processes(agent, sort, page, refresh)
        .await?;
    Ok(process_page(page, name_sort_available))
}
