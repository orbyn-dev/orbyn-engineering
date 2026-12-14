use std::collections::BTreeSet;

use orbyn_contracts::{
    BotDrainSnapshot, BotQueueItem, BotSessionState, CREW_MAX_DEPTH, CrewBotConfig,
};

use super::{BotDrainScheduler, BotSession, HelperModelOverride, validate_helper_spawn_depth};
use crate::error::{CoreError, Result};

impl BotDrainScheduler {
    // Enforce exclusivity at the common queue boundary, including direct mentions, helper
    // dispatch, retry and continue. A goal claim is persisted before it reaches the FIFO.
    pub(in crate::crew) fn allow_goal_task(&self, thread: &str, task: Option<&str>) -> Result<()> {
        if let Some(store) = &self.store
            && let Some(goal) = store.crew_goal(thread)?
            && matches!(goal.state.as_str(), "planning" | "paused" | "active")
            && !goal
                .attempts
                .iter()
                .any(|a| Some(a.task_id.as_str()) == task && a.state == "queued")
        {
            return Err(CoreError::CrewTaskBusy(
                "Stop or finish this goal before dispatching other bots.".into(),
            ));
        }
        Ok(())
    }

    pub(in crate::crew) fn remove_goal_tasks(
        &self,
        thread: &str,
        ids: &std::collections::HashSet<&str>,
    ) -> Result<Vec<BotDrainSnapshot>> {
        let mut changes = Vec::new();
        {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            for session in sessions.values_mut().filter(|s| s.thread_id == thread) {
                let owned = |item: &BotQueueItem| ids.contains(item.task_id.as_str());
                let prior = session.queue.len();
                session.queue.retain(|item| !owned(item));
                let active = session.active_item.as_ref().is_some_and(owned);
                if active {
                    session.active_item = None;
                    session.active_task_state = None;
                }
                if session.last_failed_item.as_ref().is_some_and(owned) {
                    session.last_failed_item = None;
                }
                if session.active_item.is_none() && (active || prior != session.queue.len()) {
                    session.state = if session.queue.is_empty() {
                        BotSessionState::Dormant
                    } else {
                        BotSessionState::Queued
                    };
                    changes.push(session.snapshot());
                }
            }
        }
        if let Some(store) = &self.store {
            for id in ids {
                store.remove_crew_bot_queue_item(id)?;
            }
        }
        Ok(changes)
    }

    /// Enqueues a task into `(item.thread_id, item.bot_id)` FIFO queue (`Dormant -> Queued`).
    /// Enforces `StrictDepthOne` (`item.depth <= 1`) and rejects retired sessions.
    pub fn enqueue(&self, item: BotQueueItem) -> Result<BotDrainSnapshot> {
        self.allow_goal_task(&item.thread_id, Some(&item.task_id))?;
        if item.depth > CREW_MAX_DEPTH {
            return Err(CoreError::Invalid(format!(
                "StrictDepthOne: cannot enqueue task '{}' at depth {} (max_depth = {CREW_MAX_DEPTH})",
                item.task_id, item.depth
            )));
        }
        let item_for_store = self.store.as_ref().map(|_| item.clone());
        let snapshot = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let key = (item.thread_id.clone(), item.bot_id.clone());
            let session = sessions.entry(key).or_insert_with(|| {
                BotSession::new(
                    item.thread_id.clone(),
                    item.project_id.clone(),
                    item.bot_id.clone(),
                )
            });
            if session.state == BotSessionState::Retired {
                return Err(CoreError::Invalid(format!(
                    "bot session ({}, {}) is retired and cannot accept new tasks",
                    session.thread_id, session.bot_id
                )));
            }
            session.queue.push_back(item);
            if session.state == BotSessionState::Dormant {
                session.state = BotSessionState::Queued;
            }
            session.snapshot()
        };
        if let (Some(store), Some(persisted)) = (&self.store, item_for_store.as_ref()) {
            store.enqueue_crew_bot_queue_item(persisted)?;
        }
        Ok(snapshot)
    }

    /// Spawns a bounded helper from a parent task at `parent_depth`, enforcing `StrictDepthOne`.
    pub fn enqueue_helper(
        &self,
        parent_depth: u8,
        mut helper_item: BotQueueItem,
    ) -> Result<BotDrainSnapshot> {
        let child_depth = validate_helper_spawn_depth(parent_depth)?;
        helper_item.depth = child_depth;
        self.enqueue(helper_item)
    }

    /// Spawns a bounded sub-worker (`depth = 1`) from a parent Crew Bot (`TaskLead`), enforcing
    /// `StrictDepthOne` and inheriting the parent Crew Bot's `(provider, model, effort)` unless
    /// explicitly overridden.
    pub fn enqueue_helper_from_parent(
        &self,
        parent_bot: &CrewBotConfig,
        parent_depth: u8,
        mut helper_item: BotQueueItem,
        override_cfg: Option<HelperModelOverride>,
    ) -> Result<BotDrainSnapshot> {
        let child_depth = validate_helper_spawn_depth(parent_depth)?;
        let ov = override_cfg.unwrap_or_default();
        helper_item.depth = child_depth;
        helper_item.provider = Some(ov.provider.unwrap_or_else(|| parent_bot.provider.clone()));
        helper_item.model = Some(ov.model.unwrap_or_else(|| parent_bot.model.clone()));
        helper_item.effort = Some(ov.effort.unwrap_or(parent_bot.effort));
        self.enqueue(helper_item)
    }

    /// Returns a clone of the queued items for `(thread_id, bot_id)` (useful for inspection/tests).
    pub fn queued_items(&self, thread_id: &str, bot_id: &str) -> Vec<BotQueueItem> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        sessions
            .get(&(thread_id.to_owned(), bot_id.to_owned()))
            .map(|s| s.queue.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Returns `(thread_id, bot_id)` keys for queued non-empty sessions in `project_id`,
    /// deterministically sorted by `(earliest_enqueued_at, thread_id, bot_id)`.
    pub fn queued_sessions_for_project(&self, project_id: &str) -> Vec<(String, String)> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let mut entries: Vec<(String, String, String)> = sessions
            .values()
            .filter(|s| {
                s.project_id == project_id
                    && s.state == BotSessionState::Queued
                    && !s.queue.is_empty()
            })
            .map(|s| {
                let earliest = s
                    .queue
                    .iter()
                    .map(|item| item.enqueued_at.as_str())
                    .min()
                    .unwrap_or("")
                    .to_owned();
                (earliest, s.thread_id.clone(), s.bot_id.clone())
            })
            .collect();
        entries.sort();
        entries
            .into_iter()
            .map(|(_, thread_id, bot_id)| (thread_id, bot_id))
            .collect()
    }

    /// Returns distinct project IDs that currently have queued non-empty bot sessions.
    pub fn queued_projects(&self) -> Vec<String> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        sessions
            .values()
            .filter(|s| s.state == BotSessionState::Queued && !s.queue.is_empty())
            .map(|s| s.project_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Returns all currently queued `BotQueueItem`s across sessions (used to rehydrate channel state on startup).
    pub fn all_queued_items(&self) -> Vec<BotQueueItem> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let mut items: Vec<BotQueueItem> = sessions
            .values()
            .flat_map(|s| s.queue.iter().cloned())
            .collect();
        items.sort_by(|a, b| {
            (&a.enqueued_at, &a.thread_id, &a.bot_id, &a.task_id).cmp(&(
                &b.enqueued_at,
                &b.thread_id,
                &b.bot_id,
                &b.task_id,
            ))
        });
        items
    }
}
