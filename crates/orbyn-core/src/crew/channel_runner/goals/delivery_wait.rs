//! A timer can ask the interactive lead to recheck CI. Only a new, authorized
//! lead tool call can enter the delivery adapter. No timer survives service exit.
use crate::app::Core;
use crate::crew::channel_runner::wake_observation::WakeEdge;
use orbyn_contracts::CrewGoal;
use std::{sync::Arc, time::Duration};

const RECHECK_DELAYS: [u64; 3] = [30, 60, 120];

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
            self.pause_current_goal(thread,"Delivery is still waiting. Review the last delivery result and resume to check again.");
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
            self.pause_current_goal(
                thread,
                "CI is still pending after three rechecks. Resume when the checks have progressed.",
            );
            return;
        };
        let weak = Arc::downgrade(self);
        let epoch = self.store.epoch().to_owned();
        let thread = thread.to_owned();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            let Some(core) = weak.upgrade() else { return };
            if core.store.epoch() != epoch {
                return;
            }
            let Ok(Some(current)) = core.store.crew_goal(&thread) else {
                return;
            };
            if current.id != goal.id
                || current.updated_at != goal.updated_at
                || pending(&current) != pending(&goal)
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
            let reserved = {
                let mut reg = core
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !reg.goal_ci_rechecks.get(&thread).is_some_and(|(task, n)| {
                    *n == count && pending(&current).is_some_and(|(id, _)| id == task)
                }) {
                    return;
                }
                reg.wake.reserve_goal_wake(&thread, cap)
            };
            if !reserved {
                core.pause_current_goal(&thread,"The lead's automatic wake budget was reached while waiting for CI. Resume to recheck.");
                return;
            }
            core.persist_crew_wake_state();
            if core.enqueue_for_lead_wake(&thread,&format!("<crew-goal-wake id=\"{}\"/>\nCheck the pending delivery once. Read goal status and repeat the identical authorized delivery request. If the candidate or authority changed, ask for guidance. Do not poll.",goal.id), WakeEdge::CiRecheck).is_err() {
                core.pause_current_goal(&thread,"The lead could not recheck pending CI. Resume to try again.");
            }
        });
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
