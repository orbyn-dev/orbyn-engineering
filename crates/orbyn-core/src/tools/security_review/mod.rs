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

mod analyzer;
mod store;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use orbyn_contracts::{
    Project, SecurityReviewOmittedFile, SecurityReviewPreview, SecurityReviewPreviewFile,
    SecurityReviewReport, SecurityReviewStatus, StartSecurityReviewRequest,
};
use sha2::{Digest, Sha256};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::redaction::Redactor;
use crate::util::{hex, new_id, now};

pub use store::{delete_report, get_report, list_reports, update_finding_disposition};

/// Per-file size limit for private security review text inspection (128 KiB).
pub const MAX_FILE_BYTES: usize = 128 * 1024;
/// Default local owner-only retention period in days.
pub const DEFAULT_RETENTION_DAYS: u32 = 30;

const PROVIDER_NAME: &str = "Orbyn Local Static Analyzer";
const MODEL_NAME: &str = "defensive-static-v1";
const DESTINATION_SUMMARY: &str =
    "On-device only (no network transfer, no external provider, no code execution)";
const RETENTION_TERMS: &str = "Stored in owner-only local storage for 30 days or until you delete the report. Excluded from shared Activity, Memory, threads, runs, search and telemetry.";
const COST_ESTIMATE: &str = "$0.00 (on-device static analysis)";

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
    if let Some(existing) = store::load_report_by_idempotency_key(core, &project, idempotency_key)?
    {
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

    let findings = analyzer::analyze_redacted_files(&preview.selected_files);
    let reviewed_files: Vec<String> = preview
        .selected_files
        .iter()
        .map(|file| file.path.clone())
        .collect();
    let summary = analyzer::build_summary(reviewed_files.len(), findings.len());
    let report_id = new_id();
    let created_at = now();

    if let Some(existing_id) = store::insert_report_if_absent(
        core,
        &project,
        &report_id,
        &preview,
        &reviewed_files,
        &findings,
        &summary,
        &created_at,
        idempotency_key,
    )? {
        return get_report(core, &project.id, &existing_id);
    }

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

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

pub(super) fn require_trusted_project(core: &Core, project_id: &str) -> Result<Project> {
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

pub(super) fn run_git(cwd: &Path, args: &[&str]) -> Result<std::process::Output> {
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

pub(super) fn current_head_sha(cwd: &Path) -> Option<String> {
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
