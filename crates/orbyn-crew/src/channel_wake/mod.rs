//! Chief of Staff batch auto-wake coordinator for `crew_delegate` channel bots.
//!
//! Only `DelegationOrigin::ChiefOfStaff` tasks are registered here. Human `@mention` and drawer
//! replies never register, so settling them is always a no-op. When a Chief of Staff turn ends
//! `Completed` AND every bot task it spawned in that batch has settled (`Done`, `Failed`, or
//! `Stopped`), this coordinator emits at most one consolidated, redacted, XML-data-framed wake
//! prompt (`<crew-bot-results ... trust="data">`) bounded by `MAX_WAKE_PROMPT_CHARS`.
//! Active goals may release settled results earlier when another work step becomes ready.
//! Slower siblings stay in the batch and never replay previously delivered results.

use std::collections::{HashMap, HashSet};

use orbyn_contracts::{CrewGoal, CrewGoalAttempt, RunState};
use serde::{Deserialize, Serialize};

pub use crate::redact;

/// Per-bot summary/error cap inside a consolidated wake prompt.
pub const MAX_WAKE_SUMMARY_CHARS: usize = 6_000;
/// Total cap on a consolidated wake prompt (well below the 120,000-char prompt limit).
pub const MAX_WAKE_PROMPT_CHARS: usize = 24_000;
/// Fallback consecutive auto-wake cap for a defensive zero ceiling.
pub const DEFAULT_MAX_CONSECUTIVE_WAKES: u32 = orbyn_contracts::DEFAULT_CHIEF_WAKE_CEILING;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotWakeOutcome {
    pub bot_id: String,
    pub bot_name: String,
    pub task_id: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_notice: Option<String>,
    pub summary: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WakeBatch {
    batch_run_id: String,
    pending_tasks: HashSet<String>,
    outcomes: Vec<BotWakeOutcome>,
    parent_ended: bool,
    parent_cancelled_or_failed: bool,
}

/// Readiness of one goal step: whether it can be claimed now (no current attempt, not already
/// passed, and every prerequisite has a current succeeded attempt) and how many prerequisites
/// are still unmet. Observation-only view used by the Chief wake observation probe; it does not
/// schedule, claim or change anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepReadiness {
    pub step_id: String,
    pub kind: String,
    pub ready: bool,
    pub blocked_by: usize,
}

fn current_attempt<'a>(goal: &'a CrewGoal, step_id: &str) -> Option<&'a CrewGoalAttempt> {
    goal.attempts
        .iter()
        .find(|a| a.step_id == step_id && a.superseded_at.is_none())
}

fn dependency_attempt<'a>(goal: &'a CrewGoal, dep: &str) -> Option<&'a CrewGoalAttempt> {
    goal.attempts
        .iter()
        .find(|a| a.step_id == dep && a.state == "succeeded" && a.superseded_at.is_none())
}

fn step_passed(goal: &CrewGoal, step_id: &str) -> bool {
    goal.attempts
        .iter()
        .any(|a| a.step_id == step_id && a.state == "succeeded" && a.superseded_at.is_none())
}

/// Per-step readiness in plan order using the same dependency rules as the wake coordinator.
pub fn step_readiness(goal: &CrewGoal) -> Vec<StepReadiness> {
    goal.plan
        .steps
        .iter()
        .map(|step| {
            let blocked_by = step
                .depends_on
                .iter()
                .filter(|dep| dependency_attempt(goal, dep).is_none())
                .count();
            StepReadiness {
                step_id: step.id.clone(),
                kind: step.kind.clone(),
                ready: !step_passed(goal, &step.id)
                    && current_attempt(goal, &step.id).is_none()
                    && blocked_by == 0,
                blocked_by,
            }
        })
        .collect()
}

/// Each newly available work step has one notification owner, even if several
/// prerequisites succeeded concurrently in different batches. Break timestamp
/// ties by task ID so re-reading the same evidence always chooses the same owner.
fn unblocking_tasks(goal: &CrewGoal) -> impl Iterator<Item = &str> {
    goal.plan.steps.iter().filter_map(|step| {
        if step.kind != "work" || current_attempt(goal, &step.id).is_some() {
            return None;
        }
        let mut last = None;
        for dep in &step.depends_on {
            let attempt = dependency_attempt(goal, dep)?;
            last = last.max(Some((attempt.ended_at.as_ref()?, attempt.task_id.as_str())));
        }
        last.map(|(_, task)| task)
    })
}

impl WakeBatch {
    fn can_release(&self, task: &str, goal: &CrewGoal) -> bool {
        self.parent_ended
            && !self.pending_tasks.is_empty()
            && self
                .outcomes
                .iter()
                .any(|o| o.task_id == task && o.status == "Done")
            && goal.attempts.iter().any(|a| {
                self.pending_tasks.contains(&a.task_id)
                    && matches!(a.state.as_str(), "queued" | "running")
            })
    }
}

/// A popped, formatted wake batch ready to be enqueued via `enqueue_crew_note`.
/// If enqueueing fails, pass this token back to [`ChannelWakeCoordinator::rollback_failed_wake`]
/// so neither the batch nor the `consecutive_wakes` budget is silently lost.
#[derive(Clone, Debug)]
pub struct ReadyWake {
    pub prompt: String,
    batch: WakeBatch,
    pub partial: bool,
}

impl ReadyWake {
    pub fn includes_goal(&self, goal: &orbyn_contracts::CrewGoal) -> bool {
        self.batch
            .outcomes
            .iter()
            .any(|outcome| goal.attempts.iter().any(|a| a.task_id == outcome.task_id))
    }

    /// The batch run id this wake belongs to (read-only; used by wake observation).
    pub fn batch_run_id(&self) -> &str {
        &self.batch.batch_run_id
    }

    /// The settled outcomes carried by this wake (read-only; used by wake observation).
    pub fn outcomes(&self) -> &[BotWakeOutcome] {
        &self.batch.outcomes
    }
}

/// Outcome of a coordinator state transition, indicating whether durable state changed and
/// whether a consolidated wake prompt is ready to enqueue.
#[derive(Clone, Debug)]
pub struct WakeTransition {
    pub ready: Option<ReadyWake>,
    pub changed: bool,
}

mod persist;
mod prompt;

pub use persist::{
    PersistedWakeBatch, PersistedWakeState, load_wake_coordinator, save_wake_snapshot,
};
pub use prompt::format_wake_prompt;

use prompt::truncate_chars;
#[derive(Default)]
pub struct ChannelWakeCoordinator {
    /// Active batches keyed by `(parent_thread_id, batch_run_id)`.
    batches: HashMap<(String, String), WakeBatch>,
    /// Lookup from `(parent_thread_id, task_id)` -> `batch_run_id` for O(1) settlement.
    task_to_batch: HashMap<(String, String), String>,
    /// Consecutive auto-wake turns per parent thread (reset on every human message).
    consecutive_wakes: HashMap<String, u32>,
}

impl ChannelWakeCoordinator {
    /// Builds a coordinator from a persisted SQLite snapshot, reconstructing `task_to_batch`.
    pub fn from_persisted(state: PersistedWakeState) -> Self {
        let mut coord = Self::default();
        for persisted in state.batches {
            if persisted.parent_cancelled_or_failed {
                continue;
            }
            let pending_tasks: HashSet<String> = persisted.pending_tasks.into_iter().collect();
            for task_id in &pending_tasks {
                coord.task_to_batch.insert(
                    (persisted.parent_thread_id.clone(), task_id.clone()),
                    persisted.batch_run_id.clone(),
                );
            }
            let key = (persisted.parent_thread_id, persisted.batch_run_id.clone());
            coord.batches.insert(
                key,
                WakeBatch {
                    batch_run_id: persisted.batch_run_id,
                    pending_tasks,
                    outcomes: persisted.outcomes,
                    parent_ended: persisted.parent_ended,
                    parent_cancelled_or_failed: persisted.parent_cancelled_or_failed,
                },
            );
        }
        for (thread_id, count) in state.consecutive_wakes {
            if count > 0 {
                coord.consecutive_wakes.insert(thread_id, count);
            }
        }
        coord
    }

    /// Captures a deterministic, redacted, size-bounded snapshot for SQLite persistence.
    pub fn snapshot(&self) -> PersistedWakeState {
        let mut batches: Vec<PersistedWakeBatch> = self
            .batches
            .iter()
            .map(|((parent_thread_id, _), batch)| {
                let mut pending_tasks: Vec<String> = batch.pending_tasks.iter().cloned().collect();
                pending_tasks.sort();
                let outcomes = batch
                    .outcomes
                    .iter()
                    .map(|outcome| BotWakeOutcome {
                        review_notice: outcome
                            .review_notice
                            .as_deref()
                            .map(|s| truncate_chars(&redact(s), MAX_WAKE_SUMMARY_CHARS)),
                        bot_id: outcome.bot_id.clone(),
                        bot_name: outcome.bot_name.clone(),
                        task_id: outcome.task_id.clone(),
                        status: outcome.status.clone(),
                        summary: outcome
                            .summary
                            .as_deref()
                            .map(|s| truncate_chars(&redact(s), MAX_WAKE_SUMMARY_CHARS)),
                        error: outcome
                            .error
                            .as_deref()
                            .map(|s| truncate_chars(&redact(s), MAX_WAKE_SUMMARY_CHARS)),
                    })
                    .collect();
                PersistedWakeBatch {
                    parent_thread_id: parent_thread_id.clone(),
                    batch_run_id: batch.batch_run_id.clone(),
                    pending_tasks,
                    outcomes,
                    parent_ended: batch.parent_ended,
                    parent_cancelled_or_failed: batch.parent_cancelled_or_failed,
                }
            })
            .collect();
        batches.sort_by(|a, b| {
            a.parent_thread_id
                .cmp(&b.parent_thread_id)
                .then_with(|| a.batch_run_id.cmp(&b.batch_run_id))
        });
        let consecutive_wakes = self
            .consecutive_wakes
            .iter()
            .filter(|(_, count)| **count > 0)
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        PersistedWakeState {
            batches,
            consecutive_wakes,
        }
    }

    /// Registers one Chief-of-Staff delegated task in its spawning parent run's batch.
    pub fn register_delegation(
        &mut self,
        parent_thread_id: &str,
        batch_run_id: &str,
        task_id: &str,
    ) {
        let key = (parent_thread_id.to_owned(), batch_run_id.to_owned());
        let batch = self.batches.entry(key).or_insert_with(|| WakeBatch {
            batch_run_id: batch_run_id.to_owned(),
            pending_tasks: HashSet::new(),
            outcomes: Vec::new(),
            parent_ended: false,
            parent_cancelled_or_failed: false,
        });
        batch.pending_tasks.insert(task_id.to_owned());
        self.task_to_batch.insert(
            (parent_thread_id.to_owned(), task_id.to_owned()),
            batch_run_id.to_owned(),
        );
    }

    /// Records a bot task settling (`Done`, `Failed`, or `Stopped`). Returns a consolidated
    /// wake prompt if this task belonged to a Chief-of-Staff batch whose parent run has already
    /// completed and whose remaining pending task count just reached zero.
    pub fn on_bot_settled(
        &mut self,
        parent_thread_id: &str,
        outcome: BotWakeOutcome,
        max_consecutive_wakes: u32,
    ) -> WakeTransition {
        let Some(batch_run_id) = self
            .task_to_batch
            .remove(&(parent_thread_id.to_owned(), outcome.task_id.clone()))
        else {
            return WakeTransition {
                ready: None,
                changed: false,
            };
        };
        let key = (parent_thread_id.to_owned(), batch_run_id.clone());
        let Some(batch) = self.batches.get_mut(&key) else {
            return WakeTransition {
                ready: None,
                changed: true,
            };
        };
        batch.pending_tasks.remove(&outcome.task_id);
        batch.outcomes.push(outcome);
        let ready = self.try_flush(parent_thread_id, &batch_run_id, max_consecutive_wakes);
        WakeTransition {
            ready,
            changed: true,
        }
    }

    /// Records the parent Chief of Staff run ending. If it ended `Cancelled`/`Failed`/`Interrupted`,
    /// the batch is discarded so a stopped thread is never re-woken. If it ended `Completed` and
    /// every bot in its batch already settled, flushes the consolidated wake prompt now.
    pub fn on_parent_run_ended(
        &mut self,
        parent_thread_id: &str,
        parent_run_id: &str,
        parent_state: RunState,
        max_consecutive_wakes: u32,
    ) -> WakeTransition {
        let key = (parent_thread_id.to_owned(), parent_run_id.to_owned());
        if parent_state != RunState::Completed {
            if let Some(batch) = self.batches.remove(&key) {
                for task_id in batch.pending_tasks {
                    self.task_to_batch
                        .remove(&(parent_thread_id.to_owned(), task_id));
                }
                return WakeTransition {
                    ready: None,
                    changed: true,
                };
            }
            return WakeTransition {
                ready: None,
                changed: false,
            };
        }
        let Some(batch) = self.batches.get_mut(&key) else {
            return WakeTransition {
                ready: None,
                changed: false,
            };
        };
        batch.parent_ended = true;
        let ready = self.try_flush(parent_thread_id, parent_run_id, max_consecutive_wakes);
        WakeTransition {
            ready,
            changed: true,
        }
    }

    /// Rolls back a popped wake batch and its `consecutive_wakes` increment when
    /// `enqueue_crew_note` fails. When `keep_batch` is true (transient failure), restores the
    /// batch so it is not silently dropped; when false (archived/missing thread), discards it
    /// without burning `consecutive_wakes`.
    pub fn rollback_failed_wake(
        &mut self,
        parent_thread_id: &str,
        wake: ReadyWake,
        keep_batch: bool,
    ) {
        if let Some(count) = self.consecutive_wakes.get_mut(parent_thread_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.consecutive_wakes.remove(parent_thread_id);
            }
        }
        if keep_batch {
            let key = (parent_thread_id.to_owned(), wake.batch.batch_run_id.clone());
            if wake.partial {
                // A sibling could already have settled or the person could have stopped
                // the goal during enqueue. Never resurrect a removed batch or its leases.
                if let Some(batch) = self.batches.get_mut(&key) {
                    batch.outcomes.extend(wake.batch.outcomes);
                }
            } else {
                self.batches.entry(key).or_insert(wake.batch);
            }
        }
    }

    /// Flushes any already-ready batches (`parent_ended && pending_tasks.is_empty()`) for
    /// `parent_thread_id`, e.g., after a prior transient enqueue failure was rolled back.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn take_ready_wakes(
        &mut self,
        parent_thread_id: &str,
        max_consecutive_wakes: u32,
    ) -> Vec<ReadyWake> {
        let mut batch_ids: Vec<String> = self
            .batches
            .iter()
            .filter(|((tid, _), b)| {
                tid == parent_thread_id && b.parent_ended && b.pending_tasks.is_empty()
            })
            .map(|((_, batch_id), _)| batch_id.clone())
            .collect();
        batch_ids.sort();
        let mut ready = Vec::new();
        for batch_id in batch_ids {
            if let Some(wake) = self.try_flush(parent_thread_id, &batch_id, max_consecutive_wakes) {
                ready.push(wake);
            }
        }
        ready
    }

    /// Resets the consecutive auto-wake counter when a human sends a new message on the thread.
    /// Returns true if a non-zero counter was cleared.
    pub fn on_human_message(&mut self, parent_thread_id: &str) -> bool {
        self.consecutive_wakes.remove(parent_thread_id).is_some()
    }

    /// Removes a pre-registered task if dispatch fails before enqueueing.
    pub fn unregister_task(&mut self, parent_thread_id: &str, task_id: &str) {
        let Some(batch_run_id) = self
            .task_to_batch
            .remove(&(parent_thread_id.to_owned(), task_id.to_owned()))
        else {
            return;
        };
        let key = (parent_thread_id.to_owned(), batch_run_id);
        let remove_batch = if let Some(batch) = self.batches.get_mut(&key) {
            batch.pending_tasks.remove(task_id);
            batch.pending_tasks.is_empty() && batch.outcomes.is_empty()
        } else {
            false
        };
        if remove_batch {
            self.batches.remove(&key);
        }
    }

    pub fn discard_goal_tasks(&mut self, thread: &str, tasks: &HashSet<&str>) {
        self.task_to_batch
            .retain(|(parent, task), _| parent != thread || !tasks.contains(task.as_str()));
        self.batches.retain(|(parent, _), batch| {
            if parent != thread {
                return true;
            }
            batch
                .pending_tasks
                .retain(|task| !tasks.contains(task.as_str()));
            batch
                .outcomes
                .retain(|outcome| !tasks.contains(outcome.task_id.as_str()));
            !batch.pending_tasks.is_empty() || !batch.outcomes.is_empty()
        });
    }

    /// Discards all pending batches for `parent_thread_id` (used on manual cancel / force-stop / stop_all).
    /// Returns true if any batch or pending task entry was removed.
    pub fn clear_thread(&mut self, parent_thread_id: &str) -> bool {
        let before_batches = self.batches.len();
        let before_tasks = self.task_to_batch.len();
        self.batches
            .retain(|(thread_id, _), _| thread_id != parent_thread_id);
        self.task_to_batch
            .retain(|(thread_id, _), _| thread_id != parent_thread_id);
        self.batches.len() != before_batches || self.task_to_batch.len() != before_tasks
    }

    /// Release only results that unlock new work. The remaining siblings keep their
    /// original task registrations. A snapshot after this transition contains just the
    /// undelivered results, so restoring the batch cannot repeat this wake.
    pub fn take_goal_progress(
        &mut self,
        thread: &str,
        goal: &CrewGoal,
        cap: u32,
    ) -> Option<ReadyWake> {
        if goal.state != "active" {
            return None;
        }
        let key = unblocking_tasks(goal).find_map(|task| {
            self.batches.iter().find_map(|(key, batch)| {
                (key.0 == thread && batch.can_release(task, goal)).then(|| key.clone())
            })
        })?;
        if !self.reserve_goal_wake(thread, cap) {
            return None;
        }
        let batch = self.batches.get_mut(&key)?;
        let outcomes = std::mem::take(&mut batch.outcomes);
        Some(ReadyWake {
            prompt: format_wake_prompt(&batch.batch_run_id, &outcomes),
            batch: WakeBatch {
                batch_run_id: batch.batch_run_id.clone(),
                pending_tasks: HashSet::new(),
                outcomes,
                parent_ended: true,
                parent_cancelled_or_failed: false,
            },
            partial: true,
        })
    }

    /// An idle lead follow-up consumes the same project allowance as a settled batch.
    /// Read-only Order 4 F1 check: is one more automatic wake within the ceiling for this
    /// thread? Never mutates the counter. A skip must not consume or refund budget.
    pub fn can_reserve_goal_wake(&self, thread: &str, max: u32) -> bool {
        self.consecutive_wakes.get(thread).copied().unwrap_or(0) < max
    }

    pub fn reserve_goal_wake(&mut self, thread: &str, max: u32) -> bool {
        let count = self.consecutive_wakes.entry(thread.to_owned()).or_default();
        if *count >= max {
            return false;
        }
        *count += 1;
        true
    }

    pub fn has_pending_batches(&self, parent_thread_id: &str) -> bool {
        self.batches
            .keys()
            .any(|(thread_id, _)| thread_id == parent_thread_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn consecutive_wakes_for(&self, parent_thread_id: &str) -> u32 {
        self.consecutive_wakes
            .get(parent_thread_id)
            .copied()
            .unwrap_or(0)
    }

    fn try_flush(
        &mut self,
        parent_thread_id: &str,
        batch_run_id: &str,
        max_consecutive_wakes: u32,
    ) -> Option<ReadyWake> {
        let key = (parent_thread_id.to_owned(), batch_run_id.to_owned());
        let ready = self
            .batches
            .get(&key)
            .is_some_and(|b| b.parent_ended && b.pending_tasks.is_empty());
        if !ready {
            return None;
        }
        let batch = self.batches.remove(&key)?;
        if batch.parent_cancelled_or_failed || batch.outcomes.is_empty() {
            return None;
        }
        if batch.outcomes.iter().all(|o| o.status == "Stopped") {
            return None;
        }
        let limit = if max_consecutive_wakes == 0 {
            DEFAULT_MAX_CONSECUTIVE_WAKES
        } else {
            max_consecutive_wakes
        };
        let wakes = self
            .consecutive_wakes
            .entry(parent_thread_id.to_owned())
            .or_insert(0);
        if *wakes >= limit {
            return None;
        }
        *wakes += 1;
        let prompt = format_wake_prompt(&batch.batch_run_id, &batch.outcomes);
        Some(ReadyWake {
            prompt,
            batch,
            partial: false,
        })
    }
}

#[cfg(test)]
mod goal_tests;

#[cfg(test)]
mod tests;
