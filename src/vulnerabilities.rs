use std::time::Duration;

use chrono::Utc;
use nodeye_monitoring::{
    alerts::{Category, Details, Source, State},
    gateway::{CHECKS_DISABLED, Gateway, Problem as GatewayProblem},
    vulnerabilities::{DAILY_SCAN, RETRY_INTERVAL, Report, SCAN_LEASE, Scope, local_midnight},
};
use serde_json::{Value, json};
use sqlx::{SqlitePool, types::Json};
use uuid::Uuid;

use crate::{
    App, alerts,
    audit::{self, Actor, Module},
    auth::Problem,
};

#[derive(sqlx::FromRow)]
struct Snapshot {
    enabled: bool,
    next_scan: i64,
    lease_until: i64,
    scanned_at: Option<i64>,
    error: Option<String>,
    report: Option<Json<Report>>,
}

pub(super) async fn read(
    app: &App,
    agent: Uuid,
    scope: Scope,
    page: Option<u32>,
    target: Option<&str>,
    search: Option<&str>,
) -> Result<Value, Problem> {
    let value: Snapshot = sqlx::query_as(
        "SELECT COALESCE(v.enabled,false) AS enabled, COALESCE(v.next_scan,0) AS next_scan,
                COALESCE(v.lease_until,0) AS lease_until, v.scanned_at, v.error, v.report
         FROM agent a LEFT JOIN vulnerability_scan v ON v.agent_id=a.id
         WHERE a.id=?1 AND a.ready",
    )
    .bind(agent.hyphenated())
    .fetch_optional(&app.db)
    .await?
    .ok_or(Problem::MISSING)?;
    let now = Utc::now().timestamp();
    let online = app.gateway.online().contains(&agent);
    Ok(json!({
        "enabled": value.enabled,
        "online": online,
        "supported": app.gateway.can_scan_vulnerabilities(agent),
        "can_update": app.gateway.recreate(agent),
        "queued": value.enabled && value.next_scan == 0 && value.lease_until <= now,
        "running": value.enabled && value.lease_until > now,
        "progress": app.gateway.vulnerability_progress(agent),
        "scanned_at": value.scanned_at,
        "error": value.error,
        "results": value.report.map_or_else(Report::default, |report| report.0).page(
            scope, page.unwrap_or(1), target, search
        ),
    }))
}

pub(super) async fn set_enabled(
    app: &App,
    actor: Actor<'_>,
    agent: Uuid,
    enabled: bool,
) -> Result<Value, Problem> {
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let name: String = sqlx::query_scalar("SELECT name FROM agent WHERE id=?1 AND ready")
        .bind(agent.hyphenated())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Problem::MISSING)?;
    let changed = if enabled {
        sqlx::query(
            "INSERT INTO vulnerability_scan (agent_id, enabled) VALUES (?1, true)
             ON CONFLICT (agent_id) DO UPDATE SET enabled=true, next_scan=0, error=NULL
             WHERE NOT vulnerability_scan.enabled",
        )
        .bind(agent.hyphenated())
        .execute(&mut *tx)
        .await?
    } else {
        sqlx::query(
            "UPDATE vulnerability_scan SET enabled=false, lease_until=0
             WHERE agent_id=?1 AND enabled",
        )
        .bind(agent.hyphenated())
        .execute(&mut *tx)
        .await?
    };
    if changed.rows_affected() > 0 {
        let action = if enabled {
            "Enabled vulnerability checks"
        } else {
            "Disabled vulnerability checks"
        };
        audit::record(&mut tx, actor, Module::Settings, action, &name).await?;
        log::info!("{action} for agent {agent}");
    }
    tx.commit().await?;
    if !enabled && changed.rows_affected() > 0 {
        app.gateway.cancel_vulnerability_scan(agent);
    }
    Ok(json!({"enabled": enabled}))
}

pub(super) async fn queue(
    db: &SqlitePool,
    gateway: &Gateway,
    agent: Uuid,
) -> Result<Value, Problem> {
    if !gateway.can_scan_vulnerabilities(agent) {
        return Err(GatewayProblem::OFFLINE.into());
    }
    let now = Utc::now().timestamp();
    let running: bool = sqlx::query_scalar(
        "UPDATE vulnerability_scan
         SET next_scan=CASE WHEN lease_until>?2 THEN next_scan ELSE 0 END,
             error=CASE WHEN lease_until>?2 THEN error ELSE NULL END
         WHERE agent_id=?1 AND enabled
         RETURNING lease_until>?2",
    )
    .bind(agent.hyphenated())
    .bind(now)
    .fetch_optional(db)
    .await?
    .ok_or(CHECKS_DISABLED)?;
    Ok(json!({"queued": !running, "running": running}))
}

pub(super) async fn run(app: &App, agent: Uuid) {
    if !app.gateway.can_scan_vulnerabilities(agent) {
        std::future::pending::<()>().await;
    }
    let mut timer = tokio::time::interval(Duration::from_secs(5));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut failed = false;
    let mut synced = None;
    loop {
        timer.tick().await;
        let result = async {
            let enabled = sqlx::query_scalar::<_, bool>(
                "SELECT enabled FROM vulnerability_scan WHERE agent_id=?1",
            )
            .bind(agent.hyphenated())
            .fetch_optional(&app.db)
            .await?
            .unwrap_or(false);
            if synced != Some(enabled)
                && app
                    .gateway
                    .set_vulnerability_monitoring(agent, enabled)
                    .is_ok()
            {
                synced = Some(enabled);
            }
            scan_due(&app.db, &app.gateway, agent).await
        }
        .await;
        match result {
            Err(error) if !failed => {
                // Database errors can contain data from a failed report write.
                log::warn!(
                    "Could not process vulnerability scan for agent {agent}: {}",
                    error
                        .as_database_error()
                        .and_then(|error| error.code())
                        .as_deref()
                        .unwrap_or("database unavailable")
                );
                failed = true;
            }
            Ok(()) => failed = false,
            Err(_) => {}
        }
    }
}

async fn scan_due(db: &SqlitePool, gateway: &Gateway, agent: Uuid) -> Result<(), sqlx::Error> {
    let now = Utc::now();
    let midnight = local_midnight(now, &crate::settings::time_zone(db).await?);
    let now = now.timestamp();
    let lease = now + SCAN_LEASE;
    let claimed = sqlx::query(
        "UPDATE vulnerability_scan SET lease_until=?3, next_scan=?3
         WHERE agent_id=?1 AND enabled AND lease_until<=?2
           AND ((next_scan>=0 AND next_scan<=?2) OR (next_scan=?4 AND scanned_at<?5))
           AND EXISTS (SELECT 1 FROM agent a WHERE a.id=?1 AND a.ready AND a.enabled)",
    )
    .bind(agent.hyphenated())
    .bind(now)
    .bind(lease)
    .bind(DAILY_SCAN)
    .bind(midnight)
    .execute(db)
    .await?;
    if claimed.rows_affected() == 0 {
        return Ok(());
    }
    let report = gateway.scan_vulnerabilities(agent).await;
    complete(db, agent, lease, report).await
}

async fn complete(
    db: &SqlitePool,
    agent: Uuid,
    lease: i64,
    report: Option<Report>,
) -> Result<(), sqlx::Error> {
    let now = Utc::now().timestamp();
    let error = report.as_ref().map_or(
        Some("The agent did not return a scan result. Scan again to retry."),
        |report| report.error.as_deref(),
    );
    let success = error.is_none();
    let partial = report.as_ref().is_some_and(Report::partial);
    let next = if success && !partial {
        DAILY_SCAN
    } else {
        now + RETRY_INTERVAL
    };
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let changed = sqlx::query(
        "UPDATE vulnerability_scan SET lease_until=0, next_scan=CASE WHEN next_scan=0 THEN 0 ELSE ?3 END,
                scanned_at=COALESCE(?4,scanned_at), report=COALESCE(?5,report), error=?6
         WHERE agent_id=?1 AND enabled AND lease_until=?2
           AND EXISTS (SELECT 1 FROM agent a WHERE a.id=?1 AND a.ready AND a.enabled)",
    ).bind(agent.hyphenated()).bind(lease).bind(next)
        .bind(success.then_some(now)).bind(report.as_ref().filter(|_| success).map(Json)).bind(error)
        .execute(&mut * tx).await?;
    if changed.rows_affected() == 0 {
        return Ok(());
    }
    if let Some(report) = report.as_ref().filter(|_| success) {
        let settings: Option<Json<nodeye_monitoring::alerts::Settings>> =
            sqlx::query_scalar("SELECT alert_settings FROM local_instance")
                .fetch_optional(&mut *tx)
                .await?;
        if settings.is_some_and(|settings| settings.0.vulnerabilities_enabled()) {
            for (key, target, id) in report.critical() {
                let inserted = sqlx::query(
                    "INSERT INTO vulnerability_notice (agent_id,target,vulnerability)
                     VALUES (?1,?2,?3) ON CONFLICT DO NOTHING",
                )
                .bind(agent.hyphenated())
                .bind(key)
                .bind(id)
                .execute(&mut *tx)
                .await?;
                if inserted.rows_affected() > 0 {
                    alerts::record(
                        &mut tx,
                        Source::Server,
                        Some(&agent.to_string()),
                        &format!("{} is affected by {id}.", target.name),
                        Some(Details {
                            kind: Category::Vulnerability,
                            state: State::Critical,
                            target_id: Some(agent),
                            monitor_kind: None,
                        }),
                    )
                    .await?;
                }
            }
        }
    }
    tx.commit().await?;
    if !success || partial {
        log::warn!("Vulnerability scan for agent {agent} completed with errors");
    } else {
        log::debug!("Completed vulnerability scan for agent {agent}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(critical_id: &str, installed: &str) -> Report {
        serde_json::from_value(json!({
            "docker": {"targets": [{
                "key": "web", "name": "web", "version": "web:stable", "container": "id",
                "findings": [
                    {"severity": "CRITICAL", "id": critical_id, "package": "ssl", "installed": installed, "fixed": "3"},
                    {"severity": "CRITICAL", "id": critical_id, "package": "crypto", "installed": installed, "fixed": "3"},
                    {"severity": "HIGH", "id": "other", "package": "ssl", "installed": installed, "fixed": "3"}
                ]
            }]},
            "host": {"targets": []}
        })).unwrap()
    }

    #[tokio::test]
    async fn due_scan_runs_once_and_persists_the_report() {
        use crate::protocol::{self as wire, server_frame::Payload};
        use tokio::sync::{mpsc, watch};

        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let agent = Uuid::new_v4();
        sqlx::query("INSERT INTO agent (id,name,token_hash,ready) VALUES (?1,'Host',X'01',true)")
            .bind(agent.hyphenated())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO vulnerability_scan (agent_id,enabled) VALUES (?1,true)")
            .bind(agent.hyphenated())
            .execute(&db)
            .await
            .unwrap();

        let gateway = Gateway::default();
        let (sender, mut commands) = mpsc::channel(2);
        gateway
            .register(
                agent,
                &wire::AgentHello {
                    capabilities: vec![wire::Capability::VulnerabilityScan.into()],
                    ..Default::default()
                },
                sender,
                watch::channel(false).0,
                Default::default(),
            )
            .unwrap();

        let mut respond = async || {
            let Some(Payload::ScanVulnerabilities(request)) =
                commands.recv().await.unwrap().unwrap().payload
            else {
                panic!("expected vulnerability request");
            };
            assert_eq!(
                queue(&db, &gateway, agent).await.unwrap(),
                json!({"queued": false, "running": true})
            );
            let encoded = serde_json::to_vec(&report("CVE-fixture", "1")).unwrap();
            // A response for another request must not be appended to the report.
            gateway.accept_vulnerability_chunk(
                agent,
                wire::VulnerabilityChunk {
                    request_id: Uuid::new_v4().to_string(),
                    data: vec![0],
                    done: true,
                    ..Default::default()
                },
            );
            assert!(gateway.vulnerability_progress(agent).is_none());
            gateway.accept_vulnerability_chunk(
                agent,
                wire::VulnerabilityChunk {
                    request_id: request.request_id.clone(),
                    progress: Some(wire::VulnerabilityProgress {
                        phase: wire::vulnerability_progress::Phase::DockerImages.into(),
                        image: 2,
                        images: 7,
                    }),
                    ..Default::default()
                },
            );
            assert_eq!(
                gateway.vulnerability_progress(agent),
                Some(json!({"phase": "docker_images", "image": 2, "images": 7}))
            );
            for (index, bytes) in encoded.chunks(100).enumerate() {
                gateway.accept_vulnerability_chunk(
                    agent,
                    wire::VulnerabilityChunk {
                        request_id: request.request_id.clone(),
                        data: bytes.to_vec(),
                        done: (index + 1) * 100 >= encoded.len(),
                        ..Default::default()
                    },
                );
            }
        };
        let (result, _) = tokio::join!(scan_due(&db, &gateway, agent), respond());
        result.unwrap();
        assert!(gateway.vulnerability_progress(agent).is_none());
        let (next, lease, stored): (i64, i64, Json<Report>) = sqlx::query_as(
            "SELECT next_scan, lease_until, report FROM vulnerability_scan WHERE agent_id=?1",
        )
        .bind(agent.hyphenated())
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(lease, 0);
        assert_eq!(next, DAILY_SCAN);
        assert_eq!(stored.0.docker.targets[0].findings.len(), 3);
        scan_due(&db, &gateway, agent).await.unwrap();
        let operation = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO container_operation (id,agent_id,docker_id,actor,action,state)
             VALUES (?1,?2,?3,'Operator','recreate','pending')",
        )
        .bind(operation.hyphenated())
        .bind(agent.hyphenated())
        .bind("a".repeat(64))
        .execute(&db)
        .await
        .unwrap();
        let result = wire::ContainerOperationEvent {
            operation_id: operation.to_string(),
            sequence: 1,
            event: Some(wire::container_operation_event::Event::Result(
                wire::OperationResult {
                    outcome: wire::OperationOutcome::Succeeded.into(),
                    replacement_docker_id: Some("b".repeat(64)),
                    ..Default::default()
                },
            )),
            ..Default::default()
        };
        crate::operations::record_result(&db, &gateway, agent, "Host", result.clone())
            .await
            .unwrap();
        let queued: i64 = sqlx::query_scalar("SELECT next_scan FROM vulnerability_scan")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(queued, 0);
        sqlx::query("UPDATE vulnerability_scan SET next_scan=?1")
            .bind(next)
            .execute(&db)
            .await
            .unwrap();
        crate::operations::record_result(&db, &gateway, agent, "Host", result)
            .await
            .unwrap();
        let scheduled: i64 = sqlx::query_scalar("SELECT next_scan FROM vulnerability_scan")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(scheduled, next);

        // A report from before the configured local midnight is due immediately,
        // even if the previous scan was less than 24 hours ago.
        sqlx::query("INSERT INTO local_instance (id,name,password_hash,time_zone) VALUES ('test','Operator','unused','Asia/Manila')")
            .execute(&db).await.unwrap();
        let before_midnight = local_midnight(Utc::now(), "Asia/Manila") - 1;
        sqlx::query("UPDATE vulnerability_scan SET scanned_at=?1")
            .bind(before_midnight)
            .execute(&db)
            .await
            .unwrap();
        let (result, _) = tokio::join!(scan_due(&db, &gateway, agent), respond());
        result.unwrap();
        scan_due(&db, &gateway, agent).await.unwrap();
        assert!(commands.try_recv().is_err());
    }

    #[tokio::test]
    async fn only_new_critical_findings_queue_push_and_opt_out_is_respected() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        sqlx::query("INSERT INTO local_instance (id,name,password_hash) VALUES ('test','Operator','unused')")
            .execute(&db).await.unwrap();
        let agent = Uuid::new_v4();
        sqlx::query("INSERT INTO agent (id,name,token_hash,ready) VALUES (?1,'Host',X'01',true)")
            .bind(agent.hyphenated())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO vulnerability_scan (agent_id,enabled) VALUES (?1,true)")
            .bind(agent.hyphenated())
            .execute(&db)
            .await
            .unwrap();

        for (lease, finding, version, opted_out) in [
            (1, "CVE-fixture-1", "1", false),
            (2, "CVE-fixture-1", "2", false),
            (3, "CVE-fixture-2", "2", true),
        ] {
            if opted_out {
                sqlx::query("UPDATE local_instance SET alert_settings=json_set(alert_settings, '$.vulnerabilities', json('false'))")
                    .execute(&db).await.unwrap();
            }
            sqlx::query("UPDATE vulnerability_scan SET lease_until=?1")
                .bind(lease)
                .execute(&db)
                .await
                .unwrap();
            complete(&db, agent, lease, Some(report(finding, version)))
                .await
                .unwrap();
        }
        let queued: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT a.message, a.details ->> '$.state', a.details ->> '$.target_id'
             FROM notification_outbox q JOIN alert_event a ON a.id=q.event_id",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            queued,
            [(
                "web is affected by CVE-fixture-1.".into(),
                "critical".into(),
                agent.to_string(),
            )]
        );
    }
}
