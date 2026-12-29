//! A person's re-run of a task's checks, at rest. Two transactions bracket the run, so a crash between them leaves the intent row
//! and nothing else: `begin_crew_rerun` checks the task, takes the claim and writes the intent row (`crew.task.rerun_checks`)
//! together, before any command runs (architecture rule 6); `finish_crew_rerun` writes the outcome row and lets the claim go.
//!
//! The claim is `crew_runs.verifying_since`, the column a live verification uses, so a re-run and a verification can never run
//! together, and a second re-run finds the claim taken. A claim on a task that is `passed` or `stopped` can only be a re-run's, so
//! "one re-run at a time on this device" is one query over all claims. A start of the service clears every claim
//! (`clear_crew_claims`), so a crash never leaves a task locked. The task's state is never changed here (SPEC.md H7).
//!
//! Which tasks: `passed` ones, and `stopped` ones whose reason is on [`BENIGN_STOPS`] and whose checks ran live at least once. A task
//! Autopilot stopped for hostile behaviour (`injection_suspected`, `too_many_denials`) never had the key run in its checkout, and a
//! reason this code cannot name is read as hostile: the key's commands would run the worker's files, for the first time, on a person's
//! click.

use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use super::crew::{CrewTask, find_task};
use super::crew_runs::{CrewRun, find_run};
use super::{AuditRecord, Store, insert_audit};
use crate::error::{CoreError, Result};
use crate::util::now;

/// The stop reasons that are not a safety stop. Everything else, `injection_suspected`, `too_many_denials`, `lead_stopped` (the
/// lead's reason is not known) and a reason this list does not name, is refused: allow-list, never block-list.
const BENIGN_STOPS: [&str; 3] = ["repeated_failure", "budget", "engine_error"];

pub(super) fn audit(
    tx: &rusqlite::Transaction<'_>,
    actor: &str,
    action: &str,
    task: &str,
    detail: Value,
) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: action.to_owned(),
            target: task.to_owned(),
            decision: None,
            source: if actor == "user" { "user" } else { "core" }.to_owned(),
            thread_id: None,
            run_id: None,
            detail,
        },
    )?;
    Ok(())
}

pub(super) fn busy(why: &str) -> CoreError {
    CoreError::CrewTaskBusy(why.to_owned())
}

/// Resolves `(project_id, project_path)` for `owner_thread_id` (a user lead thread or a background crew run)
/// when the owning project exists, is not removed, and is trusted. Fails closed with [`CoreError::FolderUntrusted`].
pub(super) fn trusted_owner_project(
    conn: &rusqlite::Connection,
    owner_thread_id: &str,
) -> Result<(String, String)> {
    let row: Option<(String, String, bool)> = conn
        .query_row(
            "SELECT p.id, p.path, p.trusted FROM threads t
             JOIN projects p ON p.id = t.project_id
             WHERE t.id = ?1 AND p.removed_at IS NULL
             UNION ALL
             SELECT p.id, p.path, p.trusted FROM crew_background_runs r
             JOIN crew_background b ON b.id = r.background_id
             JOIN projects p ON p.id = b.project_id
             WHERE r.id = ?1 AND p.removed_at IS NULL
             LIMIT 1",
            [owner_thread_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    match row {
        Some((project_id, path, true)) => Ok((project_id, path)),
        _ => Err(CoreError::FolderUntrusted),
    }
}

/// Verifies that the project owning `owner_thread_id` (a user lead thread or a background crew run) still exists, is not removed,
/// and is trusted. Fails closed with [`CoreError::FolderUntrusted`] when the project is missing, removed or untrusted.
pub(super) fn require_trusted_task_project(
    conn: &rusqlite::Connection,
    owner_thread_id: &str,
) -> Result<()> {
    trusted_owner_project(conn, owner_thread_id).map(|_| ())
}

/// Resolves `(project_id, project_path)` for `task_id` after verifying its owning project exists,
/// is not removed, and is trusted.
pub(super) fn trusted_task_project(
    conn: &rusqlite::Connection,
    task_id: &str,
) -> Result<(String, String)> {
    let owner: String = conn
        .query_row(
            "SELECT COALESCE((SELECT lead_thread_id FROM crew_runs WHERE task_id = ?1), crew_id)
             FROM crew_tasks WHERE id = ?1",
            [task_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("crew task {task_id}")))?;
    trusted_owner_project(conn, &owner)
}

/// What one claim writes, and how often it may be taken.
pub(super) struct Claim<'a> {
    pub actor: &'a str,
    /// The intent row's action, written with the claim and before any command runs.
    pub action: &'a str,
    /// The `LIKE` pattern of this claim's own audit rows, to count the gap from the end of the last.
    pub gap_prefix: &'a str,
    pub detail: Value,
    pub min_gap_secs: i64,
}

/// The claim a re-run and a proof on a pull request's head share: the column a live verification uses, so none of them runs
/// beside another. Refused while this task is being verified or claimed, while another task of the device holds a claim (a claim
/// on a task that has ended is one of theirs), and inside the gap after the last of its own rows. Then the intent row and the
/// claim are written together, in the caller's transaction.
pub(super) fn take_claim(
    tx: &rusqlite::Transaction<'_>,
    run: &CrewRun,
    claim: &Claim<'_>,
) -> Result<()> {
    let task_id = run.task_id.as_str();
    if run.verifying_since.is_some() {
        return Err(busy("The task's checks are being run now."));
    }
    // One at a time on this device: a claim on a task that has ended is a re-run's or a proof's.
    let running: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM crew_runs r JOIN crew_tasks t ON t.id = r.task_id
         WHERE r.verifying_since IS NOT NULL AND t.state IN ('passed', 'stopped'))",
        [],
        |row| row.get(0),
    )?;
    if running {
        return Err(busy(
            "Another task's checks are being run again. Wait for it.",
        ));
    }
    // A gap between two of one task's, counted from the end of the last.
    let last: Option<String> = tx
        .query_row(
            "SELECT MAX(ts) FROM audit_events WHERE target = ?1 AND action LIKE ?2",
            params![task_id, claim.gap_prefix],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    if let Some(last) = last.as_deref().and_then(crate::util::parse_time) {
        let wait = last + claim.min_gap_secs - crate::util::unix_now();
        if wait > 0 {
            return Err(busy(&format!(
                "This task's checks were run again just now. Try again in {wait} seconds."
            )));
        }
    }
    audit(tx, claim.actor, claim.action, task_id, claim.detail.clone())?;
    tx.execute(
        "UPDATE crew_runs SET verifying_since = ?2
         WHERE task_id = ?1 AND verifying_since IS NULL",
        params![task_id, now()],
    )?;
    Ok(())
}

impl Store {
    /// Verifies that the project owning `task_id` exists, is not removed and is trusted.
    pub fn require_trusted_crew_task(&self, task_id: &str) -> Result<()> {
        trusted_task_project(&self.reader(), task_id).map(|_| ())
    }

    /// Checks the task's project trust, the task state, takes the claim and writes the intent row in one transaction. A task with
    /// an untrusted or missing project is `FolderUntrusted`; one with no key or no checkout is `Unsupported`; one that is not ended,
    /// is cancelled, is being verified or is being re-run already is `CrewTaskBusy`.
    pub fn begin_crew_rerun(
        &self,
        task_id: &str,
        actor: &str,
        reason: Option<&str>,
        min_gap_secs: i64,
    ) -> Result<(CrewTask, CrewRun)> {
        self.commit(|tx, _| {
            let task = find_task(tx, task_id)?;
            let run = find_run(tx, task_id);
            let owner = run
                .as_ref()
                .map_or(task.crew_id.as_str(), |r| r.lead_thread_id.as_str());
            require_trusted_task_project(tx, owner)?;
            let run = run.map_err(|_| CoreError::Unsupported("The task has no checkout.".into()))?;
            let keyed: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM crew_answer_keys WHERE task_id = ?1)",
                [task_id],
                |row| row.get(0),
            )?;
            if !keyed {
                return Err(CoreError::Unsupported("The task has no key.".into()));
            }
            if run.worktree.is_none() {
                return Err(CoreError::Unsupported("The task has no checkout.".into()));
            }
            match task.state.as_str() {
                "verifying" => return Err(busy("The task's checks are being run now.")),
                "cancelled" => {
                    return Err(busy(
                        "The task was cancelled; its checkout is not checked again.",
                    ));
                }
                "running" => return Err(busy("The task's worker is still running.")),
                "passed" => {}
                "stopped" => {
                    let benign = task
                        .stop_reason
                        .as_deref()
                        .is_some_and(|r| BENIGN_STOPS.contains(&r));
                    if !benign {
                        return Err(busy(
                            "The task was stopped for a safety reason. Its checks are not run again.",
                        ));
                    }
                    let verified: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM crew_evidence WHERE task_id = ?1)",
                        [task_id],
                        |row| row.get(0),
                    )?;
                    if !verified {
                        return Err(busy(
                            "The task was stopped before its checks ever ran. They are not run now.",
                        ));
                    }
                }
                state => {
                    return Err(busy(&format!(
                        "The task is {state}. Its checks can be run again once it has ended."
                    )));
                }
            }
            take_claim(
                tx,
                &run,
                &Claim {
                    actor,
                    action: "crew.task.rerun_checks",
                    gap_prefix: "crew.task.rerun_checks%",
                    detail: json!({ "state": task.state, "reason": reason }),
                    min_gap_secs,
                },
            )?;
            Ok((task, run))
        })
    }

    /// Writes the outcome row (`action`, with counts only in `detail`) and lets the claim go, in one transaction.
    pub fn finish_crew_rerun(
        &self,
        task_id: &str,
        actor: &str,
        action: &str,
        detail: Value,
    ) -> Result<()> {
        self.commit(|tx, _| {
            audit(tx, actor, action, task_id, detail)?;
            tx.execute(
                "UPDATE crew_runs SET verifying_since = NULL
                 WHERE task_id = ?1
                   AND (SELECT state FROM crew_tasks WHERE id = ?1) <> 'verifying'",
                [task_id],
            )?;
            Ok(())
        })
    }
}
