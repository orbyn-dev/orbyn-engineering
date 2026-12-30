//! Wire-facing Reality complexity evaluation entry point and autonomous trigger adapter.
//!
//! Strictly read-only on the repository: delegates Git object reads to `complexity.rs`
//! and always preserves `human_adoption_required: true` without auto-adoption.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{
    CrewRealityCandidate, CrewRealityRun, PropertyVerdict, RealityCandidateStatus,
    RealityComplexityCandidateReport, RealityComplexityMeasuredCheck, RealityComplexityOutcome,
    RealityComplexityReport, RealityComplexityRequest,
};
use orbyn_crew::complexity::{
    BehavioralEvidence, CandidateRejection, ComplexityComparisonReport, ComplexityPolicy, Outcome,
};
use orbyn_store::GateReceipt;
use tokio::sync::watch;

use super::Core;
use super::complexity::{check_git_ref, path_matches_filter};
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
        let receipts = self.load_candidate_gate_receipts(project_id, &run.id)?;
        let evidence = resolve_evidence(
            &selected,
            req.measured_checks.as_deref(),
            &receipts,
            budget_ms,
        )?;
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

    pub(super) fn load_candidate_gate_receipts(
        &self,
        project_id: &str,
        run_id: &str,
    ) -> Result<BTreeMap<String, GateReceipt>> {
        let Some(binding) = self
            .store
            .counterexample_reality_binding_by_run(project_id, run_id)?
        else {
            return Ok(BTreeMap::new());
        };
        let receipts = self
            .store
            .counterexample_gate_receipts(project_id, &binding.identity.comparison_id)?;
        Ok(receipts
            .into_iter()
            .map(|r| (r.candidate_id.clone(), r))
            .collect())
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

fn verdict_from_bool(passed: bool) -> PropertyVerdict {
    if passed {
        PropertyVerdict::Passed
    } else {
        PropertyVerdict::Failed
    }
}

fn resolve_evidence(
    selected: &[&CrewRealityCandidate],
    checks: Option<&[RealityComplexityMeasuredCheck]>,
    receipts: &BTreeMap<String, GateReceipt>,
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
            let tb_ms = entry.timeout_budget_ms.unwrap_or(budget_ms);
            let mut ev = BehavioralEvidence {
                functional: verdict_from_bool(entry.functional_passed),
                cancellation: verdict_from_bool(entry.cancellation_passed),
                coverage: verdict_from_bool(entry.coverage_complete),
                timeout_budget: verdict_from_bool(entry.elapsed_ms <= tb_ms),
                checks_disagreed: entry.checks_disagreed,
                elapsed_ms: Some(entry.elapsed_ms),
                timeout_budget_ms: Some(tb_ms),
                failed_checks: entry.failed_checks.clone(),
            };
            merge_stored_failure(cand, receipts.get(&cand.id), &mut ev);
            map.insert(cand.id.clone(), ev);
        }
    }
    for &cand in selected {
        map.entry(cand.id.clone())
            .or_insert_with(|| evidence_from_candidate(cand, receipts.get(&cand.id), budget_ms));
    }
    Ok(map)
}

pub(super) fn merge_stored_failure(
    cand: &CrewRealityCandidate,
    receipt: Option<&GateReceipt>,
    ev: &mut BehavioralEvidence,
) {
    if matches!(
        cand.status,
        RealityCandidateStatus::Passed
            | RealityCandidateStatus::Failed
            | RealityCandidateStatus::TimedOut
            | RealityCandidateStatus::Cancelled
    ) {
        let mut push_fail = |tag: &str| {
            ev.functional = PropertyVerdict::Failed;
            if !ev.failed_checks.iter().any(|existing| existing == tag) {
                ev.failed_checks.push(tag.to_owned());
            }
        };
        if !cand.functional_passed {
            push_fail("functional_failed");
        }
        if !cand.existing_tests_passed {
            push_fail("existing_tests_failed");
        }
        if !cand.migration_compatible {
            push_fail("migration_incompatible");
        }
        if !cand.security_passed {
            push_fail("security_failed");
        }
        if cand.status == RealityCandidateStatus::Failed {
            ev.functional = PropertyVerdict::Failed;
            if ev.failed_checks.is_empty() {
                ev.failed_checks.push("failed".into());
            }
        }
        if cand.status == RealityCandidateStatus::Cancelled {
            ev.cancellation = PropertyVerdict::Failed;
        }
        if cand.status == RealityCandidateStatus::TimedOut {
            ev.timeout_budget = PropertyVerdict::Failed;
            let budget = ev.timeout_budget_ms.unwrap_or(1);
            ev.elapsed_ms = Some(ev.elapsed_ms.unwrap_or(0).max(budget.saturating_add(1)));
        }
    }
    if let Some(r) = receipt {
        if !r.tests {
            ev.functional = PropertyVerdict::Failed;
            if !ev.failed_checks.iter().any(|s| s == "receipt_tests_failed") {
                ev.failed_checks.push("receipt_tests_failed".into());
            }
        }
        if !r.migration {
            ev.functional = PropertyVerdict::Failed;
            if !ev
                .failed_checks
                .iter()
                .any(|s| s == "receipt_migration_failed")
            {
                ev.failed_checks.push("receipt_migration_failed".into());
            }
        }
        if !r.security {
            ev.functional = PropertyVerdict::Failed;
            if !ev
                .failed_checks
                .iter()
                .any(|s| s == "receipt_security_failed")
            {
                ev.failed_checks.push("receipt_security_failed".into());
            }
        }
        if receipt_gate_verdict(Some(r), "cancellation") == PropertyVerdict::Failed {
            ev.cancellation = PropertyVerdict::Failed;
        }
        if receipt_gate_verdict(Some(r), "coverage") == PropertyVerdict::Failed {
            ev.coverage = PropertyVerdict::Failed;
        }
        if r.commands.iter().any(|c| c.timed_out) {
            ev.timeout_budget = PropertyVerdict::Failed;
        }
    }
}

pub(super) fn receipt_gate_verdict(receipt: Option<&GateReceipt>, gate: &str) -> PropertyVerdict {
    let Some(r) = receipt else {
        return PropertyVerdict::Unknown;
    };
    let has_cmd = r.commands.iter().any(|c| c.gate == gate);
    let cmd_failed = r
        .commands
        .iter()
        .any(|c| c.gate == gate && (c.timed_out || c.exit_code != Some(0)));
    if cmd_failed {
        return PropertyVerdict::Failed;
    }
    if gate == "coverage"
        && let Some(&val) = r.metrics.get("coverage_complete")
    {
        if val.abs() < f64::EPSILON {
            return PropertyVerdict::Failed;
        }
        if (val - 1.0).abs() < f64::EPSILON {
            return PropertyVerdict::Passed;
        }
    }
    if has_cmd {
        PropertyVerdict::Passed
    } else {
        PropertyVerdict::Unknown
    }
}

fn evidence_from_candidate(
    cand: &CrewRealityCandidate,
    receipt: Option<&GateReceipt>,
    budget_ms: u64,
) -> BehavioralEvidence {
    match cand.status {
        RealityCandidateStatus::Passed
        | RealityCandidateStatus::Failed
        | RealityCandidateStatus::TimedOut
        | RealityCandidateStatus::Cancelled => {
            let gates_ok = cand.functional_passed
                && cand.existing_tests_passed
                && cand.migration_compatible
                && cand.security_passed
                && receipt.is_none_or(|r| r.tests && r.migration && r.security);
            let functional = if cand.status == RealityCandidateStatus::Failed || !gates_ok {
                PropertyVerdict::Failed
            } else if cand.status == RealityCandidateStatus::Passed {
                PropertyVerdict::Passed
            } else {
                PropertyVerdict::Unknown
            };
            let cancellation = if cand.status == RealityCandidateStatus::Cancelled {
                PropertyVerdict::Failed
            } else {
                receipt_gate_verdict(receipt, "cancellation")
            };
            let coverage = receipt_gate_verdict(receipt, "coverage");
            let measured_ms = cand
                .latency_p95_ms
                .or_else(|| receipt.and_then(|r| r.latency_p95_ms))
                .map(u64::from);
            let (elapsed_ms, timeout_budget) = if cand.status == RealityCandidateStatus::TimedOut {
                (
                    Some(measured_ms.unwrap_or(0).max(budget_ms.saturating_add(1))),
                    PropertyVerdict::Failed,
                )
            } else if let Some(ms) = measured_ms {
                (Some(ms), verdict_from_bool(ms <= budget_ms))
            } else {
                (None, PropertyVerdict::Unknown)
            };
            let mut ev = BehavioralEvidence {
                functional,
                cancellation,
                coverage,
                timeout_budget,
                checks_disagreed: false,
                elapsed_ms,
                timeout_budget_ms: Some(budget_ms),
                failed_checks: Vec::new(),
            };
            merge_stored_failure(cand, receipt, &mut ev);
            ev
        }
        RealityCandidateStatus::Queued | RealityCandidateStatus::Running => {
            BehavioralEvidence::unknown(Some(budget_ms))
        }
    }
}

pub(super) fn build_wire_report(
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
            let checks_preserved = eval.functional_verdict == PropertyVerdict::Passed
                && eval.cancellation_verdict == PropertyVerdict::Passed
                && eval.coverage_verdict == PropertyVerdict::Passed
                && eval.performance_verdict == PropertyVerdict::Passed
                && eval.unknown_properties.is_empty()
                && ev.failed_checks.is_empty()
                && !ev.checks_disagreed;
            let (outcome, rejection_reasons) =
                map_outcome(&eval.outcome, ev, &eval.unknown_properties);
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
                unknown_properties: eval.unknown_properties,
                functional_verdict: eval.functional_verdict,
                cancellation_verdict: eval.cancellation_verdict,
                coverage_verdict: eval.coverage_verdict,
                performance_verdict: eval.performance_verdict,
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
    unknown_properties: &[String],
) -> (RealityComplexityOutcome, Vec<String>) {
    match outcome {
        Outcome::RecommendedForHumanAdoption => (
            RealityComplexityOutcome::RecommendedForHumanAdoption,
            vec![],
        ),
        Outcome::InconclusiveMissingEvidence => (
            RealityComplexityOutcome::InconclusiveMissingEvidence,
            unknown_properties
                .iter()
                .map(|prop| format!("unknown_evidence:{prop}"))
                .collect(),
        ),
        Outcome::UncertainKeepBaseline => {
            let mut reasons = Vec::new();
            if ev.checks_disagreed {
                reasons.push("checks_disagreed".into());
            }
            if ev.coverage == PropertyVerdict::Failed {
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
                    if ev.cancellation == PropertyVerdict::Failed {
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
