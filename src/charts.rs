use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{App, auth::Problem};

#[derive(Deserialize)]
pub enum Range {
    #[serde(rename = "live")]
    Live,
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "12h")]
    HalfDay,
    #[serde(rename = "24h")]
    Day,
    #[serde(rename = "7d")]
    Week,
    #[serde(rename = "30d")]
    Month,
}

pub async fn history(
    app: &App,
    agent: Uuid,
    range: Range,
    probe: Option<Uuid>,
) -> Result<Value, Problem> {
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
    let (seconds, step) = match range {
        Range::Live => (60, 1),
        Range::Hour => (3_600, 30),
        Range::HalfDay => (43_200, 360),
        Range::Day => (86_400, 720),
        Range::Week => (604_800, 5_040),
        Range::Month => (2_592_000, 21_600),
    };
    let end = Utc::now().timestamp_millis();
    let start = end - seconds * 1_000;
    let frames = if matches!(range, Range::Live) {
        app.gateway
            .samples(agent)
            .into_iter()
            .filter(|sample| {
                sample["observed_at"]
                    .as_str()
                    .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok())
                    .is_some_and(|time| time.timestamp_millis() >= start)
            })
            .map(|sample| frame(&sample, logical_cpus))
            .collect()
    } else {
        app.gateway
            .history(agent, start, end, step, logical_cpus)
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
            .bind(start).bind(end).bind(i64::from(step) * 1_000).fetch_all(&app.db).await?
    } else {
        Vec::new()
    };
    Ok(json!({"start":start,"end":end,"step":step,"frames":frames,"latency":latency}))
}

pub fn frame(sample: &Value, logical_cpus: Option<u32>) -> Value {
    let host = &sample["host"];
    let root = host["filesystems"].as_array().and_then(|disks| {
        disks.iter().find(|disk| disk["path"] == "/").or_else(|| {
            // VM-backed agents can report a shared host filesystem in place of "/".
            (disks.len() == 1).then(|| &disks[0])
        })
    });
    let links = host["network"].as_array().into_iter().flatten();
    let eligible = links.clone().filter(|link| bandwidth_interface(link));
    let bandwidth = json!({
        "receive_rate": sum_rates(eligible.clone(), "receive_rate"),
        "transmit_rate": sum_rates(eligible, "transmit_rate"),
    });
    let network: Vec<_> = links
        .take(64)
        .map(|link| json!([link["name"], link["receive_rate"], link["transmit_rate"]]))
        .collect();
    let containers: Vec<_> = sample["containers"]
        .as_array()
        .into_iter()
        .flatten()
        .take(500)
        .map(|container| {
            let links = container["network"].as_array().into_iter().flatten();
            json!([
                container["id"],
                container["name"],
                container["host_cpu_percent"]
                    .as_f64()
                    .or_else(|| {
                        // Earlier agent samples stored CPU usage in logical-core units.
                        let cores = logical_cpus.filter(|count| *count > 0)?;
                        Some(container["cpu"].as_f64()? / f64::from(cores))
                    })
                    .filter(|percent| (0.0..=100.0).contains(percent)),
                container["memory"]["used"],
                sum_rates(links.clone(), "receive_rate"),
                sum_rates(links, "transmit_rate"),
            ])
        })
        .collect();
    json!({
        "time": sample["observed_at"],
        "cpu": host["cpu"], "memory": host["memory"], "disk": root,
        "disk_io": host["root_disk"], "load": host["load"],
        "network": network, "bandwidth": bandwidth, "containers": containers,
        "docker_available":sample["docker_available"]
    })
}

fn bandwidth_interface(link: &Value) -> bool {
    let Some(name) = link["name"].as_str() else {
        return false;
    };
    // Use the default interface exclusions from Beszel's bandwidth collector.
    !["lo", "docker", "br-", "veth", "bond", "cali"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        && link["received"].as_u64().is_some_and(|bytes| bytes > 0)
        && link["transmitted"].as_u64().is_some_and(|bytes| bytes > 0)
}

fn sum_rates<'a>(links: impl Iterator<Item = &'a Value>, field: &str) -> Option<f64> {
    links
        .filter_map(|link| link[field].as_f64())
        .reduce(|total, rate| total + rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_frames_use_the_host_cpu_scale_for_new_and_legacy_samples() {
        let persisted = json!({"containers":[
            {"id":"new", "cpu":100.0, "host_cpu_percent":25.0},
            {"id":"old", "cpu":100.0},
            {"id":"idle", "cpu":0.0, "host_cpu_percent":0.0},
            {"id":"invalid", "cpu":500.0, "host_cpu_percent":125.0}
        ]});
        let with_capacity = frame(&persisted, Some(4));
        assert_eq!(with_capacity["containers"][0][2], json!(25.0));
        assert_eq!(with_capacity["containers"][1][2], json!(25.0));
        assert_eq!(with_capacity["containers"][2][2], json!(0.0));
        assert!(with_capacity["containers"][3][2].is_null());
        assert!(frame(&persisted, None)["containers"][1][2].is_null());
    }

    #[test]
    fn bandwidth_combines_active_host_interfaces() {
        let sample = json!({"host": {"network": [
            {"name": "eth0", "received": 100, "transmitted": 100, "receive_rate": 12},
            {"name": "wlan0", "received": 100, "transmitted": 100, "receive_rate": 8},
            {"name": "docker0", "received": 100, "transmitted": 100, "receive_rate": 50, "transmit_rate": 50},
            {"name": "eth1", "received": 100, "transmitted": 0, "receive_rate": 40},
        ]}});
        assert_eq!(
            frame(&sample, None)["bandwidth"],
            json!({"receive_rate": 20.0, "transmit_rate": null})
        );
    }
}
