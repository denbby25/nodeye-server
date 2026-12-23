use chrono::Utc;
use nodeye_monitoring::charts::{Fields, History, HistoryProgress, Query, Window};
pub(crate) use nodeye_monitoring::charts::{Range, frame};
use serde_json::{Value, to_value};

use crate::{App, auth::Problem};

pub async fn history(
    app: &App,
    query: Query,
    fields: Fields,
    progress: Option<HistoryProgress>,
) -> Result<Value, Problem> {
    let window = query.window(Utc::now(), fields).ok_or(Problem::INVALID)?;
    let Query {
        agent,
        range,
        probe,
        chart,
        ..
    } = query;
    let exists =
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM agent WHERE id=?1 AND ready)")
            .bind(agent.hyphenated())
            .fetch_one(&app.db)
            .await?;
    if !exists {
        return Err(Problem::MISSING);
    }
    let logical_cpus = app
        .gateway
        .inventory(agent)
        .and_then(|inventory| inventory.data["docker_host"]["cpus"].as_u64())
        .and_then(|cpus| u32::try_from(cpus).ok());
    let Window { start, end, step } = &window;
    let frames = if matches!(range, Range::Live) {
        let frames = window.live_frames(app.gateway.samples(agent), logical_cpus, fields);
        if let Some(progress) = progress {
            progress
                .send_live(&window, frames)
                .await
                .ok_or(Problem::UNAVAILABLE)?;
            Vec::new()
        } else {
            frames
        }
    } else {
        app.gateway
            .history(agent, &window, logical_cpus, fields, progress, chart)
            .await?
    };
    let latency: Vec<Value> = if let Some(probe) = probe.filter(|_| !matches!(range, Range::Live)) {
        sqlx::query_scalar(
            "WITH RECURSIVE slots(start) AS (
                VALUES (?3) UNION ALL SELECT start+?5 FROM slots WHERE start+?5<?4
            )
            SELECT json_object('observed_at',r.observed_at,'success',json(iif(r.success,'true','false')),'latency_ms',r.latency_ms)
            FROM slots JOIN metrics.probe_result r ON r.rowid=(
                SELECT result.rowid FROM metrics.probe_result result
                WHERE result.probe_id=?2 AND result.observed_at>=strftime('%Y-%m-%dT%H:%M:%f000Z',slots.start/1000.0,'unixepoch')
                    AND result.observed_at<strftime('%Y-%m-%dT%H:%M:%f000Z',min(slots.start+?5,?4)/1000.0,'unixepoch')
                ORDER BY result.observed_at DESC LIMIT 1
            )
            WHERE EXISTS (SELECT 1 FROM uptime_probe WHERE id=?2 AND agent_id=?1)
            ORDER BY slots.start"
        ).bind(agent.hyphenated()).bind(probe.hyphenated())
            .bind(start).bind(end).bind(i64::from(*step) * 1_000).fetch_all(&app.db).await?
    } else {
        Vec::new()
    };
    Ok(to_value(History {
        window,
        frames,
        latency,
    })
    .expect("serializable chart history"))
}
