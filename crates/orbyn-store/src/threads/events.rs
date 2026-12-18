//! Filtered and paged thread-event reads used by recovery decisions. Kept beside the other
//! thread reads so a long thread never has to be loaded through a fixed first-5,000-events
//! prefix; no schema or table is added.

use orbyn_contracts::ThreadEvent;
use rusqlite::params;

use crate::error::Result;
use crate::{Store, event_row};

impl Store {
    /// One run's events in `seq` order, after `after` and at most `limit` (paged). Used by
    /// recovery decisions so a long thread's earlier events cannot hide the current run's
    /// actions or compaction; reads only the run's rows, never a fixed thread prefix.
    pub fn run_events_after(
        &self,
        thread_id: &str,
        run_id: &str,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ThreadEvent>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT thread_id, seq, run_id, ts, event FROM thread_events
             WHERE thread_id = ?1 AND run_id = ?2 AND seq > ?3 ORDER BY seq LIMIT ?4",
        )?;
        let rows = statement.query_map(params![thread_id, run_id, after, limit], event_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Custom events called `name` on one thread in `seq` order, after `after` and at most
    /// `limit` (paged). Recovery counters and episodes use it instead of an ascending thread
    /// prefix, so records beyond the first 5,000 events stay visible.
    pub fn custom_events_after(
        &self,
        thread_id: &str,
        name: &str,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ThreadEvent>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT thread_id, seq, run_id, ts, event FROM thread_events
             WHERE thread_id = ?1 AND seq > ?2 AND json_extract(event, '$.name') = ?3
             ORDER BY seq LIMIT ?4",
        )?;
        let rows = statement.query_map(params![thread_id, after, name, limit], event_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
