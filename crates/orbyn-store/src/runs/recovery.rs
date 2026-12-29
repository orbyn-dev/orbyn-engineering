//! Startup recovery for orphaned runs left active by a dead process.

use std::collections::BTreeSet;

use orbyn_contracts::{AgUiEvent, RunState};
use rusqlite::{OptionalExtension, Transaction, params};

use super::close::close_run;
use super::harness_receipts::{HarnessReceiptState, reconcile_interrupted_in_tx};
use crate::error::Result;
use crate::util::{new_id, now};
use crate::{ACTIVE_STATES, Appended, Store, insert_event, wire_name};

/// What startup recovery changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Recovery {
    pub interrupted_runs: usize,
    pub expired_approvals: usize,
    /// Someone had already pressed stop, so these ended cancelled.
    pub stopped_runs: usize,
    /// Admitted runs whose message never reached an engine, now back in the queue.
    pub returned_messages: usize,
    /// Threads whose run a dead process left mid-work.
    pub interrupted_threads: Vec<String>,
    /// Threads whose interrupted run had an open tool call with uncertain side effects.
    pub uncertain_threads: BTreeSet<String>,
}

impl Store {
    /// Fences every run a dead process owned. Called once at startup, before
    /// this process admits anything.
    pub fn recover(&self) -> Result<Recovery> {
        self.commit(|tx, appended| {
            let mut statement = tx.prepare(&format!(
                "SELECT id, thread_id, state, stop_requested FROM runs
                 WHERE state IN {} AND owner_epoch <> ?1",
                ACTIVE_STATES
            ))?;
            let orphans = statement
                .query_map([&self.epoch], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, bool>(3)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            drop(statement);
            let mut recovery = Recovery::default();
            for (run_id, thread_id, state, stopped) in orphans {
                let mut uncertain = close_open_tools(tx, appended, &run_id, &thread_id)?;
                let reconciled_receipts = reconcile_interrupted_in_tx(tx, &run_id)?;
                if reconciled_receipts
                    .iter()
                    .any(|receipt| receipt.state == HarnessReceiptState::Unknown)
                {
                    uncertain = true;
                }
                let preparation: Option<String> = tx
                    .query_row(
                        "SELECT name FROM thread_setup WHERE thread_id = ?1 AND run_id = ?2 AND (status = 'preparing' OR (status = 'running' AND wait_for_exit = 1))",
                        params![thread_id, run_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                let preparation = preparation.filter(|_| !stopped);
                if preparation.is_some() {
                    tx.execute(
                        "UPDATE thread_setup SET owner_epoch = ?2, status = 'failed', exit_code = NULL WHERE thread_id = ?1",
                        params![thread_id, self.epoch],
                    )?;
                }
                let unsent =
                    !stopped && preparation.is_none() && state == wire_name(RunState::Admitted)?;
                let preparation_message =
                    preparation.map(|name| format!("Setup script {name} did not finish successfully."));
                let (to, message) = match (stopped, unsent) {
                    (true, _) => (RunState::Cancelled, None),
                    (_, true) => (
                        RunState::Interrupted,
                        Some("Orbyn stopped before this message reached the engine."),
                    ),
                    _ => (
                        RunState::Interrupted,
                        Some("Orbyn stopped while this run was active."),
                    ),
                };
                let (to, message) = if let Some(message) = preparation_message.as_deref() {
                    (RunState::Failed, Some(message))
                } else {
                    (to, message)
                };
                let (_, expired) = close_run(
                    tx,
                    appended,
                    &run_id,
                    &thread_id,
                    to,
                    message,
                    None,
                    "system:recovery",
                )?;
                if stopped {
                    recovery.stopped_runs += 1;
                } else {
                    recovery.interrupted_runs += 1;
                    if !unsent {
                        recovery.interrupted_threads.push(thread_id.clone());
                        if uncertain {
                            recovery.uncertain_threads.insert(thread_id.clone());
                        }
                    }
                }
                recovery.expired_approvals += expired.len();
                if unsent && return_message(tx, &run_id, &thread_id)? {
                    recovery.returned_messages += 1;
                }
            }
            Ok(recovery)
        })
    }
}

/// Every event a run logged, oldest first.
fn events_of_run(tx: &Transaction<'_>, run_id: &str) -> Result<Vec<AgUiEvent>> {
    let mut statement =
        tx.prepare("SELECT event FROM thread_events WHERE run_id = ?1 ORDER BY seq")?;
    let rows = statement.query_map([run_id], |row| row.get::<_, String>(0))?;
    let mut events = Vec::new();
    for text in rows {
        events.push(serde_json::from_str(&text?)?);
    }
    Ok(events)
}

/// Returns true when a tool name is known to be purely read-only.
fn is_read_only_tool(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "read"
            | "read_file"
            | "view_file"
            | "view_file_outline"
            | "view_code_item"
            | "get_file"
            | "glob"
            | "grep"
            | "grep_search"
            | "find_by_name"
            | "list_dir"
            | "ls"
            | "search"
            | "web_search"
            | "fetch"
            | "web_fetch"
    )
}

/// A tool the dead process left open would show as running forever.
/// Returns `true` if any tool call lacking a `ToolCallResult` had uncertain (non-read-only) side effects.
fn close_open_tools(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    run_id: &str,
    thread_id: &str,
) -> Result<bool> {
    let mut open: Vec<(String, String, bool)> = Vec::new();
    for event in events_of_run(tx, run_id)? {
        match event {
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
                ..
            } => open.push((tool_call_id, tool_call_name, false)),
            AgUiEvent::ToolCallEnd { tool_call_id } => {
                for (id, _, ended) in &mut open {
                    if *id == tool_call_id {
                        *ended = true;
                    }
                }
            }
            AgUiEvent::ToolCallResult { tool_call_id, .. } => {
                open.retain(|(id, _, _)| *id != tool_call_id);
            }
            _ => {}
        }
    }
    let uncertain = open.iter().any(|(_, name, _)| !is_read_only_tool(name));
    for (tool_call_id, _, ended) in open {
        if !ended {
            insert_event(
                tx,
                appended,
                thread_id,
                Some(run_id),
                &AgUiEvent::ToolCallEnd {
                    tool_call_id: tool_call_id.clone(),
                },
            )?;
        }
        insert_event(
            tx,
            appended,
            thread_id,
            Some(run_id),
            &AgUiEvent::ToolCallResult {
                message_id: new_id(),
                tool_call_id,
                content: "Interrupted before a result.".to_owned(),
                role: Some("tool".to_owned()),
            },
        )?;
    }
    Ok(uncertain)
}

/// Puts a message that never reached an engine back at the front of a held queue, so
/// what was typed is neither lost nor sent again without someone choosing to. Its
/// admitted input and reviewed mode follow the prompt to its new queue row.
fn return_message(tx: &Transaction<'_>, run_id: &str, thread_id: &str) -> Result<bool> {
    let wanted = format!("{run_id}:prompt");
    let prompt = events_of_run(tx, run_id)?
        .into_iter()
        .find_map(|event| match event {
            AgUiEvent::TextMessageContent { message_id, delta } if message_id == wanted => {
                Some(delta)
            }
            _ => None,
        });
    let Some(prompt) = prompt else {
        return Ok(false);
    };
    tx.execute(
        "INSERT INTO queued_messages (id, thread_id, prompt, attachment_ids, held, urgent, created_at, expected_mode)
         SELECT ?1, thread_id, ?3, COALESCE(admitted_attachment_ids, '[]'), 1, 1, ?4, expected_mode
         FROM runs WHERE id = ?5 AND thread_id = ?2",
        params![new_id(), thread_id, prompt, now(), run_id],
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use crate::{
        Admission, ChannelMode, SendAttempt, Store,
        error::CoreError,
        tests::{fixture, seed_attachment},
    };
    use orbyn_contracts::CrewThreadMode;

    #[test]
    fn recovered_admissions_keep_their_audience_and_ordered_inputs() {
        let f = fixture();
        let ids = ["second".to_string(), "first".to_string()];
        for id in &ids {
            seed_attachment(&f.store, &f.thread, id);
        }
        let key = SendAttempt::new("recover", "runs", &("ask", &ids))
            .unwrap()
            .expecting(CrewThreadMode::Solo, ChannelMode::default())
            .unwrap();
        f.store
            .admit_prepared_once(
                Admission {
                    thread_id: &f.thread,
                    prompt: "ask",
                    actor: "user",
                },
                &ids,
                None,
                Some(&key),
            )
            .unwrap();
        drop(f.store);
        let db = Store::open(&f.path, "next").unwrap();
        assert_eq!(db.recover().unwrap().returned_messages, 1);
        let queue = db.list_queue(&f.thread).unwrap();
        assert!(queue[0].held);
        assert_eq!(queue[0].attachment_ids, ids);
        db.set_crew_thread_mode(&f.thread, CrewThreadMode::Team)
            .unwrap();
        db.release_queue(&f.thread).unwrap();
        assert!(matches!(
            db.admit_next(&f.thread, "user"),
            Err(CoreError::Stale(_))
        ));
        db.set_crew_thread_mode(&f.thread, CrewThreadMode::Solo)
            .unwrap();
        let (_, message) = db.admit_next(&f.thread, "user").unwrap().unwrap();
        assert_eq!(message.attachment_ids, ids);
        assert_eq!(
            db.active_run_mode(&f.thread).unwrap(),
            Some(CrewThreadMode::Solo)
        );
    }
}
