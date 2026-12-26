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
            let id = enqueue_in(tx, thread, prompt, attachments, selection, false, false)?;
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
