//! Deterministic, non-AI-preference comparator for Parallel Reality Testing (Phase 5).
//!
//! Hard invariants:
//! - Every candidate is evaluated against the run's frozen `base_revision` and `fixture_digest`.
//! - A candidate is NEVER selected merely because an AI prefers it.
//! - If fewer than 2 candidates exist or any candidate is incomplete/timed out -> `Inconclusive`.
//! - If 0 candidates pass all required gates -> `NoWinner` (`winning_candidate_id = None`).
//! - If >= 1 candidates pass -> `Compared` with exact metric deltas; ties or unranked trade-offs
//!   keep `winning_candidate_id = None` for explicit human selection.

use orbyn_contracts::{
    CrewRealityCandidate, CrewRealityRun, RealityCandidateStatus, RealityEvaluationCriteria,
    RealityRunStatus,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComparisonOutcome {
    pub status: RealityRunStatus,
    pub winning_candidate_id: Option<String>,
    pub trade_off_summary: String,
}

fn gate_failures(c: &CrewRealityCandidate, criteria: &RealityEvaluationCriteria) -> Vec<String> {
    let mut failures = Vec::new();
    if c.status != RealityCandidateStatus::Passed {
        failures.push(format!("status={}", c.status.as_str()));
    }
    if !c.functional_passed {
        failures.push("functional".into());
    }
    if !c.existing_tests_passed {
        failures.push("existing_tests".into());
    }
    if !c.migration_compatible {
        failures.push("migration".into());
    }
    if !c.security_passed {
        failures.push("security".into());
    }
    if criteria.require_offline_compatible && c.offline_compatible != Some(true) {
        failures.push("offline".into());
    }
    if criteria.require_accessibility_passed && c.accessibility_passed != Some(true) {
        failures.push("accessibility".into());
    }
    if let Some(max_ms) = criteria.max_latency_p95_ms {
        match c.latency_p95_ms {
            Some(v) if v <= max_ms => {}
            Some(v) => failures.push(format!("latency_p95_ms={v}ms>{max_ms}ms")),
            None => failures.push(format!("latency_p95_ms=missing(budget<={max_ms}ms)")),
        }
    }
    if let Some(max_mb) = criteria.max_memory_peak_mb {
        match c.memory_peak_mb {
            Some(v) if v <= max_mb => {}
            Some(v) => failures.push(format!("memory_peak_mb={v}MB>{max_mb}MB")),
            None => failures.push(format!("memory_peak_mb=missing(budget<={max_mb}MB)")),
        }
    }
    failures
}

fn format_metrics(c: &CrewRealityCandidate) -> String {
    let mut parts = Vec::new();
    if let Some(ms) = c.latency_p95_ms {
        parts.push(format!("latency_p95_ms={ms}ms"));
    }
    if let Some(mb) = c.memory_peak_mb {
        parts.push(format!("memory_peak_mb={mb}MB"));
    }
    for (k, v) in &c.metrics {
        parts.push(format!("{k}={v:.2}"));
    }
    if parts.is_empty() {
        "no numeric metrics".into()
    } else {
        parts.join(", ")
    }
}

fn known_lower_is_better_metric(c: &CrewRealityCandidate, metric: &str) -> Option<Option<f64>> {
    match metric {
        "latency_p95_ms" => Some(c.latency_p95_ms.map(f64::from)),
        "memory_peak_mb" => Some(c.memory_peak_mb.map(f64::from)),
        _ => None,
    }
}

fn custom_metrics_differ(a: &CrewRealityCandidate, b: &CrewRealityCandidate) -> bool {
    if a.metrics.len() != b.metrics.len() {
        return true;
    }
    for (k, va) in &a.metrics {
        match b.metrics.get(k) {
            Some(vb) if (va - vb).abs() <= f64::EPSILON => {}
            _ => return true,
        }
    }
    false
}

fn strictly_dominates(a: &CrewRealityCandidate, b: &CrewRealityCandidate) -> bool {
    if custom_metrics_differ(a, b) {
        return false;
    }

    let mut comparable = 0usize;
    let mut strictly_better = false;

    match (a.latency_p95_ms, b.latency_p95_ms) {
        (Some(la), Some(lb)) => {
            comparable += 1;
            if la > lb {
                return false;
            }
            if la < lb {
                strictly_better = true;
            }
        }
        (None, None) => {}
        (Some(_), None) | (None, Some(_)) => return false,
    }

    match (a.memory_peak_mb, b.memory_peak_mb) {
        (Some(ma), Some(mb)) => {
            comparable += 1;
            if ma > mb {
                return false;
            }
            if ma < mb {
                strictly_better = true;
            }
        }
        (None, None) => {}
        (Some(_), None) | (None, Some(_)) => return false,
    }

    comparable > 0 && strictly_better
}

fn describe_deltas(passing: &[&CrewRealityCandidate]) -> String {
    let mut ordered: Vec<&CrewRealityCandidate> = passing.to_vec();
    ordered.sort_by(|a, b| a.label.cmp(&b.label).then_with(|| a.id.cmp(&b.id)));
    let mut segments = Vec::new();
    for c in &ordered {
        segments.push(format!(
            "{} [branch={}]: {}",
            c.label,
            c.worktree_branch,
            format_metrics(c)
        ));
    }
    if ordered.len() == 2 {
        let (a, b) = (ordered[0], ordered[1]);
        let mut deltas = Vec::new();
        if let (Some(la), Some(lb)) = (a.latency_p95_ms, b.latency_p95_ms) {
            let diff = i64::from(la) - i64::from(lb);
            deltas.push(format!(
                "latency_p95_ms delta ({} - {}): {:+}ms",
                a.label, b.label, diff
            ));
        }
        if let (Some(ma), Some(mb)) = (a.memory_peak_mb, b.memory_peak_mb) {
            let diff = i64::from(ma) - i64::from(mb);
            deltas.push(format!(
                "memory_peak_mb delta ({} - {}): {:+}MB",
                a.label, b.label, diff
            ));
        }
        if !deltas.is_empty() {
            segments.push(deltas.join("; "));
        }
    }
    segments.join(" | ")
}

/// Deterministically compares all candidates in a reality run without AI preference.
pub fn compare_candidates(run: &CrewRealityRun) -> ComparisonOutcome {
    let header = format!("base={}, fixture={}", run.base_revision, run.fixture_digest);

    if run.candidates.len() < 2 {
        return ComparisonOutcome {
            status: RealityRunStatus::Inconclusive,
            winning_candidate_id: None,
            trade_off_summary: format!(
                "Inconclusive ({header}): at least 2 candidates are required for comparison."
            ),
        };
    }

    let incomplete: Vec<String> = run
        .candidates
        .iter()
        .filter(|c| {
            matches!(
                c.status,
                RealityCandidateStatus::Queued
                    | RealityCandidateStatus::Running
                    | RealityCandidateStatus::TimedOut
                    | RealityCandidateStatus::Cancelled
            )
        })
        .map(|c| format!("{} ({})", c.label, c.status.as_str()))
        .collect();

    if !incomplete.is_empty() {
        return ComparisonOutcome {
            status: RealityRunStatus::Inconclusive,
            winning_candidate_id: None,
            trade_off_summary: format!(
                "Inconclusive ({header}): no winner published because candidate(s) did not complete cleanly: {}.",
                incomplete.join(", ")
            ),
        };
    }

    let mut passing = Vec::new();
    let mut disqualified = Vec::new();
    for c in &run.candidates {
        let failures = gate_failures(c, &run.criteria);
        if failures.is_empty() {
            passing.push(c);
        } else {
            disqualified.push(format!("{} [{}]", c.label, failures.join(", ")));
        }
    }

    if passing.is_empty() {
        return ComparisonOutcome {
            status: RealityRunStatus::NoWinner,
            winning_candidate_id: None,
            trade_off_summary: format!(
                "No winner ({header}): 0 of {} candidates passed all required gates. Disqualified: {}.",
                run.candidates.len(),
                disqualified.join("; ")
            ),
        };
    }

    if passing.len() == 1 {
        let winner = passing[0];
        let disq_note = if disqualified.is_empty() {
            String::new()
        } else {
            format!(" Disqualified: {}.", disqualified.join("; "))
        };
        return ComparisonOutcome {
            status: RealityRunStatus::Compared,
            winning_candidate_id: Some(winner.id.clone()),
            trade_off_summary: format!(
                "Compared ({header}): {} [branch={}] is the sole candidate passing all required gates ({}).{disq_note}",
                winner.label,
                winner.worktree_branch,
                format_metrics(winner),
            ),
        };
    }

    let deltas = describe_deltas(&passing);
    let disq_note = if disqualified.is_empty() {
        String::new()
    } else {
        format!(" Disqualified: {}.", disqualified.join("; "))
    };

    if let Some(ref primary) = run.criteria.primary_metric {
        let is_known = matches!(primary.as_str(), "latency_p95_ms" | "memory_peak_mb");
        if !is_known {
            return ComparisonOutcome {
                status: RealityRunStatus::Compared,
                winning_candidate_id: None,
                trade_off_summary: format!(
                    "Compared ({header}): custom primary metric '{primary}' has no built-in optimization direction; no automatic winner selected — human selection required. {deltas}.{disq_note}"
                ),
            };
        }
        let scored: Option<Vec<(&CrewRealityCandidate, f64)>> = passing
            .iter()
            .map(|c| {
                known_lower_is_better_metric(c, primary)
                    .flatten()
                    .map(|v| (*c, v))
            })
            .collect();
        if let Some(mut pairs) = scored {
            pairs.sort_by(|a, b| a.1.total_cmp(&b.1));
            let is_strict_min = pairs.len() >= 2 && (pairs[1].1 - pairs[0].1).abs() > f64::EPSILON;
            if is_strict_min {
                let winner = pairs[0].0;
                return ComparisonOutcome {
                    status: RealityRunStatus::Compared,
                    winning_candidate_id: Some(winner.id.clone()),
                    trade_off_summary: format!(
                        "Compared ({header}): {} selected deterministically by primary metric '{primary}' ({:.2}). {deltas}.{disq_note}",
                        winner.label, pairs[0].1,
                    ),
                };
            }
            return ComparisonOutcome {
                status: RealityRunStatus::Compared,
                winning_candidate_id: None,
                trade_off_summary: format!(
                    "Compared ({header}): tied on primary metric '{primary}'; human selection required. {deltas}.{disq_note}"
                ),
            };
        }
        return ComparisonOutcome {
            status: RealityRunStatus::Compared,
            winning_candidate_id: None,
            trade_off_summary: format!(
                "Compared ({header}): primary metric '{primary}' missing on one or more passing candidates; human selection required. {deltas}.{disq_note}"
            ),
        };
    }

    let dominant: Vec<&CrewRealityCandidate> = passing
        .iter()
        .copied()
        .filter(|a| {
            passing
                .iter()
                .all(|b| a.id == b.id || strictly_dominates(a, b))
        })
        .collect();

    if dominant.len() == 1 {
        let winner = dominant[0];
        return ComparisonOutcome {
            status: RealityRunStatus::Compared,
            winning_candidate_id: Some(winner.id.clone()),
            trade_off_summary: format!(
                "Compared ({header}): {} strictly dominates on measured metrics. {deltas}.{disq_note}",
                winner.label,
            ),
        };
    }

    ComparisonOutcome {
        status: RealityRunStatus::Compared,
        winning_candidate_id: None,
        trade_off_summary: format!(
            "Compared ({header}): passing candidates are tied or trade off across measured criteria; no automatic winner selected — human selection required. {deltas}.{disq_note}"
        ),
    }
}
