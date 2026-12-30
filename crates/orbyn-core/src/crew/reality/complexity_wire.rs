//! Wire-facing Reality complexity evaluation entry point and autonomous trigger adapter.
//!
//! Strictly read-only on the repository: delegates Git object reads to `complexity.rs`
//! and always preserves `human_adoption_required: true` without auto-adoption.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{
    CrewRealityCandidate, CrewRealityRun, RealityCandidateStatus, RealityComplexityCandidateReport,
    RealityComplexityMeasuredCheck, RealityComplexityOutcome, RealityComplexityReport,
    RealityComplexityRequest,
};
use orbyn_crew::complexity::{
    BehavioralEvidence, CandidateRejection, ComplexityComparisonReport, ComplexityPolicy, Outcome,
};
use tokio::sync::watch;

use super::Core;
use super::complexity::{check_git_ref, missing_coverage_evidence, path_matches_filter};
use crate::error::{CoreError, Result};

const DEFAULT_MIN_REDUCTION_PCT: u32 = 20;
const MAX_BUDGET_MS: u64 = 86_400_000;
const AUTONOMOUS_DEFAULT_BUDGET_MS: u64 = 30_000;
const AUTONOMOUS_MAX_CANDIDATES: usize = 4;

/// Reason an autonomous complexity-reduction evaluation was triggered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComplexityTriggerReason {
    FeatureCompleted,
    ThresholdExceeded,
    FeatureCompletedAndThresholdExceeded,
}

/// Bounded, read-only evaluation spec yielded by [`should_trigger_complexity_reduction`].
/// Always enforces manual human adoption (`human_adoption_required: true`, `auto_adopt: false`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComplexityTriggerSpec {
    pub reason: ComplexityTriggerReason,
    pub request: RealityComplexityRequest,
    pub max_candidates: usize,
    pub human_adoption_required: bool,
    pub auto_adopt: bool,
}

/// Evaluates feature-completion or complexity-threshold events and yields a bounded,
/// read-only complexity evaluation spec without auto-adoption.
pub fn should_trigger_complexity_reduction(
    feature_completed: bool,
    measured_decision_points: u32,
    threshold: u32,
) -> Option<ComplexityTriggerSpec> {
    if measured_decision_points == 0 {
        return None;
    }
    let threshold_crossed = threshold > 0 && measured_decision_points >= threshold;
    let reason = match (feature_completed, threshold_crossed) {
        (true, true) => ComplexityTriggerReason::FeatureCompletedAndThresholdExceeded,
        (true, false) => ComplexityTriggerReason::FeatureCompleted,
        (false, true) => ComplexityTriggerReason::ThresholdExceeded,
        (false, false) => return None,
    };
    Some(ComplexityTriggerSpec {
        reason,
        request: RealityComplexityRequest {
            min_decision_reduction_pct: Some(DEFAULT_MIN_REDUCTION_PCT),
            candidate_branches: None,
            touched_paths: None,
            measured_checks: None,
            budget_ms: Some(AUTONOMOUS_DEFAULT_BUDGET_MS),
        },
        max_candidates: AUTONOMOUS_MAX_CANDIDATES,
        human_adoption_required: true,
        auto_adopt: false,
    })
}

impl Core {
    /// Evaluates complexity reduction candidates for a `CrewRealityRun` strictly read-only,
    /// gated by Crew Preview, project existence/trust, and Git repository checks.
    /// Never checks out, mutates worktrees, or auto-adopts any candidate.
    pub async fn crew_reality_evaluate_complexity(
        &self,
        project_id: &str,
        run_id: &str,
        req: RealityComplexityRequest,
    ) -> Result<RealityComplexityReport> {
        let run = self.reality_run(project_id, run_id)?;
        let min_pct = req
            .min_decision_reduction_pct
            .unwrap_or(DEFAULT_MIN_REDUCTION_PCT);
        if min_pct > 100 {
            return Err(CoreError::Invalid(
                "minDecisionReductionPct must be between 0 and 100.".into(),
            ));
        }
        let default_budget = u64::from(run.time_budget_secs).saturating_mul(1000).max(1);
        let budget_ms = match req.budget_ms {
            Some(ms) if ms == 0 || ms > MAX_BUDGET_MS => {
                return Err(CoreError::Invalid(format!(
                    "budgetMs must be between 1 and {MAX_BUDGET_MS}."
                )));
            }
            Some(ms) => ms,
            None => default_budget,
        };
        let selected = select_candidates(&run, req.candidate_branches.as_deref())?;
        let touched = validate_touched_paths(req.touched_paths.as_deref())?;
        let evidence = resolve_evidence(&selected, req.measured_checks.as_deref(), budget_ms)?;
        let policy = ComplexityPolicy {
            min_reduction_permille: min_pct.saturating_mul(10),
            ..ComplexityPolicy::default()
        };
        let (_tx, mut cancel) = watch::channel(false);
        let report = self
            .evaluate_selected_candidates(
                project_id,
                &run,
                &selected,
                touched.as_deref(),
                &evidence,
                &policy,
                budget_ms,
                &mut cancel,
            )
            .await?;
        Ok(build_wire_report(&run, &selected, &evidence, report))
    }
}

fn select_candidates<'a>(
    run: &'a CrewRealityRun,
    branches: Option<&[String]>,
) -> Result<Vec<&'a CrewRealityCandidate>> {
    let Some(branches) = branches else {
        return Ok(run.candidates.iter().collect());
    };
    if branches.is_empty() {
        return Err(CoreError::Invalid(
            "candidateBranches cannot be empty.".into(),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut selected = Vec::with_capacity(branches.len());
    for raw in branches {
        check_git_ref(raw)?;
        let normalized = raw.strip_prefix("refs/heads/").unwrap_or(raw);
        if !seen.insert(normalized.to_owned()) {
            return Err(CoreError::Invalid(format!(
                "duplicate candidateBranch '{raw}'."
            )));
        }
        let cand = run
            .candidates
            .iter()
            .find(|c| {
                c.worktree_branch
                    .strip_prefix("refs/heads/")
                    .unwrap_or(&c.worktree_branch)
                    == normalized
            })
            .ok_or_else(|| {
                CoreError::Invalid(format!(
                    "candidateBranch '{raw}' is not registered on Reality run '{}'.",
                    run.id
                ))
            })?;
        selected.push(cand);
    }
    Ok(selected)
}

fn validate_touched_paths(paths: Option<&[String]>) -> Result<Option<Vec<String>>> {
    let Some(paths) = paths else {
        return Ok(None);
    };
    if paths.is_empty() {
        return Err(CoreError::Invalid("touchedPaths cannot be empty.".into()));
    }
    let mut clean = Vec::with_capacity(paths.len());
    for raw in paths {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed != raw
            || trimmed.starts_with(['/', '\\'])
            || trimmed.contains('\\')
            || trimmed.chars().any(|c| c.is_control() || c == '\0')
            || trimmed.split('/').any(|seg| seg == "..")
        {
            return Err(CoreError::Invalid(format!(
                "touchedPaths entry '{raw}' must be a safe relative repository path."
            )));
        }
        clean.push(trimmed.to_owned());
    }
    Ok(Some(clean))
}

pub(super) fn filter_matches(path: &str, filters: Option<&[String]>) -> bool {
    filters.is_none_or(|list| path_matches_filter(path, list))
}

fn resolve_evidence(
    selected: &[&CrewRealityCandidate],
    checks: Option<&[RealityComplexityMeasuredCheck]>,
    budget_ms: u64,
) -> Result<BTreeMap<String, BehavioralEvidence>> {
    let mut map = BTreeMap::new();
    if let Some(entries) = checks {
        for entry in entries {
            if matches!(entry.timeout_budget_ms, Some(ms) if ms == 0 || ms > MAX_BUDGET_MS) {
                return Err(CoreError::Invalid(format!(
                    "measuredChecks.timeoutBudgetMs must be between 1 and {MAX_BUDGET_MS}."
                )));
            }
            let norm_entry = entry
                .candidate
                .strip_prefix("refs/heads/")
                .unwrap_or(&entry.candidate);
            let cand = selected
                .iter()
                .copied()
                .find(|c| {
                    let norm_branch = c
                        .worktree_branch
                        .strip_prefix("refs/heads/")
                        .unwrap_or(&c.worktree_branch);
                    c.id == entry.candidate
                        || norm_branch == norm_entry
                        || c.label == entry.candidate
                })
                .ok_or_else(|| {
                    CoreError::Invalid(format!(
                        "measuredChecks candidate '{}' does not match any selected Reality candidate.",
                        entry.candidate
                    ))
                })?;
            if map.contains_key(&cand.id) {
                return Err(CoreError::Invalid(format!(
                    "duplicate measuredChecks entry for candidate '{}'.",
                    cand.id
                )));
            }
            let mut ev = BehavioralEvidence {
                functional_passed: entry.functional_passed,
                cancellation_passed: entry.cancellation_passed,
                checks_disagreed: entry.checks_disagreed,
                coverage_complete: entry.coverage_complete,
                elapsed_ms: entry.elapsed_ms,
                timeout_budget_ms: entry.timeout_budget_ms.unwrap_or(budget_ms),
                failed_checks: entry.failed_checks.clone(),
            };
            merge_stored_failure(cand, &mut ev);
            map.insert(cand.id.clone(), ev);
        }
    }
    for &cand in selected {
        map.entry(cand.id.clone())
            .or_insert_with(|| evidence_from_candidate(cand, budget_ms));
    }
    Ok(map)
}

fn merge_stored_failure(cand: &CrewRealityCandidate, ev: &mut BehavioralEvidence) {
    if matches!(
        cand.status,
        RealityCandidateStatus::Passed
            | RealityCandidateStatus::Failed
            | RealityCandidateStatus::TimedOut
            | RealityCandidateStatus::Cancelled
    ) {
        let gates_ok = cand.functional_passed
            && cand.existing_tests_passed
            && cand.migration_compatible
            && cand.security_passed;
        ev.functional_passed &= gates_ok;
        if !gates_ok && ev.failed_checks.is_empty() {
            ev.failed_checks.push(cand.status.as_str().to_owned());
        }
        if cand.status == RealityCandidateStatus::Failed && ev.functional_passed {
            ev.functional_passed = false;
            if ev.failed_checks.is_empty() {
                ev.failed_checks.push("failed".into());
            }
        }
        if cand.status == RealityCandidateStatus::Cancelled {
            ev.cancellation_passed = false;
        }
        if cand.status == RealityCandidateStatus::TimedOut {
            ev.elapsed_ms = ev.elapsed_ms.max(ev.timeout_budget_ms.saturating_add(1));
        }
    }
}

fn evidence_from_candidate(cand: &CrewRealityCandidate, budget_ms: u64) -> BehavioralEvidence {
    match cand.status {
        RealityCandidateStatus::Passed
        | RealityCandidateStatus::Failed
        | RealityCandidateStatus::TimedOut
        | RealityCandidateStatus::Cancelled => {
            let mut ev = BehavioralEvidence {
                functional_passed: true,
                cancellation_passed: true,
                checks_disagreed: false,
                coverage_complete: true,
                elapsed_ms: u64::from(cand.latency_p95_ms.unwrap_or(0)),
                timeout_budget_ms: budget_ms,
                failed_checks: Vec::new(),
            };
            merge_stored_failure(cand, &mut ev);
            ev
        }
        RealityCandidateStatus::Queued | RealityCandidateStatus::Running => {
            missing_coverage_evidence(budget_ms)
        }
    }
}

fn build_wire_report(
    run: &CrewRealityRun,
    selected: &[&CrewRealityCandidate],
    evidence: &BTreeMap<String, BehavioralEvidence>,
    report: ComplexityComparisonReport,
) -> RealityComplexityReport {
    let candidates = selected
        .iter()
        .zip(report.evaluations)
        .map(|(&cand, eval)| {
            let ev = &evidence[&cand.id];
            let checks_preserved = ev.functional_passed
                && ev.cancellation_passed
                && ev.failed_checks.is_empty()
                && !ev.checks_disagreed
                && ev.coverage_complete
                && ev.elapsed_ms <= ev.timeout_budget_ms;
            let (outcome, rejection_reasons) = map_outcome(&eval.outcome, ev);
            RealityComplexityCandidateReport {
                candidate_id: cand.id.clone(),
                label: cand.label.clone(),
                worktree_branch: cand.worktree_branch.clone(),
                total_decision_points: eval.metrics.total_decision_points,
                primary_decision_points: eval.metrics.primary_decision_points,
                helper_decision_points: eval.metrics.helper_decision_points,
                max_nesting_depth: eval.metrics.max_nesting_depth,
                non_blank_lines: eval.metrics.non_blank_lines,
                reduction_permille: eval.reduction_permille,
                added_dependencies: eval.added_dependencies,
                checks_preserved,
                outcome,
                rejection_reasons,
                rationale: eval.rationale,
            }
        })
        .collect();
    RealityComplexityReport {
        run_id: run.id.clone(),
        baseline_decision_points: report.baseline_metrics.total_decision_points,
        recommended_candidate: report.recommended_candidate_id,
        candidates,
        human_adoption_required: true,
        summary: report.summary,
    }
}

fn map_outcome(
    outcome: &Outcome,
    ev: &BehavioralEvidence,
) -> (RealityComplexityOutcome, Vec<String>) {
    match outcome {
        Outcome::RecommendedForHumanAdoption => (
            RealityComplexityOutcome::RecommendedForHumanAdoption,
            vec![],
        ),
        Outcome::UncertainKeepBaseline => {
            let mut reasons = Vec::new();
            if ev.checks_disagreed {
                reasons.push("checks_disagreed".into());
            }
            if !ev.coverage_complete {
                reasons.push("incomplete_coverage_keep_baseline".into());
            }
            if reasons.is_empty() {
                reasons.push("uncertain_keep_baseline".into());
            }
            (RealityComplexityOutcome::UncertainKeepBaseline, reasons)
        }
        Outcome::Rejected(reason) => {
            let mut reasons = Vec::new();
            match reason {
                CandidateRejection::BehavioralRegression => {
                    reasons.push("behavioral_regression".into());
                    if !ev.cancellation_passed {
                        reasons.push("cancellation_regression".into());
                    }
                    for failed in &ev.failed_checks {
                        reasons.push(format!("failed_check:{failed}"));
                    }
                }
                CandidateRejection::TimeoutBudgetExceeded => {
                    reasons.push("timeout_budget_exceeded".into());
                }
                CandidateRejection::AddedDependencies => {
                    reasons.push("added_dependencies".into());
                }
                CandidateRejection::ComplexityShuffledIntoHelpers => {
                    reasons.push("complexity_shuffled_into_helpers".into());
                }
                CandidateRejection::InsufficientReduction => {
                    reasons.push("insufficient_reduction".into());
                }
            }
            (RealityComplexityOutcome::Rejected, reasons)
        }
    }
}
