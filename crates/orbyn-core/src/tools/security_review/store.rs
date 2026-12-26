//! SQLite persistence for owner-only `private_security_*` tables.

use std::path::Path;

use orbyn_contracts::{
    Project, SecurityFindingDisposition, SecurityFindingSeverity, SecurityReviewFinding,
    SecurityReviewOmittedFile, SecurityReviewPreview, SecurityReviewReport, SecurityReviewStatus,
    SecurityReviewSummary,
};
use rusqlite::{OptionalExtension, params};

use crate::app::Core;
use crate::error::{CoreError, Result};

use super::{DEFAULT_RETENTION_DAYS, current_head_sha, require_trusted_project};

#[allow(clippy::too_many_arguments)]
pub(super) fn insert_report_if_absent(
    core: &Core,
    project: &Project,
    report_id: &str,
    preview: &SecurityReviewPreview,
    reviewed_files: &[String],
    findings: &[SecurityReviewFinding],
    summary: &str,
    created_at: &str,
    idempotency_key: &str,
) -> Result<Option<String>> {
    let reviewed_files_json = serde_json::to_string(reviewed_files)?;
    let omitted_files_json = serde_json::to_string(&preview.omitted_files)?;

    core.store.commit_security_review(|tx| {
        // Re-check idempotency inside the write transaction in case of concurrent submission.
        let existing_id: Option<String> = tx
            .query_row(
                "SELECT id FROM private_security_reviews WHERE project_id = ?1 AND idempotency_key = ?2",
                params![&project.id, idempotency_key],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(existing_id) = existing_id {
            return Ok(Some(existing_id));
        }

        tx.execute(
            "INSERT INTO private_security_reviews (
                id, project_id, project_name, reviewed_head_sha,
                provider_name, model_name, created_at, retention_days,
                status, reviewed_files_json, omitted_files_json,
                summary, snapshot_digest, idempotency_key
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                report_id,
                &project.id,
                &project.name,
                &preview.head_sha,
                &preview.provider_name,
                &preview.model_name,
                created_at,
                i64::from(DEFAULT_RETENTION_DAYS),
                status_to_str(SecurityReviewStatus::Completed),
                &reviewed_files_json,
                &omitted_files_json,
                summary,
                &preview.snapshot_digest,
                idempotency_key,
            ],
        )?;

        for finding in findings {
            tx.execute(
                "INSERT INTO private_security_findings (
                    id, report_id, severity, title, impact, path, line,
                    redacted_evidence, confidence, suggested_fix, source, disposition
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    &finding.id,
                    report_id,
                    severity_to_str(finding.severity),
                    &finding.title,
                    &finding.impact,
                    &finding.path,
                    finding.line.map(i64::from),
                    &finding.redacted_evidence,
                    &finding.confidence,
                    &finding.suggested_fix,
                    &finding.source,
                    disposition_to_str(finding.disposition),
                ],
            )?;
        }
        Ok(None)
    })
}

/// Lists private security review summaries scoped strictly to `project_id`.
pub fn list_reports(core: &Core, project_id: &str) -> Result<Vec<SecurityReviewSummary>> {
    let project = require_trusted_project(core, project_id)?;
    let live_head = current_head_sha(Path::new(&project.path));

    let conn = core.store.reader();
    let mut stmt = conn.prepare(
        "SELECT r.id, r.project_id, r.reviewed_head_sha, r.status, r.created_at,
                (SELECT COUNT(*) FROM private_security_findings f WHERE f.report_id = r.id)
         FROM private_security_reviews r
         WHERE r.project_id = ?1
         ORDER BY r.created_at DESC, r.rowid DESC",
    )?;
    let rows = stmt.query_map(params![&project.id], |row| {
        let id: String = row.get(0)?;
        let pid: String = row.get(1)?;
        let reviewed_head_sha: String = row.get(2)?;
        let status_raw: String = row.get(3)?;
        let created_at: String = row.get(4)?;
        let finding_count: i64 = row.get(5)?;
        Ok((
            id,
            pid,
            reviewed_head_sha,
            status_raw,
            created_at,
            finding_count,
        ))
    })?;

    let mut out = Vec::new();
    for row in rows {
        let (id, pid, reviewed_head_sha, status_raw, created_at, finding_count) = row?;
        let status = parse_status(&status_raw)?;
        let stale = live_head.as_deref() != Some(reviewed_head_sha.as_str());
        out.push(SecurityReviewSummary {
            id,
            project_id: pid,
            reviewed_head_sha,
            status,
            created_at,
            finding_count: usize::try_from(finding_count.max(0)).unwrap_or(0),
            stale,
        });
    }
    Ok(out)
}

/// Loads one private security review report, enforcing `project_id` scoping and live staleness.
pub fn get_report(core: &Core, project_id: &str, report_id: &str) -> Result<SecurityReviewReport> {
    let project = require_trusted_project(core, project_id)?;
    load_report_by_id(core, &project, report_id)?
        .ok_or_else(|| CoreError::NotFound("security review report".to_owned()))
}

/// Updates the owner's local disposition (`open` / `dismissed`) on one finding.
pub fn update_finding_disposition(
    core: &Core,
    project_id: &str,
    report_id: &str,
    finding_id: &str,
    disposition: SecurityFindingDisposition,
) -> Result<SecurityReviewFinding> {
    let project = require_trusted_project(core, project_id)?;
    core.store.commit_security_review(|tx| {
        let owns_report: Option<String> = tx
            .query_row(
                "SELECT id FROM private_security_reviews WHERE id = ?1 AND project_id = ?2",
                params![report_id, &project.id],
                |row| row.get(0),
            )
            .optional()?;
        if owns_report.is_none() {
            return Err(CoreError::NotFound("security review report".to_owned()));
        }

        let updated = tx.execute(
            "UPDATE private_security_findings
         SET disposition = ?1
         WHERE id = ?2 AND report_id = ?3",
            params![disposition_to_str(disposition), finding_id, report_id],
        )?;
        if updated == 0 {
            return Err(CoreError::NotFound("security review finding".to_owned()));
        }

        let finding = tx.query_row(
            "SELECT id, severity, title, impact, path, line,
                redacted_evidence, confidence, suggested_fix, source, disposition
         FROM private_security_findings
         WHERE id = ?1 AND report_id = ?2",
            params![finding_id, report_id],
            read_finding_row,
        )?;
        parse_finding_row(finding)
    })
}

/// Permanently deletes a private security review report and its findings from local storage.
pub fn delete_report(core: &Core, project_id: &str, report_id: &str) -> Result<()> {
    let project = require_trusted_project(core, project_id)?;
    core.store.commit_security_review(|tx| {
        let deleted = tx.execute(
            "DELETE FROM private_security_reviews WHERE id = ?1 AND project_id = ?2",
            params![report_id, &project.id],
        )?;
        if deleted == 0 {
            return Err(CoreError::NotFound("security review report".to_owned()));
        }
        Ok(())
    })
}

type RawFindingRow = (
    String,
    String,
    String,
    String,
    String,
    Option<i64>,
    String,
    String,
    String,
    String,
    String,
);

fn read_finding_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawFindingRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get(10)?,
    ))
}

fn parse_finding_row(raw: RawFindingRow) -> Result<SecurityReviewFinding> {
    let (
        id,
        severity_raw,
        title,
        impact,
        path,
        line,
        redacted_evidence,
        confidence,
        suggested_fix,
        source,
        disposition_raw,
    ) = raw;
    Ok(SecurityReviewFinding {
        id,
        severity: parse_severity(&severity_raw)?,
        title,
        impact,
        path,
        line: line.and_then(|v| u32::try_from(v).ok()),
        redacted_evidence,
        confidence,
        suggested_fix,
        source,
        disposition: parse_disposition(&disposition_raw)?,
    })
}

pub(super) fn load_report_by_idempotency_key(
    core: &Core,
    project: &Project,
    idempotency_key: &str,
) -> Result<Option<SecurityReviewReport>> {
    let conn = core.store.reader();
    let report_id: Option<String> = conn
        .query_row(
            "SELECT id FROM private_security_reviews WHERE project_id = ?1 AND idempotency_key = ?2",
            params![&project.id, idempotency_key],
            |row| row.get(0),
        )
        .optional()?;
    drop(conn);
    match report_id {
        Some(id) => load_report_by_id(core, project, &id),
        None => Ok(None),
    }
}

fn load_report_by_id(
    core: &Core,
    project: &Project,
    report_id: &str,
) -> Result<Option<SecurityReviewReport>> {
    let conn = core.store.reader();
    let header = conn
        .query_row(
            "SELECT id, project_id, project_name, reviewed_head_sha,
                    provider_name, model_name, created_at, retention_days,
                    status, reviewed_files_json, omitted_files_json, summary
             FROM private_security_reviews
             WHERE id = ?1 AND project_id = ?2",
            params![report_id, &project.id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, String>(9)?,
                    row.get::<_, String>(10)?,
                    row.get::<_, String>(11)?,
                ))
            },
        )
        .optional()?;

    let Some((
        id,
        project_id,
        project_name,
        reviewed_head_sha,
        provider_name,
        model_name,
        created_at,
        retention_days,
        status_raw,
        reviewed_files_json,
        omitted_files_json,
        summary,
    )) = header
    else {
        return Ok(None);
    };

    let mut stmt = conn.prepare(
        "SELECT id, severity, title, impact, path, line,
                redacted_evidence, confidence, suggested_fix, source, disposition
         FROM private_security_findings
         WHERE report_id = ?1
         ORDER BY rowid ASC",
    )?;
    let raw_findings = stmt
        .query_map(params![&id], read_finding_row)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(stmt);
    drop(conn);

    let mut findings = Vec::with_capacity(raw_findings.len());
    for raw in raw_findings {
        findings.push(parse_finding_row(raw)?);
    }

    let reviewed_files: Vec<String> = serde_json::from_str(&reviewed_files_json)?;
    let omitted_files: Vec<SecurityReviewOmittedFile> = serde_json::from_str(&omitted_files_json)?;
    let status = parse_status(&status_raw)?;
    let current_head = current_head_sha(Path::new(&project.path));
    let stale = current_head.as_deref() != Some(reviewed_head_sha.as_str());

    Ok(Some(SecurityReviewReport {
        id,
        project_id,
        project_name,
        reviewed_head_sha,
        current_head_sha: current_head,
        stale,
        provider_name,
        model_name,
        created_at,
        retention_days: u32::try_from(retention_days.max(0)).unwrap_or(DEFAULT_RETENTION_DAYS),
        status,
        reviewed_files,
        omitted_files,
        findings,
        summary,
    }))
}

fn status_to_str(status: SecurityReviewStatus) -> &'static str {
    match status {
        SecurityReviewStatus::Completed => "completed",
        SecurityReviewStatus::Partial => "partial",
        SecurityReviewStatus::Cancelled => "cancelled",
        SecurityReviewStatus::Unavailable => "unavailable",
    }
}

fn parse_status(raw: &str) -> Result<SecurityReviewStatus> {
    match raw {
        "completed" => Ok(SecurityReviewStatus::Completed),
        "partial" => Ok(SecurityReviewStatus::Partial),
        "cancelled" => Ok(SecurityReviewStatus::Cancelled),
        "unavailable" => Ok(SecurityReviewStatus::Unavailable),
        other => Err(CoreError::Unreadable(format!(
            "Unknown security review status: {other}"
        ))),
    }
}

fn severity_to_str(severity: SecurityFindingSeverity) -> &'static str {
    match severity {
        SecurityFindingSeverity::Critical => "critical",
        SecurityFindingSeverity::High => "high",
        SecurityFindingSeverity::Medium => "medium",
        SecurityFindingSeverity::Low => "low",
        SecurityFindingSeverity::Info => "info",
    }
}

fn parse_severity(raw: &str) -> Result<SecurityFindingSeverity> {
    match raw {
        "critical" => Ok(SecurityFindingSeverity::Critical),
        "high" => Ok(SecurityFindingSeverity::High),
        "medium" => Ok(SecurityFindingSeverity::Medium),
        "low" => Ok(SecurityFindingSeverity::Low),
        "info" => Ok(SecurityFindingSeverity::Info),
        other => Err(CoreError::Unreadable(format!(
            "Unknown security finding severity: {other}"
        ))),
    }
}

fn disposition_to_str(disposition: SecurityFindingDisposition) -> &'static str {
    match disposition {
        SecurityFindingDisposition::Open => "open",
        SecurityFindingDisposition::Dismissed => "dismissed",
    }
}

fn parse_disposition(raw: &str) -> Result<SecurityFindingDisposition> {
    match raw {
        "open" => Ok(SecurityFindingDisposition::Open),
        "dismissed" => Ok(SecurityFindingDisposition::Dismissed),
        other => Err(CoreError::Unreadable(format!(
            "Unknown security finding disposition: {other}"
        ))),
    }
}
