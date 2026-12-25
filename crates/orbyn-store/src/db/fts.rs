//! Resumable indexing for databases upgraded with existing message history.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::{
    Connection, OptionalExtension, TransactionBehavior, functions::FunctionFlags, params,
};

use crate::error::Result;

const CHUNK: usize = 256;

pub(super) fn register(conn: &Connection) -> Result<()> {
    // Use the same Unicode lowercasing as the final Rust substring check.
    conn.create_scalar_function(
        "orbyn_search_lower",
        1,
        FunctionFlags::SQLITE_UTF8
            | FunctionFlags::SQLITE_DETERMINISTIC
            | FunctionFlags::SQLITE_INNOCUOUS,
        |ctx| Ok(ctx.get::<String>(0)?.to_lowercase().replace('\0', " ")),
    )?;
    Ok(())
}

/// Quote a literal substring so FTS operators and punctuation are ordinary text.
pub(crate) fn phrase(word: &str) -> Option<String> {
    (word.chars().nth(2).is_some() && !word.contains('\0'))
        .then(|| format!("\"{}\"", word.replace('"', "\"\"")))
}

pub(crate) fn pending(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM message_search_progress)",
        [],
        |row| row.get(0),
    )?)
}

pub(super) fn writer(conn: Connection) -> Result<Arc<Mutex<Connection>>> {
    let needs_index = pending(&conn)?;
    let writer = Arc::new(Mutex::new(conn));
    if needs_index {
        let weak = Arc::downgrade(&writer);
        if let Err(error) = std::thread::Builder::new()
            .name("message-index".into())
            .spawn(move || {
                while let Some(writer) = weak.upgrade() {
                    let result = step(
                        &mut writer
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner),
                    );
                    drop(writer);
                    match result {
                        Ok(false) => break,
                        Ok(true) => std::thread::sleep(Duration::from_millis(1)),
                        Err(error) => {
                            tracing::warn!(%error, "message indexing paused until next open");
                            break;
                        }
                    }
                }
            })
        {
            tracing::warn!(%error, "message indexing unavailable until next open");
        }
    }
    Ok(writer)
}

// Commit the cursor with its rows. Writes ahead of the cursor are already
// indexed by the live triggers, so ignore those keys without reindexing.
fn step(conn: &mut Connection) -> Result<bool> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let key = |row: &rusqlite::Row<'_>| -> rusqlite::Result<[String; 3]> {
        Ok([row.get(0)?, row.get(1)?, row.get(2)?])
    };
    let Some([thread, run, message]) = tx
        .query_row(
            "SELECT thread_id, run_key, message_id FROM message_search_progress",
            [],
            key,
        )
        .optional()?
    else {
        return Ok(false);
    };
    let mut last = None;
    let mut count = 0;
    {
        // Binding each component allows SQLite to seek to the entire key
        // even when a single thread spans hundreds of chunks.
        let mut query = tx.prepare_cached(
            "SELECT thread_id, run_key, message_id FROM thread_messages
             WHERE (thread_id, run_key, message_id) > (?1, ?2, ?3)
             ORDER BY thread_id, run_key, message_id LIMIT ?4",
        )?;
        let mut insert = tx.prepare_cached(
            "INSERT OR IGNORE INTO message_keys(thread_id, run_key, message_id) VALUES (?1, ?2, ?3)",
        )?;
        for row in query.query_map(params![thread, run, message, CHUNK], key)? {
            let row = row?;
            insert.execute(row.each_ref())?;
            last = Some(row);
            count += 1;
        }
    }
    if let Some(key) = last.filter(|_| count == CHUNK) {
        tx.execute(
            "UPDATE message_search_progress SET thread_id=?1, run_key=?2, message_id=?3",
            key,
        )?;
    } else {
        tx.execute("DELETE FROM message_search_progress", [])?;
    }
    tx.commit()?;
    Ok(count == CHUNK)
}

#[cfg(test)]
mod tests;
