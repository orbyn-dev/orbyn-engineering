//! Check authorization and record permission changes on the thread patch transaction.

use orbyn_contracts::{AgUiEvent, PermissionMode};
use rusqlite::{Transaction, params};
use serde_json::json;

use super::{audit, notify};
use crate::error::{CoreError, Result};
use crate::{Appended, insert_event};

pub(super) fn check_expected(
    tx: &Transaction<'_>,
    id: &str,
    expected: Option<PermissionMode>,
) -> Result<()> {
    if let Some(mode) = expected {
        let matches: bool = tx.query_row(
            "SELECT permission_mode = ?2 FROM threads WHERE id = ?1",
            params![id, crate::wire_name(mode)?],
            |row| row.get(0),
        )?;
        if !matches {
            return Err(CoreError::Stale(
                "Thread permissions changed. Retry the request.".into(),
            ));
        }
    }
    Ok(())
}

pub(super) fn apply(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    id: &str,
    actor: &str,
    mode: PermissionMode,
) -> Result<()> {
    tx.execute(
        "UPDATE threads SET permission_mode = ?2 WHERE id = ?1",
        params![id, crate::wire_name(mode)?],
    )?;
    audit(
        tx,
        actor,
        "thread.permission_mode",
        id,
        json!({ "mode": mode }),
    )?;
    notify(tx, appended, id, "permission_mode")?;
    // A run copies its mode when it starts, so a change made while one is
    // live applies from the next run; the thread says so.
    let live: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM runs WHERE thread_id = ?1
     AND state IN ('starting', 'running', 'awaiting_approval'))",
        [id],
        |row| row.get(0),
    )?;
    if live {
        insert_event(
            tx,
            appended,
            id,
            None,
            &AgUiEvent::Custom {
                name: "permission.updated".into(),
                value: json!({ "mode": mode, "applies": "next_run" }),
            },
        )?;
    }
    Ok(())
}
