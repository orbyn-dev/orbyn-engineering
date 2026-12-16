//! Selective four-version comparison and paired-difference detection.
//! Only relevant overlapping pairs are proposed; the combination space is never enumerated.

use orbyn_contracts::{CounterexampleSample, ScheduleOutcome};

/// What four controlled versions of one scenario say about a candidate pair.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FourVersionClass {
    /// All four pass: no interference demonstrated by this schedule.
    Clean,
    /// The shared base already fails; the failure is not attributed to a bot.
    PreExisting,
    /// A alone fails while base passes: investigate A.
    InvestigateA,
    /// B alone fails while base passes: investigate B.
    InvestigateB,
    /// Both single changes fail while base passes: investigate both.
    InvestigateBoth,
    /// Base, A and B pass while the combined candidate fails: a repeatable combined-only failure
    /// under this schedule supports an interaction claim.
    Interaction,
    /// Missing, unstable or incomplete observation; no claim.
    Inconclusive,
}

/// Classifies base, A, B and combined outcomes. A merge conflict, failed build, missing
/// observer down to an inconclusive outcome and an unstable run must be passed as `Inconclusive`.
pub fn classify_four(
    base: ScheduleOutcome,
    a: ScheduleOutcome,
    b: ScheduleOutcome,
    combined: ScheduleOutcome,
) -> FourVersionClass {
    use ScheduleOutcome::*;
    if matches!(base, Inconclusive) || matches!(combined, Inconclusive) {
        return FourVersionClass::Inconclusive;
    }
    if base == Fail {
        return FourVersionClass::PreExisting;
    }
    let a_fail = a == Fail;
    let b_fail = b == Fail;
    if a_fail && b_fail {
        return FourVersionClass::InvestigateBoth;
    }
    if a_fail {
        return FourVersionClass::InvestigateA;
    }
    if b_fail {
        return FourVersionClass::InvestigateB;
    }
    if a == Inconclusive || b == Inconclusive {
        return FourVersionClass::Inconclusive;
    }
    if combined == Fail {
        return FourVersionClass::Interaction;
    }
    FourVersionClass::Clean
}

/// What a candidate change touches, for selective pair choice: changed paths and the behaviors
/// (scenario fixtures or decision setting keys) it claims to affect.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangeScope {
    pub paths: Vec<String>,
    pub behaviors: Vec<String>,
}

fn share_dir(left: &str, right: &str) -> bool {
    let left = left.trim_matches('/');
    let right = right.trim_matches('/');
    if left.is_empty() || right.is_empty() {
        return false;
    }
    if left == right {
        return true;
    }
    left.starts_with(&format!("{right}/")) || right.starts_with(&format!("{left}/"))
}

/// Whether two changes warrant a combined run: they share a behavior tag or touch the same path
/// subtree. Unrelated changes are never paired just because both exist.
pub fn pairs_relevant(left: &ChangeScope, right: &ChangeScope) -> bool {
    let behavior = left.behaviors.iter().any(|one| {
        right
            .behaviors
            .iter()
            .any(|two| one.eq_ignore_ascii_case(two))
    });
    let paths = left
        .paths
        .iter()
        .any(|one| right.paths.iter().any(|two| share_dir(one, two)));
    behavior || paths
}

/// At most `limit` relevant pairs, in input order; never the full cross product of unrelated work.
pub fn candidate_pairs(changes: &[ChangeScope], limit: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for left in 0..changes.len() {
        for right in (left + 1)..changes.len() {
            if out.len() >= limit {
                return out;
            }
            if pairs_relevant(&changes[left], &changes[right]) {
                out.push((left, right));
            }
        }
    }
    out
}

/// The first index where two sample timelines differ in an observable field (loading, selected,
/// detail, body, enabled actions or completion). Timing alone is not a behavioral difference.
pub fn first_divergence(
    left: &[CounterexampleSample],
    right: &[CounterexampleSample],
) -> Option<usize> {
    let len = left.len().max(right.len());
    for index in 0..len {
        let one = left.get(index);
        let two = right.get(index);
        match (one, two) {
            (Some(one), Some(two)) => {
                if one.loading != two.loading
                    || one.selected != two.selected
                    || one.detail != two.detail
                    || one.body != two.body
                    || one.actions != two.actions
                    || one.completed != two.completed
                {
                    return Some(index);
                }
            }
            (Some(_), None) | (None, Some(_)) => return Some(index),
            (None, None) => break,
        }
    }
    None
}

/// A product question is needed only when two valid implementations both pass, they differ
/// observably and no existing policy resolves the difference.
pub fn decision_needed(
    left_pass: bool,
    right_pass: bool,
    left: &[CounterexampleSample],
    right: &[CounterexampleSample],
    policy_resolved: bool,
) -> bool {
    !policy_resolved && left_pass && right_pass && first_divergence(left, right).is_some()
}
