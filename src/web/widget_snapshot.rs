use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

use crate::{App, auth::Problem, monitor};

use super::views::server_rows;

pub(super) async fn read(app: &App) -> Result<Value, Problem> {
    let now = Utc::now();
    let agents = monitor::online_agents(&app.db, &app.gateway.uptime_agents()).await?;
    let uptime = uptime_summary(&app.db, &agents).await?;
    let recent: Vec<(String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT source, created_at FROM alert_event ORDER BY created_at DESC, id DESC LIMIT 5",
    )
    .fetch_all(&app.db)
    .await?;
    let alerts_today: i64 =
        sqlx::query_scalar("SELECT count(*) FROM alert_event WHERE created_at >= ?1")
            .bind(
                (now - TimeDelta::days(1))
                    .format("%Y-%m-%dT%H:%M:%S%.6fZ")
                    .to_string(),
            )
            .fetch_one(&app.db)
            .await?;
    let servers = server_rows(app, true, None).await?;
    Ok(project(&servers, uptime, recent, alerts_today))
}

async fn uptime_summary(
    db: &sqlx::SqlitePool,
    agents: &[uuid::Uuid],
) -> Result<Value, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT json_object(
            'total', count(*),
            'up', count(*) FILTER (WHERE enabled AND NOT maintenance AND connected AND status='up'),
            'down', count(*) FILTER (WHERE enabled AND NOT maintenance AND connected AND status='down'),
            'pending', count(*) FILTER (WHERE enabled AND NOT maintenance AND (NOT connected OR status NOT IN ('up','down'))),
            'maintenance', count(*) FILTER (WHERE enabled AND maintenance),
            'paused', count(*) FILTER (WHERE NOT enabled))
         FROM (SELECT *, coalesce(agent_id IN (SELECT value FROM json_each(?1)), false) AS connected FROM uptime_probe)",
    )
    .bind(json!(agents))
    .fetch_one(db)
    .await
}

fn project(
    servers: &[Value],
    uptime: Value,
    recent: Vec<(String, DateTime<Utc>)>,
    alerts_today: i64,
) -> Value {
    let mut online = 0;
    let mut offline = 0;
    let mut pending = 0;
    let mut paused = 0;
    let mut cpu = 0.0;
    let mut cpu_reporting = 0;
    let mut memory = Capacity::default();
    let mut storage = Capacity::default();
    for server in servers {
        if server["enabled"] == false {
            paused += 1;
        } else if server["online"] == true {
            online += 1;
            if let Some(percent) = server["cpu"].as_f64().filter(|p| (0.0..=100.0).contains(p)) {
                cpu += percent;
                cpu_reporting += 1;
            }
            memory.add(&server["memory"]);
            storage.add(&server["storage"]);
        } else if server["last_seen_at"]
            .as_str()
            .is_some_and(|time| !time.is_empty())
        {
            offline += 1;
        } else {
            pending += 1;
        }
    }
    let recent: Vec<_> = recent
        .into_iter()
        .filter_map(|(source, at)| {
            matches!(source.as_str(), "SERVER" | "UPTIME")
                .then(|| json!({"source": source, "at": at.timestamp_millis()}))
        })
        .collect();
    json!({
        "servers": {"total": servers.len(), "online": online, "offline": offline, "paused": paused, "pending": pending},
        "uptime": uptime,
        "resources": {
            "cpu": (cpu_reporting > 0).then(|| (cpu / f64::from(cpu_reporting)).round() as u8),
            "memory": memory.percent(), "storage": storage.percent(),
        },
        "alerts_today": alerts_today,
        "recent": recent,
    })
}

#[derive(Default)]
struct Capacity {
    used: f64,
    total: f64,
}

impl Capacity {
    fn add(&mut self, metric: &Value) {
        if let (Some(used), Some(total)) = (metric["used"].as_f64(), metric["capacity"].as_f64())
            && total > 0.0
            && (0.0..=total).contains(&used)
        {
            self.used += used;
            self.total += total;
        }
    }

    fn percent(&self) -> Option<u8> {
        (self.total > 0.0).then(|| (self.used / self.total * 100.0).round() as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[tokio::test]
    async fn uptime_summary_distinguishes_down_maintenance_paused_and_disconnected() {
        let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let agent = Uuid::new_v4();
        sqlx::query("INSERT INTO agent (id,name,token_hash) VALUES (?1,'Private host',X'01')")
            .bind(agent.to_string())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO uptime_probe (id, name, target, interval_seconds, agent_id, status, enabled, maintenance)
             VALUES ('1','One','secret.local',30,?1,'up',true,false),
                    ('2','Two','secret.local',30,?1,'down',true,false),
                    ('3','Three','secret.local',30,?1,'down',true,true),
                    ('4','Four','secret.local',30,?1,'down',false,true),
                    ('5','Five','secret.local',30,NULL,'up',true,false)",
        )
        .bind(agent.to_string())
        .execute(&db)
        .await
        .unwrap();
        let summary = uptime_summary(&db, &[agent]).await.unwrap();
        assert_eq!(
            summary,
            json!({"total":5,"up":1,"down":1,"pending":1,"paused":1,"maintenance":1})
        );
    }

    #[test]
    fn fleet_projection_uses_online_samples_and_omits_identifiers() {
        let servers = [
            json!({"name":"private-a","online":true,"cpu":20,"memory":{"used":1,"capacity":2}}),
            json!({"name":"private-b","online":true,"cpu":64,"memory":{"used":1,"capacity":8},"storage":{"path":"/private","used":40,"capacity":50}}),
            json!({"name":"private-c","online":false,"last_seen_at":"previous","cpu":90}),
            json!({"name":"private-d","online":false,"enabled":false}),
        ];
        let summary = project(&servers, json!({}), vec![("SERVER".into(), Utc::now())], 1);
        assert_eq!(
            summary["servers"],
            json!({"total":4,"online":2,"offline":1,"paused":1,"pending":0})
        );
        assert_eq!(
            summary["resources"],
            json!({"cpu":42,"memory":20,"storage":80})
        );
        assert_eq!(summary["recent"][0]["source"], "SERVER");
        assert_eq!(summary["recent"][0].as_object().unwrap().len(), 2);
        assert!(!summary.to_string().contains("private"));
    }
}
