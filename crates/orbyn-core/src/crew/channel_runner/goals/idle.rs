//! Idle-goal outcome validation (Order 4, Slice B).
//!
//! The pure classifier lives in orbyn-crew goal::advance. This module owns the small runtime
//! policy: in-flight guards first, then closed terminal blockers, then one corrective planning
//! reminder per progress key and a blocker-named pause. It never fabricates work, wakes on a
//! stale/invalid wait, or grows the wake budget.

use crate::app::Core;
use crate::crew::channel_runner::wake_observation::WakeEdge;
use crate::crew::goal::advance::{self, GoalAdvance, GoalBlockReason};

use super::delivery_wait;

const FORMAL_UNREADABLE: &str =
    "The formal verification state could not be read. Review the task before resuming.";
const QUEUE_HELD: &str = "The lead queue is on hold. Review the queued messages before resuming.";

/// Ordering gate for the pre-existing in-flight guards. Kept pure so the order is unit-tested
/// independently of the classifier: in-flight run/batch/formal/queue work returns, a held queue
/// pauses as before, and only then can a classifier terminal blocker pause the goal.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum IdleGate {
    Proceed,
    Return,
    Pause(&'static str),
}

pub(super) fn gate(
    lead_active: bool,
    pending_batch: bool,
    formal_pending: bool,
    queue_held: bool,
    queue_busy: bool,
) -> IdleGate {
    if lead_active || pending_batch || formal_pending || queue_busy {
        return IdleGate::Return;
    }
    if queue_held {
        return IdleGate::Pause(QUEUE_HELD);
    }
    IdleGate::Proceed
}

pub(super) fn check(core: &Core, thread: &str, cap: u32) {
    let Ok(Some(goal)) = core.store.crew_goal(thread) else {
        return;
    };
    if goal.state != "active" {
        return;
    }
    let advance = advance::classify(&goal);

    // Valid waits are accepted before any guard: a live worker (including wait_reason) or a
    // scheduled bounded CI recheck already has a wake condition and is not an idle goal.
    if matches!(advance, GoalAdvance::Waiting { .. }) {
        return;
    }
    let missing_ci_wait = match &advance {
        GoalAdvance::DeliveryWaiting { task, .. } => {
            // Re-validate the full two-part "Waiting for CI <digest> <run>" marker and the
            // scheduled recheck; a prefix alone or a stale timer entry is not a valid wait.
            let marker = delivery_wait::pending(&goal).is_some_and(|(pending, _)| pending == task);
            let scheduled = {
                let reg = core
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                marker
                    && reg
                        .goal_ci_rechecks
                        .get(thread)
                        .is_some_and(|(pending, count)| pending == task && *count > 0)
            };
            if scheduled {
                return;
            }
            true
        }
        _ => false,
    };

    // Pre-existing in-flight guards run before every terminal pause: never pause a goal while a
    // lead run, pending batch, formal verification wait or non-empty/held queue is in flight.
    let lead_active = !core
        .store
        .thread(thread)
        .is_ok_and(|t| t.active_run.is_none());
    let pending_batch = {
        let reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.wake.has_pending_batches(thread)
    };
    if lead_active || pending_batch {
        return;
    }
    let formal_pending = if goal.plan.delivery == "merge" {
        match core.formal_goal_status(&goal) {
            Ok(Some(formal)) => formal["pending"] == true,
            Ok(None) => false,
            Err(_) => {
                core.pause_current_goal(thread, FORMAL_UNREADABLE);
                return;
            }
        }
    } else {
        false
    };
    let (queue_held, queue_busy) = match core.store.list_queue(thread) {
        Ok(queue) if queue.first().is_some_and(|item| item.held) => (true, false),
        Ok(queue) if queue.is_empty() => (false, false),
        _ => (false, true),
    };
    match gate(
        lead_active,
        pending_batch,
        formal_pending,
        queue_held,
        queue_busy,
    ) {
        IdleGate::Proceed => {}
        IdleGate::Return => return,
        IdleGate::Pause(reason) => {
            core.pause_current_goal(thread, reason);
            return;
        }
    }

    // Terminal classifier states now pause with closed blockers, after all in-flight guards.
    match &advance {
        GoalAdvance::InvalidPlan { .. } | GoalAdvance::Exhausted { .. } => {
            if let Some(reason) = advance.terminal_blocker(true) {
                core.pause_current_goal(thread, &reason);
            }
            return;
        }
        GoalAdvance::Blocked {
            reason: GoalBlockReason::StaleWait,
            ..
        } => {
            if let Some(reason) = advance.terminal_blocker(true) {
                core.pause_current_goal(thread, &reason);
            }
            return;
        }
        GoalAdvance::DeliveryWaiting { .. } if missing_ci_wait => {
            if let Some(reason) = advance.terminal_blocker(false) {
                core.pause_current_goal(thread, &reason);
            }
            return;
        }
        GoalAdvance::Inactive => return,
        GoalAdvance::Ready { .. }
        | GoalAdvance::AwaitingCompletion
        | GoalAdvance::Blocked { .. }
        | GoalAdvance::DeliveryWaiting { .. }
        | GoalAdvance::Waiting { .. } => {}
    }

    let progress = advance::progress_key(&goal);
    let round = (goal.id.clone(), progress);
    enum IdleAction {
        Pause(String),
        Remind(String),
    }
    let action = {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if reg.goal_idle_rounds.get(thread) == Some(&round) {
            // The one corrective planning turn made no progress. The blocker is named from the
            // closed classifier; a failed retry or a text-only turn does not re-arm this reminder.
            IdleAction::Pause(advance.corrective_pause_reason())
        } else if reg.wake.reserve_goal_wake(thread, cap) {
            reg.goal_idle_rounds.insert(thread.to_owned(), round);
            IdleAction::Remind(advance.corrective_prompt(&goal.id))
        } else {
            IdleAction::Pause(
                "wake_ceiling_reached: the Chief wake ceiling was reached. Review the results before granting another wake window."
                    .to_owned(),
            )
        }
    };
    match action {
        IdleAction::Pause(reason) => core.pause_current_goal(thread, &reason),
        IdleAction::Remind(prompt) => {
            core.persist_crew_wake_state();
            if let Err(error) = core.enqueue_for_lead_wake(thread, &prompt, WakeEdge::IdleGoal) {
                tracing::warn!(%error, %thread, "could not wake the idle goal lead");
                core.pause_current_goal(
                    thread,
                    "The next lead turn could not start. Resume after checking the thread.",
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_flight_guards_run_before_terminal_pauses() {
        assert_eq!(
            gate(true, false, false, false, false),
            IdleGate::Return,
            "active lead run"
        );
        assert_eq!(
            gate(false, true, false, false, false),
            IdleGate::Return,
            "pending wake batch"
        );
        assert_eq!(
            gate(false, false, true, false, false),
            IdleGate::Return,
            "pending formal verification"
        );
        assert_eq!(
            gate(false, false, false, false, true),
            IdleGate::Return,
            "busy queue"
        );
        assert_eq!(
            gate(false, false, false, true, false),
            IdleGate::Pause(QUEUE_HELD),
            "held queue keeps its existing guard pause"
        );
        assert_eq!(gate(false, false, false, false, false), IdleGate::Proceed);
    }
}
