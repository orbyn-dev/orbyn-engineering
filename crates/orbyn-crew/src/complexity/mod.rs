//! Pure, deterministic, IO-free complexity reduction analyzer and anti-gaming evaluator.

pub mod measure;

#[cfg(test)]
mod tests;

pub use measure::{ComplexityMetrics, SourceUnit, measure_source_set};
use serde::{Deserialize, Serialize};

/// Deterministic check evidence attached to a complexity reduction candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BehavioralEvidence {
    pub functional_passed: bool,
    pub cancellation_passed: bool,
    pub checks_disagreed: bool,
    pub coverage_complete: bool,
    pub elapsed_ms: u64,
    pub timeout_budget_ms: u64,
    pub failed_checks: Vec<String>,
}

/// Policy gates controlling when a candidate can be recommended over baseline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComplexityPolicy {
    pub min_reduction_permille: u32,
    pub allow_new_dependencies: bool,
    pub require_complete_coverage: bool,
}

impl Default for ComplexityPolicy {
    fn default() -> Self {
        Self {
            min_reduction_permille: 200,
            allow_new_dependencies: false,
            require_complete_coverage: true,
        }
    }
}

/// Candidate submission evaluated against a frozen baseline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComplexityCandidate {
    pub id: String,
    pub units: Vec<SourceUnit>,
    pub evidence: BehavioralEvidence,
}

/// Specific gate failure reason for a rejected candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CandidateRejection {
    BehavioralRegression,
    TimeoutBudgetExceeded,
    AddedDependencies,
    ComplexityShuffledIntoHelpers,
    InsufficientReduction,
}

/// Evaluation verdict for a single candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    RecommendedForHumanAdoption,
    UncertainKeepBaseline,
    Rejected(CandidateRejection),
}

/// Per-candidate measurements, deltas, and verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CandidateEvaluation {
    pub candidate_id: String,
    pub metrics: ComplexityMetrics,
    pub reduction_permille: i32,
    pub added_dependencies: Vec<String>,
    pub outcome: Outcome,
    pub rationale: String,
}

/// Deterministic comparison report across all candidates relative to baseline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComplexityComparisonReport {
    pub baseline_metrics: ComplexityMetrics,
    pub evaluations: Vec<CandidateEvaluation>,
    pub recommended_candidate_id: Option<String>,
    pub human_adoption_required: bool,
    pub summary: String,
}

/// Deterministically compares candidates against the frozen baseline with anti-gaming gates.
pub fn evaluate_candidates(
    baseline: &[SourceUnit],
    candidates: &[ComplexityCandidate],
    policy: &ComplexityPolicy,
) -> ComplexityComparisonReport {
    let base = measure_source_set(baseline);
    let (mut evals, mut rows, mut rec) = (vec![], vec![], None::<String>);
    let mut best = ((u32::MAX, u32::MAX, u32::MAX), String::new());
    for c in candidates {
        let e = eval_one(&base, c, policy);
        let m = &e.metrics;
        let k = (
            m.total_decision_points,
            m.max_nesting_depth,
            m.non_blank_lines,
        );
        if e.outcome == Outcome::RecommendedForHumanAdoption
            && (rec.is_none() || (k, &e.candidate_id) < (best.0, &best.1))
        {
            rec = Some(e.candidate_id.clone());
            best = (k, e.candidate_id.clone());
        }
        rows.push(format!("{}: {}", e.candidate_id, e.rationale));
        evals.push(e);
    }
    let (bt, joined) = (base.total_decision_points, rows.join(" | "));
    let tag = rec.as_deref().unwrap_or("keep_baseline");
    let summary = format!("baseline({bt}); human_adoption_required=true; rec={tag}. {joined}");
    ComplexityComparisonReport {
        baseline_metrics: base,
        evaluations: evals,
        recommended_candidate_id: rec,
        human_adoption_required: true,
        summary,
    }
}

type EvalOut = CandidateEvaluation;

fn eval_one(b: &ComplexityMetrics, cand: &ComplexityCandidate, p: &ComplexityPolicy) -> EvalOut {
    use CandidateRejection::*;
    let m = measure_source_set(&cand.units);
    let (bd, md) = (&b.external_dependencies, &m.external_dependencies);
    let added: Vec<_> = md.iter().filter(|d| !bd.contains(d)).cloned().collect();
    let (bt, ct) = (b.total_decision_points, m.total_decision_points);
    let min_p = p.min_reduction_permille;
    let mut perm = 0i32;
    if bt > 0 {
        perm = ((i64::from(bt) - i64::from(ct)) * 1000 / i64::from(bt))
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    }
    let ok_min = bt > 0 && ct < bt && u64::from(bt - ct) * 1000 >= u64::from(bt) * u64::from(min_p);
    let ev = &cand.evidence;
    let (fp, cp) = (ev.functional_passed, ev.cancellation_passed);
    let (dis, cov) = (ev.checks_disagreed, ev.coverage_complete);
    let shuf = m.primary_decision_points < b.primary_decision_points
        && m.helper_decision_points > b.helper_decision_points;
    let rationale;
    let outcome = if !fp || !cp || !ev.failed_checks.is_empty() {
        rationale = format!("rejected: func={fp} cancel={cp} {:?}", ev.failed_checks);
        Outcome::Rejected(BehavioralRegression)
    } else if ev.elapsed_ms > ev.timeout_budget_ms {
        rationale = format!("rejected: {}ms > {}ms", ev.elapsed_ms, ev.timeout_budget_ms);
        Outcome::Rejected(TimeoutBudgetExceeded)
    } else if dis || (p.require_complete_coverage && !cov) {
        rationale = format!("uncertain: {bt}->{ct} ({perm}‰), disagreed={dis}, cov={cov}");
        Outcome::UncertainKeepBaseline
    } else if !p.allow_new_dependencies && !added.is_empty() {
        rationale = format!("rejected: deps {}", added.join(", "));
        Outcome::Rejected(AddedDependencies)
    } else if !ok_min && shuf {
        rationale = format!("rejected: shuffled {bt}->{ct} ({perm}‰<{min_p}‰)");
        Outcome::Rejected(ComplexityShuffledIntoHelpers)
    } else if !ok_min {
        rationale = format!("rejected: {bt}->{ct} ({perm}‰<{min_p}‰)");
        Outcome::Rejected(InsufficientReduction)
    } else {
        rationale = format!("recommended: {bt}->{ct} ({perm}‰>={min_p}‰)");
        Outcome::RecommendedForHumanAdoption
    };
    CandidateEvaluation {
        candidate_id: cand.id.clone(),
        metrics: m,
        reduction_permille: perm,
        added_dependencies: added,
        outcome,
        rationale,
    }
}
