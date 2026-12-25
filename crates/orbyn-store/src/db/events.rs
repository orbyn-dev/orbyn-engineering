//! Reserve contiguous sequence numbers inside the caller's transaction.
use super::{AgUiEvent, Appended, Result, ThreadEvent, Transaction, now, params};

pub(crate) fn insert_event(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    thread_id: &str,
    run_id: Option<&str>,
    event: &AgUiEvent,
) -> Result<ThreadEvent> {
    let seq = reserve(tx, thread_id, 1)?;
    insert_at(tx, appended, thread_id, run_id, seq, event)
}

fn reserve(tx: &Transaction<'_>, thread_id: &str, count: i64) -> Result<i64> {
    Ok(tx
        .prepare_cached(
            "UPDATE threads SET next_seq = next_seq + ?3, updated_at = ?2 WHERE id = ?1
         RETURNING next_seq - ?3",
        )?
        .query_row(params![thread_id, now(), count], |row| row.get(0))?)
}

pub(crate) fn insert_events(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    thread_id: &str,
    run_id: &str,
    events: &[AgUiEvent],
) -> Result<Vec<ThreadEvent>> {
    let count = i64::try_from(events.len())
        .map_err(|_| super::CoreError::Invalid("too many events".into()))?;
    let first = reserve(tx, thread_id, count)?;
    (first..)
        .zip(events)
        .map(|(seq, event)| insert_at(tx, appended, thread_id, Some(run_id), seq, event))
        .collect()
}

fn insert_at(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    thread_id: &str,
    run_id: Option<&str>,
    seq: i64,
    event: &AgUiEvent,
) -> Result<ThreadEvent> {
    let record = ThreadEvent {
        seq,
        thread_id: thread_id.to_owned(),
        run_id: run_id.map(str::to_owned),
        ts: now(),
        event: event.clone(),
    };
    tx.prepare_cached(
        "INSERT INTO thread_events (thread_id, seq, run_id, ts, event)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?
    .execute(params![
        record.thread_id,
        record.seq,
        record.run_id,
        record.ts,
        serde_json::to_string(event)?
    ])?;
    match event {
        AgUiEvent::TextMessageStart { message_id, role } => {
            index_message(tx, &record, message_id, role, "")?;
        }
        AgUiEvent::TextMessageContent { message_id, delta } => {
            index_message(tx, &record, message_id, "assistant", delta)?;
        }
        _ => {}
    }
    appended.0.push((thread_id.to_owned(), seq));
    Ok(record)
}

/// Keeps the whole text of a message beside the log, for search.
fn index_message(
    tx: &Transaction<'_>,
    record: &ThreadEvent,
    message_id: &str,
    role: &str,
    text: &str,
) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO thread_messages (thread_id, run_key, message_id, seq, role, ts, text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (thread_id, run_key, message_id)
         DO UPDATE SET text = text || excluded.text",
    )?
    .execute(params![
        record.thread_id,
        record.run_id.as_deref().unwrap_or(""),
        message_id,
        record.seq,
        role,
        record.ts,
        text
    ])?;
    Ok(())
}
