//! A timer can ask the interactive lead to recheck CI. Only a new, authorized
//! lead tool call can enter the delivery adapter. No timer survives service exit.
//!
//! Order 4 F1 adds one opt-in (default OFF) suppression gate in front of the existing
//! reservation at recheck count 1 or 2 only. It can skip a redundant CI poll only when the
//! fresh observation probe is `redundant_candidate`, strict useful work is active, the live
//! goal/lead/queue/authority/lease-expiry checks pass, and the wake ceiling has room. A skip
//! consumes no wake budget, advances the existing cadence, and leaves the Slice A baseline on
//! the last actual wake. Count 3 always wakes; count 4 keeps today's pause. Everything else
//! (flag off, other edges, unknown/read errors, terminal, budget-at-cap) stays on today's path.
use crate::app::Core;
use crate::crew::channel_runner::wake_observation::suppression::{
    CiGateOutcome, ci_goal_work, ci_useful_work_locked,
};
use crate::crew::channel_runner::wake_observation::{
    PendingWakeObservation, WakeEdge, WakeSuppressionDecision, WakeSuppressionReason,
};
use orbyn_contracts::CrewGoal;
use std::{sync::Arc, time::Duration};

const RECHECK_DELAYS: [u64; 3] = [30, 60, 120];
const BUDGET_PAUSE: &str =
    "The lead's automatic wake budget was reached while waiting for CI. Resume to recheck.";
const ENQUEUE_PAUSE: &str = "The lead could not recheck pending CI. Resume to try again.";
const STALE_PRIOR_PAUSE: &str =
    "Delivery is still waiting. Review the last delivery result and resume to check again.";
const THREE_RECHECKS_PAUSE: &str =
    "CI is still pending after three rechecks. Resume when the checks have progressed.";

pub(in crate::crew::channel_runner) fn pending(goal: &CrewGoal) -> Option<(&str, &str)> {
    if goal.state != "active" {
        return None;
    }
    goal.attempts.iter().find_map(|attempt| {
        if attempt.state != "running"
            || attempt.superseded_at.is_some()
            || attempt.bot_id != "chief"
        {
            return None;
        }
        let line = attempt
            .evidence
            .as_deref()?
            .lines()
            .next()?
            .strip_prefix("Waiting for CI ")?;
        let (_, run) = line.split_once(' ')?;
        Some((attempt.task_id.as_str(), run))
    })
}

fn recheck_prompt(goal_id: &str) -> String {
    format!(
        "<crew-goal-wake id=\"{goal_id}\"/>\nCheck the pending delivery once. Read goal status and repeat the identical authorized delivery request. If the candidate or authority changed, ask for guidance. Do not poll."
    )
}

impl Core {
    pub(in crate::crew::channel_runner) fn schedule_goal_ci_recheck(
        self: &Arc<Self>,
        thread: &str,
        run: &str,
    ) {
        let Ok(Some(goal)) = self.store.crew_goal(thread) else {
            return;
        };
        let Some((task, prior)) = pending(&goal) else {
            return;
        };
        if prior != run {
            self.pause_current_goal(thread, STALE_PRIOR_PAUSE);
            return;
        }
        let count = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = reg.goal_ci_rechecks.entry(thread.to_owned()).or_default();
            if entry.0 != task {
                *entry = (task.to_owned(), 0);
            }
            entry.1 += 1;
            entry.1
        };
        let Some(seconds) = RECHECK_DELAYS.get(count - 1).copied() else {
            self.pause_current_goal(thread, THREE_RECHECKS_PAUSE);
            return;
        };
        self.spawn_ci_recheck_timer(thread, &goal, count, seconds);
    }

    /// Spawns the one existing bounded recheck timer. The callback re-reads every guard; no
    /// state is carried across a service restart.
    fn spawn_ci_recheck_timer(
        self: &Arc<Self>,
        thread: &str,
        goal: &CrewGoal,
        count: usize,
        seconds: u64,
    ) {
        let weak = Arc::downgrade(self);
        let epoch = self.store.epoch().to_owned();
        let thread = thread.to_owned();
        let goal = goal.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            let Some(core) = weak.upgrade() else {
                return;
            };
            if core.store.epoch() != epoch {
                return;
            }
            let Ok(Some(current)) = core.store.crew_goal(&thread) else {
                return;
            };
            let Some((task, prior)) = pending(&goal) else {
                return;
            };
            let task = task.to_owned();
            let prior = prior.to_owned();
            if current.id != goal.id
                || current.updated_at != goal.updated_at
                || pending(&current) != Some((task.as_str(), prior.as_str()))
            {
                return;
            }
            let Ok(lead) = core.store.thread(&thread) else {
                return;
            };
            if lead.active_run.is_some() {
                return;
            }
            if !core.goal_lead_allowed(&lead)
                || !core
                    .store
                    .project(&lead.project_id)
                    .is_ok_and(|p| p.trusted)
                || core.validate_goal_checks(&lead, &current).is_err()
                || !core.store.list_queue(&thread).is_ok_and(|q| q.is_empty())
            {
                core.pause_current_goal(&thread,"The lead or project is no longer ready to check CI. Review the queue and project settings before resuming.");
                return;
            }
            let cap = core.max_consecutive_wakes_for_project(&lead.project_id);
            if core.wake_suppression_enabled() {
                let gate = core.probe_ci_suppression(&thread, &current, &task, &prior, count);
                if !gate.pending.is_disabled() {
                    core.finish_ci_recheck(
                        &thread,
                        &current,
                        &task,
                        &prior,
                        count,
                        cap,
                        gate.pending,
                        gate.outcome,
                    );
                    return;
                }
                // Observation disabled or target unattributable: exact existing path.
                core.reserve_and_enqueue_ci_recheck(&thread, &current, &task, &prior, count, cap);
                return;
            }
            // Flag OFF (default): byte-for-byte the pre-F1 reserve/enqueue path.
            core.reserve_and_enqueue_ci_recheck(&thread, &current, &task, &prior, count, cap);
        });
    }

    /// Today's CI wake path: re-validate the recheck under the existing lock, reserve one wake,
    /// persist, enqueue (observation happens inside the enqueue hook) and pause on failure.
    fn reserve_and_enqueue_ci_recheck(
        self: &Arc<Self>,
        thread: &str,
        goal: &CrewGoal,
        task: &str,
        prior: &str,
        count: usize,
        cap: u32,
    ) {
        let reserved = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !reg
                .goal_ci_rechecks
                .get(thread)
                .is_some_and(|(entry_task, n)| {
                    *n == count && entry_task == task && pending(goal) == Some((task, prior))
                })
            {
                return;
            }
            reg.wake.reserve_goal_wake(thread, cap)
        };
        if !reserved {
            self.pause_current_goal(thread, BUDGET_PAUSE);
            return;
        }
        self.persist_crew_wake_state();
        if self
            .enqueue_for_lead_wake(thread, &recheck_prompt(&goal.id), WakeEdge::CiRecheck)
            .is_err()
        {
            self.pause_current_goal(thread, ENQUEUE_PAUSE);
        }
    }

    /// F1 decided path. `observation` is the gate's single fresh probe; never probe twice.
    #[allow(clippy::too_many_arguments)]
    fn finish_ci_recheck(
        self: &Arc<Self>,
        thread: &str,
        goal: &CrewGoal,
        task: &str,
        prior: &str,
        count: usize,
        cap: u32,
        mut observation: PendingWakeObservation,
        outcome: CiGateOutcome,
    ) {
        let reason = match outcome {
            CiGateOutcome::Disabled => {
                self.reserve_and_enqueue_ci_recheck(thread, goal, task, prior, count, cap);
                return;
            }
            CiGateOutcome::Wake(reason) => reason,
            CiGateOutcome::Suppress => {
                // Re-validate count/pending, budget room and useful work inside the same
                // `channel_runs` lock as the reservation. At cap, do not suppress: the existing
                // budget pause must still happen. If useful work ended, wake.
                enum Check {
                    Stale,
                    AtCap,
                    Skip,
                    Wake,
                }
                let check = {
                    let reg = self
                        .crew
                        .channel_runs
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if !reg
                        .goal_ci_rechecks
                        .get(thread)
                        .is_some_and(|(entry_task, n)| {
                            *n == count
                                && entry_task == task
                                && pending(goal) == Some((task, prior))
                        })
                    {
                        Check::Stale
                    } else if !reg.wake.can_reserve_goal_wake(thread, cap) {
                        Check::AtCap
                    } else if ci_useful_work_locked(&reg, thread, task) || ci_goal_work(goal, task)
                    {
                        Check::Skip
                    } else {
                        Check::Wake
                    }
                };
                match check {
                    Check::Stale => return,
                    Check::AtCap => {
                        self.pause_current_goal(thread, BUDGET_PAUSE);
                        observation.set_suppression(
                            WakeSuppressionDecision::NotSuppressed,
                            WakeSuppressionReason::BudgetAtCap,
                        );
                        observation.mark_not_attempted();
                        self.commit_wake_observation(observation, false);
                        return;
                    }
                    Check::Wake => WakeSuppressionReason::NoUsefulWork,
                    Check::Skip => {
                        if self.advance_ci_recheck_after_skip(thread, goal, task, prior, count) {
                            let next_secs = RECHECK_DELAYS
                                .get(count)
                                .copied()
                                .unwrap_or(RECHECK_DELAYS[2]);
                            observation.set_suppression(
                                WakeSuppressionDecision::Suppressed,
                                WakeSuppressionReason::RedundantUnchanged,
                            );
                            // No reservation, no wake, baseline stays on the last actual wake.
                            self.commit_wake_observation(observation, false);
                            self.record_wake_suppressed_event(thread, count, next_secs);
                            return;
                        }
                        // Fail open: no skip record; fall through to the existing wake path.
                        WakeSuppressionReason::RecheckRescheduleFailed
                    }
                }
            }
        };
        // Wake path (gate refused, terminal count, useful work ended, or reschedule failed).
        // Reserve under the existing lock; at cap keep today's pause and record not_attempted.
        let reserved = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !reg
                .goal_ci_rechecks
                .get(thread)
                .is_some_and(|(entry_task, n)| {
                    *n == count && entry_task == task && pending(goal) == Some((task, prior))
                })
            {
                return;
            }
            if !reg.wake.can_reserve_goal_wake(thread, cap) {
                None
            } else if reg.wake.reserve_goal_wake(thread, cap) {
                Some(())
            } else {
                None
            }
        };
        if reserved.is_none() {
            self.pause_current_goal(thread, BUDGET_PAUSE);
            observation.set_suppression(
                WakeSuppressionDecision::NotSuppressed,
                WakeSuppressionReason::BudgetAtCap,
            );
            observation.mark_not_attempted();
            self.commit_wake_observation(observation, false);
            return;
        }
        self.persist_crew_wake_state();
        observation.set_suppression(WakeSuppressionDecision::NotSuppressed, reason);
        if self
            .enqueue_for_lead_wake_observed(thread, &recheck_prompt(&goal.id), observation)
            .is_err()
        {
            self.pause_current_goal(thread, ENQUEUE_PAUSE);
        }
    }

    /// Advances the existing CI cadence by exactly one recheck without consuming wake budget,
    /// batch state or baseline. Returns false when the serialized entry no longer matches; the
    /// caller then fails open to the existing wake path.
    fn advance_ci_recheck_after_skip(
        self: &Arc<Self>,
        thread: &str,
        goal: &CrewGoal,
        task: &str,
        prior: &str,
        count: usize,
    ) -> bool {
        if pending(goal) != Some((task, prior)) {
            return false;
        }
        let next = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(entry) = reg.goal_ci_rechecks.get_mut(thread) else {
                return false;
            };
            if entry.0 != task || entry.1 != count || count >= 3 {
                return false;
            }
            entry.1 += 1;
            entry.1
        };
        let Some(seconds) = RECHECK_DELAYS.get(next - 1).copied() else {
            return false;
        };
        self.spawn_ci_recheck_timer(thread, goal, next, seconds);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_live_pending_delivery_can_schedule_a_bounded_recheck() {
        let mut goal: CrewGoal = serde_json::from_value(serde_json::json!({
            "id":"g","state":"active","created_at":"t","updated_at":"t",
            "plan":{"objective":"fix","acceptance":"tested","delivery":"merge","steps":[]},
            "attempts":[{"task_id":"a","step_id":"d","bot_id":"chief","bot_name":"Lead","reason":"merge","state":"running","queued_at":"t","evidence":"Waiting for CI digest run1\nPending"}]
        })).unwrap();
        assert_eq!(pending(&goal), Some(("a", "run1")));
        assert_eq!(RECHECK_DELAYS.get(3), None);
        goal.state = "paused".into();
        assert_eq!(pending(&goal), None);
        goal.state = "active".into();
        goal.attempts[0].state = "succeeded".into();
        assert_eq!(pending(&goal), None);
        goal.attempts[0].state = "running".into();
        goal.attempts[0].evidence = Some("Checking authorized delivery".into());
        assert_eq!(pending(&goal), None);
    }
}
