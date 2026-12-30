//! Parallel Reality Testing service logic (Phase 5).
//!
//! Enforces:
//! - Crew Preview + trusted-project gating on every read and mutation.
//! - Secret screening on every text field, branch/path name, URI, and metric key.
//! - Shared frozen `base_revision` and `fixture_digest` across all candidates in a run.
//! - Distinct isolated candidate branches (`>= 2` candidates per run).
//! - Deterministic, non-AI-preference evaluation (`evaluate::compare_candidates`).
//! - Reversible cancel that preserves isolated candidate branches without merging.

use std::collections::{BTreeMap, HashSet};

use orbyn_contracts::{
    CrewRealityProject, CrewRealityRun, RealityEvaluationCriteria, StartRealityRunRequest,
};
use serde_json::json;

use crate::app::Core;
use crate::crew::guard::find_secret;
use crate::error::{CoreError, Result};
use crate::store::crew_reality::{
    CreateRealityRunParams, FinalizeRealityComparisonParams, NewRealityCandidate,
    RecordCandidateEvaluationParams,
};
use crate::util::{new_id, now};

pub use crate::store::crew_reality::evaluate;
pub mod complexity;
#[cfg(test)]
mod complexity_evidence_tests;
pub mod complexity_exec;
#[cfg(test)]
mod complexity_tests;
mod complexity_wire;
pub use complexity_wire::{
    ComplexityTriggerReason, ComplexityTriggerSpec, should_trigger_complexity_reduction,
};
pub mod measured;
#[cfg(test)]
mod tests;

const MIN_CANDIDATES: usize = 2;
const MAX_CANDIDATES: usize = 8;
const MAX_TITLE_CHARS: usize = 200;
const MAX_REQUIREMENT_CHARS: usize = 2_000;
const MAX_DIGEST_CHARS: usize = 128;
const MAX_LABEL_CHARS: usize = 100;
const MAX_BRANCH_CHARS: usize = 200;
const MAX_PATH_CHARS: usize = 512;
const MAX_METRIC_KEY_CHARS: usize = 80;
const MAX_METRICS: usize = 32;
const MAX_TIME_BUDGET_SECS: u32 = 86_400;
const MAX_SPEND_BUDGET_CENTS: u32 = 100_000;

impl Core {
    /// Compares frozen candidate metrics without writing to storage or accepting/merging a branch.
    pub fn compare_reality_candidates(
        &self,
        run: &CrewRealityRun,
    ) -> crate::store::crew_reality::evaluate::ComparisonOutcome {
        evaluate::compare_candidates(run)
    }
}

fn validate_safe_text(text: &str, max_chars: usize, field: &str) -> Result<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid(format!("{field} cannot be empty.")));
    }
    if trimmed.chars().count() > max_chars {
        return Err(CoreError::Invalid(format!(
            "{field} exceeds {max_chars} characters."
        )));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(CoreError::Invalid(format!(
            "{field} contains unsupported control characters."
        )));
    }
    if find_secret(&json!(trimmed)).is_some()
        || !crate::redaction::Redactor::locked()
            .spans(trimmed)
            .is_empty()
    {
        return Err(CoreError::Invalid(format!(
            "{field} cannot contain secrets or credentials."
        )));
    }
    Ok(trimmed.to_owned())
}

fn validate_branch(branch: &str) -> Result<String> {
    let clean = validate_safe_text(branch, MAX_BRANCH_CHARS, "worktreeBranch")?;
    let has_forbidden = clean.starts_with('-')
        || clean.starts_with('/')
        || clean.ends_with('/')
        || clean.ends_with(".lock")
        || clean.contains("..")
        || clean.contains("//")
        || clean.contains("@{")
        || clean
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\'));
    if has_forbidden {
        return Err(CoreError::Invalid(
            "worktreeBranch must be a valid isolated git branch name.".into(),
        ));
    }
    if matches!(
        clean.as_str(),
        "main"
            | "master"
            | "HEAD"
            | "refs/heads/main"
            | "refs/heads/master"
            | "origin/main"
            | "origin/master"
    ) {
        return Err(CoreError::Invalid(
            "worktreeBranch must be an isolated candidate branch, not main/master/HEAD.".into(),
        ));
    }
    Ok(clean)
}

fn validate_worktree_path(path: &str) -> Result<String> {
    let clean = validate_safe_text(path, MAX_PATH_CHARS, "candidate.worktreePath")?;
    if clean.split(['/', '\\']).any(|seg| seg == "..") {
        return Err(CoreError::Invalid(
            "candidate.worktreePath cannot contain '..' traversal segments.".into(),
        ));
    }
    Ok(clean)
}

fn validate_criteria(criteria: RealityEvaluationCriteria) -> Result<RealityEvaluationCriteria> {
    let primary_metric = match criteria.primary_metric {
        Some(m) => Some(validate_safe_text(
            &m,
            MAX_METRIC_KEY_CHARS,
            "criteria.primaryMetric",
        )?),
        None => None,
    };
    Ok(RealityEvaluationCriteria {
        require_offline_compatible: criteria.require_offline_compatible,
        require_accessibility_passed: criteria.require_accessibility_passed,
        max_latency_p95_ms: criteria.max_latency_p95_ms,
        max_memory_peak_mb: criteria.max_memory_peak_mb,
        primary_metric,
    })
}

fn validate_metrics(metrics: BTreeMap<String, f64>) -> Result<BTreeMap<String, f64>> {
    if metrics.len() > MAX_METRICS {
        return Err(CoreError::Invalid(format!(
            "metrics accepts at most {MAX_METRICS} entries."
        )));
    }
    let mut clean = BTreeMap::new();
    for (k, v) in metrics {
        let key = validate_safe_text(&k, MAX_METRIC_KEY_CHARS, "metrics key")?;
        if !v.is_finite() {
            return Err(CoreError::Invalid(format!(
                "metric '{key}' must be a finite number."
            )));
        }
        clean.insert(key, v);
    }
    Ok(clean)
}

impl Core {
    fn reality_access(&self, project_id: &str) -> Result<()> {
        self.crew_preview_only()?;
        let owner = self.store.project(project_id)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        Ok(())
    }

    pub fn crew_reality_project(&self, project_id: &str) -> Result<CrewRealityProject> {
        let runs = self.list_reality_runs(project_id)?;
        Ok(CrewRealityProject {
            project_id: project_id.to_owned(),
            runs,
        })
    }

    pub fn list_reality_runs(&self, project_id: &str) -> Result<Vec<CrewRealityRun>> {
        self.reality_access(project_id)?;
        self.store.list_reality_runs(project_id)
    }

    /// Reads one Reality run for candidate inspection in a trusted project.
    pub fn reality_run(&self, project_id: &str, run_id: &str) -> Result<CrewRealityRun> {
        self.reality_access(project_id)?;
        self.store.get_reality_run(project_id, run_id)
    }

    pub fn create_reality_run(
        &self,
        project_id: &str,
        req: StartRealityRunRequest,
        created_by: &str,
    ) -> Result<CrewRealityRun> {
        self.reality_access(project_id)?;
        let title = validate_safe_text(&req.title, MAX_TITLE_CHARS, "title")?;
        let requirement =
            validate_safe_text(&req.requirement, MAX_REQUIREMENT_CHARS, "requirement")?;
        let base_revision =
            validate_safe_text(&req.base_revision, MAX_DIGEST_CHARS, "baseRevision")?;
        let fixture_digest =
            validate_safe_text(&req.fixture_digest, MAX_DIGEST_CHARS, "fixtureDigest")?;
        let criteria = validate_criteria(req.criteria)?;
        let actor = validate_safe_text(created_by, MAX_LABEL_CHARS, "createdBy")?;

        if req.time_budget_secs == 0 || req.time_budget_secs > MAX_TIME_BUDGET_SECS {
            return Err(CoreError::Invalid(format!(
                "timeBudgetSecs must be between 1 and {MAX_TIME_BUDGET_SECS}."
            )));
        }
        if req.spend_budget_cents > MAX_SPEND_BUDGET_CENTS {
            return Err(CoreError::Invalid(format!(
                "spendBudgetCents cannot exceed {MAX_SPEND_BUDGET_CENTS}."
            )));
        }
        if req.candidates.len() < MIN_CANDIDATES || req.candidates.len() > MAX_CANDIDATES {
            return Err(CoreError::Invalid(format!(
                "candidates must contain between {MIN_CANDIDATES} and {MAX_CANDIDATES} isolated entries."
            )));
        }

        let mut seen_labels = HashSet::new();
        let mut seen_branches = HashSet::new();
        let mut seen_paths = HashSet::new();
        let mut owned_candidates = Vec::with_capacity(req.candidates.len());

        for spec in req.candidates {
            let label = validate_safe_text(&spec.label, MAX_LABEL_CHARS, "candidate.label")?;
            let branch = validate_branch(&spec.worktree_branch)?;
            let path = match spec.worktree_path {
                Some(p) => {
                    let clean_path = validate_worktree_path(&p)?;
                    if !seen_paths.insert(clean_path.clone()) {
                        return Err(CoreError::Invalid(format!(
                            "duplicate candidate worktreePath '{clean_path}'; candidates must stay isolated."
                        )));
                    }
                    Some(clean_path)
                }
                None => None,
            };
            if !seen_labels.insert(label.clone()) {
                return Err(CoreError::Invalid(format!(
                    "duplicate candidate label '{label}'."
                )));
            }
            if !seen_branches.insert(branch.clone()) {
                return Err(CoreError::Invalid(format!(
                    "duplicate candidate worktreeBranch '{branch}'; candidates must stay isolated."
                )));
            }
            owned_candidates.push((new_id(), label, branch, path));
        }

        let refs: Vec<NewRealityCandidate<'_>> = owned_candidates
            .iter()
            .map(|(id, label, branch, path)| NewRealityCandidate {
                id,
                label,
                worktree_branch: branch,
                worktree_path: path.as_deref(),
            })
            .collect();

        let run_id = new_id();
        let now_ts = now();
        self.store.create_reality_run(CreateRealityRunParams {
            id: &run_id,
            project_id,
            title: &title,
            requirement: &requirement,
            base_revision: &base_revision,
            fixture_digest: &fixture_digest,
            criteria: &criteria,
            time_budget_secs: req.time_budget_secs,
            spend_budget_cents: req.spend_budget_cents,
            created_by: &actor,
            now_ts: &now_ts,
            candidates: &refs,
        })
    }

    #[cfg(test)]
    fn record_candidate_evaluation(
        &self,
        project_id: &str,
        run_id: &str,
        req: orbyn_contracts::RecordCandidateEvaluationRequest,
        actor: &str,
    ) -> Result<CrewRealityRun> {
        self.reality_access(project_id)?;
        let candidate_id = validate_safe_text(&req.candidate_id, MAX_DIGEST_CHARS, "candidateId")?;
        let base_revision =
            validate_safe_text(&req.base_revision, MAX_DIGEST_CHARS, "baseRevision")?;
        let fixture_digest =
            validate_safe_text(&req.fixture_digest, MAX_DIGEST_CHARS, "fixtureDigest")?;
        let evidence_uri = match req.evidence_uri {
            Some(uri) => Some(validate_safe_text(&uri, MAX_PATH_CHARS, "evidenceUri")?),
            None => None,
        };
        let metrics = validate_metrics(req.metrics)?;
        let clean_actor = validate_safe_text(actor, MAX_LABEL_CHARS, "actor")?;
        let now_ts = now();

        self.store
            .record_candidate_evaluation(RecordCandidateEvaluationParams {
                project_id,
                run_id,
                candidate_id: &candidate_id,
                base_revision: &base_revision,
                fixture_digest: &fixture_digest,
                status: req.status,
                functional_passed: req.functional_passed,
                existing_tests_passed: req.existing_tests_passed,
                latency_p95_ms: req.latency_p95_ms,
                memory_peak_mb: req.memory_peak_mb,
                migration_compatible: req.migration_compatible,
                offline_compatible: Some(req.offline_compatible),
                accessibility_passed: Some(req.accessibility_passed),
                security_passed: req.security_passed,
                evidence_uri: evidence_uri.as_deref(),
                measured_commit: None,
                measured_tree: None,
                gate_digest: None,
                metrics: &metrics,
                actor: &clean_actor,
                now_ts: &now_ts,
            })
    }

    pub fn finalize_reality_comparison(
        &self,
        project_id: &str,
        run_id: &str,
        actor: &str,
    ) -> Result<CrewRealityRun> {
        self.reality_access(project_id)?;
        let clean_actor = validate_safe_text(actor, MAX_LABEL_CHARS, "actor")?;
        let now_ts = now();
        self.store
            .finalize_reality_comparison(FinalizeRealityComparisonParams {
                project_id,
                run_id,
                actor: &clean_actor,
                now_ts: &now_ts,
            })
    }

    pub fn cancel_reality_run(
        &self,
        project_id: &str,
        run_id: &str,
        actor: &str,
    ) -> Result<CrewRealityRun> {
        self.reality_access(project_id)?;
        let clean_actor = validate_safe_text(actor, MAX_LABEL_CHARS, "actor")?;
        let now_ts = now();
        self.store
            .cancel_reality_run(project_id, run_id, &clean_actor, &now_ts)
    }
}
