//! Return the original queue receipt even after promotion or a deliberate removal.
use super::{ModelSelection, QueuedMessage, Result, Store, enqueue_in, queued_row};
use crate::SendAttempt;

impl Store {
    pub(super) fn enqueue_asked(
        &self,
        thread_id: &str,
        prompt: &str,
        attachments: &[String],
        selection: &ModelSelection,
        crew_note: bool,
    ) -> Result<QueuedMessage> {
        let id = self.commit(|tx, _| {
            enqueue_in(
                tx,
                thread_id,
                prompt,
                attachments,
                selection,
                false,
                crew_note,
            )
        })?;
        self.queued(&id)
    }

    pub fn enqueue_once(
        &self,
        thread: &str,
        prompt: &str,
        attachments: &[String],
        selection: &ModelSelection,
        attempt: &SendAttempt,
    ) -> Result<(QueuedMessage, bool)> {
        self.commit(|tx, _| {
            if let Some(message) = attempt.read_queue(tx, thread, prompt)? {
                return Ok((message, true));
            }
            attempt.check_mode(tx, thread)?;
            attempt.pin_images(tx, thread, attachments)?;
            let id = enqueue_in(tx, thread, prompt, attachments, selection, false, false)?;
            if let Some(expected) = attempt.expected {
                tx.execute(
                    "UPDATE queued_messages SET expected_mode = ?2 WHERE id = ?1",
                    [&id, &serde_json::to_string(&expected)?],
                )?;
            }
            let message = tx.query_row(
                "SELECT * FROM queued_messages WHERE id = ?1",
                [id],
                queued_row,
            )?;
            let mut receipt = message.clone();
            receipt.prompt.clear();
            attempt.save(tx, thread, &receipt)?;
            Ok((message, false))
        })
    }
}
