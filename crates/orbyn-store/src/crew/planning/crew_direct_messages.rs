//! Durable direct human-to-bot messages: one row per client message, with the last state a real
//! acknowledgment moved it to. Text is never stored here.

use orbyn_contracts::{
    DIRECT_NOT_DISPATCHED_PREFIX, DIRECT_REASON_CODE_NOT_DISPATCHED,
    DIRECT_REASON_CODE_REMOVED_BEFORE_START, DIRECT_REASON_CODE_RUN_UNCONFIRMED,
    DIRECT_REMOVED_BEFORE_START_REASON, DIRECT_RUN_UNCONFIRMED_REASON, DirectBotAction,
    DirectBotAttachment, DirectBotMessage, DirectBotMessageStatus,
};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::Store;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

/// The most recent direct messages one `(thread, bot)` read returns.
pub const DIRECT_MESSAGES_LIMIT: u32 = 100;

/// A new direct message before its first acknowledgment. The caller resolves identity and text.
pub struct NewDirectBotMessage<'a> {
    pub thread_id: &'a str,
    pub project_id: &'a str,
    pub bot_id: &'a str,
    pub client_message_id: &'a str,
    pub action: DirectBotAction,
}

fn action_name(action: DirectBotAction) -> &'static str {
    match action {
        DirectBotAction::Send => "send",
        DirectBotAction::Queue => "queue",
        DirectBotAction::Steer => "steer",
        DirectBotAction::Continue => "continue",
    }
}

fn status_name(status: DirectBotMessageStatus) -> &'static str {
    match status {
        DirectBotMessageStatus::Queued => "queued",
        DirectBotMessageStatus::Accepted => "accepted",
        DirectBotMessageStatus::Delivered => "delivered",
        DirectBotMessageStatus::Declined => "declined",
        DirectBotMessageStatus::Uncertain => "uncertain",
    }
}

fn parse_action(raw: &str) -> rusqlite::Result<DirectBotAction> {
    Ok(match raw {
        "send" => DirectBotAction::Send,
        "queue" => DirectBotAction::Queue,
        "steer" => DirectBotAction::Steer,
        "continue" => DirectBotAction::Continue,
        other => {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                format!("unknown direct message action: {other}").into(),
            ));
        }
    })
}

fn parse_status(raw: &str) -> rusqlite::Result<DirectBotMessageStatus> {
    Ok(match raw {
        "queued" => DirectBotMessageStatus::Queued,
        "accepted" => DirectBotMessageStatus::Accepted,
        "delivered" => DirectBotMessageStatus::Delivered,
        "declined" => DirectBotMessageStatus::Declined,
        "uncertain" => DirectBotMessageStatus::Uncertain,
        other => {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                format!("unknown direct message status: {other}").into(),
            ));
        }
    })
}

fn row(row: &Row<'_>) -> rusqlite::Result<DirectBotMessage> {
    let action: String = row.get("action")?;
    let status: String = row.get("status")?;
    let attachments_raw: String = row.get("attachments")?;
    let attachments: Vec<DirectBotAttachment> = crate::db::parse_json(12, &attachments_raw)?;
    let status = parse_status(&status)?;
    let reason: Option<String> = row.get("reason")?;
    let reason_code = direct_reason_code(&status, reason.as_deref()).map(str::to_owned);
    Ok(DirectBotMessage {
        attachments,
        id: row.get("id")?,
        thread_id: row.get("parent_thread_id")?,
        project_id: row.get("project_id")?,
        bot_id: row.get("bot_id")?,
        client_message_id: row.get("client_message_id")?,
        action: parse_action(&action)?,
        status,
        queued_text: None,
        task_id: row.get("task_id")?,
        worker_thread_id: row.get("worker_thread_id")?,
        reason,
        reason_code,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

/// The stable code for a direct message, derived from the durable acknowledgement it stored —
/// never persisted, so no migration is needed. Only the three known terminal failures carry a
/// code; free-form acquire/setup failures, stop/archive/restart settlements, every other row and
/// legacy rows whose reason is none of these exact cases stay `None`.
fn direct_reason_code(
    status: &DirectBotMessageStatus,
    reason: Option<&str>,
) -> Option<&'static str> {
    match status {
        DirectBotMessageStatus::Declined => {
            let reason = reason?;
            if reason == DIRECT_REMOVED_BEFORE_START_REASON {
                Some(DIRECT_REASON_CODE_REMOVED_BEFORE_START)
            } else if reason.starts_with(DIRECT_NOT_DISPATCHED_PREFIX) {
                Some(DIRECT_REASON_CODE_NOT_DISPATCHED)
            } else {
                None
            }
        }
        DirectBotMessageStatus::Uncertain if reason == Some(DIRECT_RUN_UNCONFIRMED_REASON) => {
            Some(DIRECT_REASON_CODE_RUN_UNCONFIRMED)
        }
        _ => None,
    }
}

const COLUMNS: &str = "id, parent_thread_id, project_id, bot_id, client_message_id, action, status, task_id, worker_thread_id, reason, created_at, updated_at, attachments";

fn read_one(conn: &Connection, id: &str) -> Result<DirectBotMessage> {
    conn.query_row(
        &format!("SELECT {COLUMNS} FROM crew_direct_messages WHERE id = ?1"),
        params![id],
        row,
    )
    .optional()?
    .ok_or_else(|| CoreError::NotFound(format!("direct message {id}")))
}

fn read_by_client(
    conn: &Connection,
    thread: &str,
    bot: &str,
    client_message_id: &str,
) -> Result<Option<DirectBotMessage>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {COLUMNS} FROM crew_direct_messages
                 WHERE parent_thread_id = ?1 AND bot_id = ?2 AND client_message_id = ?3"
            ),
            params![thread, bot, client_message_id],
            row,
        )
        .optional()?)
}

impl Store {
    /// Inserts the message, or returns the existing record for `(thread, bot, client_message_id)`.
    /// A declined record is reset to `queued` so an explicit retry keeps one durable id; every other
    /// state is replayed as-is and never dispatched again.
    pub fn begin_direct_bot_message(
        &self,
        input: NewDirectBotMessage<'_>,
    ) -> Result<(DirectBotMessage, bool)> {
        self.begin_direct_bot_message_with_attachments(input, &[])
    }

    /// As [`begin_direct_bot_message`], recording the attachment snapshot the message carries. A
    /// declined record retried with the same client id takes the retry's new snapshot; every queued
    /// or later record replays its original snapshot and is never dispatched again.
    pub fn begin_direct_bot_message_with_attachments(
        &self,
        input: NewDirectBotMessage<'_>,
        attachments: &[DirectBotAttachment],
    ) -> Result<(DirectBotMessage, bool)> {
        let requested = input.bot_id;
        self.begin_direct_bot_message_at_target(input, attachments, requested)
    }

    /// Snapshots require the actual requested project bot, even if roster lookup
    /// found a display-name alias or global fallback during capability checks.
    pub fn begin_direct_bot_message_at_target(
        &self,
        input: NewDirectBotMessage<'_>,
        attachments: &[DirectBotAttachment],
        requested: &str,
    ) -> Result<(DirectBotMessage, bool)> {
        let attachments_raw = serde_json::to_string(attachments)?;
        self.commit(|tx, _| {
            let existing =
                read_by_client(tx, input.thread_id, input.bot_id, input.client_message_id)?;
            if let Some(message) = &existing
                && (message.status != DirectBotMessageStatus::Declined
                    || tx.query_row(
                        "SELECT removed_snapshot FROM crew_direct_messages WHERE id = ?1",
                        [&message.id],
                        |row| row.get::<_, bool>(0),
                    )?)
            {
                return Ok((message.clone(), true));
            }
            let mut snapshot = false;
            for file in attachments {
                crate::pulls::queue::require_attachment(tx, input.thread_id, &file.id)?;
                snapshot |= tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM attachment_sources WHERE attachment_id = ?1)",
                    [&file.id],
                    |row| row.get::<_, bool>(0),
                )?;
            }
            if snapshot {
                let raw: Option<String> = tx
                    .query_row(
                        "SELECT value FROM project_preferences WHERE project_id = ?1 AND key = ?2",
                        params![input.project_id, super::crew_profile::PROJECT_PROFILE_KEY],
                        |row| row.get(0),
                    )
                    .optional()?;
                let profile = raw
                    .as_deref()
                    .map(|text| super::crew_profile::parse_project_profile(input.project_id, text))
                    .transpose()?;
                if input.bot_id != requested
                    || !profile.is_some_and(|profile| {
                        profile.state == orbyn_contracts::ProjectCrewProfileState::Ready
                            && profile
                                .roster
                                .iter()
                                .any(|bot| bot.enabled && bot.id == requested)
                    })
                {
                    return Err(CoreError::Stale(
                        "Review the snapshot recipient. The selected project bot is unavailable."
                            .into(),
                    ));
                }
            }
            if let Some(existing) = existing {
                let stamp = now();
                tx.execute(
                    "UPDATE crew_direct_messages
                     SET action = ?2, status = 'queued', task_id = NULL, worker_thread_id = NULL,
                         reason = NULL, attachments = ?4, updated_at = ?3
                     WHERE id = ?1",
                    params![
                        existing.id,
                        action_name(input.action),
                        stamp,
                        attachments_raw
                    ],
                )?;
                return Ok((read_one(tx, &existing.id)?, false));
            }
            let id = new_id();
            let stamp = now();
            tx.execute(
                "INSERT INTO crew_direct_messages
                 (id, parent_thread_id, project_id, bot_id, client_message_id, action, status,
                  task_id, worker_thread_id, reason, created_at, updated_at, attachments)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'queued', NULL, NULL, NULL, ?7, ?7, ?8)",
                params![
                    id,
                    input.thread_id,
                    input.project_id,
                    input.bot_id,
                    input.client_message_id,
                    action_name(input.action),
                    stamp,
                    attachments_raw,
                ],
            )?;
            Ok((read_one(tx, &id)?, false))
        })
    }

    /// The newest direct message that was dispatched with `task_id` (a bot queue item the worker
    /// launch is about to run), if any. Ordinary Crew tasks have no row and read `None`.
    pub fn direct_bot_message_for_task(&self, task_id: &str) -> Result<Option<DirectBotMessage>> {
        let conn = self.reader();
        Ok(conn
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM crew_direct_messages
                     WHERE task_id = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1"
                ),
                params![task_id],
                row,
            )
            .optional()?)
    }

    /// Moves one message to the state its real acknowledgment reported.
    pub fn set_direct_bot_message(
        &self,
        id: &str,
        status: DirectBotMessageStatus,
        task_id: Option<&str>,
        worker_thread_id: Option<&str>,
        reason: Option<&str>,
    ) -> Result<DirectBotMessage> {
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE crew_direct_messages
                 SET status = ?2, task_id = COALESCE(?3, task_id),
                     worker_thread_id = COALESCE(?4, worker_thread_id),
                     reason = ?5, updated_at = ?6,
                     removed_snapshot = ?7 AND EXISTS (
                         SELECT 1 FROM json_each(attachments) item
                         JOIN attachment_sources source ON source.attachment_id = json_extract(item.value, '$.id')
                     )
                 WHERE id = ?1 AND removed_snapshot = 0",
                params![
                    id,
                    status_name(status),
                    task_id,
                    worker_thread_id,
                    reason,
                    now(),
                    status == DirectBotMessageStatus::Declined && reason == Some(DIRECT_REMOVED_BEFORE_START_REASON)
                ],
            )?;
            if changed != 1 {
                return Err(CoreError::NotFound(format!("direct message {id}")));
            }
            read_one(tx, id)
        })
    }

    /// Bumps one direct message's `updated_at` without changing its acknowledged state, so a
    /// server-confirmed edit can supersede a polled copy; a message that vanished is `NotFound`.
    pub fn touch_direct_bot_message(&self, id: &str) -> Result<DirectBotMessage> {
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE crew_direct_messages SET updated_at = ?2 WHERE id = ?1",
                params![id, now()],
            )?;
            if changed != 1 {
                return Err(CoreError::NotFound(format!("direct message {id}")));
            }
            read_one(tx, id)
        })
    }

    /// Every direct message still waiting to be delivered (`queued` or `accepted`), oldest first,
    /// optionally for one parent thread. Used to settle rows whose queue item is gone after a stop,
    /// archive or restart so a stuck `queued` row is never left for edit/remove to trip over.
    pub fn pending_direct_bot_messages(
        &self,
        thread_id: Option<&str>,
    ) -> Result<Vec<DirectBotMessage>> {
        let conn = self.reader();
        let mut rows = match thread_id {
            Some(thread_id) => {
                let mut statement = conn.prepare_cached(&format!(
                    "SELECT {COLUMNS} FROM crew_direct_messages
                     WHERE parent_thread_id = ?1 AND status IN ('queued', 'accepted')
                     ORDER BY created_at ASC, rowid ASC LIMIT ?2"
                ))?;
                statement
                    .query_map(params![thread_id, DIRECT_MESSAGES_LIMIT], row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            }
            None => {
                let mut statement = conn.prepare_cached(&format!(
                    "SELECT {COLUMNS} FROM crew_direct_messages
                     WHERE status IN ('queued', 'accepted')
                     ORDER BY created_at ASC, rowid ASC LIMIT ?1"
                ))?;
                statement
                    .query_map(params![DIRECT_MESSAGES_LIMIT], row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            }
        };
        rows.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(rows)
    }

    /// Exact number of direct messages for one parent thread still waiting to be delivered
    /// (`queued` or `accepted`). Used by the delegated-work status; returns no message text.
    pub fn pending_direct_bot_messages_count(&self, thread_id: &str) -> Result<u32> {
        let count: i64 = self.reader().query_row(
            "SELECT COUNT(*) FROM crew_direct_messages
             WHERE parent_thread_id = ?1 AND status IN ('queued', 'accepted')",
            params![thread_id],
            |row| row.get(0),
        )?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// Acknowledges every direct message still waiting on `task_id`, in the forward direction only:
    /// a later stale acknowledgment never overwrites a delivered or declined record.
    pub fn ack_direct_bot_messages_for_task(
        &self,
        task_id: &str,
        status: DirectBotMessageStatus,
        worker_thread_id: Option<&str>,
        reason: Option<&str>,
    ) -> Result<usize> {
        if task_id.trim().is_empty() {
            return Ok(0);
        }
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE crew_direct_messages
                 SET status = ?2, reason = ?4,
                     worker_thread_id = COALESCE(?3, worker_thread_id), updated_at = ?5
                 WHERE task_id = ?1 AND status IN ('queued', 'accepted')",
                params![
                    task_id,
                    status_name(status),
                    worker_thread_id,
                    reason,
                    now()
                ],
            )?;
            Ok(changed)
        })
    }

    pub fn direct_bot_message(&self, id: &str) -> Result<Option<DirectBotMessage>> {
        let conn = self.reader();
        Ok(conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM crew_direct_messages WHERE id = ?1"),
                params![id],
                row,
            )
            .optional()?)
    }

    /// The newest `limit` messages of one `(thread, bot)`, oldest first.
    pub fn direct_bot_messages(
        &self,
        thread_id: &str,
        bot_id: &str,
        limit: u32,
    ) -> Result<Vec<DirectBotMessage>> {
        let limit = limit.clamp(1, DIRECT_MESSAGES_LIMIT);
        let conn = self.reader();
        let mut statement = conn.prepare_cached(&format!(
            "SELECT {COLUMNS} FROM crew_direct_messages
             WHERE parent_thread_id = ?1 AND bot_id = ?2
             ORDER BY created_at DESC, rowid DESC LIMIT ?3"
        ))?;
        let mut rows = statement
            .query_map(params![thread_id, bot_id, limit], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.reverse();
        Ok(rows)
    }
}
