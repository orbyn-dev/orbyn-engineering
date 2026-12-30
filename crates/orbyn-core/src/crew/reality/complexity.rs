//! Evaluates complexity reduction candidates across isolated Git branches for a `CrewRealityRun`.
//!
//! Reads immutable Git objects (`diff --name-only`, `ls-tree`, `cat-file`) via `git_hardened_capped`
//! without checking out, modifying, or merging any branch, and enforces manual human adoption.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use orbyn_contracts::{CrewRealityCandidate, CrewRealityRun};
use orbyn_crew::complexity::{
    BehavioralEvidence, ComplexityCandidate, ComplexityComparisonReport, ComplexityPolicy,
    SourceUnit, evaluate_candidates,
};
use tokio::sync::watch;

use super::Core;
use super::complexity_wire::filter_matches;
pub use super::complexity_wire::{
    ComplexityTriggerReason, ComplexityTriggerSpec, should_trigger_complexity_reduction,
};
use crate::error::{CoreError, Result};
use crate::source_control::git::git_hardened_capped;

const MAX_LIST_BYTES: usize = 256 * 1024;
const MAX_BLOB_BYTES: usize = 1024 * 1024;
const LS_TREE_CHUNK: usize = 100;

impl Core {
    /// Evaluates complexity reduction candidates for a `CrewRealityRun` across isolated Git branches.
    ///
    /// Computes the union of changed/added `.rs`, `.ts`, and `.tsx` files between `run.base_revision`
    /// and each candidate's `worktree_branch`, reads baseline and candidate blobs from Git without
    /// modifying the working tree or checking out branches, and enforces `human_adoption_required`.
    pub async fn evaluate_reality_complexity(
        &self,
        project_id: &str,
        run_id: &str,
        behavioral_by_candidate: &BTreeMap<String, BehavioralEvidence>,
        policy: &ComplexityPolicy,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<ComplexityComparisonReport> {
        check_cancelled(&cancel)?;
        let run = self.reality_run(project_id, run_id)?;
        let selected: Vec<&CrewRealityCandidate> = run.candidates.iter().collect();
        let budget = u64::from(run.time_budget_secs).saturating_mul(1000).max(1);
        self.evaluate_selected_candidates(
            project_id,
            &run,
            &selected,
            None,
            behavioral_by_candidate,
            policy,
            budget,
            &mut cancel,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn evaluate_selected_candidates(
        &self,
        project_id: &str,
        run: &CrewRealityRun,
        selected: &[&CrewRealityCandidate],
        touched_paths: Option<&[String]>,
        behavioral_by_candidate: &BTreeMap<String, BehavioralEvidence>,
        policy: &ComplexityPolicy,
        budget_ms: u64,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<ComplexityComparisonReport> {
        check_cancelled(cancel)?;
        let owner = self.store.project(project_id)?;
        if !owner.is_git {
            return Err(CoreError::NotGit(owner.path));
        }
        let root = Path::new(&owner.path);
        let base = resolve_commit(root, &run.base_revision, false, cancel).await?;
        let mut commits = Vec::with_capacity(selected.len());
        let mut union_paths = BTreeSet::new();
        for &cand in selected {
            let oid = resolve_commit(root, &cand.worktree_branch, true, cancel).await?;
            let args = [
                "diff",
                "--name-status",
                "-z",
                "--no-renames",
                &base,
                &oid,
                "--",
            ];
            let bytes = git_read(root, &args, MAX_LIST_BYTES, cancel).await?;
            for (is_added, path) in parse_diff_entries(&bytes)? {
                if is_added || filter_matches(&path, touched_paths) {
                    union_paths.insert(path);
                }
            }
            commits.push((cand, oid));
        }

        let ordered: Vec<String> = union_paths.into_iter().collect();
        let (baseline_units, base_paths) = load_units(root, &base, &ordered, None, cancel).await?;
        let mut candidates = Vec::with_capacity(commits.len());
        for (cand, oid) in commits {
            let (units, _) = load_units(root, &oid, &ordered, Some(&base_paths), cancel).await?;
            let evidence = behavioral_by_candidate
                .get(&cand.id)
                .or_else(|| behavioral_by_candidate.get(&cand.label))
                .cloned()
                .unwrap_or_else(|| missing_evidence(budget_ms));
            candidates.push(ComplexityCandidate {
                id: cand.id.clone(),
                units,
                evidence,
            });
        }

        check_cancelled(cancel)?;
        let mut report = evaluate_candidates(&baseline_units, &candidates, policy);
        report.human_adoption_required = true;
        Ok(report)
    }
}

async fn load_units(
    root: &Path,
    rev: &str,
    ordered_paths: &[String],
    baseline_paths: Option<&BTreeSet<String>>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(Vec<SourceUnit>, BTreeSet<String>)> {
    let blobs = existing_blobs(root, rev, ordered_paths, cancel).await?;
    let mut units = Vec::with_capacity(blobs.len());
    let mut present = BTreeSet::new();
    for (path, sha) in blobs {
        let bytes = git_read(root, &["cat-file", "blob", &sha], MAX_BLOB_BYTES, cancel).await?;
        if bytes.contains(&0) {
            return Err(CoreError::Unreadable(format!(
                "Source file '{path}' contains NUL bytes."
            )));
        }
        let content = String::from_utf8(bytes).map_err(|_| {
            CoreError::Unreadable(format!("Source file '{path}' is not valid UTF-8."))
        })?;
        let is_extracted_helper = baseline_paths.is_some_and(|base| !base.contains(&path));
        present.insert(path.clone());
        units.push(SourceUnit {
            path,
            content,
            is_extracted_helper,
        });
    }
    Ok((units, present))
}

pub(super) fn check_cancelled(cancel: &watch::Receiver<bool>) -> Result<()> {
    if *cancel.borrow() {
        return Err(CoreError::Invalid(
            "Complexity evaluation cancelled.".into(),
        ));
    }
    Ok(())
}

pub(super) async fn wait_cancelled(cancel: &mut watch::Receiver<bool>) {
    while !*cancel.borrow() {
        if cancel.changed().await.is_err() {
            std::future::pending::<()>().await;
            return;
        }
    }
}

pub(super) async fn git_read(
    root: &Path,
    args: &[&str],
    cap: usize,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Vec<u8>> {
    check_cancelled(cancel)?;
    tokio::select! {
        biased;
        () = wait_cancelled(cancel) => Err(CoreError::Invalid("Complexity evaluation cancelled.".into())),
        res = git_hardened_capped(root, args, cap) => res,
    }
}

pub(super) fn check_git_ref(reference: &str) -> Result<()> {
    let t = reference.trim();
    let bad = t.is_empty()
        || t != reference
        || t.starts_with(['-', '/'])
        || t.ends_with('/')
        || t.contains("..")
        || t.contains("//")
        || t.contains("@{")
        || t.split('/').any(|s| s.ends_with(".lock"))
        || t.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, ':' | '^' | '~' | '*' | '?' | '[' | '\\')
        });
    if bad {
        return Err(CoreError::Invalid("Invalid git reference.".into()));
    }
    Ok(())
}

pub(super) fn path_matches_filter(path: &str, filters: &[String]) -> bool {
    filters.iter().any(|f| {
        let prefix = f.trim_end_matches('/');
        path == prefix
            || path
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

pub(super) async fn resolve_commit(
    root: &Path,
    reference: &str,
    branch_only: bool,
    cancel: &mut watch::Receiver<bool>,
) -> Result<String> {
    check_git_ref(reference)?;
    let spec = if branch_only {
        format!(
            "refs/heads/{}^{{commit}}",
            reference.strip_prefix("refs/heads/").unwrap_or(reference)
        )
    } else {
        format!("{reference}^{{commit}}")
    };
    let bytes = git_read(root, &["rev-parse", "--verify", &spec], 128, cancel).await?;
    let oid = String::from_utf8_lossy(&bytes).trim().to_owned();
    if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::Git(format!(
            "'{reference}' did not resolve to a valid commit OID."
        )));
    }
    Ok(oid)
}

fn parse_diff_entries(bytes: &[u8]) -> Result<Vec<(bool, String)>> {
    let mut parts = bytes.split(|&b| b == 0).filter(|s| !s.is_empty());
    let mut out = Vec::new();
    while let Some(status_bytes) = parts.next() {
        let status = std::str::from_utf8(status_bytes)
            .map_err(|_| CoreError::Unreadable("Git returned a non-UTF-8 diff status.".into()))?;
        if status.starts_with(['R', 'C']) {
            let _ = parts.next();
        }
        let path_bytes = parts.next().ok_or_else(|| {
            CoreError::Unreadable("Malformed git diff --name-status output.".into())
        })?;
        let path = std::str::from_utf8(path_bytes)
            .map_err(|_| CoreError::Unreadable("Git returned a non-UTF-8 file path.".into()))?;
        if matches!(
            Path::new(path).extension().and_then(|e| e.to_str()),
            Some("rs" | "ts" | "tsx")
        ) {
            out.push((status == "A", path.to_owned()));
        }
    }
    Ok(out)
}

async fn existing_blobs(
    root: &Path,
    rev: &str,
    paths: &[String],
    cancel: &mut watch::Receiver<bool>,
) -> Result<BTreeMap<String, String>> {
    let wanted: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    let mut blobs = BTreeMap::new();
    for chunk in paths.chunks(LS_TREE_CHUNK) {
        let mut args = vec!["ls-tree", "-r", "--full-tree", "-l", "-z", rev, "--"];
        args.extend(chunk.iter().map(String::as_str));
        let bytes = git_read(root, &args, MAX_LIST_BYTES, cancel).await?;
        for rec in bytes.split(|&b| b == 0).filter(|s| !s.is_empty()) {
            let line = std::str::from_utf8(rec).map_err(|_| {
                CoreError::Unreadable("Git returned a non-UTF-8 tree entry.".into())
            })?;
            let (meta, path) = line
                .split_once('\t')
                .ok_or_else(|| CoreError::Unreadable("Malformed git ls-tree entry.".into()))?;
            if !wanted.contains(path) {
                continue;
            }
            let mut parts = meta.split_whitespace();
            let (Some(mode), Some(kind), Some(sha), Some(sz)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return Err(CoreError::Unreadable(
                    "Malformed git ls-tree metadata.".into(),
                ));
            };
            if kind != "blob" || mode == "120000" {
                continue;
            }
            let size: usize = sz.parse().map_err(|_| {
                CoreError::Unreadable(format!("Invalid git object size for '{path}'."))
            })?;
            if size > MAX_BLOB_BYTES {
                return Err(CoreError::Invalid(format!(
                    "Source file '{path}' exceeds {MAX_BLOB_BYTES} bytes."
                )));
            }
            blobs.insert(path.to_owned(), sha.to_owned());
        }
    }
    Ok(blobs)
}

pub(super) fn missing_evidence(timeout_budget_ms: u64) -> BehavioralEvidence {
    BehavioralEvidence::unknown(Some(timeout_budget_ms))
}

pub(super) fn has_dotdot(s: &str) -> bool {
    s.split(['/', '\\']).any(|seg| seg == "..")
}

pub(super) fn check_safe_text(v: &str, max: usize, field: &str) -> Result<()> {
    let sec = !crate::redaction::Redactor::locked().spans(v).is_empty();
    if v.trim().is_empty() || v.chars().count() > max || v.chars().any(char::is_control) {
        return Err(CoreError::Invalid(format!("{field} is invalid.")));
    }
    if crate::crew::guard::find_secret(&serde_json::json!(v)).is_some() || sec {
        return Err(CoreError::Invalid(format!(
            "{field} cannot contain secrets."
        )));
    }
    Ok(())
}

pub(super) fn check_safe_args(args: &[String], label: &str, ok: fn(&str) -> bool) -> Result<()> {
    if args.len() > 32 {
        return Err(CoreError::Invalid(format!(
            "{label}.args exceeds 32 entries."
        )));
    }
    for (i, a) in args.iter().enumerate() {
        check_safe_text(a, 512, &format!("{label}.args[{i}]"))?;
        if !ok(a) {
            return Err(CoreError::Invalid(format!("Disallowed {label} arg '{a}'.")));
        }
    }
    Ok(())
}

pub(super) fn check_local_script_path(relative_path: &str) -> Result<()> {
    check_safe_text(relative_path, 256, "localScript.relativePath")?;
    let c0 = Path::new(relative_path).components().next();
    if matches!(
        c0,
        Some(std::path::Component::RootDir | std::path::Component::Prefix(_))
    ) || has_dotdot(relative_path)
    {
        return Err(CoreError::Invalid(
            "localScript must stay inside checkout.".into(),
        ));
    }
    let b = relative_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let shells = "sh,bash,zsh,dash,fish,cmd,cmd.exe,powershell,pwsh,powershell.exe,pwsh.exe";
    if shells.split(',').any(|s| s == b) {
        return Err(CoreError::Invalid(
            "Shell interpreters are not permitted.".into(),
        ));
    }
    Ok(())
}

pub(super) fn is_safe_rel_value(v: &str) -> bool {
    let rooted = v.starts_with(['/', '\\'])
        || matches!(
            Path::new(v).components().next(),
            Some(std::path::Component::RootDir | std::path::Component::Prefix(_))
        )
        || (v.as_bytes().get(1) == Some(&b':') && v.as_bytes()[0].is_ascii_alphabetic());
    !v.is_empty() && !v.contains('\0') && !has_dotdot(v) && !rooted
}

pub(super) fn ok_cargo_arg(a: &str) -> bool {
    if a.is_empty() || a.contains('\0') || has_dotdot(a) {
        return false;
    }
    if !a.starts_with('-') {
        return is_safe_rel_value(a);
    }
    if let Some((flag, val)) = a.split_once('=') {
        return matches!(
            flag,
            "--package" | "--test" | "--bin" | "--features" | "--test-threads" | "--jobs"
        ) && is_safe_rel_value(val);
    }
    matches!(
        a,
        "--offline"
            | "--frozen"
            | "--locked"
            | "--release"
            | "--lib"
            | "--bins"
            | "--tests"
            | "--doc"
            | "--workspace"
            | "--all-targets"
            | "--all-features"
            | "--no-default-features"
            | "--quiet"
            | "-q"
            | "--nocapture"
            | "--exact"
            | "--ignored"
            | "--include-ignored"
            | "--"
            | "--package"
            | "-p"
            | "--test"
            | "--bin"
            | "--features"
            | "--test-threads"
            | "--jobs"
            | "-j"
    )
}

pub(super) fn ok_node_arg(a: &str) -> bool {
    if a.is_empty() || a.contains('\0') || has_dotdot(a) {
        return false;
    }
    if !a.starts_with('-') {
        return is_safe_rel_value(a);
    }
    if let Some((flag, val)) = a.split_once('=') {
        return matches!(
            flag,
            "--test-name-pattern"
                | "--test-timeout"
                | "--test-concurrency"
                | "--test-coverage-branches"
                | "--test-coverage-functions"
                | "--test-coverage-lines"
        ) && is_safe_rel_value(val);
    }
    matches!(
        a,
        "--test-only"
            | "--test-force-exit"
            | "--experimental-test-coverage"
            | "--no-warnings"
            | "--"
            | "--test-name-pattern"
            | "--test-timeout"
            | "--test-concurrency"
    )
}

pub(super) fn check_node_paths(co: &Path, args: &[String]) -> Result<()> {
    for arg in args.iter().filter(|a| !a.starts_with('-')) {
        let cand = co.join(arg);
        if std::fs::symlink_metadata(&cand).is_ok() {
            let p = crate::util::canonicalize(&cand).map_err(|_| {
                CoreError::Invalid(format!("NodeTest path '{arg}' is invalid symlink."))
            })?;
            if !p.starts_with(co) {
                return Err(CoreError::Invalid(format!(
                    "NodeTest path '{arg}' escapes checkout."
                )));
            }
        }
    }
    Ok(())
}
