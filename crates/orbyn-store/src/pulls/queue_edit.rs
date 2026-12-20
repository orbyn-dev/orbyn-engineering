//! CAS-guarded queued-message edits and removals.

use orbyn_contracts::QueuedMessage;
use rusqlite::{OptionalExtension, params};

use super::queue::queued_row;
use crate::Store;
use crate::error::{CoreError, Result};

impl Store {
    pub fn edit_queued(&self, id: &str, prompt: &str) -> Result<QueuedMessage> {
        self.edit_queued_expected(id, prompt, None)
    }

    pub fn edit_queued_expected(
        &self,
        id: &str,
        prompt: &str,
        expected_prompt: Option<&str>,
    ) -> Result<QueuedMessage> {
        self.commit(|tx, _| {
            // Dispatch can consume the row as soon as this transaction commits.
            if let Some(expected) = expected_prompt {
                if let Some(row) = tx
                    .query_row(
                        "UPDATE queued_messages SET prompt = ?2 WHERE id = ?1 AND prompt = ?3 RETURNING *",
                        params![id, prompt, expected],
                        queued_row,
                    )
                    .optional()?
                {
                    return Ok(row);
                }
                let exists = tx
                    .query_row("SELECT 1 FROM queued_messages WHERE id = ?1", [id], |_| {
                        Ok(())
                    })
                    .optional()?
                    .is_some();
                return Err(if exists {
                    CoreError::Stale(
                        "That queued message changed in another window. Reload before saving."
                            .into(),
                    )
                } else {
                    CoreError::NotFound("queued message".into())
                });
            }
            tx.query_row(
                "UPDATE queued_messages SET prompt = ?2 WHERE id = ?1 RETURNING *",
                params![id, prompt],
                queued_row,
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("queued message".into()))
        })
    }

    pub fn remove_queued(&self, id: &str) -> Result<()> {
        self.remove_queued_expected_sha256(id, None)
    }

    pub fn remove_queued_expected_sha256(
        &self,
        id: &str,
        expected_sha256: Option<&str>,
    ) -> Result<()> {
        self.commit(|tx, _| {
            if let Some(expected_hex) = expected_sha256 {
                let Some(prompt) = tx
                    .query_row(
                        "SELECT prompt FROM queued_messages WHERE id = ?1",
                        [id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                else {
                    return Err(CoreError::NotFound("queued message".into()));
                };
                if crate::util::sha256_hex(prompt.as_bytes()) != expected_hex {
                    return Err(CoreError::Stale(
                        "That queued message changed before it could be removed.".into(),
                    ));
                }
            }
            let changed = tx.execute("DELETE FROM queued_messages WHERE id = ?1", [id])?;
            if changed == 0 {
                return Err(CoreError::NotFound("queued message".into()));
            }
            Ok(())
        })
    }
}
