//! Terminal run transitions and pending approval expiration.

use orbyn_contracts::{AgUiEvent, Approval, ApprovalState, Run, RunState};
use rusqlite::{Transaction, params};
use serde_json::{Value, json};

use super::RUN_COLUMNS;
use super::lifecycle::guard_active;
use crate::approvals::{activity_event, add_run_wait, approval_row};
use crate::error::{CoreError, Result};
use crate::util::now;
use crate::{Appended, AuditRecord, Store, insert_audit, insert_event, run_row, wire_name};

fn clear_handoff_for_run(tx: &Transaction<'_>, thread_id: &str, run: &str) -> Result<()> {
    let cleared = tx.execute(
        "UPDATE threads SET handoff = NULL WHERE id = ?1 AND engine = (SELECT engine FROM runs WHERE id = ?2)",
        params![thread_id, run],
    )?;
    if cleared > 0 {
        tx.execute(
            "UPDATE context_handoffs
             SET status = 'consumed', consumed_at = ?3, consumed_by_run_id = ?2
             WHERE thread_id = ?1 AND status = 'ready'",
            params![thread_id, run, now()],
        )?;
    }
    tx.execute(
        "UPDATE runs SET preparation_handoff = NULL WHERE id = ?1",
        [run],
    )?;
    Ok(())
}

impl Store {
    /// Ends a run. Pending approvals expire in the same transaction, so there is
    /// no instant at which a decision can land on a finished run.
    pub fn finish_run(
        &self,
        run_id: &str,
        to: RunState,
        error: Option<&str>,
    ) -> Result<(Run, Vec<Approval>)> {
        self.finish_run_with_sign_in(run_id, to, error, None)
    }

    /// The failure note is committed with the terminal result: sign-in guidance
    /// and the stable code the outcome carries. It is omitted when a saved stop
    /// makes that result cancellation instead.
    pub fn finish_run_with_sign_in(
        &self,
        run_id: &str,
        to: RunState,
        error: Option<&str>,
        failure_note: Option<&Value>,
    ) -> Result<(Run, Vec<Approval>)> {
        self.run_changed(self.finish_run_unannounced(run_id, to, error, failure_note))
    }

    fn finish_run_unannounced(
        &self,
        run_id: &str,
        to: RunState,
        error: Option<&str>,
        failure_note: Option<&Value>,
    ) -> Result<(Run, Vec<Approval>)> {
        if !matches!(
            to,
            RunState::Completed | RunState::Failed | RunState::Cancelled
        ) {
            return Err(CoreError::InvalidTransition {
                from: "active".into(),
                to: wire_name(to)?,
            });
        }
        self.commit(|tx, appended| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            let failure_code = failure_note
                .and_then(|note| note.get("code"))
                .and_then(Value::as_str);
            let stopped: bool = tx.query_row(
                "SELECT stop_requested FROM runs WHERE id = ?1",
                [run_id],
                |row| row.get(0),
            )?;
            // The same writer orders stop acceptance and terminal commit. A
            // startup error or completed engine cannot overwrite an accepted stop.
            let (to, error) = if stopped {
                (RunState::Cancelled, None)
            } else {
                (to, error)
            };
            if to == RunState::Completed {
                clear_handoff_for_run(tx, &guard.thread_id, run_id)?;
            }
            if to == RunState::Failed
                && let Some(note) = failure_note
                && note.get("command").is_some()
            {
                let mut value = note.clone();
                if let Some(obj) = value.as_object_mut()
                    && !obj.contains_key("engine")
                    && let Ok(engine) = tx.query_row::<String, _, _>(
                        "SELECT engine FROM runs WHERE id = ?1",
                        [run_id],
                        |row| row.get(0),
                    )
                {
                    let is_bundled = engine == "deepseek" || engine.starts_with("deepseek:");
                    obj.entry("bundled").or_insert_with(|| json!(is_bundled));
                    obj.insert("engine".into(), json!(engine));
                }
                insert_event(
                    tx,
                    appended,
                    &guard.thread_id,
                    Some(run_id),
                    &AgUiEvent::Custom {
                        name: "engine.sign_in_required".into(),
                        value,
                    },
                )?;
            }
            close_run(
                tx,
                appended,
                run_id,
                &guard.thread_id,
                to,
                error,
                failure_code,
                "system:run",
            )
        })
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "the terminal record is built from the run's own identity and outcome; a struct would only rename them"
)]
pub(super) fn close_run(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    run_id: &str,
    thread_id: &str,
    to: RunState,
    error: Option<&str>,
    code: Option<&str>,
    actor: &str,
) -> Result<(Run, Vec<Approval>)> {
    let target = wire_name(to)?;
    let updated = tx.execute(
        &format!(
            "UPDATE runs SET state = ?2, error = ?3, ended_at = ?4 WHERE id = ?1 AND state IN {}",
            crate::ACTIVE_STATES
        ),
        params![run_id, target, error, now()],
    )?;
    if updated == 0 {
        return Err(CoreError::RunClosed);
    }
    let expired = expire_pending(tx, appended, run_id, thread_id, actor)?;
    crate::questions::expire_questions(tx, appended, run_id, actor)?;
    // A stop, failure or crash keeps queued work from starting on its own, except
    // a message whose send-now caused the stop.
    if to != RunState::Completed {
        let preparation =
            to == RunState::Failed && crate::setup::owns_failure(tx, thread_id, run_id)?;
        tx.execute(
            "UPDATE queued_messages SET preparation_run_id = CASE WHEN ?2 AND held = 0 THEN ?3 WHEN ?2 THEN preparation_run_id ELSE NULL END, held = 1 WHERE thread_id = ?1 AND urgent = 0",
            params![thread_id, preparation, run_id],
        )?;
    }
    // An answer or a failure ends a snooze early.
    crate::threads::wake_early(tx, thread_id)?;
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: "run.finish".into(),
            target,
            decision: None,
            source: "system".into(),
            thread_id: Some(thread_id.to_owned()),
            run_id: Some(run_id.to_owned()),
            detail: error.map_or(Value::Null, |message| json!({ "error": message })),
        },
    )?;
    crate::crew_goal::finish_planning(tx, run_id, to == RunState::Cancelled)?;
    let event = match to {
        RunState::Completed => AgUiEvent::RunFinished {
            thread_id: thread_id.to_owned(),
            run_id: run_id.to_owned(),
            outcome: Some(json!({ "type": "success" })),
        },
        RunState::Cancelled => AgUiEvent::RunFinished {
            thread_id: thread_id.to_owned(),
            run_id: run_id.to_owned(),
            outcome: Some(json!({ "type": "cancelled" })),
        },
        RunState::Interrupted => AgUiEvent::RunError {
            message: error.unwrap_or("Run interrupted.").to_owned(),
            code: Some("interrupted".into()),
        },
        _ => AgUiEvent::RunError {
            message: error.unwrap_or("The engine failed.").to_owned(),
            code: Some(
                if crate::setup::owns_failure(tx, thread_id, run_id)? {
                    let captured: bool = tx.query_row(
                        "SELECT script IS NOT NULL AND run_id = ?2 FROM thread_setup WHERE thread_id = ?1",
                        params![thread_id, run_id],
                        |row| row.get(0),
                    )?;
                    if captured {
                        "workspace_preparation_failed"
                    } else {
                        "workspace_preparation_unavailable"
                    }
                } else {
                    code.unwrap_or("engine_failed")
                }
                .into(),
            ),
        },
    };
    insert_event(tx, appended, thread_id, Some(run_id), &event)?;
    let run = tx.query_row(
        &format!("SELECT {RUN_COLUMNS} FROM runs WHERE id = ?1"),
        [run_id],
        run_row,
    )?;
    Ok((run, expired))
}

fn expire_pending(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    run_id: &str,
    thread_id: &str,
    actor: &str,
) -> Result<Vec<Approval>> {
    let mut statement = tx.prepare(
        "SELECT * FROM approvals WHERE run_id = ?1 AND state = 'pending' ORDER BY created_at",
    )?;
    let pending = statement
        .query_map([run_id], approval_row)?
        .collect::<Result<Vec<_>, _>>()?;
    drop(statement);
    let mut expired = Vec::with_capacity(pending.len());
    for (mut approval, target) in pending {
        let stamp = now();
        tx.execute(
            "UPDATE approvals SET state = 'expired', decided_by = ?2, decided_at = ?3
             WHERE id = ?1 AND state = 'pending'",
            params![approval.id, actor, stamp],
        )?;
        approval.state = ApprovalState::Expired;
        approval.decided_by = Some(actor.to_owned());
        approval.decided_at = Some(stamp);
        add_run_wait(tx, &approval);
        insert_audit(
            tx,
            &AuditRecord {
                actor: actor.to_owned(),
                action: "approval.expire".into(),
                target,
                decision: Some(orbyn_contracts::PolicyEffect::Deny),
                source: "system".into(),
                thread_id: Some(thread_id.to_owned()),
                run_id: Some(run_id.to_owned()),
                detail: json!({ "approval_id": approval.id }),
            },
        )?;
        insert_event(
            tx,
            appended,
            thread_id,
            Some(run_id),
            &activity_event(&approval)?,
        )?;
        expired.push(approval);
    }
    Ok(expired)
}
