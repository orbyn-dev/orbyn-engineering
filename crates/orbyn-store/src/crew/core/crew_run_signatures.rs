//! Stored Ed25519 signature over a finished Crew task's canonical run proof (`docs/crew-run-page.md`).

use rusqlite::{OptionalExtension, params};

use super::Store;
use crate::error::Result;

/// One signed proof record for a Crew task on this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrewRunSignature {
    pub task_id: String,
    pub result_id: String,
    pub digest: String,
    pub signature: String,
    pub public_key: String,
    pub signed_at: String,
}

impl Store {
    /// Stores or replaces the local signature over a finished task's run proof.
    pub fn record_crew_run_signature(&self, sig: &CrewRunSignature) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "INSERT OR REPLACE INTO crew_run_signatures
                 (task_id, result_id, digest, signature, public_key, signed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    sig.task_id,
                    sig.result_id,
                    sig.digest,
                    sig.signature,
                    sig.public_key,
                    sig.signed_at,
                ],
            )?;
            Ok(())
        })
    }

    /// Reads the local signature for a task's run proof, if one was recorded on this device.
    pub fn crew_run_signature(&self, task_id: &str) -> Result<Option<CrewRunSignature>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT task_id, result_id, digest, signature, public_key, signed_at
                 FROM crew_run_signatures
                 WHERE task_id = ?1",
                [task_id],
                |row| {
                    Ok(CrewRunSignature {
                        task_id: row.get(0)?,
                        result_id: row.get(1)?,
                        digest: row.get(2)?,
                        signature: row.get(3)?,
                        public_key: row.get(4)?,
                        signed_at: row.get(5)?,
                    })
                },
            )
            .optional()?)
    }
}
