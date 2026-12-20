use std::time::Duration;

use chrono::Utc;
use nodeye_monitoring::{
    alerts::{Category, Details, Source, State},
    gateway::{CHECKS_DISABLED, Gateway, Problem as GatewayProblem},
    vulnerabilities::{
        DAILY_SCAN, MAX_RETRIES, RETRY_INTERVAL, Report, SCAN_LEASE, ScanResult, Scope,
        local_midnight, visible_scan_error,
    },
};
use serde_json::{Value, json};
use sqlx::{SqlitePool, types::Json};
use uuid::Uuid;

use crate::{
    App, alerts,
    audit::{self, Actor, Module},
    auth::Problem,
};

mod refresh;
mod store;

#[derive(sqlx::FromRow)]
struct Snapshot {
    enabled: bool,
    next_scan: i64,
    refresh_queued: bool,
    lease_until: i64,
    scanned_at: Option<i64>,
    error: Option<String>,
    report: Option<Json<Report>>,
    report_id: Option<String>,
}

pub(super) async fn read(
    app: &App,
    agent: Uuid,
    scope: Scope,
    page: Option<u32>,
    target: Option<&str>,
    search: Option<&str>,
) -> Result<Value, Problem> {
    let mut tx = app.db.begin().await?;
    let value: Snapshot = sqlx::query_as(
        "SELECT COALESCE(v.enabled,false) AS enabled, COALESCE(v.next_scan,0) AS next_scan,
                EXISTS(SELECT 1 FROM vulnerability_refresh r WHERE r.agent_id=a.id AND r.next_scan=0 AND v.report_id IS NOT NULL) AS refresh_queued,
                COALESCE(v.lease_until,0) AS lease_until, v.scanned_at, v.error, v.report, v.report_id
         FROM agent a LEFT JOIN vulnerability_scan v ON v.agent_id=a.id
         WHERE a.id=?1 AND a.ready",
    )
    .bind(agent.hyphenated())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Problem::MISSING)?;
    let page = page.unwrap_or(1);
    let results = if let Some(report) = value.report_id {
        store::page(&mut tx, report, scope, page, target, search).await?
    } else {
        value
            .report
            .map_or_else(Report::default, |report| report.0)
            .page(scope, page, target, search)
    };
    tx.commit().await?;
    let now = Utc::now().timestamp();
    let online = app.gateway.online().contains(&agent);
    Ok(json!({
        "enabled": value.enabled,
        "online": online,
        "supported": app.gateway.can_scan_vulnerabilities(agent),
        "can_update": app.gateway.recreate(agent),
        "queued": value.enabled && (value.next_scan == 0 || (value.refresh_queued && app.gateway.can_scan_container_vulnerabilities(agent))) && value.lease_until <= now,
        "running": value.enabled && value.lease_until > now,
        "progress": app.gateway.vulnerability_progress(agent),
        "scanned_at": value.scanned_at,
        "error": value.error.as_deref().filter(|message| visible_scan_error(message)),
        "results": results,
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
            "UPDATE vulnerability_scan SET enabled=false, lease_until=0, pending_report_id=NULL
             WHERE agent_id=?1 AND enabled",
        )
        .bind(agent.hyphenated())
        .execute(&mut *tx)
        .await?
    };
    if changed.rows_affected() > 0 {
        if !enabled {
            refresh::clear(&mut tx, agent).await?;
            store::discard_stale(&mut tx, agent).await?;
        }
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
    let pending = Uuid::new_v4();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    // A new local day takes priority over a pending retry. Reserve the next retry
    // at claim time in case the scan is interrupted.
    let claimed = sqlx::query(
        "UPDATE vulnerability_scan SET lease_until=?3,
             next_scan=CASE WHEN next_scan>0 AND COALESCE(last_attempt_at,scanned_at,0)>=?5 AND retry_count+1>=?7 THEN ?4 ELSE ?3+?8 END,
             retry_count=CASE WHEN next_scan>0 AND COALESCE(last_attempt_at,scanned_at,0)>=?5 THEN retry_count+1 ELSE 0 END,
             last_attempt_at=?2, pending_report_id=?6
         WHERE agent_id=?1 AND enabled AND lease_until<=?2
           AND ((next_scan>=0 AND next_scan<=?2) OR COALESCE(last_attempt_at,scanned_at,0)<?5)
           AND EXISTS (SELECT 1 FROM agent a WHERE a.id=?1 AND a.ready AND a.enabled)",
    )
    .bind(agent.hyphenated())
    .bind(now)
    .bind(lease)
    .bind(DAILY_SCAN)
    .bind(midnight)
    .bind(pending.hyphenated())
    .bind(MAX_RETRIES)
    .bind(RETRY_INTERVAL)
    .execute(&mut *tx)
    .await?;
    let target = if claimed.rows_affected() > 0 {
        refresh::cover(&mut tx, agent, pending).await?;
        None
    } else {
        if !gateway.can_scan_container_vulnerabilities(agent) {
            return Ok(());
        }
        let Some(target) = refresh::claim(&mut tx, agent, now, lease, pending).await? else {
            return Ok(());
        };
        Some(target)
    };
    // The report ID marks staging rows until completion makes this snapshot visible.
    store::discard_stale(&mut tx, agent).await?;
    store::create(&mut tx, agent, pending).await?;
    tx.commit().await?;
    let result = gateway
        .scan_vulnerabilities(
            agent,
            pending,
            target.as_ref().map(|refresh| refresh.container_id.as_str()),
            |batch| store::store(db, agent, pending, batch),
        )
        .await;
    let (report, failure) = match result {
        Ok(report) => (report, None),
        Err(error) => (None, Some(error)),
    };
    if let Some(target) = target {
        refresh::complete(db, agent, lease, pending, target, report).await?;
    } else {
        complete(db, agent, lease, Some(pending), report).await?;
    }
    failure.map_or(Ok(()), Err)
}

pub(crate) async fn expire_staging(db: &SqlitePool) -> Result<(), sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let expired: Vec<(String, String)> = sqlx::query_as(
        "SELECT agent_id,pending_report_id FROM vulnerability_scan
         WHERE pending_report_id IS NOT NULL AND lease_until<=?1
         ORDER BY lease_until,agent_id LIMIT 4",
    )
    .bind(Utc::now().timestamp())
    .fetch_all(&mut *tx)
    .await?;
    for (agent, report) in &expired {
        sqlx::query(
            "UPDATE vulnerability_scan SET lease_until=0,pending_report_id=NULL
             WHERE agent_id=?1 AND pending_report_id=?2",
        )
        .bind(agent)
        .bind(report)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM vulnerability_report WHERE agent_id=?1 AND id=?2
               AND NOT EXISTS (SELECT 1 FROM vulnerability_scan s
                   WHERE s.agent_id=?1 AND s.report_id=vulnerability_report.id)",
        )
        .bind(agent)
        .bind(report)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    if !expired.is_empty() {
        log::debug!(
            "Removed {} expired vulnerability scan reports",
            expired.len()
        );
    }
    Ok(())
}

async fn complete(
    db: &SqlitePool,
    agent: Uuid,
    lease: i64,
    pending: Option<Uuid>,
    result: Option<ScanResult>,
) -> Result<(), sqlx::Error> {
    let now = Utc::now().timestamp();
    let (legacy, batched, error) = match result {
        Some(ScanResult::Legacy(ref report)) => (
            report.error.is_none().then_some(report),
            None,
            report.error.as_deref(),
        ),
        Some(ScanResult::Batched(ref status)) => (
            None,
            status.error.is_none().then_some(status),
            status.error.as_deref(),
        ),
        None => (
            None,
            None,
            Some("The agent did not return a scan result. Scan again to retry."),
        ),
    };
    let success = error.is_none();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let current: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM vulnerability_scan
         WHERE agent_id=?1 AND enabled AND lease_until=?2
           AND pending_report_id IS ?3)",
    )
    .bind(agent.hyphenated())
    .bind(lease)
    .bind(pending.map(|id| id.to_string()))
    .fetch_one(&mut *tx)
    .await?;
    if !current {
        return Ok(());
    }
    let active = pending.filter(|_| batched.is_some());
    let partial = if let Some((id, status)) = active.zip(batched) {
        store::finalize(&mut tx, id, status).await?
    } else {
        legacy.is_some_and(Report::partial)
    };
    let next = if success && !partial {
        DAILY_SCAN
    } else {
        now + RETRY_INTERVAL
    };
    let changed = sqlx::query(
        "UPDATE vulnerability_scan
         SET lease_until=0, pending_report_id=NULL, next_scan=CASE WHEN next_scan=0 THEN 0 WHEN retry_count>=?10 THEN ?11 ELSE ?3 END,
             last_attempt_at=CASE WHEN retry_count=0 THEN ?9 ELSE COALESCE(last_attempt_at,?9) END,
             scanned_at=COALESCE(?4,scanned_at),
             report=CASE WHEN ?4 IS NULL THEN report ELSE ?5 END,
             report_id=CASE WHEN ?4 IS NULL THEN report_id ELSE ?6 END,
             error=?7
         WHERE agent_id=?1 AND enabled AND lease_until=?2
           AND pending_report_id IS ?8
           AND EXISTS (SELECT 1 FROM agent a WHERE a.id=?1 AND a.ready AND a.enabled)",
    ).bind(agent.hyphenated()).bind(lease).bind(next).bind(success.then_some(now)).bind(legacy.map(Json))
        .bind(active.map(|id| id.to_string())).bind(error).bind(pending.map(|id| id.to_string())).bind(now).bind(MAX_RETRIES).bind(DAILY_SCAN).execute(&mut *tx).await?;
    if changed.rows_affected() == 0 {
        return Ok(());
    }
    if success
        && !partial
        && let Some(report) = pending
    {
        refresh::finish_full(&mut tx, agent, report).await?;
    }
    store::discard_stale(&mut tx, agent).await?;
    if success {
        notify_critical(&mut tx, agent, legacy, active).await?;
    }
    tx.commit().await?;
    if !success || partial {
        log::warn!("Vulnerability scan for agent {agent} completed with errors");
    } else {
        log::debug!("Completed vulnerability scan for agent {agent}");
    }
    Ok(())
}

async fn notify_critical(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    agent: Uuid,
    legacy: Option<&Report>,
    active: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    let settings: Option<Json<nodeye_monitoring::alerts::Settings>> =
        sqlx::query_scalar("SELECT alert_settings FROM local_instance")
            .fetch_optional(&mut **tx)
            .await?;
    if settings.is_some_and(|settings| settings.0.vulnerabilities_enabled()) {
        let mut new_critical = 0;
        if let Some(report) = legacy {
            new_critical += store::record_legacy_critical(tx, agent, report).await?;
        }
        if let Some(report) = active {
            new_critical += store::record_new_critical(tx, agent, report).await?;
        }
        if new_critical > 0 {
            alerts::record(
                tx,
                Source::Server,
                Some(&agent.to_string()),
                &format!("New critical vulnerability findings ({new_critical})."),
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
    async fn large_batched_report_is_staged_and_an_interrupted_retry_keeps_it() {
        use crate::protocol::{self as wire, server_frame::Payload};
        use nodeye_monitoring::vulnerabilities::{
            BatchFinding, BatchTarget, CHUNK_BYTES, Finding, LEGACY_MAX_REPORT, ReportBatch,
            ReportSource, ReportStatus, Severity,
        };
        use tokio::sync::{mpsc, watch};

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

        let gateway = Gateway::default();
        let (sender, mut commands) = mpsc::channel(2);
        gateway
            .register(
                agent,
                &wire::AgentHello {
                    capabilities: vec![
                        wire::Capability::VulnerabilityScan.into(),
                        wire::Capability::TargetedVulnerabilityScan.into(),
                    ],
                    ..Default::default()
                },
                sender,
                watch::channel(false).0,
                Default::default(),
            )
            .unwrap();
        let target = |key: &str| BatchTarget {
            source: ReportSource::Docker,
            group_key: "shared-image".into(),
            key: key.into(),
            name: key.into(),
            version: "latest".into(),
            container: Some(format!("container-{key}")),
            error: None,
        };
        let send_batch = async |request: &wire::ScanVulnerabilities, batch: ReportBatch| {
            let done = matches!(batch, ReportBatch::Complete(_));
            let data = serde_json::to_vec(&batch).unwrap();
            assert!(data.len() <= CHUNK_BYTES);
            let size = data.len();
            gateway
                .accept_vulnerability_chunk(
                    agent,
                    wire::VulnerabilityChunk {
                        request_id: request.request_id.clone(),
                        data,
                        done,
                        batched_report: true,
                        progress: None,
                    },
                )
                .await;
            size
        };
        let respond = async {
            let Some(Payload::ScanVulnerabilities(request)) =
                commands.recv().await.unwrap().unwrap().payload
            else {
                panic!("expected vulnerability request");
            };
            assert!(request.batched_report);
            let mut clean = target("clean");
            clean.group_key = "clean-image".into();
            let mut failed = target("failed");
            failed.group_key = "failed-image".into();
            failed.error = Some("Trivy timed out.".into());
            send_batch(
                &request,
                ReportBatch::Targets(vec![target("web"), target("worker"), clean, failed]),
            )
            .await;
            let padding = "a".repeat(180);
            let mut bytes = 0;
            for batch in 0..110 {
                bytes += send_batch(
                    &request,
                    ReportBatch::Findings(
                        (0..128)
                            .map(|row| BatchFinding {
                                source: ReportSource::Docker,
                                group_key: "shared-image".into(),
                                finding: Finding {
                                    id: format!("CVE-fixture-{batch:03}-{row:03}"),
                                    severity: if batch == 0 && row < 2 {
                                        Severity::Critical
                                    } else {
                                        Severity::High
                                    },
                                    package: padding.clone(),
                                    installed: padding.clone(),
                                    fixed: padding.clone(),
                                    title: (row % 2 == 0).then(|| "Example vulnerability".into()),
                                },
                            })
                            .collect(),
                    ),
                )
                .await;
            }
            assert!(bytes > LEGACY_MAX_REPORT);
            let staged: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM vulnerability_report_finding")
                    .fetch_one(&db)
                    .await
                    .unwrap();
            assert!(staged > 0);
            let active: Option<String> =
                sqlx::query_scalar("SELECT report_id FROM vulnerability_scan")
                    .fetch_one(&db)
                    .await
                    .unwrap();
            assert!(active.is_none());
            send_batch(&request, ReportBatch::Complete(ReportStatus::default())).await;
        };
        let (completed, ()) = tokio::join!(scan_due(&db, &gateway, agent), respond);
        completed.unwrap();
        let (next, scanned): (i64, i64) =
            sqlx::query_as("SELECT next_scan, scanned_at FROM vulnerability_scan")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(next, scanned + RETRY_INTERVAL);
        let active: String = sqlx::query_scalar("SELECT report_id FROM vulnerability_scan")
            .fetch_one(&db)
            .await
            .unwrap();
        let mut conn = db.acquire().await.unwrap();
        let all = store::page(&mut conn, active.clone(), Scope::All, 1, None, None)
            .await
            .unwrap();
        assert_eq!(all["total"], 3);
        assert_eq!(all["rows"][2]["key"], "failed");
        assert_eq!(all["rows"][2]["error"], "Trivy timed out.");
        assert_eq!(all["error"], Value::Null);
        let list = store::page(
            &mut conn,
            active.clone(),
            Scope::All,
            1,
            None,
            Some("cve-fixture-109-127"),
        )
        .await
        .unwrap();
        assert_eq!(list["total"], 2);
        assert_eq!(list["rows"][0]["findings"], 14080);
        let detail = store::page(
            &mut conn,
            active.clone(),
            Scope::Docker,
            470,
            Some("worker"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(detail["total"], 14080);
        assert_eq!(detail["findings"].as_array().unwrap().len(), 10);
        assert_eq!(detail["findings"][0]["title"], "Example vulnerability");
        assert_eq!(detail["findings"][1]["title"], Value::Null);
        assert_eq!(detail["more"], false);
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vulnerability_report_finding")
            .fetch_one(&mut *conn)
            .await
            .unwrap();
        assert_eq!(rows, 14080);
        let alerts: Vec<String> = sqlx::query_scalar("SELECT message FROM alert_event")
            .fetch_all(&mut *conn)
            .await
            .unwrap();
        assert_eq!(alerts, ["New critical vulnerability findings (4)."]);
        drop(conn);

        // Refresh just the replaced container. Its previous image remains in use by the worker.
        sqlx::query("INSERT INTO vulnerability_refresh (agent_id, container_id, previous_id) VALUES (?1,'new-web','container-web')")
            .bind(agent.hyphenated()).execute(&db).await.unwrap();
        let failed_refresh = async {
            let Some(Payload::ScanVulnerabilities(request)) =
                commands.recv().await.unwrap().unwrap().payload
            else {
                panic!("expected targeted scan request");
            };
            assert_eq!(request.container_id, "new-web");
            let mut replacement = target("web");
            replacement.container = Some("new-web".into());
            replacement.group_key = "new-image".into();
            replacement.error = Some("Trivy timed out.".into());
            send_batch(&request, ReportBatch::Targets(vec![replacement])).await;
            send_batch(&request, ReportBatch::Complete(ReportStatus::default())).await;
        };
        let (completed, ()) = tokio::join!(scan_due(&db, &gateway, agent), failed_refresh);
        completed.unwrap();
        let mut conn = db.acquire().await.unwrap();
        let (attempts, retry_at): (i32, i64) =
            sqlx::query_as("SELECT attempts,next_scan FROM vulnerability_refresh")
                .fetch_one(&mut *conn)
                .await
                .unwrap();
        assert_eq!(attempts, 1);
        assert!(retry_at > Utc::now().timestamp());
        let worker = store::page(
            &mut conn,
            active.clone(),
            Scope::Docker,
            1,
            Some("worker"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(worker["total"], 14080);
        let failed = store::page(
            &mut conn,
            active.clone(),
            Scope::Docker,
            1,
            Some("web"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(failed["target"]["error"], "Trivy timed out.");
        drop(conn);
        sqlx::query("UPDATE vulnerability_refresh SET next_scan=1")
            .execute(&db)
            .await
            .unwrap();

        let respond = async {
            let Some(Payload::ScanVulnerabilities(request)) =
                commands.recv().await.unwrap().unwrap().payload
            else {
                panic!("expected targeted scan request");
            };
            assert_eq!(request.container_id, "new-web");
            let mut replacement = target("web");
            replacement.container = Some("new-web".into());
            replacement.group_key = "new-image".into();
            send_batch(&request, ReportBatch::Targets(vec![replacement])).await;
            send_batch(
                &request,
                ReportBatch::Findings(vec![BatchFinding {
                    source: ReportSource::Docker,
                    group_key: "new-image".into(),
                    finding: Finding {
                        id: "CVE-replacement".into(),
                        package: "package".into(),
                        installed: "1".into(),
                        fixed: "2".into(),
                        severity: Severity::High,
                        title: None,
                    },
                }]),
            )
            .await;
            send_batch(&request, ReportBatch::Complete(ReportStatus::default())).await;
        };
        let (completed, ()) = tokio::join!(scan_due(&db, &gateway, agent), respond);
        completed.unwrap();
        let mut conn = db.acquire().await.unwrap();
        let current = store::page(
            &mut conn,
            active.clone(),
            Scope::Docker,
            1,
            Some("web"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(current["total"], 1);
        assert_eq!(current["target"]["container"], "new-web");
        assert_eq!(current["findings"][0]["id"], "CVE-replacement");
        let worker = store::page(
            &mut conn,
            active.clone(),
            Scope::Docker,
            1,
            Some("worker"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(worker["total"], 14080);
        let scheduled: i64 = sqlx::query_scalar("SELECT next_scan FROM vulnerability_scan")
            .fetch_one(&mut *conn)
            .await
            .unwrap();
        assert_eq!(scheduled, next);
        let queued: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vulnerability_refresh")
            .fetch_one(&mut *conn)
            .await
            .unwrap();
        assert_eq!(queued, 0);
        drop(conn);

        queue(&db, &gateway, agent).await.unwrap();
        let interrupted = async {
            let Some(Payload::ScanVulnerabilities(request)) =
                commands.recv().await.unwrap().unwrap().payload
            else {
                panic!("expected queued vulnerability request");
            };
            send_batch(&request, ReportBatch::Targets(vec![target("unpublished")])).await;
            gateway
                .accept_vulnerability_chunk(
                    agent,
                    wire::VulnerabilityChunk {
                        request_id: request.request_id,
                        data: vec![0],
                        done: true,
                        batched_report: true,
                        progress: None,
                    },
                )
                .await;
        };
        let (completed, ()) = tokio::join!(scan_due(&db, &gateway, agent), interrupted);
        completed.unwrap();
        let (still_active, pending): (String, Option<String>) =
            sqlx::query_as("SELECT report_id,pending_report_id FROM vulnerability_scan")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(still_active, active);
        assert!(pending.is_none());
        let reports: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vulnerability_report")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(reports, 1);

        // A disconnected agent can leave an unfinished report behind until its lease expires.
        let abandoned = Uuid::new_v4();
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        store::create(&mut tx, agent, abandoned).await.unwrap();
        sqlx::query(
            "UPDATE vulnerability_scan SET pending_report_id=?1,lease_until=?2 WHERE agent_id=?3",
        )
        .bind(abandoned.hyphenated())
        .bind(Utc::now().timestamp() + SCAN_LEASE)
        .bind(agent.hyphenated())
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        expire_staging(&db).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM vulnerability_report")
                .fetch_one(&db)
                .await
                .unwrap(),
            2
        );
        sqlx::query("UPDATE vulnerability_scan SET lease_until=0 WHERE agent_id=?1")
            .bind(agent.hyphenated())
            .execute(&db)
            .await
            .unwrap();
        expire_staging(&db).await.unwrap();
        let (published, pending): (String, Option<String>) =
            sqlx::query_as("SELECT report_id,pending_report_id FROM vulnerability_scan")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(published, active);
        assert!(pending.is_none());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM vulnerability_report")
                .fetch_one(&db)
                .await
                .unwrap(),
            1
        );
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
            gateway
                .accept_vulnerability_chunk(
                    agent,
                    wire::VulnerabilityChunk {
                        request_id: Uuid::new_v4().to_string(),
                        data: vec![0],
                        done: true,
                        ..Default::default()
                    },
                )
                .await;
            assert!(gateway.vulnerability_progress(agent).is_none());
            gateway
                .accept_vulnerability_chunk(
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
                )
                .await;
            assert_eq!(
                gateway.vulnerability_progress(agent),
                Some(json!({"phase": "docker_images", "image": 2, "images": 7}))
            );
            for (index, bytes) in encoded.chunks(100).enumerate() {
                gateway
                    .accept_vulnerability_chunk(
                        agent,
                        wire::VulnerabilityChunk {
                            request_id: request.request_id.clone(),
                            data: bytes.to_vec(),
                            done: (index + 1) * 100 >= encoded.len(),
                            ..Default::default()
                        },
                    )
                    .await;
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
        assert_eq!(queued, next);
        let refresh: (String, String) =
            sqlx::query_as("SELECT previous_id,container_id FROM vulnerability_refresh")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(refresh, ("a".repeat(64), "b".repeat(64)));
        crate::operations::record_result(&db, &gateway, agent, "Host", result)
            .await
            .unwrap();
        let scheduled: i64 = sqlx::query_scalar("SELECT next_scan FROM vulnerability_scan")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(scheduled, next);
        let refreshes: i64 = sqlx::query_scalar("SELECT count(*) FROM vulnerability_refresh")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(refreshes, 1);

        // A second replacement supersedes the queued refresh for the intermediate container.
        let operation = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO container_operation (id,agent_id,docker_id,actor,action,state)
             VALUES (?1,?2,?3,'Operator','recreate','pending')",
        )
        .bind(operation.hyphenated())
        .bind(agent.hyphenated())
        .bind("b".repeat(64))
        .execute(&db)
        .await
        .unwrap();
        crate::operations::record_result(
            &db,
            &gateway,
            agent,
            "Host",
            wire::ContainerOperationEvent {
                operation_id: operation.to_string(),
                sequence: 1,
                event: Some(wire::container_operation_event::Event::Result(
                    wire::OperationResult {
                        outcome: wire::OperationOutcome::Succeeded.into(),
                        replacement_docker_id: Some("c".repeat(64)),
                        ..Default::default()
                    },
                )),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let refreshes: Vec<(String, String)> =
            sqlx::query_as("SELECT previous_id,container_id FROM vulnerability_refresh")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(refreshes, [("a".repeat(64), "c".repeat(64))]);

        // A report from before the configured local midnight is due immediately,
        // even if the previous scan was less than 24 hours ago.
        sqlx::query("INSERT INTO local_instance (id,name,password_hash,time_zone) VALUES ('test','Operator','unused','Asia/Manila')")
            .execute(&db).await.unwrap();
        let before_midnight = local_midnight(Utc::now(), "Asia/Manila") - 1;
        sqlx::query("UPDATE vulnerability_scan SET scanned_at=?1, last_attempt_at=?1")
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
    async fn failed_scan_retries_hourly_at_most_three_times() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        sqlx::query("INSERT INTO local_instance (id,name,password_hash,time_zone) VALUES ('test','Operator','unused','Asia/Manila')")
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

        let gateway = Gateway::default();
        for retry in 0..=MAX_RETRIES {
            let started = Utc::now().timestamp();
            scan_due(&db, &gateway, agent).await.unwrap();
            let (next, attempts, attempted, scanned): (i64, i32, i64, Option<i64>) =
                sqlx::query_as("SELECT next_scan, retry_count, last_attempt_at, scanned_at FROM vulnerability_scan")
                    .fetch_one(&db).await.unwrap();
            assert_eq!(attempts, retry);
            assert_eq!(scanned, None);
            assert!(attempted >= started);
            if retry == MAX_RETRIES {
                assert_eq!(next, DAILY_SCAN);
            } else {
                assert!(
                    (started + RETRY_INTERVAL..=Utc::now().timestamp() + RETRY_INTERVAL)
                        .contains(&next)
                );
            }
            scan_due(&db, &gateway, agent).await.unwrap();
            let count: i32 = sqlx::query_scalar("SELECT retry_count FROM vulnerability_scan")
                .fetch_one(&db)
                .await
                .unwrap();
            assert_eq!(count, retry);

            if retry < MAX_RETRIES {
                sqlx::query("UPDATE vulnerability_scan SET next_scan=1")
                    .execute(&db)
                    .await
                    .unwrap();
            }
        }

        // A retry that started yesterday can finish, but its next retry must
        // not block today's scheduled scan.
        let before_midnight = local_midnight(Utc::now(), "Asia/Manila") - 1;
        let lease = Utc::now().timestamp() + SCAN_LEASE;
        sqlx::query("UPDATE vulnerability_scan SET last_attempt_at=?1, lease_until=?2, next_scan=?3, retry_count=2")
            .bind(before_midnight).bind(lease).bind(lease + RETRY_INTERVAL)
            .execute(&db).await.unwrap();
        scan_due(&db, &gateway, agent).await.unwrap();
        let running: i64 = sqlx::query_scalar("SELECT lease_until FROM vulnerability_scan")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(running, lease);
        complete(&db, agent, lease, None, None).await.unwrap();
        let (scheduled, attempted): (i64, i64) =
            sqlx::query_as("SELECT next_scan, last_attempt_at FROM vulnerability_scan")
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(scheduled > Utc::now().timestamp());
        assert_eq!(attempted, before_midnight);
        scan_due(&db, &gateway, agent).await.unwrap();
        let (next, retries, attempted): (i64, i32, i64) = sqlx::query_as(
            "SELECT next_scan, retry_count, last_attempt_at FROM vulnerability_scan",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(retries, 0);
        assert_eq!(next, attempted + RETRY_INTERVAL);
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
            let mut scanned = report(finding, version);
            let mut additional = scanned.docker.targets[0].findings[0].clone();
            additional.id = "CVE-other".into();
            scanned.docker.targets[0].findings.push(additional);
            complete(&db, agent, lease, None, Some(ScanResult::Legacy(scanned)))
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
                "New critical vulnerability findings (2).".into(),
                "critical".into(),
                agent.to_string(),
            )]
        );
    }
}
