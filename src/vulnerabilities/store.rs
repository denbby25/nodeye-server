use nodeye_monitoring::vulnerabilities::{
    PAGE_SIZE, Report, ReportBatch, ReportStatus, Scope, scan_errors,
};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{QueryBuilder, Sqlite, SqliteConnection, SqlitePool};
use uuid::Uuid;

pub(super) async fn create(
    conn: &mut SqliteConnection,
    agent: Uuid,
    report: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO vulnerability_report (agent_id, id) VALUES (?1, ?2)")
        .bind(agent.hyphenated())
        .bind(report.hyphenated())
        .execute(conn)
        .await?;
    Ok(())
}

pub(super) async fn discard_stale(
    conn: &mut SqliteConnection,
    agent: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM vulnerability_report
         WHERE agent_id=?1 AND NOT EXISTS (
            SELECT 1 FROM vulnerability_scan s WHERE s.agent_id=?1
              AND (s.report_id=vulnerability_report.id OR s.pending_report_id=vulnerability_report.id)
         )",
    )
    .bind(agent.hyphenated()).execute(conn).await?;
    Ok(())
}

pub(super) async fn store(
    db: &SqlitePool,
    agent: Uuid,
    report: Uuid,
    batch: ReportBatch,
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let pending: Option<String> = sqlx::query_scalar(
        "SELECT pending_report_id FROM vulnerability_scan
         WHERE agent_id=?1 AND pending_report_id=?2 AND enabled",
    )
    .bind(agent.hyphenated())
    .bind(report.hyphenated())
    .fetch_optional(&mut *tx)
    .await?;
    if pending.is_none() {
        return Err(sqlx::Error::RowNotFound);
    }
    match batch {
        ReportBatch::Targets(rows) if !rows.is_empty() => {
            let mut query = QueryBuilder::<Sqlite>::new(
                "INSERT INTO vulnerability_report_target
                 (report_id, source, target_key, group_key, search_name, search_version, container, error, name, version) ",
            );
            query.push_values(rows, |mut row, target| {
                row.push_bind(report.hyphenated())
                    .push_bind(target.source.as_str())
                    .push_bind(target.key)
                    .push_bind(target.group_key)
                    .push_bind(target.name.to_lowercase())
                    .push_bind(target.version.to_lowercase())
                    .push_bind(target.container)
                    .push_bind(target.error)
                    .push_bind(target.name)
                    .push_bind(target.version);
            });
            query
                .push(" ON CONFLICT DO NOTHING")
                .build()
                .execute(&mut *tx)
                .await?;
        }
        ReportBatch::Findings(rows) if !rows.is_empty() => {
            let mut query = QueryBuilder::<Sqlite>::new(
                "INSERT INTO vulnerability_report_finding
                 (report_id, source, group_key, fingerprint, severity, severity_rank,
                  search_id, package, installed, fixed, vulnerability, title) ",
            );
            query.push_values(rows, |mut row, entry| {
                let finding = entry.finding;
                let encoded = serde_json::to_vec(&finding)
                    .expect("findings contain only strings and severity");
                let fingerprint = Sha256::digest(&encoded).to_vec();
                row.push_bind(report.hyphenated())
                    .push_bind(entry.source.as_str())
                    .push_bind(entry.group_key)
                    .push_bind(fingerprint)
                    .push_bind(finding.severity.as_str())
                    .push_bind(finding.severity as i32)
                    .push_bind(finding.id.to_lowercase())
                    .push_bind(finding.package)
                    .push_bind(finding.installed)
                    .push_bind(finding.fixed)
                    .push_bind(finding.id)
                    .push_bind(finding.title);
            });
            query
                .push(" ON CONFLICT DO NOTHING")
                .build()
                .execute(&mut *tx)
                .await?;
        }
        _ => {}
    }
    tx.commit().await
}

pub(super) async fn finalize(
    conn: &mut SqliteConnection,
    report: Uuid,
    status: &ReportStatus,
) -> Result<bool, sqlx::Error> {
    sqlx::query(
        "UPDATE vulnerability_report_target AS t
         SET finding_count=f.total, critical=f.critical, severity_rank=f.severity_rank
         FROM (
             SELECT source, group_key, COUNT(*) AS total,
                    COUNT(*) FILTER (WHERE severity_rank=0) AS critical,
                    MIN(severity_rank) AS severity_rank
             FROM vulnerability_report_finding WHERE report_id=?1
             GROUP BY source, group_key
         ) AS f
         WHERE t.report_id=?1 AND t.source=f.source AND t.group_key=f.group_key AND t.error IS NULL",
    ).bind(report.hyphenated()).execute(&mut *conn).await?;
    let target_errors: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM vulnerability_report_target WHERE report_id=?1 AND error IS NOT NULL)",
    ).bind(report.hyphenated()).fetch_one(&mut *conn).await?;
    sqlx::query(
        "UPDATE vulnerability_report SET docker_error=?2, host_error=?3,
             critical_total=COALESCE((SELECT SUM(critical) FROM vulnerability_report_target WHERE report_id=?1), 0)
         WHERE id=?1",
    ).bind(report.hyphenated()).bind(&status.docker_error).bind(&status.host_error).execute(conn).await?;
    Ok(target_errors || status.docker_error.is_some() || status.host_error.is_some())
}

/// Merge only the scanned image and the containers that currently use it.
pub(super) async fn merge_image(
    conn: &mut SqliteConnection,
    active: &str,
    staged: Uuid,
    container: &str,
    previous: &str,
    status: &ReportStatus,
) -> Result<Option<bool>, sqlx::Error> {
    let image: Option<String> = sqlx::query_scalar(
        "SELECT group_key FROM vulnerability_report_target
         WHERE report_id=?1 AND source='docker' AND container=?2",
    )
    .bind(staged.hyphenated())
    .bind(container)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(image) = image else { return Ok(None) };
    let invalid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM vulnerability_report_target WHERE report_id=?1 AND (source<>'docker' OR group_key<>?2))
             OR EXISTS(SELECT 1 FROM vulnerability_report_finding WHERE report_id=?1 AND (source<>'docker' OR group_key<>?2))",
    ).bind(staged.hyphenated()).bind(&image).fetch_one(&mut *conn).await?;
    if invalid {
        return Ok(None);
    }
    let partial = finalize(conn, staged, status).await?;

    sqlx::query(
        "DELETE FROM vulnerability_report_target WHERE report_id=?1 AND source='docker'
           AND (group_key=?2 OR container=?3 OR target_key IN (
               SELECT target_key FROM vulnerability_report_target WHERE report_id=?4
           ))",
    )
    .bind(active)
    .bind(&image)
    .bind(previous)
    .bind(staged.hyphenated())
    .execute(&mut *conn)
    .await?;
    // Keep findings for the old image when another container still uses it.
    sqlx::query(
        "DELETE FROM vulnerability_report_finding AS f WHERE f.report_id=?1 AND f.source='docker'
           AND (f.group_key=?2 OR NOT EXISTS (
               SELECT 1 FROM vulnerability_report_target t
               WHERE t.report_id=f.report_id AND t.source=f.source AND t.group_key=f.group_key
           ))",
    )
    .bind(active)
    .bind(&image)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO vulnerability_report_target
            (report_id,source,target_key,group_key,name,version,search_name,search_version,container,error,finding_count,critical,severity_rank)
         SELECT ?1,source,target_key,group_key,name,version,search_name,search_version,container,error,finding_count,critical,severity_rank
         FROM vulnerability_report_target WHERE report_id=?2",
    ).bind(active).bind(staged.hyphenated()).execute(&mut *conn).await?;
    sqlx::query(
        "INSERT INTO vulnerability_report_finding
            (report_id,source,group_key,fingerprint,severity,severity_rank,vulnerability,search_id,package,installed,fixed,title)
         SELECT ?1,source,group_key,fingerprint,severity,severity_rank,vulnerability,search_id,package,installed,fixed,title
         FROM vulnerability_report_finding WHERE report_id=?2",
    ).bind(active).bind(staged.hyphenated()).execute(&mut *conn).await?;
    sqlx::query(
        "UPDATE vulnerability_report SET critical_total=COALESCE((
            SELECT SUM(critical) FROM vulnerability_report_target WHERE report_id=?1
         ),0) WHERE id=?1",
    )
    .bind(active)
    .execute(conn)
    .await?;
    Ok(Some(partial))
}

#[derive(sqlx::FromRow, Serialize)]
struct TargetRow {
    #[serde(rename = "scope")]
    source: String,
    #[serde(rename = "key")]
    target_key: String,
    name: String,
    version: String,
    container: Option<String>,
    error: Option<String>,
    #[serde(rename = "findings")]
    finding_count: i64,
    critical: i64,
    #[serde(skip)]
    group_key: String,
}

#[derive(sqlx::FromRow, Serialize)]
struct FindingRow {
    #[serde(rename = "id")]
    vulnerability: String,
    severity: String,
    package: String,
    installed: String,
    fixed: String,
    title: Option<String>,
}

pub(super) async fn page(
    conn: &mut SqliteConnection,
    report: String,
    scope: Scope,
    page: u32,
    target: Option<&str>,
    search: Option<&str>,
) -> Result<Value, sqlx::Error> {
    let (docker_error, host_error, critical_total): (Option<String>, Option<String>, i64) =
        sqlx::query_as(
            "SELECT docker_error, host_error, critical_total FROM vulnerability_report WHERE id=?1",
        )
        .bind(&report)
        .fetch_one(&mut *conn)
        .await?;
    let source = scope.filter();
    let error = scan_errors(
        [
            docker_error.filter(|_| source != Some("host")),
            host_error.filter(|_| source != Some("docker")),
        ]
        .iter()
        .filter_map(Option::as_deref),
    );
    let offset = i64::from(page.saturating_sub(1)) * PAGE_SIZE as i64;
    let limit = PAGE_SIZE as i64;
    if let Some(target) = target {
        let row: Option<TargetRow> = sqlx::query_as(
            "SELECT source, target_key, group_key, name, version, container, error, finding_count, critical
             FROM vulnerability_report_target
             WHERE report_id=?1 AND (?2 IS NULL OR source=?2) AND target_key=?3
             ORDER BY source LIMIT 1",
        ).bind(&report).bind(source).bind(target).fetch_optional(&mut *conn).await?;
        let total = row.as_ref().map_or(0, |row| row.finding_count);
        let findings: Vec<FindingRow> = if let Some(row) =
            row.as_ref().filter(|row| row.finding_count > 0)
        {
            sqlx::query_as(
                "SELECT vulnerability, severity, package, installed, fixed, title FROM vulnerability_report_finding
                 WHERE report_id=?1 AND source=?2 AND group_key=?3
                 ORDER BY severity_rank, vulnerability, package, installed, fixed, title LIMIT ?4 OFFSET ?5",
            ).bind(&report).bind(&row.source).bind(&row.group_key).bind(limit).bind(offset).fetch_all(&mut *conn).await?
        } else {
            Vec::new()
        };
        return Ok(
            json!({ "rows": [], "target": row, "findings": findings, "error": error,
            "more": total > offset + limit, "total": total, "critical_total": critical_total }),
        );
    }
    let search = search
        .unwrap_or_default()
        .trim()
        .chars()
        .take(120)
        .collect::<String>()
        .to_lowercase();
    macro_rules! target_filter {
        () => { " FROM vulnerability_report_target t
        WHERE t.report_id=?1 AND (?2 IS NULL OR t.source=?2) AND (t.finding_count>0 OR t.error IS NOT NULL)
          AND (?3='' OR instr(t.search_name, ?3)>0 OR instr(t.search_version, ?3)>0 OR (t.finding_count>0 AND EXISTS (
            SELECT 1 FROM vulnerability_report_finding f
            WHERE f.report_id=t.report_id AND f.source=t.source AND f.group_key=t.group_key
              AND instr(f.search_id, ?3)>0
          ))) " };
    }
    let total: i64 = sqlx::query_scalar(concat!("SELECT COUNT(*)", target_filter!()))
        .bind(&report)
        .bind(source)
        .bind(&search)
        .fetch_one(&mut *conn)
        .await?;
    let rows: Vec<TargetRow> = sqlx::query_as(concat!(
        "SELECT source, target_key, group_key, name, version, container, error, finding_count, critical",
        target_filter!(),
        "ORDER BY (finding_count=0), severity_rank, search_name, target_key, source
         LIMIT ?4 OFFSET ?5"
    )).bind(&report).bind(source).bind(&search).bind(limit).bind(offset).fetch_all(&mut *conn).await?;
    Ok(
        json!({ "rows": rows, "target": null, "findings": [], "error": error,
        "more": total > offset + limit, "total": total, "critical_total": critical_total }),
    )
}

pub(super) async fn record_legacy_critical(
    conn: &mut SqliteConnection,
    agent: Uuid,
    report: &Report,
) -> Result<u64, sqlx::Error> {
    let rows: Vec<_> = report.critical().collect();
    let mut inserted = 0;
    for batch in rows.chunks(256) {
        let mut query = QueryBuilder::<Sqlite>::new(
            "INSERT INTO vulnerability_notice (agent_id, target, vulnerability) ",
        );
        query.push_values(batch, |mut row, (key, _, id)| {
            row.push_bind(agent.hyphenated())
                .push_bind(key)
                .push_bind(*id);
        });
        inserted += query
            .push(" ON CONFLICT DO NOTHING")
            .build()
            .execute(&mut *conn)
            .await?
            .rows_affected();
    }
    Ok(inserted)
}

pub(super) async fn record_new_critical(
    conn: &mut SqliteConnection,
    agent: Uuid,
    report: Uuid,
) -> Result<u64, sqlx::Error> {
    let inserted = sqlx::query(
        "INSERT INTO vulnerability_notice (agent_id, target, vulnerability)
         SELECT DISTINCT ?1, t.source || ':' || t.target_key, f.vulnerability
         FROM vulnerability_report_target t JOIN vulnerability_report_finding f
           ON f.report_id=t.report_id AND f.source=t.source AND f.group_key=t.group_key
         WHERE t.report_id=?2 AND t.critical>0 AND f.severity_rank=0
         ON CONFLICT DO NOTHING",
    )
    .bind(agent.hyphenated())
    .bind(report.hyphenated())
    .execute(conn)
    .await?;
    Ok(inserted.rows_affected())
}
