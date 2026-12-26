//! Promote one eligible message and transfer ownership to its new run.
use super::*;

impl Store {
    /// Turns the next message into a run, or does nothing if there is none, it is
    /// held, or the thread is busy. Losing the race leaves the message queued.
    pub fn admit_next(&self, thread_id: &str, actor: &str) -> Result<Option<(Run, QueuedMessage)>> {
        self.admit_next_in_mode(thread_id, actor, crate::ChannelMode::default())
    }

    pub fn admit_next_in_mode(
        &self,
        thread_id: &str,
        actor: &str,
        runtime: crate::ChannelMode,
    ) -> Result<Option<(Run, QueuedMessage)>> {
        let outcome = self.commit(|tx, appended| {
            let next = tx
                .query_row(
                    "SELECT * FROM queued_messages WHERE thread_id = ?1
                     ORDER BY urgent DESC, rowid LIMIT 1",
                    [thread_id],
                    |row| Ok((queued_row(row)?, row.get::<_, bool>("crew_note")?, row.get::<_, Option<String>>("expected_mode")?)),
                )
                .optional()?;
            let Some((message, crew_note, expected)) = next else {
                return Ok(None);
            };
            if crate::setup::failed(tx, thread_id)? {
                tx.execute(
                    "UPDATE queued_messages SET preparation_run_id = CASE WHEN held = 0 THEN ?2 ELSE preparation_run_id END, held = 1 WHERE thread_id = ?1",
                    params![thread_id, crate::setup::hold_owner(tx, thread_id)?],
                )?;
                return Ok(None);
            }
            if message.held {
                return Ok(None);
            }
            if let Some(mode) = expected.as_deref() {
                runtime.check(tx, thread_id, serde_json::from_str(mode)?)?;
            }
            let run = admit_in(
                tx,
                appended,
                &self.epoch,
                &Admission {
                    thread_id,
                    prompt: &message.prompt,
                    actor,
                },
            )?;
            tx.execute(
                enqueue::LINK_RUN,
                params![run.id, message.id, crew_note],
            )?;
            if let Some(mode) = expected {
                tx.execute("UPDATE runs SET expected_mode = ?2 WHERE id = ?1", [&run.id, &mode])?;
            }
            tx.execute("DELETE FROM queued_messages WHERE id = ?1", [&message.id])?;
            apply_selection(
                tx,
                appended,
                thread_id,
                message.model.as_deref(),
                message.effort.as_deref(),
                Some(&message.options),
            )?;
            crate::setup::capture_input(tx, &run, &message.prompt, &message.attachment_ids)?;
            Ok(Some((run, message)))
        });
        match outcome {
            Err(CoreError::ThreadBusy) => Ok(None),
            other => self.run_changed(other),
        }
    }
}
