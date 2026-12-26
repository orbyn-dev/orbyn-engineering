//! Resolve attachment ownership under the same writer as admission and cleanup.
use super::{CoreError, OptionalExtension, Result, Store, Transaction, params};

pub(crate) fn require_attachment(tx: &Transaction<'_>, thread: &str, id: &str) -> Result<()> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM attachments WHERE id = ?1 AND thread_id = ?2)",
        params![id, thread],
        |row| row.get(0),
    )?;
    if !exists {
        return Err(CoreError::Invalid("That attachment is not ready.".into()));
    }
    Ok(())
}

impl Store {
    /// Whether the thread's queued messages or a run it admitted already name this attachment.
    pub fn attachment_is_sent(&self, attachment_id: &str, thread_id: &str) -> Result<bool> {
        Self::attachment_is_sent_in(&self.reader(), attachment_id, thread_id)
    }

    fn attachment_is_sent_in(
        conn: &rusqlite::Connection,
        attachment_id: &str,
        thread_id: &str,
    ) -> Result<bool> {
        Ok(conn.query_row(
            "SELECT EXISTS (
                 SELECT 1 FROM attachments WHERE thread_id = ?1 AND id = ?2 AND admitted = 1
             ) OR EXISTS (
                 SELECT 1 FROM queued_messages q, json_each(q.attachment_ids) item
                 WHERE q.thread_id = ?1 AND item.value = ?2
             ) OR EXISTS (
                 SELECT 1 FROM thread_setup s
                 WHERE s.thread_id = ?1 AND s.attachment_ids IS NOT NULL
                   AND EXISTS (
                       SELECT 1 FROM json_each(s.attachment_ids) item WHERE item.value = ?2
                   )
             ) OR EXISTS (
                 SELECT 1 FROM thread_events e
                 WHERE e.thread_id = ?1
                   AND json_extract(e.event, '$.type') = 'CUSTOM'
                   AND json_extract(e.event, '$.name') = 'user.attachments'
                   AND json_type(e.event, '$.value.attachments') = 'array'
                   AND EXISTS (
                       SELECT 1 FROM json_each(e.event, '$.value.attachments') item
                       WHERE json_extract(item.value, '$.id') = ?2
                   )
             ) OR EXISTS (
                 SELECT 1 FROM question_requests q, json_tree(q.attachments) item
                 WHERE q.thread_id = ?1 AND item.type = 'text' AND item.value = ?2
             ) OR EXISTS (
                 SELECT 1 FROM crew_direct_messages m, json_each(m.attachments) item
                 WHERE m.parent_thread_id = ?1
                   AND m.status IN ('queued', 'accepted', 'delivered', 'uncertain')
                   AND json_extract(item.value, '$.id') = ?2
             )",
            params![thread_id, attachment_id],
            |row| row.get(0),
        )?)
    }

    // The same writer also admits runs, promotes queued messages and claims Crew input.
    pub(super) fn draft_attachment_path(tx: &Transaction<'_>, id: &str) -> Result<String> {
        let (thread, path): (String, String) = tx
            .query_row(
                "SELECT thread_id, path FROM attachments WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("attachment".into()))?;
        if Self::attachment_is_sent_in(tx, id, &thread)? {
            return Err(CoreError::NotFound("attachment".into()));
        }
        Ok(path)
    }
}
