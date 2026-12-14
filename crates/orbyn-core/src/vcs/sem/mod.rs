//! Local-only wrapper around the `sem` CLI (`v0.30.1`).
//!
//! Invocations strip cloud/network/telemetry env vars, validate inputs against
//! flag injection and path traversal, cap stdout at 4 MiB, and return typed
//! `available: false` fallbacks when `sem` is unavailable or fails.

mod exec;
mod parse;
mod validate;

#[cfg(test)]
pub(crate) mod tests;

use std::path::{Path, PathBuf};

use orbyn_contracts::{
    SemCertifyResponse, SemDiffResponse, SemDiffSummary, SemFindResponse, SemImpactResponse,
    SemStatus,
};

use crate::app::Core;
use crate::error::{CoreError, Result};

use exec::{
    QUERY_TIMEOUT, VERSION_TIMEOUT, failure_detail, resolve_sem, run_sem_checked, run_sem_raw,
};
use parse::{parse_certify_output, parse_diff_output, parse_find_output, parse_impact_output};
use validate::{canonicalize_checkout, non_empty};
pub(crate) use validate::{validate_arg_value, validate_relative_file};

/// Pinned `sem` release tag bundled/tested with Orbyn.
pub const SEM_PINNED_VERSION: &str = "v0.30.1";
/// Pinned `sem` commit hash matching `SEM_PINNED_VERSION`.
pub const SEM_PINNED_COMMIT: &str = "036dde8e9cbeb2e9a835a87558f9ec306415a9bf";

const DEFAULT_CERTIFY_RANGE: &str = "HEAD~1..HEAD";
const DEFAULT_IMPACT_DIFF_RANGE: &str = "HEAD";

/// Lookup mode for `Core::sem_find_in`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemFindMode {
    Exact,
    Callers,
    Refs,
    Context,
}

impl Core {
    /// Resolves and canonicalizes the checkout root for a project or one of its threads.
    pub fn resolve_sem_checkout(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
    ) -> Result<PathBuf> {
        let project = self.store.project(project_id)?;
        let raw = if let Some(tid) = thread_id {
            let thread = self.store.thread(tid)?;
            if thread.project_id != project.id {
                return Err(CoreError::NotFound("thread".into()));
            }
            PathBuf::from(&thread.cwd)
        } else {
            PathBuf::from(&project.path)
        };
        canonicalize_checkout(&raw)
    }

    /// Probes local `sem` availability and version without network or cloud access.
    pub async fn sem_status(&self) -> SemStatus {
        let status = |available, version, source, reason| SemStatus {
            available,
            version,
            source,
            local_only: true,
            pinned_version: SEM_PINNED_VERSION.to_owned(),
            pinned_commit: SEM_PINNED_COMMIT.to_owned(),
            reason,
        };
        let target = match resolve_sem() {
            Ok(t) => t,
            Err((source, reason)) => return status(false, None, source, Some(reason)),
        };
        let args = vec!["--version".to_owned()];
        match run_sem_raw(
            &target,
            &std::env::temp_dir(),
            &args,
            VERSION_TIMEOUT,
            "sem",
        )
        .await
        {
            Ok((true, stdout, _)) => {
                let line = stdout.lines().next().unwrap_or("").trim();
                let ver = line.strip_prefix("sem ").unwrap_or(line).trim().to_owned();
                status(true, (!ver.is_empty()).then_some(ver), target.source, None)
            }
            Ok((false, stdout, stderr)) => status(
                false,
                None,
                target.source,
                Some(failure_detail(&stderr, &stdout, "sem --version failed.")),
            ),
            Err(reason) => status(false, None, target.source, Some(reason)),
        }
    }

    /// Runs `sem diff --json` for a project or thread checkout.
    pub async fn sem_diff(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        range: Option<&str>,
        staged: bool,
    ) -> Result<SemDiffResponse> {
        let cwd = self.resolve_sem_checkout(project_id, thread_id)?;
        self.sem_diff_in(&cwd, range, staged).await
    }

    /// Runs `sem diff --json` directly inside a validated checkout path.
    pub async fn sem_diff_in(
        &self,
        cwd: &Path,
        range: Option<&str>,
        staged: bool,
    ) -> Result<SemDiffResponse> {
        let cwd_canon = canonicalize_checkout(cwd)?;
        let validated_range = match non_empty(range) {
            Some(r) => Some(validate_arg_value("range", r)?.to_owned()),
            None => None,
        };
        if staged && validated_range.is_some() {
            return Err(CoreError::Invalid(
                "Cannot combine staged with a commit range for sem diff.".into(),
            ));
        }
        let fallback = |reason| SemDiffResponse {
            available: false,
            local_only: true,
            version: None,
            range: validated_range.clone(),
            staged,
            summary: SemDiffSummary::default(),
            changes: Vec::new(),
            fallback_reason: Some(reason),
        };
        let target = match resolve_sem() {
            Ok(t) => t,
            Err((_, reason)) => return Ok(fallback(reason)),
        };
        let mut args = vec!["diff".to_owned()];
        if staged {
            args.push("--staged".to_owned());
        } else if let Some(ref r) = validated_range {
            args.push(r.clone());
        }
        args.push("--json".to_owned());
        Ok(
            match run_sem_checked(&target, &cwd_canon, &args, "sem diff").await {
                Ok(stdout) => parse_diff_output(&stdout, validated_range.clone(), staged)
                    .unwrap_or_else(fallback),
                Err(reason) => fallback(reason),
            },
        )
    }

    /// Runs `sem impact --json` for a project or thread checkout.
    pub async fn sem_impact(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        target: Option<&str>,
        diff_range: Option<&str>,
        file: Option<&str>,
        tests_only: bool,
    ) -> Result<SemImpactResponse> {
        let cwd = self.resolve_sem_checkout(project_id, thread_id)?;
        self.sem_impact_in(&cwd, target, diff_range, file, tests_only)
            .await
    }

    /// Runs `sem impact --json` directly inside a validated checkout path.
    pub async fn sem_impact_in(
        &self,
        cwd: &Path,
        target: Option<&str>,
        diff_range: Option<&str>,
        file: Option<&str>,
        tests_only: bool,
    ) -> Result<SemImpactResponse> {
        let cwd_canon = canonicalize_checkout(cwd)?;
        let validated_file = match non_empty(file) {
            Some(f) => Some(validate_relative_file(&cwd_canon, f)?.to_owned()),
            None => None,
        };
        let mut args = vec!["impact".to_owned()];
        let label = if let Some(r) = non_empty(diff_range) {
            let v = validate_arg_value("diff", r)?.to_owned();
            args.extend(["--diff".to_owned(), v.clone()]);
            v
        } else if let Some(t) = non_empty(target) {
            let v = validate_arg_value("target", t)?.to_owned();
            args.push(v.clone());
            if let Some(ref f) = validated_file {
                args.extend(["--file".to_owned(), f.clone()]);
            }
            v
        } else {
            args.extend(["--diff".to_owned(), DEFAULT_IMPACT_DIFF_RANGE.to_owned()]);
            DEFAULT_IMPACT_DIFF_RANGE.to_owned()
        };
        if tests_only {
            args.push("--tests".to_owned());
        }
        args.push("--json".to_owned());
        let fallback = |reason| SemImpactResponse {
            available: false,
            local_only: true,
            version: None,
            target: label.clone(),
            tests_only,
            affected_entities: Vec::new(),
            affected_tests: Vec::new(),
            affected_files: Vec::new(),
            fallback_reason: Some(reason),
        };
        let sem_bin = match resolve_sem() {
            Ok(b) => b,
            Err((_, reason)) => return Ok(fallback(reason)),
        };
        Ok(
            match run_sem_checked(&sem_bin, &cwd_canon, &args, "sem impact").await {
                Ok(stdout) => {
                    parse_impact_output(&stdout, label.clone(), tests_only).unwrap_or_else(fallback)
                }
                Err(reason) => fallback(reason),
            },
        )
    }

    /// Runs `sem certify --json` for a project or thread checkout.
    pub async fn sem_certify(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        range: Option<&str>,
    ) -> Result<SemCertifyResponse> {
        let cwd = self.resolve_sem_checkout(project_id, thread_id)?;
        self.sem_certify_in(&cwd, range).await
    }

    /// Runs `sem certify --json` directly inside a validated checkout path.
    pub async fn sem_certify_in(
        &self,
        cwd: &Path,
        range: Option<&str>,
    ) -> Result<SemCertifyResponse> {
        let cwd_canon = canonicalize_checkout(cwd)?;
        let validated_range = match non_empty(range) {
            Some(r) => validate_arg_value("range", r)?.to_owned(),
            None => DEFAULT_CERTIFY_RANGE.to_owned(),
        };
        let fallback = |reason| SemCertifyResponse {
            available: false,
            local_only: true,
            version: None,
            range: validated_range.clone(),
            summary: SemDiffSummary::default(),
            changed_entities: Vec::new(),
            untouched_callers: Vec::new(),
            affected_tests: Vec::new(),
            no_test_reaches: false,
            limits: None,
            fallback_reason: Some(reason),
        };
        let target = match resolve_sem() {
            Ok(b) => b,
            Err((_, reason)) => return Ok(fallback(reason)),
        };
        let args = vec![
            "certify".to_owned(),
            validated_range.clone(),
            "--json".to_owned(),
        ];
        Ok(
            match run_sem_checked(&target, &cwd_canon, &args, "sem certify").await {
                Ok(stdout) => {
                    parse_certify_output(&stdout, validated_range.clone()).unwrap_or_else(fallback)
                }
                Err(reason) => fallback(reason),
            },
        )
    }

    /// Runs `sem find --json` for a project or thread checkout.
    pub async fn sem_find(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        query: &str,
        mode: SemFindMode,
        file: Option<&str>,
    ) -> Result<SemFindResponse> {
        let cwd = self.resolve_sem_checkout(project_id, thread_id)?;
        self.sem_find_in(&cwd, query, mode, file).await
    }

    /// Runs `sem find --json` directly inside a validated checkout path.
    pub async fn sem_find_in(
        &self,
        cwd: &Path,
        query: &str,
        mode: SemFindMode,
        file: Option<&str>,
    ) -> Result<SemFindResponse> {
        let cwd_canon = canonicalize_checkout(cwd)?;
        let validated_query = validate_arg_value("query", query)?.to_owned();
        let validated_file = match non_empty(file) {
            Some(f) => Some(validate_relative_file(&cwd_canon, f)?.to_owned()),
            None => None,
        };
        let fallback = |reason| SemFindResponse {
            available: false,
            local_only: true,
            version: None,
            query: validated_query.clone(),
            matches: Vec::new(),
            fallback_reason: Some(reason),
        };
        let target = match resolve_sem() {
            Ok(b) => b,
            Err((_, reason)) => return Ok(fallback(reason)),
        };
        let mut args = vec!["find".to_owned(), validated_query.clone()];
        match mode {
            SemFindMode::Exact => {}
            SemFindMode::Callers => args.push("--callers".to_owned()),
            SemFindMode::Refs => args.push("--refs".to_owned()),
            SemFindMode::Context => args.push("--context".to_owned()),
        }
        if let Some(ref f) = validated_file {
            args.extend(["--file".to_owned(), f.clone()]);
        }
        args.push("--json".to_owned());
        Ok(
            match run_sem_raw(&target, &cwd_canon, &args, QUERY_TIMEOUT, "sem find").await {
                Ok((success, stdout, stderr)) if !success && stdout.trim().is_empty() => {
                    fallback(failure_detail(&stderr, &stdout, "sem find failed."))
                }
                Ok((success, stdout, stderr)) => {
                    // `sem find <miss> --json` exits 1 while emitting valid JSON (`[]` or `{ "resolved": false }`).
                    match parse_find_output(&stdout, validated_query.clone()) {
                        Ok(parsed) => parsed,
                        Err(e) if !success => fallback(failure_detail(&stderr, &stdout, &e)),
                        Err(e) => fallback(e),
                    }
                }
                Err(reason) => fallback(reason),
            },
        )
    }
}
