//! Cross-component schedule planning, trace evaluation, and failure shrinking.

use serde::{Deserialize, Serialize};

use super::super::explore::{HOLD_QUICK_MS, HOLD_SLOW_MS};
pub use super::super::judge::Terminal;
use super::super::shrink::MAX_SHRINK_ATTEMPTS;
use super::{ComponentCapability, ImmunityError, ImmunityRule, RulePattern, RuleState};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OwnerSlot {
    Initial,
    Current,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScheduleKind {
    StaleCompletionAttack,
    PositiveControl,
    NegativeControl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepOp {
    StartWork,
    TransferOwnership,
    DeliverCompletion,
    Probe,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferStep {
    pub kind: StepOp,
    pub op: String,
    pub owner: OwnerSlot,
    pub hold_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferSchedule {
    pub kind: ScheduleKind,
    pub steps: Vec<TransferStep>,
}

/// Each event is `(active_owner, applied_completion_owner, state_corrupted)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExecutionTrace {
    pub terminal: Terminal,
    pub reported_violation: bool,
    pub events: Vec<(OwnerSlot, Option<OwnerSlot>, bool)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Violation {
    StaleCompletionApplied(u32),
    OwnerClobbered(u32),
    StateCorrupted(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransferVerdict {
    Pass,
    Fail(Violation),
    FalsePositive,
    Inconclusive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShrinkOutcome {
    pub schedule: TransferSchedule,
    pub attempts: u32,
    pub verified: bool,
}

pub fn transfer_and_plan(
    rule: &ImmunityRule,
    cap: &ComponentCapability,
) -> Result<Vec<TransferSchedule>, ImmunityError> {
    rule.validate()?;
    cap.validate()?;
    if !matches!(rule.state, RuleState::Proposed | RuleState::Active) {
        return Err(ImmunityError::InactiveRule(rule.state));
    }
    let RulePattern::OwnershipHandoff = rule.pattern;
    use OwnerSlot::{Current as C, Initial as I};
    use ScheduleKind::{NegativeControl as N, PositiveControl as P, StaleCompletionAttack as A};
    use StepOp::{DeliverCompletion as D, Probe as R, StartWork as S, TransferOwnership as T};
    let (q, l) = (HOLD_QUICK_MS, HOLD_SLOW_MS);
    let mk = |kind, v: &[(StepOp, OwnerSlot, u64)]| TransferSchedule {
        kind,
        steps: v
            .iter()
            .map(|&(k, owner, hold_ms)| TransferStep {
                kind: k,
                op: cap.op_for(k).into(),
                owner,
                hold_ms,
            })
            .collect(),
    };
    Ok(vec![
        mk(A, &[(S, I, 0), (D, I, 0), (S, I, q), (T, C, 0), (D, I, l)]),
        mk(A, &[(S, I, q), (R, I, 0), (T, C, 0), (D, I, 900)]),
        mk(P, &[(S, I, 0), (T, C, 0), (S, C, q), (D, C, l)]),
        mk(N, &[(S, I, 0), (D, I, q)]),
    ])
}

pub fn evaluate_transfer(sched: &TransferSchedule, trace: &ExecutionTrace) -> TransferVerdict {
    use OwnerSlot::{Current as Cur, Initial as Init};
    use ScheduleKind::*;
    use TransferVerdict::*;
    use Violation::*;
    if trace.terminal != Terminal::Completed || trace.events.is_empty() {
        return Inconclusive;
    }
    let last = trace.events.last().unwrap().0;
    let exp = match sched.kind {
        StaleCompletionAttack | PositiveControl => Cur,
        NegativeControl => Init,
    };
    if sched.kind != StaleCompletionAttack {
        let evs = &trace.events;
        let ok = evs.iter().any(|e| e.1 == Some(exp))
            && last == exp
            && !evs.iter().any(|e| e.2)
            && !trace.reported_violation;
        return if ok { Pass } else { FalsePositive };
    }
    let mut xfer = false;
    for (idx, &(act, app, bad)) in trace.events.iter().enumerate() {
        let seq = u32::try_from(idx).unwrap_or(u32::MAX).saturating_add(1);
        xfer |= act == Cur;
        if xfer && app == Some(Init) {
            return Fail(StaleCompletionApplied(seq));
        }
        if bad {
            return Fail(StateCorrupted(seq));
        }
        if xfer && act != Cur {
            return Fail(OwnerClobbered(seq));
        }
    }
    if !xfer {
        Inconclusive
    } else if trace.reported_violation {
        FalsePositive
    } else {
        Pass
    }
}

pub fn shrink_failure(
    failing: &TransferSchedule,
    mut run: impl FnMut(&TransferSchedule) -> ExecutionTrace,
) -> ShrinkOutcome {
    let mut cur = failing.clone();
    let mut ok = fails(&cur, &mut run);
    let mut attempts = 1 + u32::from(ok);
    'outer: while ok && attempts < MAX_SHRINK_ATTEMPTS {
        let n = cur.steps.len();
        for idx in 0..n * 2 {
            let (i, is_h) = (idx % n, idx >= n);
            if (!is_h && n <= 1) || (is_h && cur.steps[i].hold_ms == 0) {
                continue;
            }
            if attempts >= MAX_SHRINK_ATTEMPTS {
                break 'outer;
            }
            let mut c = cur.clone();
            if is_h {
                c.steps[i].hold_ms = u64::from(c.steps[i].hold_ms > HOLD_QUICK_MS) * HOLD_QUICK_MS;
            } else {
                c.steps.remove(i);
            }
            attempts += 1;
            if fails(&c, &mut run) {
                cur = c;
                continue 'outer;
            }
        }
        break;
    }
    if ok {
        ok = fails(&cur, &mut run);
    }
    ShrinkOutcome {
        schedule: cur,
        attempts,
        verified: ok,
    }
}

fn fails(s: &TransferSchedule, run: &mut impl FnMut(&TransferSchedule) -> ExecutionTrace) -> bool {
    matches!(evaluate_transfer(s, &run(s)), TransferVerdict::Fail(_))
}
