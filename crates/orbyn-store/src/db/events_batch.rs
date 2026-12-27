//! Batched thread event insertion and atomic usage-plus-event write helpers.

use std::collections::HashMap;

use orbyn_contracts::{AgUiEvent, ThreadEvent, ThreadUsage};
use rusqlite::{ToSql, Transaction, params};

use crate::db::{Appended, index_message};
use crate::error::{CoreError, Result};
use crate::insert_event;
use crate::util::now;

pub(crate) const INSERT_EVENT_SQL: &str =
    "INSERT INTO thread_events (thread_id, seq, run_id, ts, event) VALUES (?1, ?2, ?3, ?4, ?5)";
const SEQ_SQL: &str = "UPDATE threads SET next_seq = next_seq + ?2, updated_at = ?3 WHERE id = ?1 RETURNING next_seq - ?2";

#[derive(Clone, Default)]
pub struct UsageSnapshotWrite<'a> {
    pub thread_usage: Option<&'a ThreadUsage>,
    pub run_usage: Option<&'a ThreadUsage>,
    pub event: Option<&'a AgUiEvent>,
    pub clear_run_usage_if: Option<fn(&ThreadUsage) -> bool>,
}
impl UsageSnapshotWrite<'_> {
    pub(crate) fn is_noop(&self) -> bool {
        let u = self.thread_usage.is_none() && self.run_usage.is_none();
        u && self.event.is_none() && self.clear_run_usage_if.is_none()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UsageLedgerWrite {
    #[default]
    Skipped,
    Inserted,
    Duplicate,
    Failed,
}

pub(crate) fn exec_cached(tx: &Transaction<'_>, sql: &str, p: &[&dyn ToSql]) -> Result<usize> {
    Ok(tx.prepare_cached(sql)?.execute(p)?)
}

pub(crate) fn exec_if_valid(
    tx: &Transaction<'_>,
    ok: Result<()>,
    sql: &str,
    p: &[&dyn ToSql],
) -> Result<usize> {
    ok?;
    exec_cached(tx, sql, p)
}

pub(crate) fn insert_events_batch(
    tx: &Transaction<'_>,
    app: &mut Appended,
    tid: &str,
    rid: Option<&str>,
    evs: &[AgUiEvent],
) -> Result<Vec<ThreadEvent>> {
    if evs.is_empty() {
        return Ok(Vec::new());
    }
    let n = i64::try_from(evs.len()).map_err(|_| CoreError::Invalid("batch too large".into()))?;
    let ts = now();
    let seq0: i64 = tx
        .prepare_cached(SEQ_SQL)?
        .query_row(params![tid, n, ts], |r| r.get(0))?;
    let mut stmt = tx.prepare_cached(INSERT_EVENT_SQL)?;
    let mut out = Vec::with_capacity(evs.len());
    // Coalesce per-message text upserts so `thread_messages` + FTS5 triggers run once per
    // distinct `message_id` in the batch while preserving first-seen `(seq, role, ts)`.
    let mut pending: Vec<(&str, usize, &str, String)> = Vec::new();
    let mut pending_idx: HashMap<&str, usize> = HashMap::new();
    for (i, ev) in evs.iter().enumerate() {
        let (seq, j) = (seq0 + i as i64, serde_json::to_string(ev)?);
        stmt.execute(params![tid, seq, rid, ts, j])?;
        let (thread_id, run_id, ts, event) =
            (tid.into(), rid.map(Into::into), ts.clone(), ev.clone());
        let r = ThreadEvent {
            seq,
            thread_id,
            run_id,
            ts,
            event,
        };
        let piece = match ev {
            AgUiEvent::TextMessageStart { message_id, role } => {
                Some((message_id.as_str(), role.as_str(), ""))
            }
            AgUiEvent::TextMessageContent { message_id, delta } => {
                Some((message_id.as_str(), "assistant", delta.as_str()))
            }
            _ => None,
        };
        if let Some((mid, role, delta)) = piece {
            if let Some(&slot) = pending_idx.get(mid) {
                pending[slot].3.push_str(delta);
            } else {
                pending_idx.insert(mid, pending.len());
                pending.push((mid, out.len(), role, delta.to_owned()));
            }
        }
        out.push(r);
    }
    for (mid, rec_idx, role, text) in pending {
        index_message(tx, &out[rec_idx], mid, role, &text)?;
    }
    if let Some(last) = out.last() {
        app.0.push((tid.into(), last.seq));
    }
    Ok(out)
}

/// A model switch emits a runless null usage marker in the selection transaction.
/// Compare sequence numbers under this same writer lock. Checking model names
/// alone misses profile changes and A -> B -> A while A is still running.
pub(crate) fn occupancy_retired(tx: &Transaction<'_>, tid: &str, rid: &str) -> Result<bool> {
    Ok(tx
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM thread_events INDEXED BY thread_events_by_thread_run
             WHERE thread_id=?1 AND run_id IS NULL
               AND seq > (SELECT MIN(seq) FROM thread_events WHERE thread_id=?1 AND run_id=?2)
               AND json_valid(event) AND json_extract(event,'$.name')='usage'
               AND json_type(event,'$.value')='null')",
        )?
        .query_row(params![tid, rid], |r| r.get(0))?)
}

pub(crate) fn apply_usage(
    tx: &Transaction<'_>,
    app: &mut Appended,
    tid: &str,
    rid: &str,
    s: &UsageSnapshotWrite<'_>,
) -> Result<Option<ThreadEvent>> {
    let retired =
        (s.thread_usage.is_some() || s.event.is_some()) && occupancy_retired(tx, tid, rid)?;
    for (opt, sql, id) in [
        (
            s.thread_usage.filter(|_| !retired),
            "UPDATE threads SET usage = ?2 WHERE id = ?1",
            tid,
        ),
        (s.run_usage, "UPDATE runs SET usage = ?2 WHERE id = ?1", rid),
    ] {
        if let Some(u) = opt {
            let j = serde_json::to_string(u)?;
            exec_if_valid(tx, Ok(()), sql, params![id, j])?;
        }
    }
    if let Some(matches) = s.clear_run_usage_if {
        let mut q = tx.prepare_cached("SELECT usage FROM runs WHERE id = ?1")?;
        if let Some(t) = q.query_row([rid], |r| r.get::<_, Option<String>>(0))?
            && matches(&serde_json::from_str(&t)?)
        {
            exec_if_valid(
                tx,
                Ok(()),
                "UPDATE runs SET usage = NULL WHERE id = ?1",
                params![rid],
            )?;
        }
    }
    s.event
        .filter(|_| !retired)
        .map(|e| insert_event(tx, app, tid, Some(rid), e))
        .transpose()
}
