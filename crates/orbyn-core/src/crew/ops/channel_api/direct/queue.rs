//! Queued direct-message editing and removal: only a message whose item still waits in the bot
//! FIFO queue can be edited or taken out. A started (accepted/delivered), declined or uncertain
//! message, and another bot's or thread's message, is refused; removal never claims delivery.
//!
//! Parking a queued message is deliberately deferred: the scheduler has no queue-held pause state
//! (only an active item can be paused), so this slice offers editing and removal only.

use orbyn_contracts::{
    DirectBotMessage, DirectBotMessageEditRequest, DirectBotMessageResponse, DirectBotMessageStatus,
};

use super::super::require_non_empty_id;
use crate::app::Core;
use crate::conversation::composer::check_prompt;
use crate::error::{CoreError, Result};

/// The reason a removed queued message is marked declined with. It is also the idempotency key:
/// deleting that same already-removed message again returns the same declined record without
/// touching the queue or any worker run.
pub(crate) const REMOVED_BEFORE_START: &str = orbyn_contracts::DIRECT_REMOVED_BEFORE_START_REASON;

impl Core {
    /// Edits the prompt of one queued direct message while its queue item is still waiting.
    pub fn crew_edit_direct_bot_message(
        &self,
        thread_id: &str,
        bot_id: &str,
        message_id: &str,
        request: &DirectBotMessageEditRequest,
    ) -> Result<DirectBotMessageResponse> {
        let _settle = super::settle_guard();
        let message = self.direct_message_for_queue_change(thread_id, bot_id, message_id)?;
        check_prompt(&request.text)?;
        if message.status != DirectBotMessageStatus::Queued {
            return Err(message_not_queued(&message));
        }
        let task_id = message.task_id.as_deref().ok_or_else(|| {
            CoreError::CrewTaskBusy("This message is no longer waiting in the queue.".into())
        })?;
        self.crew
            .bot_drain
            .edit_queued_prompt(&message.thread_id, &message.bot_id, task_id, &request.text)
            .map_err(|error| self.queue_change_refusal(&message, error))?;
        // Bump updated_at without touching the acknowledged state, so the server-confirmed edit
        // supersedes a polled row; a concurrent accept/delivery keeps its newer state and omits
        // queued_text instead of the response carrying a stale prompt.
        let updated = self.store.touch_direct_bot_message(&message.id)?;
        let bots = self.crew_thread_bots(thread_id)?.bots;
        Ok(DirectBotMessageResponse {
            message: self.decorate_direct_message(updated),
            replayed: false,
            delegated_bots: bots,
        })
    }

    /// Removes one queued direct message before it starts, marking it `declined` with the reason
    /// [`REMOVED_BEFORE_START`]. Repeating that removal succeeds with the same declined record; a
    /// message that already started is refused and never marked delivered or declined.
    pub fn crew_remove_direct_bot_message(
        &self,
        thread_id: &str,
        bot_id: &str,
        message_id: &str,
    ) -> Result<DirectBotMessageResponse> {
        let _settle = super::settle_guard();
        let message = self.direct_message_for_queue_change(thread_id, bot_id, message_id)?;
        if message.status == DirectBotMessageStatus::Declined
            && message.reason.as_deref() == Some(REMOVED_BEFORE_START)
        {
            let bots = self.crew_thread_bots(thread_id)?.bots;
            return Ok(DirectBotMessageResponse {
                message: self.decorate_direct_message(message),
                replayed: false,
                delegated_bots: bots,
            });
        }
        if message.status != DirectBotMessageStatus::Queued {
            return Err(message_not_queued(&message));
        }
        let task_id = message
            .task_id
            .as_deref()
            .ok_or_else(|| {
                CoreError::CrewTaskBusy("This message is no longer waiting in the queue.".into())
            })?
            .to_owned();
        let snapshots = match self.crew.bot_drain.remove_queued_item(
            &message.thread_id,
            &message.bot_id,
            &task_id,
        ) {
            Ok(snapshots) => snapshots,
            // A queued row whose item already vanished (a partial removal or crash) can still be
            // cleared: nothing is waiting and nothing is active, so settle it as removed instead of
            // leaving a stuck queued row. An active task stays a plain refusal.
            Err(CoreError::NotFound(_)) if !self.direct_task_is_active(&message, &task_id) => {
                let updated = self.store.set_direct_bot_message(
                    &message.id,
                    DirectBotMessageStatus::Declined,
                    None,
                    None,
                    Some(REMOVED_BEFORE_START),
                )?;
                if let Some(snapshot) = self
                    .crew
                    .bot_drain
                    .snapshot(&message.thread_id, &message.bot_id)
                {
                    self.crew.channels.sync_bot_queue_removed(
                        &message.thread_id,
                        &message.bot_id,
                        &task_id,
                        &snapshot,
                    );
                }
                let bots = self.crew_thread_bots(thread_id)?.bots;
                return Ok(DirectBotMessageResponse {
                    message: self.decorate_direct_message(updated),
                    replayed: false,
                    delegated_bots: bots,
                });
            }
            Err(error) => return Err(self.queue_change_refusal(&message, error)),
        };
        let updated = self.store.set_direct_bot_message(
            &message.id,
            DirectBotMessageStatus::Declined,
            None,
            None,
            Some(REMOVED_BEFORE_START),
        )?;
        for snapshot in snapshots {
            self.crew.channels.sync_bot_queue_removed(
                &message.thread_id,
                &message.bot_id,
                &task_id,
                &snapshot,
            );
        }
        let bots = self.crew_thread_bots(thread_id)?.bots;
        Ok(DirectBotMessageResponse {
            message: self.decorate_direct_message(updated),
            replayed: false,
            delegated_bots: bots,
        })
    }

    /// Loads a message that belongs to `(thread_id, bot_id)` for a queue change: only the parent
    /// conversation, and another bot's or thread's message is reported as unknown.
    fn direct_message_for_queue_change(
        &self,
        thread_id: &str,
        bot_id: &str,
        message_id: &str,
    ) -> Result<DirectBotMessage> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("bot_id", bot_id)?;
        require_non_empty_id("message_id", message_id)?;
        let thread = self.store.thread(thread_id)?;
        if thread.scratch
            || thread.lifecycle.as_ref().is_some_and(|lifecycle| {
                lifecycle.relation.is_some() || lifecycle.archived_at.is_some()
            })
        {
            return Err(CoreError::Invalid(
                "Open the parent conversation to edit or remove a direct message.".into(),
            ));
        }
        let message = self
            .store
            .direct_bot_message(message_id)?
            .filter(|message| {
                message.thread_id == thread_id && message.bot_id.eq_ignore_ascii_case(bot_id)
            })
            .ok_or_else(|| CoreError::NotFound(format!("direct message {message_id}")))?;
        Ok(message)
    }

    /// Whether `task_id` is the session's active item (started, paused or compacting); never true
    /// for a row that is merely missing from the queue.
    fn direct_task_is_active(&self, message: &DirectBotMessage, task_id: &str) -> bool {
        self.crew
            .bot_drain
            .peek_active_item(&message.thread_id, &message.bot_id)
            .is_some_and(|item| item.task_id == task_id)
    }

    /// Turns a scheduler refusal into a plain 409: a started item is reported as started; a
    /// queued row that vanished is reported as no longer waiting.
    fn queue_change_refusal(&self, message: &DirectBotMessage, error: CoreError) -> CoreError {
        match error {
            CoreError::CrewTaskBusy(_) => CoreError::CrewTaskBusy(
                "This message already started; it can no longer be edited or removed.".into(),
            ),
            CoreError::NotFound(_) => {
                let active = message
                    .task_id
                    .as_deref()
                    .is_some_and(|task_id| self.direct_task_is_active(message, task_id));
                if active {
                    CoreError::CrewTaskBusy(
                        "This message already started; it can no longer be edited or removed."
                            .into(),
                    )
                } else {
                    CoreError::CrewTaskBusy(
                        "This message is no longer waiting in the queue.".into(),
                    )
                }
            }
            other => other,
        }
    }
}

/// A plain 409 for a message that is not queued any more: accepted/delivered/declined/uncertain.
fn message_not_queued(message: &DirectBotMessage) -> CoreError {
    let why = match message.status {
        DirectBotMessageStatus::Accepted => {
            "This message already started; it can no longer be edited or removed."
        }
        DirectBotMessageStatus::Delivered => {
            "This message was already delivered; it can no longer be edited or removed."
        }
        DirectBotMessageStatus::Declined => {
            "This message was already declined; it can no longer be edited or removed."
        }
        DirectBotMessageStatus::Uncertain => {
            "This message's delivery is uncertain; it can no longer be edited or removed."
        }
        DirectBotMessageStatus::Queued => "This message is no longer waiting in the queue.",
    };
    CoreError::CrewTaskBusy(why.into())
}
