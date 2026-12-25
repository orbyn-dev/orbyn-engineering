//! Only the queue's order changes. The message id owns all payload and run references.

use super::{CoreError, QueuedMessage, Result, Store, params, queued_row};

struct Slot {
    position: i64,
    id: String,
    protected: bool,
}

fn stale() -> CoreError {
    CoreError::Stale("The queue changed. Refresh it and try again.".into())
}

impl Store {
    pub fn list_queue(&self, thread_id: &str) -> Result<Vec<QueuedMessage>> {
        Self::queue_in(&self.reader(), thread_id)
    }

    /// True when `thread_id` has an unheld queued internal Crew note waiting to run.
    pub fn has_queued_crew_note(&self, thread_id: &str) -> Result<bool> {
        Ok(self.reader().query_row(
            "SELECT EXISTS (
                 SELECT 1 FROM queued_messages
                 WHERE thread_id = ?1 AND crew_note != 0 AND held = 0
             )",
            [thread_id],
            |row| row.get(0),
        )?)
    }

    fn queue_in(conn: &rusqlite::Connection, thread_id: &str) -> Result<Vec<QueuedMessage>> {
        let mut statement = conn.prepare_cached(
            "SELECT * FROM queued_messages WHERE thread_id = ?1 ORDER BY urgent DESC, rowid",
        )?;
        let rows = statement.query_map([thread_id], queued_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn reorder_queue(
        &self,
        thread_id: &str,
        id: &str,
        before_id: Option<&str>,
        expected_ids: &[String],
    ) -> Result<Vec<QueuedMessage>> {
        self.commit(|tx, _| {
            // Take the same writer lock and order as admit_next. A dispatch that
            // won the lock first invalidates the caller's complete snapshot.
            let mut query = tx.prepare(
                "SELECT rowid, id, urgent OR held OR crew_note OR preparation_run_id IS NOT NULL
                 FROM queued_messages WHERE thread_id = ?1 ORDER BY urgent DESC, rowid",
            )?;
            let slots = query
                .query_map([thread_id], |row| {
                    Ok(Slot {
                        position: row.get(0)?,
                        id: row.get(1)?,
                        protected: row.get(2)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if slots.iter().map(|s| &s.id).ne(expected_ids) {
                return Err(stale());
            }
            let index = |key: &str| slots.iter().position(|s| s.id == key).ok_or_else(stale);
            let from = index(id)?;
            let before = before_id.map(index).transpose()?.unwrap_or(slots.len());
            let to = if before > from { before - 1 } else { before };
            let affected = &slots[from.min(to)..=from.max(to)];
            if affected.iter().any(|slot| slot.protected) {
                return Err(CoreError::Stale(
                    "Only waiting prompts can move. Held, priority and Crew items stay in place."
                        .into(),
                ));
            }
            if from != to {
                // The queue allocates positive rowids. Park one row at zero
                // while sliding its neighbours into the gap. No other thread's
                // slots are touched, even if its inserts were interleaved.
                let mut update = tx.prepare(
                    "UPDATE queued_messages SET rowid = ?1 WHERE thread_id = ?2 AND id = ?3",
                )?;
                let mut place = |key: &str, position: i64| -> Result<()> {
                    if update.execute(params![position, thread_id, key])? != 1 {
                        return Err(stale());
                    }
                    Ok(())
                };
                place(id, 0)?;
                if from < to {
                    for pair in affected.windows(2) {
                        place(&pair[1].id, pair[0].position)?;
                    }
                } else {
                    for pair in affected.windows(2).rev() {
                        place(&pair[0].id, pair[1].position)?;
                    }
                }
                place(id, slots[to].position)?;
            }
            Self::queue_in(tx, thread_id)
        })
    }
}
