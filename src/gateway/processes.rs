use axum::http::StatusCode;
use serde::Deserialize;

use super::*;

const PAGE_SIZE: usize = 10;
const PROCESS_SAMPLE_FAILED: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "process_sample_failed",
    "The agent could not read the process list.",
);

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Sort {
    Cpu,
    Memory,
    Name,
}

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
    let processes: Vec<_> = page
        .processes
        .into_iter()
        .take(PAGE_SIZE)
        .map(|process| {
            json!({
                "pid": process.pid,
                "name": process.name.chars().take(128).collect::<String>(),
                "cpu_percent": process.cpu_percent,
                "memory_bytes": process.memory_bytes,
                "uptime_seconds": process.uptime_seconds,
                "command_line": process.command_line.map(|line| line.chars().take(2049).collect::<String>()),
            })
        })
        .collect();
    Ok(json!({
        "page": page.page,
        "page_count": page.page_count,
        "name_sort_available": name_sort_available,
        "processes": processes,
    }))
}

impl Gateway {
    async fn read_host_processes(
        &self,
        agent: Uuid,
        sort: Sort,
        page: u32,
        refresh: bool,
    ) -> Result<(wire::HostProcessPage, bool), Problem> {
        let (reads, name_sort_available) = {
            let agents = self.agents.lock().expect("agent registry");
            let link = agents
                .get(&agent)
                .filter(|link| !*link.cancelled.borrow())
                .ok_or(Problem::OFFLINE)?;
            if !link.host_processes {
                return Err(Problem(
                    StatusCode::CONFLICT,
                    "agent_upgrade_required",
                    "Update the agent to view host processes.",
                ));
            }
            (Arc::clone(&link.process_reads), link.process_name_sort)
        };
        // Multiple consoles can read pages from the same agent snapshot in order.
        let _read = tokio::time::timeout(Duration::from_secs(2), reads.lock())
            .await
            .map_err(|_| Problem::LIMITED)?;

        let id = Uuid::new_v4();
        let (sender, receiver) = oneshot::channel();
        {
            let mut agents = self.agents.lock().expect("agent registry");
            let link = agents
                .get_mut(&agent)
                .filter(|link| {
                    !*link.cancelled.borrow() && Arc::ptr_eq(&link.process_reads, &reads)
                })
                .ok_or(Problem::OFFLINE)?;
            if link
                .process_request
                .as_ref()
                .is_some_and(|(_, sender)| !sender.is_closed())
            {
                return Err(Problem::OFFLINE);
            }
            let sort = match sort {
                Sort::Name if name_sort_available => wire::ProcessSort::Name,
                Sort::Name | Sort::Cpu => wire::ProcessSort::Cpu,
                Sort::Memory => wire::ProcessSort::Memory,
            };
            link.commands
                .try_send(Ok(ServerFrame {
                    payload: Some(ServerPayload::ReadHostProcesses(wire::ReadHostProcesses {
                        request_id: id.to_string(),
                        sort: sort.into(),
                        page,
                        refresh,
                    })),
                }))
                .map_err(|_| Problem::OFFLINE)?;
            link.process_request = Some((id, sender));
        }
        let response = tokio::time::timeout(Duration::from_secs(7), receiver)
            .await
            .map_err(|_| PROCESS_SAMPLE_FAILED)?
            .map_err(|_| Problem::OFFLINE)?;
        if response.failed {
            return Err(PROCESS_SAMPLE_FAILED);
        }
        Ok((response, name_sort_available))
    }

    pub(super) fn finish_host_processes(&self, agent: Uuid, page: wire::HostProcessPage) {
        let Ok(id) = Uuid::parse_str(&page.request_id) else {
            return;
        };
        let mut agents = self.agents.lock().expect("agent registry");
        if let Some(link) = agents.get_mut(&agent)
            && link
                .process_request
                .as_ref()
                .is_some_and(|pending| pending.0 == id)
            && let Some((_, sender)) = link.process_request.take()
        {
            let _ = sender.send(page);
        }
    }
}
