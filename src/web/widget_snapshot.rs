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
    Ok(nodeye_monitoring::dashboard::widget_snapshot(
        &servers,
        uptime,
        recent,
        alerts_today,
    ))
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
}
