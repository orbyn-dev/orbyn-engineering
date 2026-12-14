//! Explicit, person-only scoped Private security review engine.
//!
//! Rules enforced here:
//! - No background scans, no automatic selection, no Codex Security scan, no code execution.
//! - No writes to repository files; no entries written to shared Activity, Memory, threads, runs,
//!   search or telemetry.
//! - Binary files, oversized files (> 128 KiB), unreadable/non-regular files and unselected files
//!   are omitted with explicit reasons.
//! - All selected text is redacted via `Redactor::locked()` before preview, digesting, analysis
//!   and storage so raw secrets never leave the selection boundary.
//! - Every read and write re-verifies project existence, trust and `project_id` scoping.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use orbyn_contracts::{
    Project, SecurityFindingDisposition, SecurityFindingSeverity, SecurityReviewFinding,
    SecurityReviewOmittedFile, SecurityReviewPreview, SecurityReviewPreviewFile,
    SecurityReviewReport, SecurityReviewStatus, SecurityReviewSummary, StartSecurityReviewRequest,
};
use regex::Regex;
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::redaction::{Redactor, cut_safely};
use crate::util::{hex, new_id, now};

/// Per-file size limit for private security review text inspection (128 KiB).
pub const MAX_FILE_BYTES: usize = 128 * 1024;
/// Default local owner-only retention period in days.
pub const DEFAULT_RETENTION_DAYS: u32 = 30;
/// Maximum length of a stored redacted evidence snippet.
const MAX_EVIDENCE_CHARS: usize = 200;

const PROVIDER_NAME: &str = "Orbyn Local Static Analyzer";
const MODEL_NAME: &str = "defensive-static-v1";
const DESTINATION_SUMMARY: &str =
    "On-device only (no network transfer, no external provider, no code execution)";
const RETENTION_TERMS: &str = "Stored in owner-only local storage for 30 days or until you delete the report. Excluded from shared Activity, Memory, threads, runs, search and telemetry.";
const COST_ESTIMATE: &str = "$0.00 (on-device static analysis)";
const FINDING_SOURCE: &str = "Orbyn Local Static Analyzer (defensive-static-v1)";

const SAFE_GIT_CONFIG: &[&str] = &[
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "diff.external=",
];

/// Builds an exact, redacted preview and snapshot digest for the selected changed files.
pub fn preview_scope(
    core: &Core,
    project_id: &str,
    selected_paths: &[String],
) -> Result<SecurityReviewPreview> {
    let project = require_trusted_project(core, project_id)?;
    let root = canonical_project_root(&project)?;
    let (base_ref, head_sha, changed_paths) = collect_changed_paths(&root)?;

    let mut normalized_selected = BTreeSet::new();
    for raw in selected_paths {
        if let Some(norm) = normalize_rel_path(raw) {
            normalized_selected.insert(norm);
        }
    }

    let redactor = Redactor::locked();
    let mut available_files = Vec::new();
    let mut selected_files = Vec::new();
    let mut omitted_by_path: BTreeMap<String, String> = BTreeMap::new();

    for rel_path in &changed_paths {
        match read_scoped_text(&root, rel_path) {
            ScopedFile::Text(content) => {
                available_files.push(rel_path.clone());
                if normalized_selected.contains(rel_path) {
                    let redacted_count = redactor.spans(&content).len();
                    let redacted_preview = redactor.labelled(&content);
                    selected_files.push(SecurityReviewPreviewFile {
                        path: rel_path.clone(),
                        redacted_preview,
                        redacted_count,
                    });
                } else {
                    omitted_by_path.insert(rel_path.clone(), "Not selected".to_owned());
                }
            }
            ScopedFile::Omitted(reason) => {
                omitted_by_path.insert(rel_path.clone(), reason);
            }
        }
    }

    for requested in &normalized_selected {
        if !available_files.iter().any(|p| p == requested)
            && !omitted_by_path.contains_key(requested)
        {
            omitted_by_path.insert(requested.clone(), "Not in changed files".to_owned());
        }
    }

    let omitted_files: Vec<SecurityReviewOmittedFile> = omitted_by_path
        .into_iter()
        .map(|(path, reason)| SecurityReviewOmittedFile { path, reason })
        .collect();

    let snapshot_digest = compute_snapshot_digest(
        &project.id,
        &head_sha,
        PROVIDER_NAME,
        MODEL_NAME,
        &selected_files,
    );

    Ok(SecurityReviewPreview {
        project_id: project.id,
        project_name: project.name,
        base_ref,
        head_sha,
        available_files,
        selected_files,
        omitted_files,
        provider_name: PROVIDER_NAME.to_owned(),
        model_name: MODEL_NAME.to_owned(),
        destination_summary: DESTINATION_SUMMARY.to_owned(),
        retention_terms: RETENTION_TERMS.to_owned(),
        cost_estimate: Some(COST_ESTIMATE.to_owned()),
        snapshot_digest,
    })
}

/// Runs a deterministic local defensive static review over the confirmed redacted snapshot.
pub fn run_private_review(
    core: &Core,
    req: &StartSecurityReviewRequest,
) -> Result<SecurityReviewReport> {
    let project = require_trusted_project(core, &req.project_id)?;
    let idempotency_key = req.idempotency_key.trim();
    if idempotency_key.is_empty() {
        return Err(CoreError::Invalid(
            "An idempotency key is required to prevent duplicate submissions.".to_owned(),
        ));
    }

    // Idempotency check: return existing report for the same (project_id, idempotency_key).
    if let Some(existing) = load_report_by_idempotency_key(core, &project, idempotency_key)? {
        return Ok(existing);
    }

    if !req.confirmed {
        return Err(CoreError::Invalid(
            "Explicit confirmation is required before running a private security review."
                .to_owned(),
        ));
    }
    if req.selected_paths.is_empty() {
        return Err(CoreError::Invalid(
            "Select at least one changed text file to review.".to_owned(),
        ));
    }

    let preview = preview_scope(core, &project.id, &req.selected_paths)?;
    if preview.selected_files.is_empty() {
        return Err(CoreError::Invalid(
            "No eligible changed text files were selected for review.".to_owned(),
        ));
    }
    if preview.snapshot_digest != req.snapshot_digest {
        return Err(CoreError::Stale(
            "The checkout or selected files changed since preview. Refresh the preview and confirm again."
                .to_owned(),
        ));
    }

    let findings = analyze_redacted_files(&preview.selected_files);
    let reviewed_files: Vec<String> = preview
        .selected_files
        .iter()
        .map(|file| file.path.clone())
        .collect();
    let summary = build_summary(reviewed_files.len(), findings.len());
    let report_id = new_id();
    let created_at = now();

    let reviewed_files_json = serde_json::to_string(&reviewed_files)?;
    let omitted_files_json = serde_json::to_string(&preview.omitted_files)?;

    let mut conn = core.store.reader();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Re-check idempotency inside the write transaction in case of concurrent submission.
    let existing_id: Option<String> = tx
        .query_row(
            "SELECT id FROM private_security_reviews WHERE project_id = ?1 AND idempotency_key = ?2",
            params![&project.id, idempotency_key],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(existing_id) = existing_id {
        drop(tx);
        drop(conn);
        return get_report(core, &project.id, &existing_id);
    }

    tx.execute(
        "INSERT INTO private_security_reviews (
            id, project_id, project_name, reviewed_head_sha,
            provider_name, model_name, created_at, retention_days,
            status, reviewed_files_json, omitted_files_json,
            summary, snapshot_digest, idempotency_key
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            &report_id,
            &project.id,
            &project.name,
            &preview.head_sha,
            &preview.provider_name,
            &preview.model_name,
            &created_at,
            i64::from(DEFAULT_RETENTION_DAYS),
            status_to_str(SecurityReviewStatus::Completed),
            &reviewed_files_json,
            &omitted_files_json,
            &summary,
            &preview.snapshot_digest,
            idempotency_key,
        ],
    )?;

    for finding in &findings {
        tx.execute(
            "INSERT INTO private_security_findings (
                id, report_id, severity, title, impact, path, line,
                redacted_evidence, confidence, suggested_fix, source, disposition
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                &finding.id,
                &report_id,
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
    tx.commit()?;
    drop(conn);

    Ok(SecurityReviewReport {
        id: report_id,
        project_id: project.id,
        project_name: project.name,
        reviewed_head_sha: preview.head_sha.clone(),
        current_head_sha: Some(preview.head_sha),
        stale: false,
        provider_name: preview.provider_name,
        model_name: preview.model_name,
        created_at,
        retention_days: DEFAULT_RETENTION_DAYS,
        status: SecurityReviewStatus::Completed,
        reviewed_files,
        omitted_files: preview.omitted_files,
        findings,
        summary,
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
    let mut conn = core.store.reader();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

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
    tx.commit()?;
    parse_finding_row(finding)
}

/// Permanently deletes a private security review report and its findings from local storage.
pub fn delete_report(core: &Core, project_id: &str, report_id: &str) -> Result<()> {
    let project = require_trusted_project(core, project_id)?;
    let mut conn = core.store.reader();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let deleted = tx.execute(
        "DELETE FROM private_security_reviews WHERE id = ?1 AND project_id = ?2",
        params![report_id, &project.id],
    )?;
    if deleted == 0 {
        return Err(CoreError::NotFound("security review report".to_owned()));
    }
    tx.commit()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn require_trusted_project(core: &Core, project_id: &str) -> Result<Project> {
    let trimmed = project_id.trim();
    if trimmed.is_empty() {
        return Err(CoreError::NotFound("project".to_owned()));
    }
    let project = core
        .store
        .project(trimmed)
        .map_err(|_| CoreError::NotFound("project".to_owned()))?;
    if !project.trusted {
        return Err(CoreError::FolderUntrusted);
    }
    Ok(project)
}

fn canonical_project_root(project: &Project) -> Result<PathBuf> {
    crate::util::canonicalize(Path::new(&project.path))
        .map_err(|_| CoreError::NotFound("project folder".to_owned()))
}

fn run_git(cwd: &Path, args: &[&str]) -> Result<std::process::Output> {
    let mut command = Command::new("git");
    crate::host::child_env::for_tool(&mut command);
    command
        .args(SAFE_GIT_CONFIG)
        .args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_PREFIX")
        .output()
        .map_err(|error| CoreError::Git(format!("Could not run git: {error}")))
}

fn current_head_sha(cwd: &Path) -> Option<String> {
    let out = run_git(cwd, &["rev-parse", "HEAD"]).ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!sha.is_empty()).then_some(sha)
}

fn collect_changed_paths(root: &Path) -> Result<(String, String, Vec<String>)> {
    let head_sha = current_head_sha(root).ok_or_else(|| {
        CoreError::NotGit("This project does not have a Git HEAD commit to review.".to_owned())
    })?;

    let status_out = run_git(root, &["status", "--porcelain=v1", "-z", "-uall"])?;
    if !status_out.status.success() {
        return Err(CoreError::Git(
            String::from_utf8_lossy(&status_out.stderr)
                .trim()
                .to_owned(),
        ));
    }

    let mut paths = parse_porcelain_z(&status_out.stdout);
    let base_ref;
    if !paths.is_empty() {
        base_ref = "HEAD".to_owned();
    } else {
        let diff_out = run_git(root, &["diff", "--name-only", "-z", "HEAD~1..HEAD"])?;
        if diff_out.status.success() {
            base_ref = "HEAD~1".to_owned();
            paths = parse_nul_paths(&diff_out.stdout);
        } else {
            let root_out = run_git(
                root,
                &[
                    "diff-tree",
                    "--no-commit-id",
                    "--name-only",
                    "-r",
                    "-z",
                    "--root",
                    "HEAD",
                ],
            )?;
            if !root_out.status.success() {
                return Err(CoreError::Git(
                    String::from_utf8_lossy(&root_out.stderr).trim().to_owned(),
                ));
            }
            base_ref = "root".to_owned();
            paths = parse_nul_paths(&root_out.stdout);
        }
    }

    Ok((base_ref, head_sha, paths.into_iter().collect()))
}

fn parse_porcelain_z(stdout: &[u8]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut entries = stdout.split(|&b| b == 0);
    while let Some(entry) = entries.next() {
        if entry.len() < 4 {
            continue;
        }
        let x = entry[0] as char;
        let y = entry[1] as char;
        let path_bytes = &entry[3..];
        // Renames/copies carry an extra NUL-terminated original path right after.
        if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
            let _ = entries.next();
        }
        // Skip deleted files.
        if x == 'D' || y == 'D' {
            continue;
        }
        let raw = String::from_utf8_lossy(path_bytes);
        if let Some(norm) = normalize_rel_path(&raw) {
            out.insert(norm);
        }
    }
    out
}

fn parse_nul_paths(stdout: &[u8]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for entry in stdout.split(|&b| b == 0) {
        if entry.is_empty() {
            continue;
        }
        let raw = String::from_utf8_lossy(entry);
        if let Some(norm) = normalize_rel_path(&raw) {
            out.insert(norm);
        }
    }
    out
}

fn normalize_rel_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(seg) => parts.push(seg.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

enum ScopedFile {
    Text(String),
    Omitted(String),
}

fn read_scoped_text(root: &Path, rel_path: &str) -> ScopedFile {
    let full = root.join(rel_path);
    let Ok(canonical) = crate::util::canonicalize(&full) else {
        return ScopedFile::Omitted("Unreadable or missing file".to_owned());
    };
    if !canonical.starts_with(root) {
        return ScopedFile::Omitted("Outside project boundary".to_owned());
    }
    let Ok(meta) = std::fs::metadata(&canonical) else {
        return ScopedFile::Omitted("Unreadable file".to_owned());
    };
    if !meta.is_file() {
        return ScopedFile::Omitted("Non-regular file excluded".to_owned());
    }
    if meta.len() > MAX_FILE_BYTES as u64 {
        return ScopedFile::Omitted("Exceeds 128 KiB per-file limit".to_owned());
    }
    let Ok(bytes) = std::fs::read(&canonical) else {
        return ScopedFile::Omitted("Unreadable file".to_owned());
    };
    if bytes.len() > MAX_FILE_BYTES {
        return ScopedFile::Omitted("Exceeds 128 KiB per-file limit".to_owned());
    }
    if bytes.contains(&0) {
        return ScopedFile::Omitted("Binary file excluded".to_owned());
    }
    match String::from_utf8(bytes) {
        Ok(text) => ScopedFile::Text(text),
        Err(_) => ScopedFile::Omitted("Binary file excluded".to_owned()),
    }
}

fn compute_snapshot_digest(
    project_id: &str,
    head_sha: &str,
    provider_name: &str,
    model_name: &str,
    selected_files: &[SecurityReviewPreviewFile],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"orbyn-private-security-review-v1\0");
    hasher.update(project_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(head_sha.as_bytes());
    hasher.update(b"\0");
    hasher.update(provider_name.as_bytes());
    hasher.update(b"\0");
    hasher.update(model_name.as_bytes());
    hasher.update(b"\0");
    for file in selected_files {
        hasher.update(file.path.as_bytes());
        hasher.update(b"\0");
        hasher.update(file.redacted_preview.len().to_le_bytes());
        hasher.update(file.redacted_preview.as_bytes());
        hasher.update(b"\0");
    }
    hex(&hasher.finalize())
}

// ---------------------------------------------------------------------------
// Deterministic local defensive static analyzer (runs on redacted text only)
// ---------------------------------------------------------------------------

struct Rule {
    severity: SecurityFindingSeverity,
    title: &'static str,
    impact: &'static str,
    confidence: &'static str,
    suggested_fix: &'static str,
    pattern: Regex,
}

fn static_rules() -> &'static [Rule] {
    static RULES: OnceLock<Vec<Rule>> = OnceLock::new();
    RULES.get_or_init(|| {
        vec![
            Rule {
                severity: SecurityFindingSeverity::Critical,
                title: "TLS certificate verification disabled",
                impact: "Disabling certificate verification lets an active network attacker intercept or tamper with encrypted traffic.",
                confidence: "high",
                suggested_fix: "Advice only: keep standard TLS certificate verification enabled and configure trusted CA certificates explicitly if needed.",
                pattern: Regex::new(
                    r"(?i)(danger_accept_invalid_certs\s*\(\s*true\s*\)|rejectUnauthorized\s*:\s*false|NODE_TLS_REJECT_UNAUTHORIZED\s*=\s*['\x22]?0|InsecureSkipVerify\s*:\s*true|verify\s*=\s*False)",
                )
                .expect("valid static regex"),
            },
            Rule {
                severity: SecurityFindingSeverity::High,
                title: "Hardcoded secret or credential in source",
                impact: "Credentials committed to source can be extracted from repository history and reused without authorization.",
                confidence: "high",
                suggested_fix: "Advice only: move the credential to an environment variable or platform secret store, rotate the value, and remove it from source.",
                pattern: Regex::new(r"\[hidden: [^\]]+\]").expect("valid static regex"),
            },
            Rule {
                severity: SecurityFindingSeverity::High,
                title: "Dynamic code evaluation",
                impact: "Evaluating dynamic strings allows untrusted input to execute arbitrary code with this process's privileges.",
                confidence: "medium",
                suggested_fix: "Advice only: replace dynamic evaluation with a structured parser or an explicit allowlist of operations.",
                pattern: Regex::new(r"\b(?:eval\s*\(|new\s+Function\s*\()").expect("valid static regex"),
            },
            Rule {
                severity: SecurityFindingSeverity::High,
                title: "Potential shell command injection",
                impact: "Interpolating input into a shell command string can allow arbitrary command execution.",
                confidence: "medium",
                suggested_fix: "Advice only: invoke executables directly with an argument array rather than a shell string, and validate arguments strictly.",
                pattern: Regex::new(
                    r#"(?i)(Command::new\(\s*"(?:sh|bash|cmd)"\s*\)|child_process\.exec\s*\(|execSync\s*\([^)]*(?:\$\{|\+)|subprocess\.[A-Za-z_]+\([^)]*shell\s*=\s*True|os\.system\s*\()"#,
                )
                .expect("valid static regex"),
            },
            Rule {
                severity: SecurityFindingSeverity::High,
                title: "Potential SQL injection via string interpolation",
                impact: "Formatting values directly into SQL statements can allow callers to alter query logic or read unintended rows.",
                confidence: "medium",
                suggested_fix: "Advice only: use parameterized queries with bound placeholders instead of string formatting.",
                pattern: Regex::new(
                    r#"(?i)(?:SELECT|INSERT|UPDATE|DELETE)\b[^\n]*(?:\$\{|\{\}|"\s*\+\s*|\bformat!\s*\()"#,
                )
                .expect("valid static regex"),
            },
            Rule {
                severity: SecurityFindingSeverity::Medium,
                title: "Unescaped HTML rendering",
                impact: "Injecting raw HTML into the DOM can introduce cross-site scripting (XSS) if any part of the string is untrusted.",
                confidence: "medium",
                suggested_fix: "Advice only: render plain text or structured JSX elements instead, or sanitize HTML with a strict allowlist.",
                pattern: Regex::new(r"\b(?:dangerouslySetInnerHTML|\.innerHTML\s*=)")
                    .expect("valid static regex"),
            },
            Rule {
                severity: SecurityFindingSeverity::Low,
                title: "Excess diagnostic detail exposed",
                impact: "Exposing stack traces, backtraces, or raw environment dumps in diagnostics can reveal internal paths, tokens, or architecture details.",
                confidence: "medium",
                suggested_fix: "Advice only: return a concise, stable error message to callers and keep internal diagnostics redacted and bounded.",
                pattern: Regex::new(
                    r"\b(?:error\.stack|err\.stack|std::backtrace|backtrace::Backtrace|env::vars\s*\(|dump_env|DEBUG_DUMP)\b",
                )
                .expect("valid static regex"),
            },
        ]
    })
}

fn analyze_redacted_files(files: &[SecurityReviewPreviewFile]) -> Vec<SecurityReviewFinding> {
    let rules = static_rules();
    let mut findings = Vec::new();
    for file in files {
        for (idx, line) in file.redacted_preview.lines().enumerate() {
            let line_no = u32::try_from(idx + 1).ok();
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            for rule in rules {
                if rule.pattern.is_match(line) {
                    findings.push(SecurityReviewFinding {
                        id: new_id(),
                        severity: rule.severity,
                        title: rule.title.to_owned(),
                        impact: rule.impact.to_owned(),
                        path: file.path.clone(),
                        line: line_no,
                        redacted_evidence: cut_safely(trimmed, MAX_EVIDENCE_CHARS),
                        confidence: rule.confidence.to_owned(),
                        suggested_fix: rule.suggested_fix.to_owned(),
                        source: FINDING_SOURCE.to_owned(),
                        disposition: SecurityFindingDisposition::Open,
                    });
                }
            }
        }
    }
    findings
}

fn build_summary(reviewed_count: usize, finding_count: usize) -> String {
    let file_word = if reviewed_count == 1 { "file" } else { "files" };
    if finding_count == 0 {
        format!(
            "Reviewed {reviewed_count} selected {file_word}. No concerns reported in the reviewed changes."
        )
    } else {
        let concern_word = if finding_count == 1 {
            "concern"
        } else {
            "concerns"
        };
        format!(
            "Reviewed {reviewed_count} selected {file_word} and reported {finding_count} {concern_word} for your attention."
        )
    }
}

// ---------------------------------------------------------------------------
// SQLite persistence helpers (owner-only private_security_* tables)
// ---------------------------------------------------------------------------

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

fn load_report_by_idempotency_key(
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

// ---------------------------------------------------------------------------
// Unit tests covering Fixtures R1–R5
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::CoreConfig;
    use crate::store::NewProject;
    use crate::testing::TempDir;

    struct Fixture {
        core: Core,
        project_id: String,
        project_path: PathBuf,
        other_project_id: String,
        untrusted_project_id: String,
        _dir: TempDir,
    }

    fn git_ok(dir: &Path, args: &[&str]) {
        let out = run_git(dir, args).expect("git command");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn init_git_repo(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        git_ok(dir, &["init", "-b", "main"]);
        git_ok(dir, &["config", "user.email", "owner@example.com"]);
        git_ok(dir, &["config", "user.name", "Owner"]);
        std::fs::write(dir.join("README.md"), "# Demo\n").unwrap();
        git_ok(dir, &["add", "README.md"]);
        git_ok(dir, &["commit", "-m", "initial"]);
    }

    fn fixture() -> Fixture {
        let dir = TempDir::new();
        let config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        let core = Core::open(config).unwrap();
        // Ensure private security review tables exist even before migrations.rs wiring.
        core.store
            .reader()
            .execute_batch(include_str!("../store/private_security_reviews.sql"))
            .unwrap();

        let p1 = dir.path().join("repo-alpha");
        let p2 = dir.path().join("repo-beta");
        let p3 = dir.path().join("repo-untrusted");
        init_git_repo(&p1);
        init_git_repo(&p2);
        init_git_repo(&p3);

        let proj1 = core
            .store
            .add_project(NewProject {
                path: &p1.to_string_lossy(),
                name: "alpha",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&proj1.id, "owner").unwrap();

        let proj2 = core
            .store
            .add_project(NewProject {
                path: &p2.to_string_lossy(),
                name: "beta",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&proj2.id, "owner").unwrap();

        let proj3 = core
            .store
            .add_project(NewProject {
                path: &p3.to_string_lossy(),
                name: "untrusted",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();

        Fixture {
            core,
            project_id: proj1.id,
            project_path: p1,
            other_project_id: proj2.id,
            untrusted_project_id: proj3.id,
            _dir: dir,
        }
    }

    /// R1: Two selected text changes, one omitted binary, one synthetic secret marker.
    /// Preview matches exact redacted content; binary & raw secret never cross the boundary.
    #[test]
    fn r1_scope_preview_redacts_secrets_and_omits_binaries_and_oversized() {
        let f = fixture();
        let secret = format!("sk-{}", "a1b2c3d4e5f6g7h8i9j0k1l2m3n4o5p6q7r8s9t0");
        std::fs::write(
            f.project_path.join("a.ts"),
            format!("export const token = \"{secret}\";\n"),
        )
        .unwrap();
        std::fs::write(
            f.project_path.join("b.ts"),
            "export const greet = (name: string) => `hello ${name}`;\n",
        )
        .unwrap();
        std::fs::write(
            f.project_path.join("unselected.ts"),
            "export const x = 1;\n",
        )
        .unwrap();
        std::fs::write(
            f.project_path.join("asset.bin"),
            b"\x89PNG\r\n\x1a\n\x00\x01\x02",
        )
        .unwrap();
        std::fs::write(
            f.project_path.join("huge.txt"),
            "a".repeat(MAX_FILE_BYTES + 64),
        )
        .unwrap();

        let preview = preview_scope(
            &f.core,
            &f.project_id,
            &["a.ts".into(), "b.ts".into(), "asset.bin".into()],
        )
        .unwrap();

        assert_eq!(
            preview.available_files,
            vec!["a.ts", "b.ts", "unselected.ts"]
        );
        assert_eq!(preview.selected_files.len(), 2);

        let file_a = preview
            .selected_files
            .iter()
            .find(|p| p.path == "a.ts")
            .unwrap();
        assert!(
            !file_a.redacted_preview.contains(&secret),
            "raw secret must never appear in preview"
        );
        assert!(file_a.redacted_preview.contains("[hidden:"));
        assert!(file_a.redacted_count >= 1);

        let omitted_map: BTreeMap<_, _> = preview
            .omitted_files
            .iter()
            .map(|o| (o.path.as_str(), o.reason.as_str()))
            .collect();
        assert_eq!(omitted_map.get("asset.bin"), Some(&"Binary file excluded"));
        assert_eq!(
            omitted_map.get("huge.txt"),
            Some(&"Exceeds 128 KiB per-file limit")
        );
        assert_eq!(omitted_map.get("unselected.ts"), Some(&"Not selected"));
    }

    /// R2: Empty selection, untrusted project, unconfirmed, stale digest, and duplicate idempotency.
    #[test]
    fn r2_rejects_unconfirmed_empty_untrusted_stale_digest_and_deduplicates_idempotency() {
        let f = fixture();
        std::fs::write(f.project_path.join("clean.ts"), "export const ok = true;\n").unwrap();

        // Untrusted project is blocked.
        assert!(matches!(
            preview_scope(&f.core, &f.untrusted_project_id, &[]),
            Err(CoreError::FolderUntrusted)
        ));

        let preview = preview_scope(&f.core, &f.project_id, &["clean.ts".into()]).unwrap();

        // Unconfirmed request rejected.
        assert!(matches!(
            run_private_review(
                &f.core,
                &StartSecurityReviewRequest {
                    project_id: f.project_id.clone(),
                    selected_paths: vec!["clean.ts".into()],
                    snapshot_digest: preview.snapshot_digest.clone(),
                    confirmed: false,
                    idempotency_key: "key-unconfirmed".into(),
                }
            ),
            Err(CoreError::Invalid(_))
        ));

        // Empty selection rejected.
        assert!(matches!(
            run_private_review(
                &f.core,
                &StartSecurityReviewRequest {
                    project_id: f.project_id.clone(),
                    selected_paths: vec![],
                    snapshot_digest: preview.snapshot_digest.clone(),
                    confirmed: true,
                    idempotency_key: "key-empty".into(),
                }
            ),
            Err(CoreError::Invalid(_))
        ));

        // Stale snapshot digest rejected with 409 Stale.
        assert!(matches!(
            run_private_review(
                &f.core,
                &StartSecurityReviewRequest {
                    project_id: f.project_id.clone(),
                    selected_paths: vec!["clean.ts".into()],
                    snapshot_digest: "deadbeef".into(),
                    confirmed: true,
                    idempotency_key: "key-stale".into(),
                }
            ),
            Err(CoreError::Stale(_))
        ));

        // Valid confirmed submission succeeds once; duplicate idempotency key returns same report.
        let req = StartSecurityReviewRequest {
            project_id: f.project_id.clone(),
            selected_paths: vec!["clean.ts".into()],
            snapshot_digest: preview.snapshot_digest,
            confirmed: true,
            idempotency_key: "key-once".into(),
        };
        let first = run_private_review(&f.core, &req).unwrap();
        let second = run_private_review(&f.core, &req).unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(list_reports(&f.core, &f.project_id).unwrap().len(), 1);
    }

    /// R3: Completed empty report vs findings report.
    #[test]
    fn r3_completed_empty_report_and_findings_report() {
        let f = fixture();
        std::fs::write(f.project_path.join("safe.ts"), "export const n = 42;\n").unwrap();
        let preview_clean = preview_scope(&f.core, &f.project_id, &["safe.ts".into()]).unwrap();
        let clean_report = run_private_review(
            &f.core,
            &StartSecurityReviewRequest {
                project_id: f.project_id.clone(),
                selected_paths: vec!["safe.ts".into()],
                snapshot_digest: preview_clean.snapshot_digest,
                confirmed: true,
                idempotency_key: "clean-1".into(),
            },
        )
        .unwrap();
        assert_eq!(clean_report.status, SecurityReviewStatus::Completed);
        assert!(clean_report.findings.is_empty());
        assert!(clean_report.summary.contains("No concerns reported"));

        // Now add a file with diagnostic detail and eval.
        std::fs::write(
            f.project_path.join("risky.ts"),
            "export function run(x: string) { console.log(error.stack); return eval(x); }\n",
        )
        .unwrap();
        let preview_risky = preview_scope(&f.core, &f.project_id, &["risky.ts".into()]).unwrap();
        let risky_report = run_private_review(
            &f.core,
            &StartSecurityReviewRequest {
                project_id: f.project_id.clone(),
                selected_paths: vec!["risky.ts".into()],
                snapshot_digest: preview_risky.snapshot_digest,
                confirmed: true,
                idempotency_key: "risky-1".into(),
            },
        )
        .unwrap();
        assert_eq!(risky_report.status, SecurityReviewStatus::Completed);
        assert!(risky_report.findings.len() >= 2);
        assert!(
            risky_report
                .findings
                .iter()
                .any(|f| f.title.contains("Dynamic code evaluation"))
        );
        assert!(
            risky_report
                .findings
                .iter()
                .any(|f| f.title.contains("Excess diagnostic detail"))
        );
    }

    /// R4: Staleness detection when HEAD moves, plus disposition update.
    #[test]
    fn r4_detects_staleness_after_new_commit_and_updates_disposition() {
        let f = fixture();
        std::fs::write(
            f.project_path.join("diag.ts"),
            "export const dump = (err: Error) => err.stack;\n",
        )
        .unwrap();
        let preview = preview_scope(&f.core, &f.project_id, &["diag.ts".into()]).unwrap();
        let report = run_private_review(
            &f.core,
            &StartSecurityReviewRequest {
                project_id: f.project_id.clone(),
                selected_paths: vec!["diag.ts".into()],
                snapshot_digest: preview.snapshot_digest,
                confirmed: true,
                idempotency_key: "r4-1".into(),
            },
        )
        .unwrap();
        assert!(!report.stale);
        assert_eq!(report.findings.len(), 1);
        let finding_id = report.findings[0].id.clone();

        // Dismiss the finding locally.
        let dismissed = update_finding_disposition(
            &f.core,
            &f.project_id,
            &report.id,
            &finding_id,
            SecurityFindingDisposition::Dismissed,
        )
        .unwrap();
        assert_eq!(dismissed.disposition, SecurityFindingDisposition::Dismissed);

        // Advance HEAD to a newer commit -> report becomes stale while keeping original reviewed_head_sha.
        git_ok(&f.project_path, &["add", "diag.ts"]);
        git_ok(&f.project_path, &["commit", "-m", "add diag"]);
        let reloaded = get_report(&f.core, &f.project_id, &report.id).unwrap();
        assert!(reloaded.stale);
        assert_eq!(reloaded.reviewed_head_sha, report.reviewed_head_sha);
        assert_ne!(
            reloaded.current_head_sha.as_deref(),
            Some(reloaded.reviewed_head_sha.as_str())
        );
        assert_eq!(
            reloaded.findings[0].disposition,
            SecurityFindingDisposition::Dismissed
        );
    }

    /// R5: Cross-project isolation (discloses nothing) and deletion removes report & findings.
    #[test]
    fn r5_cross_project_isolation_and_deletion() {
        let f = fixture();
        std::fs::write(
            f.project_path.join("tls.rs"),
            "let _ = builder.danger_accept_invalid_certs(true);\n",
        )
        .unwrap();
        let preview = preview_scope(&f.core, &f.project_id, &["tls.rs".into()]).unwrap();
        let report = run_private_review(
            &f.core,
            &StartSecurityReviewRequest {
                project_id: f.project_id.clone(),
                selected_paths: vec!["tls.rs".into()],
                snapshot_digest: preview.snapshot_digest,
                confirmed: true,
                idempotency_key: "r5-1".into(),
            },
        )
        .unwrap();
        let finding_id = report.findings[0].id.clone();

        // Other project cannot list, read, update or delete this report (gets NotFound).
        assert!(
            list_reports(&f.core, &f.other_project_id)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            get_report(&f.core, &f.other_project_id, &report.id),
            Err(CoreError::NotFound(_))
        ));
        assert!(matches!(
            update_finding_disposition(
                &f.core,
                &f.other_project_id,
                &report.id,
                &finding_id,
                SecurityFindingDisposition::Dismissed,
            ),
            Err(CoreError::NotFound(_))
        ));
        assert!(matches!(
            delete_report(&f.core, &f.other_project_id, &report.id),
            Err(CoreError::NotFound(_))
        ));

        // Authorized deletion removes the report and cascades to findings.
        delete_report(&f.core, &f.project_id, &report.id).unwrap();
        assert!(matches!(
            get_report(&f.core, &f.project_id, &report.id),
            Err(CoreError::NotFound(_))
        ));
        let remaining_findings: i64 = f
            .core
            .store
            .reader()
            .query_row(
                "SELECT COUNT(*) FROM private_security_findings WHERE report_id = ?1",
                params![&report.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(remaining_findings, 0);
    }
}
