use orbyn_contracts::{BotDrainSnapshot, BotSessionState, CrewBotConfig, DelegatedTaskState};

use super::lease::LeaseConflict;
use super::{BotDrainScheduler, BotSession, HelperModelOverride, validate_task_transition};
use orbyn_util::error::{CoreError, Result};

impl BotDrainScheduler {
    /// Transitions `Executing | Compacting | Acquiring -> Paused` (and task `Running | WaitingApproval -> Stopped`).
    pub fn pause(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if !matches!(
            session.state,
            BotSessionState::Executing | BotSessionState::Compacting | BotSessionState::Acquiring
        ) {
            return Err(CoreError::Invalid(format!(
                "cannot pause from state {:?}",
                session.state
            )));
        }
        if let Some(task_state) = session.active_task_state {
            if task_state == DelegatedTaskState::Open {
                session.active_task_state = Some(DelegatedTaskState::Stopped);
            } else {
                validate_task_transition(task_state, DelegatedTaskState::Stopped)?;
                session.active_task_state = Some(DelegatedTaskState::Stopped);
            }
        }
        session.state = BotSessionState::Paused;
        Ok(session.snapshot())
    }

    /// Re-enqueues a `Paused` session's stopped `active_item` onto the front of its FIFO queue
    /// (`Paused -> Queued`, validating `Stopped -> Running`) so `drain_project_queues` acquires a
    /// slot, checks write leases, and launches a real engine run without wedging in `Executing`.
    pub fn requeue_paused(
        &self,
        thread_id: &str,
        bot_id: &str,
        resume_prompt: Option<String>,
    ) -> Result<BotDrainSnapshot> {
        self.allow_goal_task(thread_id, None)?;
        let (snapshot, item_for_store) = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let key = (thread_id.to_owned(), bot_id.to_owned());
            let session = sessions.get_mut(&key).ok_or_else(|| {
                CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
            })?;
            if session.state != BotSessionState::Paused {
                return Err(CoreError::Invalid(format!(
                    "cannot requeue paused session from state {:?}",
                    session.state
                )));
            }
            if let Some(task_state) = session.active_task_state {
                validate_task_transition(task_state, DelegatedTaskState::Running)?;
            }
            let mut item = session
                .active_item
                .take()
                .ok_or_else(|| CoreError::Invalid("paused session has no active item".into()))?;
            if let Some(prompt) = resume_prompt {
                item.prompt = prompt;
            }
            let for_store = self.store.as_ref().map(|_| item.clone());
            session.queue.push_front(item);
            session.active_task_state = None;
            session.state = BotSessionState::Queued;
            (session.snapshot(), for_store)
        };
        if let (Some(store), Some(item)) = (&self.store, item_for_store.as_ref()) {
            store.enqueue_crew_bot_queue_item(item)?;
        }
        Ok(snapshot)
    }

    /// Stops one bot session cleanly:
    /// - `Executing | Compacting | Acquiring`: transitions to `Paused` (`Stopped`) preserving
    ///   `active_item` so deterministic `"continue"` can resume it, while releasing the slot.
    /// - `Queued`: drops queued items and returns to `Dormant`.
    /// - `Paused | Dormant | Retired`: returns current snapshot without error.
    pub fn stop_bot(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let (snapshot, cleared_queue) = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let session = sessions
                .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
                .ok_or_else(|| {
                    CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
                })?;
            match session.state {
                BotSessionState::Executing
                | BotSessionState::Compacting
                | BotSessionState::Acquiring => {
                    if let Some(task_state) = session.active_task_state {
                        if task_state != DelegatedTaskState::Open {
                            validate_task_transition(task_state, DelegatedTaskState::Stopped)?;
                        }
                        session.active_task_state = Some(DelegatedTaskState::Stopped);
                    }
                    session.state = BotSessionState::Paused;
                    (session.snapshot(), None)
                }
                BotSessionState::Queued => {
                    let prev_task_state = session.active_task_state;
                    let drained: Vec<_> = session.queue.drain(..).collect();
                    session.active_item = None;
                    session.active_task_state = Some(DelegatedTaskState::Stopped);
                    session.state = BotSessionState::Dormant;
                    (session.snapshot(), Some((drained, prev_task_state)))
                }
                BotSessionState::Paused | BotSessionState::Dormant | BotSessionState::Retired => {
                    (session.snapshot(), None)
                }
            }
        };
        if let (Some((drained, prev_task_state)), Some(store)) = (cleared_queue, &self.store)
            && let Err(err) = store.clear_crew_bot_queue_for_bot(thread_id, bot_id)
        {
            tracing::warn!(
                thread_id,
                bot_id,
                error = %err,
                "failed to clear persisted crew bot queue on stop_bot; rolling back to Queued"
            );
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            if let Some(session) = sessions.get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
                && session.state == BotSessionState::Dormant
            {
                for item in drained.into_iter().rev() {
                    session.queue.push_front(item);
                }
                session.active_task_state = prev_task_state;
                if !session.queue.is_empty() {
                    session.state = BotSessionState::Queued;
                }
            }
            return Err(err);
        }
        Ok(snapshot)
    }

    /// Transitions `Paused -> Executing` (and task `Stopped -> Running`), enforcing
    /// `max_parallel_bots` slot gating and `SingleWriteLease`.
    pub fn resume(
        &self,
        thread_id: &str,
        bot_id: &str,
        max_parallel_bots: u32,
    ) -> Result<BotDrainSnapshot> {
        if max_parallel_bots == 0 {
            return Err(CoreError::Invalid(
                "max_parallel_bots must be at least 1".into(),
            ));
        }
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let key = (thread_id.to_owned(), bot_id.to_owned());
        let (project_id, candidate) = {
            let session = sessions.get(&key).ok_or_else(|| {
                CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
            })?;
            if session.state != BotSessionState::Paused {
                return Err(CoreError::Invalid(format!(
                    "cannot resume from state {:?}",
                    session.state
                )));
            }
            (session.project_id.clone(), session.active_item.clone())
        };

        let active_slots = sessions
            .values()
            .filter(|s| s.project_id == project_id && s.holds_slot())
            .count() as u32;
        if active_slots >= max_parallel_bots {
            return Err(CoreError::Invalid(format!(
                "project '{project_id}' is at max_parallel_bots capacity ({active_slots}/{max_parallel_bots}); cannot resume"
            )));
        }

        if let Some(item) = candidate.as_ref() {
            Self::check_write_lease(&sessions, &key, item).map_err(LeaseConflict::error)?;
        }

        let session = sessions.get_mut(&key).expect("checked above");
        if let Some(task_state) = session.active_task_state {
            validate_task_transition(task_state, DelegatedTaskState::Running)?;
            session.active_task_state = Some(DelegatedTaskState::Running);
        }
        session.state = BotSessionState::Executing;
        Ok(session.snapshot())
    }

    /// Stops all non-retired sessions for `thread_id`, clearing active items/queues and releasing
    /// write leases back to `Dormant`.
    pub fn stop_thread(&self, thread_id: &str) {
        {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            for session in sessions.values_mut().filter(|s| s.thread_id == thread_id) {
                if session.state != BotSessionState::Retired {
                    session.active_item = None;
                    session.active_task_state = None;
                    session.last_failed_item = None;
                    session.queue.clear();
                    session.state = BotSessionState::Dormant;
                }
            }
        }
        if let Some(store) = &self.store
            && let Err(err) = store.clear_crew_bot_queue_for_thread(thread_id)
        {
            tracing::warn!(
                thread_id,
                error = %err,
                "failed to clear persisted crew bot queue on stop_thread"
            );
        }
    }

    pub fn failed_task_id(&self, thread_id: &str, bot_id: &str) -> Option<String> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions.get(&(thread_id.to_owned(), bot_id.to_owned()))?;
        session
            .last_failed_item
            .as_ref()
            .map(|item| item.task_id.clone())
    }

    /// Implements Region C `Failed -> Running : CoS.RetryOrEscalateModel / Reassign`:
    /// re-enqueues the most recently failed task onto either the same bot (with optional
    /// provider/model/effort escalation) or a reassigned `target_bot_id`.
    pub fn retry_failed_task(
        &self,
        thread_id: &str,
        failed_bot_id: &str,
        target_bot_id: Option<&str>,
        target_bot: Option<&CrewBotConfig>,
        override_cfg: Option<HelperModelOverride>,
    ) -> Result<(String, BotDrainSnapshot)> {
        self.allow_goal_task(thread_id, None)?;
        let (task_id, snapshot, item_for_store) = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let source_key = (thread_id.to_owned(), failed_bot_id.to_owned());
            let mut item = {
                let source = sessions.get_mut(&source_key).ok_or_else(|| {
                    CoreError::NotFound(format!("bot session ({thread_id}, {failed_bot_id})"))
                })?;
                if source.active_task_state != Some(DelegatedTaskState::Failed) {
                    return Err(CoreError::Invalid(format!(
                        "bot session ({thread_id}, {failed_bot_id}) has no failed task to retry (state={:?})",
                        source.active_task_state
                    )));
                }
                validate_task_transition(DelegatedTaskState::Failed, DelegatedTaskState::Running)?;
                let item = source.last_failed_item.take().ok_or_else(|| {
                    CoreError::Invalid("failed session has no recorded task item".into())
                })?;
                source.active_task_state = None;
                item
            };

            // Retrying or reassigning resolves the target bot's current saved/global selection in
            // drain: drop the failed item's copied legacy fields (and any old override) first. The
            // explicit override below then names only the fields it truly replaces.
            let reassigned = target_bot_id.is_some_and(|id| {
                let id = id.trim();
                !id.is_empty() && id != failed_bot_id
            });
            if target_bot.is_some() || reassigned {
                item.provider = None;
                item.model = None;
                item.effort = None;
            }
            if let Some(ov) = override_cfg {
                if let Some(provider) = ov.provider {
                    item.provider = Some(provider);
                }
                if let Some(model) = ov.model {
                    item.model = Some(model);
                }
                if let Some(effort) = ov.effort {
                    item.effort = Some(effort);
                }
            }

            let dest_bot_id = target_bot_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(failed_bot_id)
                .to_owned();
            item.bot_id = dest_bot_id.clone();
            let task_id = item.task_id.clone();
            let dest_key = (thread_id.to_owned(), dest_bot_id.clone());
            let project_id = item.project_id.clone();
            let dest = sessions
                .entry(dest_key)
                .or_insert_with(|| BotSession::new(thread_id.to_owned(), project_id, dest_bot_id));
            if dest.state == BotSessionState::Retired {
                return Err(CoreError::Invalid(format!(
                    "bot session ({}, {}) is retired and cannot accept retried tasks",
                    dest.thread_id, dest.bot_id
                )));
            }
            let for_store = self.store.as_ref().map(|_| item.clone());
            dest.queue.push_front(item);
            if dest.state == BotSessionState::Dormant {
                dest.state = BotSessionState::Queued;
            }
            (task_id, dest.snapshot(), for_store)
        };
        if let (Some(store), Some(item)) = (&self.store, item_for_store.as_ref()) {
            store.enqueue_crew_bot_queue_item(item)?;
        }
        Ok((task_id, snapshot))
    }

    /// Aborts a session in `Acquiring` state, clearing `active_item`, marking the active task
    /// `Failed`, and transitioning to `Queued` (if items remain) or `Dormant`.
    pub fn abort_acquiring(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let (snapshot, aborted_task_id) = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let session = sessions
                .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
                .ok_or_else(|| {
                    CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
                })?;
            if session.state != BotSessionState::Acquiring {
                return Err(CoreError::Invalid(format!(
                    "cannot abort acquiring from state {:?}",
                    session.state
                )));
            }
            let aborted = session.active_item.take();
            let task_id = aborted.as_ref().map(|i| i.task_id.clone());
            session.last_failed_item = aborted;
            session.active_task_state = Some(DelegatedTaskState::Failed);
            session.state = if session.queue.is_empty() {
                BotSessionState::Dormant
            } else {
                BotSessionState::Queued
            };
            (session.snapshot(), task_id)
        };
        if let (Some(store), Some(task_id)) = (&self.store, aborted_task_id.as_deref()) {
            let _ = store.remove_crew_bot_queue_item(task_id);
        }
        Ok(snapshot)
    }

    /// Settles an interrupted turn from `Acquiring`, `Executing`, `Compacting`, or `Paused`,
    /// clearing `active_item`, marking the task `Failed` or `Stopped`, and transitioning to
    /// `Queued` (if items remain) or `Dormant`.
    pub fn settle_interrupted_turn(
        &self,
        thread_id: &str,
        bot_id: &str,
        failed: bool,
    ) -> Result<BotDrainSnapshot> {
        let (snapshot, settled_task_id) = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let session = sessions
                .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
                .ok_or_else(|| {
                    CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
                })?;
            if !matches!(
                session.state,
                BotSessionState::Acquiring
                    | BotSessionState::Executing
                    | BotSessionState::Compacting
                    | BotSessionState::Paused
            ) {
                return Err(CoreError::Invalid(format!(
                    "cannot settle interrupted turn from state {:?}",
                    session.state
                )));
            }
            let removed = session.active_item.take();
            let task_id = removed.as_ref().map(|i| i.task_id.clone());
            if failed {
                session.last_failed_item = removed;
            }
            session.active_task_state = Some(if failed {
                DelegatedTaskState::Failed
            } else {
                DelegatedTaskState::Stopped
            });
            session.state = if session.queue.is_empty() {
                BotSessionState::Dormant
            } else {
                BotSessionState::Queued
            };
            (session.snapshot(), task_id)
        };
        if let (Some(store), Some(task_id)) = (&self.store, settled_task_id.as_deref())
            && let Err(err) = store.remove_crew_bot_queue_item(task_id)
        {
            tracing::warn!(
                thread_id,
                bot_id,
                task_id,
                error = %err,
                "failed to remove persisted crew bot queue item on settle_interrupted_turn"
            );
            return Err(err);
        }
        Ok(snapshot)
    }

    /// Removes all tracked sessions for `thread_id` and clears any persisted queue items for it.
    pub fn remove_thread(&self, thread_id: &str) -> usize {
        let removed = {
            let mut sessions = self
                .sessions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let before = sessions.len();
            sessions.retain(|_, session| session.thread_id != thread_id);
            before - sessions.len()
        };
        if let Some(store) = &self.store
            && let Err(err) = store.clear_crew_bot_queue_for_thread(thread_id)
        {
            tracing::warn!(
                thread_id,
                error = %err,
                "failed to clear persisted crew bot queue on remove_thread"
            );
        }
        removed
    }

    /// Removes retired sessions with no active item or queued work remaining.
    pub fn prune_retired(&self) -> usize {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = sessions.len();
        sessions.retain(|_, s| {
            !(s.state == BotSessionState::Retired && s.active_item.is_none() && s.queue.is_empty())
        });
        before - sessions.len()
    }

    /// Returns the number of tracked `(thread_id, bot_id)` sessions.
    pub fn session_count(&self) -> usize {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }
}
