//! Pure rollout and rollback order planner over the 4-cell compatibility matrix (#6090).

use orbyn_contracts::{
    CompatOrder, CompatPairKind, CompatPairOutcome, CompatPairResult, CompatRecommendation,
};

fn find_pair(pairs: &[CompatPairResult], kind: CompatPairKind) -> Option<&CompatPairResult> {
    pairs.iter().find(|entry| entry.pair == kind)
}

fn is_verified_pass(pair: Option<&CompatPairResult>) -> bool {
    pair.is_some_and(|entry| entry.outcome == CompatPairOutcome::Pass && !entry.stale)
}

fn is_explicit_fail(pair: Option<&CompatPairResult>) -> bool {
    pair.is_some_and(|entry| !entry.stale && entry.outcome == CompatPairOutcome::ContractFail)
}

fn status_phrase(pair: Option<&CompatPairResult>) -> &'static str {
    let Some(entry) = pair else {
        return "missing";
    };
    if entry.stale {
        return "stale";
    }
    match entry.outcome {
        CompatPairOutcome::Pending => "pending",
        CompatPairOutcome::Running => "running",
        CompatPairOutcome::Pass => "passing",
        CompatPairOutcome::ContractFail => "failed",
        CompatPairOutcome::Timeout => "timed out",
        CompatPairOutcome::MissingTool => "missing tool",
        CompatPairOutcome::Cancelled => "cancelled",
        CompatPairOutcome::Error => "errored",
        CompatPairOutcome::Unknown => "unknown",
    }
}

fn plan_rollout(
    cc: Option<&CompatPairResult>,
    cur_cand: Option<&CompatPairResult>,
    cand_cur: Option<&CompatPairResult>,
    ss: Option<&CompatPairResult>,
) -> (CompatOrder, String) {
    if !is_verified_pass(cc) || !is_verified_pass(ss) {
        let mut failed = Vec::new();
        let mut unverified = Vec::new();
        for (label, cell) in [("Current+Current", cc), ("Candidate+Candidate", ss)] {
            if !is_verified_pass(cell) {
                let phrase = status_phrase(cell);
                if is_explicit_fail(cell) {
                    failed.push(format!("{label} ({phrase})"));
                } else {
                    unverified.push(format!("{label} ({phrase})"));
                }
            }
        }
        if !failed.is_empty() {
            let extra = if unverified.is_empty() {
                String::new()
            } else {
                format!("; {} lacks passing evidence", unverified.join(", "))
            };
            return (
                CompatOrder::Blocked,
                format!(
                    "Rollout blocked because {} failed contract checks{extra}.",
                    failed.join(", ")
                ),
            );
        }
        return (
            CompatOrder::Unknown,
            format!(
                "Rollout order unknown: {} lacks verified passing evidence.",
                unverified.join(", ")
            ),
        );
    }

    let client_first_ok = is_verified_pass(cur_cand);
    let service_first_ok = is_verified_pass(cand_cur);

    match (client_first_ok, service_first_ok) {
        (true, true) => (
            CompatOrder::EitherOrder,
            "Both intermediate combinations passed; deploy candidate client or candidate service first."
                .to_owned(),
        ),
        (true, false) => (
            CompatOrder::ClientFirst,
            format!(
                "Deploy candidate client first, then candidate service (Candidate+Current is {}).",
                status_phrase(cand_cur)
            ),
        ),
        (false, true) => (
            CompatOrder::ServiceFirst,
            format!(
                "Deploy candidate service first, then candidate client (Current+Candidate is {}).",
                status_phrase(cur_cand)
            ),
        ),
        (false, false) => {
            if is_explicit_fail(cur_cand) && is_explicit_fail(cand_cur) {
                (
                    CompatOrder::Blocked,
                    "Neither intermediate combination passed: both Current+Candidate and Candidate+Current failed contract checks."
                        .to_owned(),
                )
            } else {
                (
                    CompatOrder::Unknown,
                    format!(
                        "Rollout order unknown: intermediate evidence incomplete (Current+Candidate is {}; Candidate+Current is {}).",
                        status_phrase(cur_cand),
                        status_phrase(cand_cur)
                    ),
                )
            }
        }
    }
}

fn plan_rollback(
    cc: Option<&CompatPairResult>,
    cur_cand: Option<&CompatPairResult>,
    cand_cur: Option<&CompatPairResult>,
) -> (CompatOrder, String) {
    if !is_verified_pass(cc) {
        if is_explicit_fail(cc) {
            return (
                CompatOrder::Blocked,
                "Rollback order blocked because Current+Current failed contract checks.".to_owned(),
            );
        }
        return (
            CompatOrder::Unknown,
            format!(
                "Rollback order unknown: Current+Current is {} and lacks verified passing evidence.",
                status_phrase(cc)
            ),
        );
    }

    // Restoring old service while candidate client stays running transitions through Current+Candidate.
    let service_first_ok = is_verified_pass(cur_cand);
    // Restoring old client while candidate service stays running transitions through Candidate+Current.
    let client_first_ok = is_verified_pass(cand_cur);

    match (service_first_ok, client_first_ok) {
        (true, true) => (
            CompatOrder::EitherOrder,
            "Both intermediate combinations passed; restore old service or old client first (stateless code path)."
                .to_owned(),
        ),
        (true, false) => (
            CompatOrder::ServiceFirst,
            "Restore old service first, then old client (stateless code path).".to_owned(),
        ),
        (false, true) => (
            CompatOrder::ClientFirst,
            "Restore old client first, then old service (stateless code path).".to_owned(),
        ),
        (false, false) => {
            if is_explicit_fail(cur_cand) && is_explicit_fail(cand_cur) {
                (
                    CompatOrder::Blocked,
                    "Rollback order blocked: both intermediate combinations failed contract checks."
                        .to_owned(),
                )
            } else {
                (
                    CompatOrder::Unknown,
                    format!(
                        "Rollback order unknown: intermediate evidence incomplete (Current+Candidate is {}; Candidate+Current is {}).",
                        status_phrase(cur_cand),
                        status_phrase(cand_cur)
                    ),
                )
            }
        }
    }
}

/// Computes rollout and rollback recommendations strictly from verified, non-stale cell results.
pub(super) fn compute_recommendation(
    pairs: &[CompatPairResult],
    stateful_changes: bool,
) -> CompatRecommendation {
    let cc = find_pair(pairs, CompatPairKind::CurrentCurrent);
    let cur_cand = find_pair(pairs, CompatPairKind::CurrentCandidate);
    let cand_cur = find_pair(pairs, CompatPairKind::CandidateCurrent);
    let ss = find_pair(pairs, CompatPairKind::CandidateCandidate);

    let (rollout_order, rollout_reason) = plan_rollout(cc, cur_cand, cand_cur, ss);
    let (rollback_order, rollback_reason) = if !is_verified_pass(ss) {
        (
            if is_explicit_fail(ss) {
                CompatOrder::Blocked
            } else {
                CompatOrder::Unknown
            },
            format!(
                "Rollback order unverified because Candidate+Candidate is {}.",
                status_phrase(ss)
            ),
        )
    } else if stateful_changes {
        (
            CompatOrder::Unknown,
            "Verify data and schema recovery prerequisites before choosing a rollback order."
                .to_owned(),
        )
    } else {
        plan_rollback(cc, cur_cand, cand_cur)
    };

    let stateful_caveat = if stateful_changes {
        "WARNING: This check declares stateful or schema changes. Passing compatibility checks verify code interfaces only and CANNOT prove that data, database schemas, or persisted state can be rolled back safely."
            .to_owned()
    } else {
        "Passing compatibility checks verify code interfaces only and cannot prove stateful or schema data rollback is safe."
            .to_owned()
    };

    CompatRecommendation {
        rollout_order,
        rollout_reason,
        rollback_order,
        rollback_reason,
        stateful_caveat,
    }
}
