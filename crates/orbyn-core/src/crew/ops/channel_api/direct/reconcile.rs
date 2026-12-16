//! Settling direct messages whose queue item can no longer run: a stop, Stop All, archive or
//! restart drops scheduler work, and a `queued` or `accepted` row left behind would otherwise be
//! stuck forever (and its edit/remove would trip over a missing item).

use orbyn_contracts::DirectBotMessageStatus;

use crate::app::Core;
use crate::crew::bot_drain::BotDrainScheduler;
use crate::error::Result;
use crate::store::Store;

pub(crate) const RESTART_QUEUED_REASON: &str = "Interrupted before this message started.";
pub(crate) const RESTART_ACCEPTED_REASON: &str = "Interrupted before the run was confirmed.";

/// Settles every pending direct message (optionally for one thread) whose task is neither waiting
/// in the bot FIFO queue nor the session's active item. A `queued` row becomes `declined` with
/// `queued_reason`; an `accepted` row becomes `uncertain` with `accepted_reason`. Rows that still
/// have a live waiting or active item are left alone, and a later call is a no-op for settled rows.
pub(crate) fn settle_orphaned_direct_messages(
    store: &Store,
    drain: &BotDrainScheduler,
    thread_id: Option<&str>,
    queued_reason: &str,
    accepted_reason: &str,
) -> Result<usize> {
    // Same serialisation as send/edit/remove: reconciliation must not settle a row that a concurrent
    // same-id retry has just reset and re-dispatched (or read a half-written send).
    let _settle = super::settle_guard();
    let pending = store.pending_direct_bot_messages(thread_id)?;
    let mut settled = 0usize;
    for message in pending {
        let task_id = message.task_id.as_deref();
        let waiting = task_id.is_some_and(|task| {
            drain
                .peek_queued_item(&message.thread_id, &message.bot_id, task)
                .is_some()
        });
        let active = task_id.is_some_and(|task| {
            drain
                .peek_active_item(&message.thread_id, &message.bot_id)
                .is_some_and(|item| item.task_id == task)
        });
        if waiting || active {
            continue;
        }
        let (status, reason) = match message.status {
            DirectBotMessageStatus::Queued => (DirectBotMessageStatus::Declined, queued_reason),
            DirectBotMessageStatus::Accepted => {
                (DirectBotMessageStatus::Uncertain, accepted_reason)
            }
            _ => continue,
        };
        store.set_direct_bot_message(&message.id, status, None, None, Some(reason))?;
        settled += 1;
    }
    Ok(settled)
}

/// Startup reconciliation: runs once after the scheduler rehydrated its persisted queue rows, so
/// any message whose queue row was lost to a crash/partial removal is settled honestly.
pub(crate) fn settle_after_restart(store: &Store, drain: &BotDrainScheduler) -> Result<usize> {
    settle_orphaned_direct_messages(
        store,
        drain,
        None,
        RESTART_QUEUED_REASON,
        RESTART_ACCEPTED_REASON,
    )
}

impl Core {
    /// Settles the pending direct messages of `thread_id` whose scheduler work was dropped by a
    /// stop, Stop All or archive. Live waiting/active items are left untouched.
    pub(crate) fn settle_orphaned_direct_messages_for_thread(
        &self,
        thread_id: &str,
        queued_reason: &str,
        accepted_reason: &str,
    ) -> Result<usize> {
        settle_orphaned_direct_messages(
            &self.store,
            &self.crew.bot_drain,
            Some(thread_id),
            queued_reason,
            accepted_reason,
        )
    }
}
