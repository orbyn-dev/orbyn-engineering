//! The daily digest's device notification at rest (KC10, migration 98): one claim per local day, and the items a window
//! announced since the last claim, so the digest can say how many things waited and how many are still open. Ids, enums and
//! times only; nothing here touches a task, a merge or a run.

use rusqlite::params;

use super::Store;
use crate::error::Result;

impl Store {
    /// Claims one local day for the digest notification: true for the first caller, false for every later one. One statement,
    /// so two windows asking at once are told apart by the database.
    pub fn claim_crew_digest_day(&self, day: i64, now: i64) -> Result<bool> {
        self.commit(|tx, _| {
            Ok(tx.execute(
                "INSERT OR IGNORE INTO crew_digest_claims (day, claimed_unix) VALUES (?1, ?2)",
                params![day, now],
            )? == 1)
        })
    }

    /// When the digest was last claimed, if ever.
    pub fn crew_digest_last_claim(&self) -> Result<Option<i64>> {
        Ok(self.reader().query_row(
            "SELECT MAX(claimed_unix) FROM crew_digest_claims",
            [],
            |row| row.get(0),
        )?)
    }

    /// The items announced after `unix`, each as its kind word, id and the `since` it was announced at.
    pub fn crew_needs_you_noticed_since(&self, unix: i64) -> Result<Vec<(String, String, String)>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT kind, id, since FROM crew_needs_you_notified WHERE notified_unix > ?1 ORDER BY notified_unix, kind, id",
        )?;
        let rows =
            statement.query_map([unix], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}
