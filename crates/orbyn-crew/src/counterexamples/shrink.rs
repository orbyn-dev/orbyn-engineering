//! Bounded reduction candidates for a failing schedule. The core runs candidates in order and
//! stops at the first that still fails, then repeats it from fresh state; this module chooses no
//! outcome and runs nothing.

use orbyn_contracts::{RunnerReply, ScenarioCache, ScenarioSpec, ScenarioStep};

use super::schedule::PlannedSchedule;

pub const MAX_REDUCTION_CANDIDATES: usize = 10;
const QUICK_MS: u64 = 60;

fn runnable(steps: &[ScenarioStep], spec: &ScenarioSpec) -> bool {
    if !matches!(steps.first(), Some(ScenarioStep::Open)) || steps.len() > 8 {
        return false;
    }
    let keys: Vec<&str> = spec.items.iter().map(|item| item.key.as_str()).collect();
    let mut has_action = false;
    for step in steps {
        match step {
            ScenarioStep::Open => {}
            ScenarioStep::Select { item } | ScenarioStep::WaitFor { item } => {
                if !keys.contains(&item.as_str()) {
                    return false;
                }
                has_action = true;
            }
        }
    }
    has_action
}

fn replies_fast(spec: &ScenarioSpec) -> Vec<RunnerReply> {
    spec.items
        .iter()
        .map(|item| RunnerReply {
            item: item.key.clone(),
            hold_ms: QUICK_MS,
        })
        .collect()
}

/// Reduction candidates ordered smallest first: fewer steps before more, then simplified replies
/// before held replies. Deduplicated and bounded; a caller never runs more than
/// [`MAX_REDUCTION_CANDIDATES`] without another explicit decision.
pub fn reduction_candidates(
    spec: &ScenarioSpec,
    failing: &PlannedSchedule,
    limit: usize,
) -> Vec<PlannedSchedule> {
    let limit = limit.min(MAX_REDUCTION_CANDIDATES);
    let mut raw: Vec<(Vec<ScenarioStep>, ScenarioCache, Vec<RunnerReply>, String)> = Vec::new();
    let steps = &failing.steps;
    // Try removing one step at a time (the surface opener stays), then the smallest runnable
    // subsequence that still requests the last selected item.
    for index in (1..steps.len()).rev() {
        let mut reduced = steps.clone();
        reduced.remove(index);
        if runnable(&reduced, spec) {
            raw.push((
                reduced.clone(),
                failing.cache,
                failing.replies.clone(),
                format!("without step {index}"),
            ));
            raw.push((
                reduced,
                failing.cache,
                replies_fast(spec),
                format!("without step {index}, fast replies"),
            ));
        }
    }
    let last_selected = steps.iter().rev().find_map(|step| match step {
        ScenarioStep::Select { item } => Some(item.clone()),
        _ => None,
    });
    let waits: Vec<ScenarioStep> = steps
        .iter()
        .filter(|step| matches!(step, ScenarioStep::WaitFor { .. }))
        .cloned()
        .collect();
    if let Some(target) = last_selected {
        let mut minimal = vec![ScenarioStep::Open, ScenarioStep::Select { item: target }];
        minimal.extend(waits.iter().cloned());
        if runnable(&minimal, spec) && minimal != *steps {
            raw.push((
                minimal.clone(),
                failing.cache,
                replies_fast(spec),
                "minimal select".into(),
            ));
            raw.push((
                minimal,
                failing.cache,
                failing.replies.clone(),
                "minimal select, held replies".into(),
            ));
        }
    }
    // A wait-for step is never required to observe a switch; drop one if a select remains.
    let without_waits: Vec<ScenarioStep> = steps
        .iter()
        .filter(|step| !matches!(step, ScenarioStep::WaitFor { .. }))
        .cloned()
        .collect();
    if without_waits != *steps && runnable(&without_waits, spec) {
        raw.push((
            without_waits,
            failing.cache,
            replies_fast(spec),
            "without waits".into(),
        ));
    }

    raw.sort_by(|left, right| {
        left.0
            .len()
            .cmp(&right.0.len())
            .then_with(|| reply_weight(&left.2).cmp(&reply_weight(&right.2)))
            .then_with(|| left.3.cmp(&right.3))
    });
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<PlannedSchedule> = Vec::new();
    for (index, (reduced_steps, cache, replies, label)) in raw.into_iter().enumerate() {
        if out.len() >= limit {
            break;
        }
        let candidate = PlannedSchedule {
            id: failing.id,
            label: format!("{label} ({index})"),
            steps: reduced_steps,
            cache,
            replies,
            seed: failing.seed,
        };
        if seen.insert(candidate.key()) {
            out.push(candidate);
        }
    }
    out
}

fn reply_weight(replies: &[RunnerReply]) -> u64 {
    replies.iter().map(|reply| reply.hold_ms).sum()
}
