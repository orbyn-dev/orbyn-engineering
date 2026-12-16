//! Frame-rule judging. A final state is never sufficient: every sampled frame is checked.

use orbyn_contracts::{
    Confidence, CounterexampleSample, ScenarioSpec, ScheduleOutcome, ViolationKind,
};

/// The verdict of one schedule from its observed frames.
#[derive(Clone, Debug, PartialEq)]
pub struct VerificationVerdict {
    pub outcome: ScheduleOutcome,
    pub violation: Option<ViolationKind>,
    pub earliest: Option<CounterexampleSample>,
    pub reason: Option<String>,
    pub samples: u32,
    pub completed: bool,
}

/// Whether one sampled frame violates the identity rule.
///
/// The detail heading, visible body and enabled actions must belong to one item. While loading,
/// a blank panel (`detail`/`body` absent) or the previous item clearly labeled with its own
/// heading, body and no enabled actions is valid even when another row is selected.
pub fn violation_in(sample: &CounterexampleSample) -> Option<ViolationKind> {
    let detail = sample.detail.as_deref();
    let body = sample.body.as_deref();
    let selected = sample.selected.as_deref();
    if let (Some(detail), Some(body)) = (detail, body) {
        if detail != body {
            return Some(ViolationKind::BodyMismatch);
        }
    }
    if body.is_some() && detail.is_none() {
        return Some(ViolationKind::BodyMismatch);
    }
    for action in &sample.actions {
        match detail {
            Some(detail) if detail == action => {}
            _ => return Some(ViolationKind::ActionMismatch),
        }
    }
    if !sample.actions.is_empty()
        && let (Some(selected), Some(detail)) = (selected, detail)
        && detail != selected
    {
        // A previous item may stay visible while another row is selected only with actions disabled.
        return Some(ViolationKind::ActionMismatch);
    }
    if !sample.loading
        && let (Some(selected), Some(detail)) = (selected, detail)
        && detail != selected
    {
        return Some(ViolationKind::DetailMismatch);
    }
    None
}

/// Judges one schedule's frames. The earliest violating frame wins. A run that never reaches the
/// requested completion fails (`notCompleted`): an empty page cannot pass.
pub fn judge(
    _spec: &ScenarioSpec,
    samples: &[CounterexampleSample],
    completed: bool,
    _duration_ms: u64,
) -> VerificationVerdict {
    let mut ordered: Vec<&CounterexampleSample> = samples.iter().collect();
    ordered.sort_by_key(|sample| sample.seq);
    if ordered.is_empty() {
        return VerificationVerdict {
            outcome: ScheduleOutcome::Inconclusive,
            violation: Some(ViolationKind::ObserverMissing),
            earliest: None,
            reason: Some("The observer reported no frames.".into()),
            samples: 0,
            completed,
        };
    }
    let completed = completed || ordered.iter().any(|sample| sample.completed);
    for sample in &ordered {
        if let Some(violation) = violation_in(sample) {
            return VerificationVerdict {
                outcome: ScheduleOutcome::Fail,
                violation: Some(violation),
                earliest: Some((*sample).clone()),
                reason: None,
                samples: ordered.len() as u32,
                completed,
            };
        }
    }
    if !completed {
        return VerificationVerdict {
            outcome: ScheduleOutcome::Fail,
            violation: Some(ViolationKind::NotCompleted),
            earliest: ordered.last().map(|sample| (*sample).clone()),
            reason: Some("The requested content never appeared.".into()),
            samples: ordered.len() as u32,
            completed: false,
        };
    }
    VerificationVerdict {
        outcome: ScheduleOutcome::Pass,
        violation: None,
        earliest: None,
        reason: None,
        samples: ordered.len() as u32,
        completed: true,
    }
}

/// Confidence for fresh repeats of a reduced failure: all repeats failing is repeatable,
/// some failing is unstable, none failing is inconclusive (never a confirmed finding).
pub fn confidence_for_repeat(failures: u32, repeats: u32) -> Confidence {
    if repeats == 0 || failures == 0 {
        Confidence::Inconclusive
    } else if failures >= repeats {
        Confidence::Repeatable
    } else {
        Confidence::Unstable
    }
}
