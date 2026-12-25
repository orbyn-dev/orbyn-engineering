use orbyn_contracts::{BotDrainSnapshot, BotQueueItem, BotSessionState, DelegatedTaskState};

use super::{BotDrainScheduler, BotSession, validate_task_transition};
use orbyn_util::error::{CoreError, Result};

impl BotDrainScheduler {
    /// Attempts `Queued -> Acquiring` if active project slots `< max_parallel_bots`.
    pub fn try_acquire(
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
        let project_id = {
            let session = sessions.get(&key).ok_or_else(|| {
                CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
            })?;
            if session.state != BotSessionState::Queued {
                return Err(CoreError::Invalid(format!(
                    "cannot acquire slot from state {:?}",
                    session.state
                )));
            }
            if session.queue.is_empty() {
                return Err(CoreError::Invalid("FIFO queue is empty".into()));
            }
            session.project_id.clone()
        };

        let active_slots = sessions
            .values()
            .filter(|s| s.project_id == project_id && s.holds_slot())
            .count() as u32;
        if active_slots >= max_parallel_bots {
            return Err(CoreError::Invalid(format!(
                "project '{project_id}' is at max_parallel_bots capacity ({active_slots}/{max_parallel_bots})"
            )));
        }

        let session = sessions.get_mut(&key).expect("checked above");
        let next_item = session.queue.pop_front().expect("checked non-empty");
        session.active_item = Some(next_item);
        session.active_task_state = Some(DelegatedTaskState::Open);
        session.state = BotSessionState::Acquiring;
        Ok(session.snapshot())
    }

    /// Transitions `Acquiring -> Executing` (and task `Open -> Running`), enforcing `SingleWriteLease`.
    /// On lease conflict, rolls back `Acquiring -> Queued` (re-queuing the item at the front of
    /// the FIFO queue and releasing the acquiring slot) so the session is never stranded.
    pub fn grant_execution(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let (snapshot, granted_task_id) = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let key = (thread_id.to_owned(), bot_id.to_owned());
            let candidate = {
                let session = sessions.get(&key).ok_or_else(|| {
                    CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
                })?;
                if session.state != BotSessionState::Acquiring {
                    return Err(CoreError::Invalid(format!(
                        "cannot grant execution from state {:?}",
                        session.state
                    )));
                }
                session.active_item.clone().ok_or_else(|| {
                    CoreError::Invalid("acquiring session has no active item".into())
                })?
            };

            if let Err(conflict) = Self::check_write_lease(&sessions, &key, &candidate) {
                let err = conflict.error();
                if let Some(session) = sessions.get_mut(&key) {
                    if let Some(item) = session.active_item.take() {
                        session.queue.push_front(item);
                    }
                    session.active_task_state = None;
                    session.state = BotSessionState::Queued;
                }
                return Err(err);
            }

            let session = sessions.get_mut(&key).expect("checked above");
            let task_from = session
                .active_task_state
                .unwrap_or(DelegatedTaskState::Open);
            validate_task_transition(task_from, DelegatedTaskState::Running)?;
            session.active_task_state = Some(DelegatedTaskState::Running);
            session.state = BotSessionState::Executing;
            (session.snapshot(), candidate.task_id)
        };
        if let Some(store) = &self.store
            && let Err(err) = store.remove_crew_bot_queue_item(&granted_task_id)
        {
            tracing::warn!(
                thread_id,
                bot_id,
                task_id = %granted_task_id,
                error = %err,
                "failed to remove persisted crew bot queue item on grant_execution; rolling back to Queued"
            );
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            if let Some(session) = sessions.get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
                && session.state == BotSessionState::Executing
                && session
                    .active_item
                    .as_ref()
                    .is_some_and(|item| item.task_id == granted_task_id)
            {
                if let Some(item) = session.active_item.take() {
                    session.queue.push_front(item);
                }
                session.active_task_state = None;
                session.state = BotSessionState::Queued;
            }
            return Err(err);
        }
        Ok(snapshot)
    }

    /// Transitions `Executing -> Compacting`.
    pub fn begin_compacting(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if session.state != BotSessionState::Executing {
            return Err(CoreError::Invalid(format!(
                "cannot compact from state {:?}",
                session.state
            )));
        }
        session.state = BotSessionState::Compacting;
        Ok(session.snapshot())
    }

    /// Transitions `Compacting -> Executing`.
    pub fn finish_compacting(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if session.state != BotSessionState::Compacting {
            return Err(CoreError::Invalid(format!(
                "cannot finish compacting from state {:?}",
                session.state
            )));
        }
        session.state = BotSessionState::Executing;
        Ok(session.snapshot())
    }

    /// Transitions active task `Running -> WaitingApproval`.
    pub fn mark_waiting_approval(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        let current = session
            .active_task_state
            .ok_or_else(|| CoreError::Invalid("no active task".into()))?;
        validate_task_transition(current, DelegatedTaskState::WaitingApproval)?;
        session.active_task_state = Some(DelegatedTaskState::WaitingApproval);
        Ok(session.snapshot())
    }

    /// Transitions active task `WaitingApproval -> Running`.
    pub fn approve_waiting_task(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        let current = session
            .active_task_state
            .ok_or_else(|| CoreError::Invalid("no active task".into()))?;
        validate_task_transition(current, DelegatedTaskState::Running)?;
        session.active_task_state = Some(DelegatedTaskState::Running);
        Ok(session.snapshot())
    }

    /// Completes the active turn (`Running -> Completed`) and drains the FIFO queue:
    /// `Executing -> Queued` if more items remain, else `Executing -> Dormant`.
    pub fn complete_turn(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if session.state != BotSessionState::Executing {
            return Err(CoreError::Invalid(format!(
                "cannot complete turn from state {:?}",
                session.state
            )));
        }
        if let Some(task_state) = session.active_task_state {
            validate_task_transition(task_state, DelegatedTaskState::Completed)?;
        }
        session.active_item = None;
        session.active_task_state = None;
        session.last_failed_item = None;
        session.state = if session.queue.is_empty() {
            BotSessionState::Dormant
        } else {
            BotSessionState::Queued
        };
        Ok(session.snapshot())
    }

    /// Marks the active task `Failed` and drains (`Queued` if queue non-empty, else `Dormant`),
    /// preserving the failed item so Region C `Failed -> Running` retry/escalation/reassign works.
    pub fn fail_turn(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if session.state != BotSessionState::Executing {
            return Err(CoreError::Invalid(format!(
                "cannot fail turn from state {:?}",
                session.state
            )));
        }
        if let Some(task_state) = session.active_task_state {
            validate_task_transition(task_state, DelegatedTaskState::Failed)?;
        }
        session.last_failed_item = session.active_item.take();
        session.active_task_state = Some(DelegatedTaskState::Failed);
        session.state = if session.queue.is_empty() {
            BotSessionState::Dormant
        } else {
            BotSessionState::Queued
        };
        Ok(session.snapshot())
    }

    /// Transitions `Dormant -> Retired` when a thread is archived or deleted.
    pub fn retire_session(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if session.state != BotSessionState::Dormant {
            return Err(CoreError::Invalid(format!(
                "cannot retire session from state {:?}; must be Dormant",
                session.state
            )));
        }
        session.state = BotSessionState::Retired;
        Ok(session.snapshot())
    }

    pub fn snapshot(&self, thread_id: &str, bot_id: &str) -> Option<BotDrainSnapshot> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        sessions
            .get(&(thread_id.to_owned(), bot_id.to_owned()))
            .map(BotSession::snapshot)
    }

    pub fn thread_snapshots(&self, thread_id: &str) -> Vec<BotDrainSnapshot> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let mut out: Vec<BotDrainSnapshot> = sessions
            .values()
            .filter(|s| s.thread_id == thread_id)
            .map(BotSession::snapshot)
            .collect();
        out.sort_by(|a, b| a.bot_id.cmp(&b.bot_id));
        out
    }

    /// Snapshot of every tracked session in one project (advisory overlap only; never authority).
    pub fn project_snapshots(&self, project_id: &str) -> Vec<BotDrainSnapshot> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let mut out: Vec<BotDrainSnapshot> = sessions
            .values()
            .filter(|s| s.project_id == project_id)
            .map(BotSession::snapshot)
            .collect();
        out.sort_by(|a, b| {
            a.thread_id
                .cmp(&b.thread_id)
                .then_with(|| a.bot_id.cmp(&b.bot_id))
        });
        out
    }

    /// Clones the currently active queue item for `(thread_id, bot_id)`, if any.
    pub fn peek_active_item(&self, thread_id: &str, bot_id: &str) -> Option<BotQueueItem> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        sessions
            .get(&(thread_id.to_owned(), bot_id.to_owned()))
            .and_then(|s| s.active_item.clone())
    }

    /// Updates `active_item.worktree_path` while the session is in `Acquiring` state.
    pub fn set_active_worktree(
        &self,
        thread_id: &str,
        bot_id: &str,
        worktree_path: Option<String>,
    ) -> Result<()> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if session.state != BotSessionState::Acquiring {
            return Err(CoreError::Invalid(format!(
                "cannot set active worktree from state {:?}; expected Acquiring",
                session.state
            )));
        }
        let item = session
            .active_item
            .as_mut()
            .ok_or_else(|| CoreError::Invalid("acquiring session has no active item".into()))?;
        item.worktree_path = worktree_path;
        Ok(())
    }
}
