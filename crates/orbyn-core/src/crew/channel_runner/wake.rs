use std::sync::Arc;

use orbyn_contracts::{RunState, ThreadChannelState};

use crate::app::Core;
use crate::crew::channel_runner::wake_observation::{PendingWakeObservation, edge_for_ready_wake};
use crate::crew::channel_wake::{
    BotWakeOutcome, DEFAULT_MAX_CONSECUTIVE_WAKES, WakeTransition, save_wake_snapshot,
};
use crate::crew::profile::ProjectCrewStore;
use crate::error::CoreError;

/// Serializes the Chief-of-Staff wake settlement path. Two bots in a batch can settle
/// concurrently on separate tasks; the batch decision (pending results, goal-progress wake,
/// or an idle-goal follow-up) and the enqueue it decides on must not interleave, or an idle
/// follow-up can be enqueued before the batch's own results note is queued.
static WAKE_SETTLE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Core {
    /// Order 4 F1: enqueues a pre-observed CI-recheck wake. The caller already ran the gate probe
    /// and set the closed suppression decision on `observation`; this commits that exact
    /// observation once instead of probing a second time. Other edges keep `enqueue_for_lead_wake`.
    pub(in crate::crew) fn enqueue_for_lead_wake_observed(
        &self,
        lead_thread_id: &str,
        text: &str,
        observation: PendingWakeObservation,
    ) -> crate::error::Result<()> {
        if self.crew_background_lead(lead_thread_id) {
            return Err(CoreError::CrewTaskBusy(
                "A background run's lead thread takes no messages.".into(),
            ));
        }
        let result = self.runs.enqueue_crew_note(lead_thread_id, text, &[]);
        self.commit_wake_observation(observation, result.is_ok());
        result.map(|_| ())
    }

    pub(super) fn persist_crew_wake_state(&self) {
        let _persist = self
            .crew
            .wake_persist_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let snapshot = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.snapshot()
        };
        save_wake_snapshot(&self.store, &snapshot);
    }

    pub(super) fn max_consecutive_wakes_for_project(&self, project_id: &str) -> u32 {
        ProjectCrewStore::new(self.store.clone())
            .profile(project_id)
            .ok()
            .map(|p| p.effective_chief_wake_ceiling())
            .filter(|b| *b > 0)
            .unwrap_or(DEFAULT_MAX_CONSECUTIVE_WAKES)
    }

    pub(super) fn enqueue_cos_wake_if_ready(
        self: &Arc<Self>,
        parent_thread_id: &str,
        transition: WakeTransition,
    ) {
        if let Some(ready) = transition.ready {
            if self
                .store
                .thread(parent_thread_id)
                .ok()
                .is_some_and(|t| self.is_solo_thread(&t))
            {
                self.persist_crew_wake_state();
                return;
            }
            // A pause holds the next wave. The durable attempt history already has
            // these results, and a person's Resume will give the lead a fresh turn.
            let mut goal_prompt = None;
            let paused = match self.store.crew_goal(parent_thread_id) {
                Ok(Some(goal)) if ready.includes_goal(&goal) => {
                    goal_prompt = Some(format!(
                        "<crew-goal-wake id=\"{}\"/>\n{}",
                        goal.id, ready.prompt
                    ));
                    goal.state != "active"
                }
                // A partial batch belongs only to the goal that unlocked it. A
                // replacement goal must never inherit an ordinary untagged wake.
                Ok(_) => ready.partial,
                Err(error) => {
                    tracing::warn!(%error, parent = %parent_thread_id, "could not confirm lead eligibility for a Crew wake");
                    true
                }
            };
            if paused {
                self.persist_crew_wake_state();
                return;
            }
            // Save consumed results before enqueue. If this process stops between
            // these writes, the pending sibling still wakes the lead with goal status.
            if ready.partial {
                self.persist_crew_wake_state();
            }
            let observation =
                self.observe_wake_before(parent_thread_id, edge_for_ready_wake(&ready));
            let enqueue_result = self.runs.enqueue_crew_note(
                parent_thread_id,
                goal_prompt.as_deref().unwrap_or(&ready.prompt),
                &[],
            );
            self.commit_wake_observation(observation, enqueue_result.is_ok());
            if let Err(err) = enqueue_result {
                tracing::warn!(
                    %err,
                    parent = %parent_thread_id,
                    "could not enqueue Chief of Staff auto-wake note; rolling back wake budget"
                );
                let keep_batch = !matches!(err, CoreError::ThreadArchived | CoreError::NotFound(_));
                let mut reg = self
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                reg.wake
                    .rollback_failed_wake(parent_thread_id, ready, keep_batch);
                drop(reg);
                self.pause_current_goal(
                    parent_thread_id,
                    "The lead could not receive the worker results. Resume after checking the thread.",
                );
            } else if ready.partial {
                return;
            }
            self.persist_crew_wake_state();
        } else if transition.changed {
            self.persist_crew_wake_state();
        }
    }

    // A worker can finish before or after its parent turn. Recheck readiness from
    // durable goal evidence after either transition, outside the channel lock.
    fn release_ready_goal_work(&self, thread: &str, transition: &mut WakeTransition, cap: u32) {
        if transition.changed
            && transition.ready.is_none()
            && let Ok(Some(goal)) = self.store.crew_goal(thread)
        {
            transition.ready = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .wake
                .take_goal_progress(thread, &goal, cap);
        }
    }

    pub(super) fn record_cos_wake_outcome(
        self: &Arc<Self>,
        parent_thread_id: &str,
        project_id: &str,
        outcome: BotWakeOutcome,
    ) {
        let _settle = WAKE_SETTLE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if outcome.status != "Done" {
            let state = if outcome.status == "Stopped" {
                "cancelled"
            } else {
                "failed"
            };
            let evidence = [outcome.error.as_deref(), outcome.summary.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n");
            self.record_goal_outcome(parent_thread_id, &outcome.task_id, state, Some(&evidence));
            self.crew.channels.notify_goal(parent_thread_id);
        }
        let cap = self.max_consecutive_wakes_for_project(project_id);
        let mut transition = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.on_bot_settled(parent_thread_id, outcome, cap)
        };
        self.release_ready_goal_work(parent_thread_id, &mut transition, cap);
        let no_wake = transition.changed && transition.ready.is_none();
        self.enqueue_cos_wake_if_ready(parent_thread_id, transition);
        if no_wake {
            self.check_idle_goal(parent_thread_id, cap);
        }
    }

    pub(super) fn crew_parent_run_ended(self: &Arc<Self>, thread_id: &str, run_id: &str) {
        {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.cos_edited_files.remove(run_id);
        }
        if self.is_channel_bot_thread(thread_id) {
            return;
        }
        let Ok(thread) = self.store.thread(thread_id) else {
            return;
        };
        // Planning can finish without any tool call. The run's closing transaction
        // records this failure, so explicitly refresh the goal inspector here.
        if self.store.crew_goal(thread_id).is_ok_and(|goal| {
            goal.is_some_and(|g| matches!(g.state.as_str(), "plan_failed" | "stopped"))
        }) {
            self.crew.channels.notify_goal(thread_id);
        }
        let _settle = WAKE_SETTLE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = self.store.run(run_id).map_or(RunState::Failed, |r| r.state);
        let cap = self.max_consecutive_wakes_for_project(&thread.project_id);
        let mut transition = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.on_parent_run_ended(thread_id, run_id, state, cap)
        };
        if state == RunState::Completed {
            self.release_ready_goal_work(thread_id, &mut transition, cap);
        }
        let had_wake = transition.ready.is_some();
        self.enqueue_cos_wake_if_ready(thread_id, transition);
        if state != RunState::Completed {
            self.pause_current_goal(
                thread_id,
                "The lead turn stopped before the goal was complete. Review the result and resume.",
            );
        } else if !had_wake {
            self.schedule_goal_ci_recheck(thread_id, run_id);
            self.check_idle_goal(thread_id, cap);
        }
        // Region B: `CoSDirect -> Idle` once the parent Chief of Staff turn ends with no live bots.
        if !had_wake
            && self.crew.channels.active_bots(thread_id).is_empty()
            && self.crew.channels.thread_bots(thread_id).state == ThreadChannelState::CoSDirect
        {
            let _ = self.crew.channels.complete_cos_direct(thread_id);
        }
    }

    /// Kicks channel drains on daemon startup for every project that has persisted FIFO bot tasks.
    pub fn resume_persisted_crew_queues(self: &Arc<Self>) {
        if !self.crew_enabled() {
            return;
        }
        if let Err(error) = crate::crew::goal::CrewGoalStore::recover_crew_goals(&*self.store) {
            tracing::error!(%error, "could not reconcile Crew goal attempts before draining");
            return;
        }
        let projects = self.crew.bot_drain.queued_projects();
        if projects.is_empty() {
            return;
        }
        self.runs.ensure_crew_bound(self);
        for project_id in projects {
            self.kick_channel_drain(project_id);
        }
    }

    /// Clears pending Chief-of-Staff (and nested Task Lead helper) auto-wake batches when the
    /// parent thread is stopped/cancelled.
    pub(crate) fn clear_crew_channel_wakes(&self, thread_id: &str) {
        let (changed, child_ids) = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut changed = reg.wake.clear_thread(thread_id);
            let child_ids: Vec<String> = reg
                .persistent_child
                .iter()
                .filter(|((parent, _), _)| parent == thread_id)
                .map(|(_, child)| child.clone())
                .collect();
            for child_id in &child_ids {
                changed |= reg.wake.clear_thread(child_id);
            }
            (changed, child_ids)
        };
        self.invalidate_wake_baselines(thread_id, &child_ids);
        if changed {
            self.persist_crew_wake_state();
        }
    }

    /// Resets the consecutive auto-wake counter when a human sends a new message on `thread_id`.
    pub(crate) fn note_crew_human_message(&self, thread_id: &str) {
        let changed = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.goal_idle_rounds.remove(thread_id);
            reg.goal_ci_rechecks.remove(thread_id);
            crate::crew::stall::clear_parent(&mut reg, thread_id);
            reg.wake.on_human_message(thread_id)
        };
        self.note_wake_guidance(thread_id);
        if changed {
            self.persist_crew_wake_state();
        }
    }
}
