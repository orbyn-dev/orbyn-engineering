//! Inspector item persistence for runs and threads.

use orbyn_contracts::ThreadItemRecord;
use rusqlite::{OptionalExtension, params};

use super::lifecycle::guard_active;
use crate::error::{CoreError, Result};
use crate::store::{Store, parse_json};
use crate::util::now;
use crate::util::primitives::run_types::ItemRecord;

impl Store {
    /// Keeps an engine item for the inspector. Later reports replace earlier ones.
    pub fn record_item(&self, run_id: &str, item: &ItemRecord) -> Result<()> {
        self.commit(|tx, _| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            tx.execute(
                "INSERT INTO thread_items (thread_id, item_id, run_id, kind, raw, exit_code, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (thread_id, item_id) DO UPDATE SET run_id = excluded.run_id,
                    kind = excluded.kind, raw = excluded.raw, exit_code = excluded.exit_code,
                    updated_at = excluded.updated_at",
                params![
                    guard.thread_id,
                    item.id,
                    run_id,
                    item.kind,
                    item.raw.to_string(),
                    item.exit_code,
                    now()
                ],
            )?;
            Ok(())
        })
    }

    pub fn items(&self, thread_id: &str, limit: u32) -> Result<Vec<ThreadItemRecord>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT * FROM thread_items WHERE thread_id = ?1 ORDER BY updated_at DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![thread_id, limit.min(1000)], item_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The raw items of one run, oldest first.
    pub fn run_items(&self, thread_id: &str, run_id: &str) -> Result<Vec<ThreadItemRecord>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT * FROM thread_items WHERE thread_id = ?1 AND run_id = ?2 ORDER BY updated_at, item_id",
        )?;
        let rows = statement.query_map([thread_id, run_id], item_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn item(&self, thread_id: &str, item_id: &str) -> Result<ThreadItemRecord> {
        self.reader()
            .query_row(
                "SELECT * FROM thread_items WHERE thread_id = ?1 AND item_id = ?2",
                [thread_id, item_id],
                item_row,
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("item".into()))
    }
}

fn item_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ThreadItemRecord> {
    let raw: String = row.get("raw")?;
    Ok(ThreadItemRecord {
        item_id: row.get("item_id")?,
        run_id: row.get("run_id")?,
        kind: row.get("kind")?,
        raw: parse_json(4, &raw)?,
        exit_code: row.get("exit_code")?,
        updated_at: row.get("updated_at")?,
    })
}
