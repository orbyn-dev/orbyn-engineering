//! Batched thread event insertion and shared cached statement helpers.

use orbyn_contracts::{AgUiEvent, ThreadEvent};
use rusqlite::{ToSql, Transaction, params};

use crate::db::{Appended, index_message};
use crate::error::{CoreError, Result};
use crate::util::now;

pub(crate) const INSERT_EVENT_SQL: &str =
    "INSERT INTO thread_events (thread_id, seq, run_id, ts, event) VALUES (?1, ?2, ?3, ?4, ?5)";
const SEQ_SQL: &str = "UPDATE threads SET next_seq = next_seq + ?2, updated_at = ?3 WHERE id = ?1 RETURNING next_seq - ?2";

pub(crate) fn exec_cached(tx: &Transaction<'_>, sql: &str, p: &[&dyn ToSql]) -> Result<usize> {
    Ok(tx.prepare_cached(sql)?.execute(p)?)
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
    for (i, ev) in evs.iter().enumerate() {
        let (seq, j) = (seq0 + i as i64, serde_json::to_string(ev)?);
        stmt.execute(params![tid, seq, rid, ts, j])?;
        let r = ThreadEvent {
            seq,
            thread_id: tid.into(),
            run_id: rid.map(Into::into),
            ts: ts.clone(),
            event: ev.clone(),
        };
        match &r.event {
            AgUiEvent::TextMessageStart { message_id, role } => {
                index_message(tx, &r, message_id, role, "")?;
            }
            AgUiEvent::TextMessageContent { message_id, delta } => {
                index_message(tx, &r, message_id, "assistant", delta)?;
            }
            _ => {}
        }
        out.push(r);
    }
    if let Some(last) = out.last() {
        app.0.push((tid.into(), last.seq));
    }
    Ok(out)
}
