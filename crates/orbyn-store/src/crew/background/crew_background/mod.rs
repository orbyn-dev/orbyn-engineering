//! Background crews at rest (docs/crew.md, "Background crews"): the crew the person defined, and its runs with what each spent against
//! its budget. The caller validates and redacts; this layer keeps the rules that must hold whatever the caller does: an audit row is
//! written in the same transaction as every change (rule 6), the budget never changes after creation, at most one run per crew is
//! running, and a run that reaches its budget stops with the reason `budget` and waits for the person's review. The person
//! settles a waiting review by acknowledging it: the wait clears, and the run keeps its reason.

use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde_json::{Value, json};

use super::{AuditRecord, CrewTask, insert_audit};
use crate::error::{CoreError, Result};
use crate::util::now;

mod crud;
mod daily;
mod runs;

/// The most background crews one project may have, so the list stays readable and a loop cannot fill the table.
pub const PER_PROJECT_MAX: u32 = 50;

/// One background crew as stored.
#[derive(Clone, Debug, PartialEq)]
pub struct BackgroundRow {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub template: String,
    pub trigger_kind: String,
    pub trigger_settings: Value,
    pub budget_turns: u32,
    pub budget_minutes: u32,
    /// What each engine may spend on the crew in a day; 0 and 0 is a crew from before the daily budget.
    pub daily_runs: u32,
    pub daily_turns: u32,
    /// The person's clock in minutes east of UTC, so the daily budget resets at their midnight.
    pub utc_offset_minutes: i32,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// What a new background crew is made of. The text has been redacted.
pub struct NewBackground<'a> {
    pub project_id: &'a str,
    pub name: &'a str,
    pub template: &'a str,
    pub trigger_kind: &'a str,
    pub trigger_settings: &'a Value,
    pub budget_turns: u32,
    pub budget_minutes: u32,
    pub daily_runs: u32,
    pub daily_turns: u32,
    pub utc_offset_minutes: i32,
}

/// One run as stored.
#[derive(Clone, Debug, PartialEq)]
pub struct BackgroundRunRow {
    pub id: String,
    pub background_id: String,
    pub state: String,
    pub stop_reason: Option<String>,
    /// Why the run never started (`disk_low`), when it is a start a guard refused rather than a run that stopped.
    pub reason_code: Option<String>,
    pub turns_spent: u32,
    pub minutes_spent: u32,
    pub budget_turns: u32,
    pub budget_minutes: u32,
    pub review_waiting: bool,
    pub review_reason: Option<String>,
    pub started_at: String,
    pub updated_at: String,
    pub ended_at: Option<String>,
}

/// One run that waits for the person, with the crew it belongs to: the Review queue joins a run to the name and template of
/// its crew, which are stored on the crew row, not the run.
#[derive(Clone, Debug, PartialEq)]
pub struct BackgroundReviewRow {
    pub run: BackgroundRunRow,
    pub crew_name: String,
    pub project_id: String,
    pub template: String,
}

/// How a run ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunEnd<'a> {
    /// Stopped for a reason, with no review: the run left nothing to look at.
    Stopped(&'a str),
    /// Finished with work for the person to look at.
    NeedsReview(&'a str),
}

fn row(row: &Row<'_>) -> rusqlite::Result<BackgroundRow> {
    let settings: String = row.get("trigger_settings")?;
    Ok(BackgroundRow {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        name: row.get("name")?,
        template: row.get("template")?,
        trigger_kind: row.get("trigger_kind")?,
        trigger_settings: serde_json::from_str(&settings).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        budget_turns: row.get("budget_turns")?,
        budget_minutes: row.get("budget_minutes")?,
        daily_runs: row.get("daily_runs")?,
        daily_turns: row.get("daily_turns")?,
        utc_offset_minutes: row.get("utc_offset_minutes")?,
        enabled: row.get::<_, i64>("enabled")? == 1,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

fn run_row(row: &Row<'_>) -> rusqlite::Result<BackgroundRunRow> {
    Ok(BackgroundRunRow {
        id: row.get("id")?,
        background_id: row.get("background_id")?,
        state: row.get("state")?,
        stop_reason: row.get("stop_reason")?,
        reason_code: row.get("reason_code")?,
        turns_spent: row.get("turns_spent")?,
        minutes_spent: row.get("minutes_spent")?,
        budget_turns: row.get("budget_turns")?,
        budget_minutes: row.get("budget_minutes")?,
        review_waiting: row.get::<_, i64>("review_waiting")? == 1,
        review_reason: row.get("review_reason")?,
        started_at: row.get("started_at")?,
        updated_at: row.get("updated_at")?,
        ended_at: row.get("ended_at")?,
    })
}

fn audit(
    tx: &Transaction<'_>,
    actor: &str,
    action: &str,
    target: &str,
    detail: Value,
) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: action.to_owned(),
            target: target.to_owned(),
            decision: None,
            source: if actor == "user" { "user" } else { "core" }.to_owned(),
            thread_id: None,
            run_id: None,
            detail,
        },
    )?;
    Ok(())
}

fn crew_in(tx: &Transaction<'_>, id: &str) -> Result<BackgroundRow> {
    tx.query_row("SELECT * FROM crew_background WHERE id = ?1", [id], row)
        .optional()?
        .ok_or_else(|| CoreError::NotFound("background crew".into()))
}

fn daily_in(tx: &Transaction<'_>, crew: &str, day: &str, engine: &str) -> Result<(u32, u32)> {
    Ok(tx.query_row(
        "SELECT COUNT(*), COALESCE(SUM(turns_spent), 0) FROM crew_background_daily
         WHERE background_id = ?1 AND day = ?2 AND engine = ?3",
        params![crew, day, engine],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

fn running_in(tx: &Transaction<'_>, crew: &str) -> Result<Option<BackgroundRunRow>> {
    Ok(tx
        .query_row(
            "SELECT * FROM crew_background_runs WHERE background_id = ?1 AND state = 'running'",
            [crew],
            run_row,
        )
        .optional()?)
}

/// Whether `name` is taken by another crew of the project: compared without regard to case for any script, which the unique index
/// does for ASCII only. A project holds at most `PER_PROJECT_MAX` crews, so reading their names is cheap.
fn name_taken(
    tx: &Transaction<'_>,
    project: &str,
    name: &str,
    except: Option<&str>,
) -> Result<bool> {
    let folded = name.to_lowercase();
    let mut statement = tx.prepare("SELECT id, name FROM crew_background WHERE project_id = ?1")?;
    let names = statement
        .query_map([project], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(names
        .iter()
        .any(|(id, other)| Some(id.as_str()) != except && other.to_lowercase() == folded))
}

/// What `Store::unwind_background_run` did.
#[derive(Debug, Default)]
pub struct Unwound {
    /// The run and its lead thread were taken back: no task existed.
    pub discarded: bool,
    /// Every task of the retained run that now waits for a person: the ones moved here and the ones already waiting (as they stood
    /// before the move). The caller releases their leases and gives each a result if it has none.
    pub held: Vec<CrewTask>,
    deleted_threads: Vec<String>,
}

/// What `Store::recover_background_starts` did.
#[derive(Debug, Default)]
pub struct Recovered {
    /// How many runs were ended.
    pub runs: usize,
    /// The tasks of those runs that now wait for a person, each with the reason the run was ended for.
    pub held: Vec<(CrewTask, &'static str)>,
}

/// Deletes a run's lead thread, in the caller's transaction. Returns the deleted thread ids; the caller
/// removes them from the hub after the commit.
fn discard_lead_in(tx: &Transaction<'_>, thread_id: &str) -> Result<Vec<String>> {
    let present: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM threads WHERE id = ?1)",
        [thread_id],
        |row| row.get(0),
    )?;
    if present {
        super::delete_thread_in(tx, thread_id, "crew")
    } else {
        Ok(Vec::new())
    }
}

/// Holds every task of the run's crew for a person and ends the run `needs_review` with `why`, inside the caller's transaction.
/// `None` when the crew has no task at all (nothing was held and the run is untouched). Shared by every path that must retain a
/// run whose start did not finish: the task hold and the run end commit together or not at all. `actor` is written on the run's end
/// audit. Returns the tasks that now wait for a person: the ones moved here and the ones already waiting.
pub fn hold_tasks_and_end_run(
    tx: &Transaction<'_>,
    run: &BackgroundRunRow,
    why: &str,
    actor: &str,
) -> Result<Option<Vec<CrewTask>>> {
    let tasks = {
        let mut statement = tx.prepare("SELECT * FROM crew_tasks WHERE crew_id = ?1")?;
        statement
            .query_map([&run.id], super::crew::task_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    if tasks.is_empty() {
        return Ok(None);
    }
    let mut held = Vec::new();
    for task in tasks {
        if crate::util::primitives::crew_lifecycle::allowed(&task.state, "needs_person") {
            super::crew_runs::step(tx, &task, "needs_person", None, &[])?;
            held.push(task);
        } else if task.state == "needs_person" {
            held.push(task);
        }
    }
    end_run(tx, run, RunEnd::NeedsReview(why), Some(why), actor)?;
    Ok(Some(held))
}

/// Ends a run in the transaction, with the audit row first. The caller has checked that it is running. When this stop ends a spend, the
/// run has spent: `run` carries the totals, written in the same statement as the state.
fn end_run(
    tx: &Transaction<'_>,
    run: &BackgroundRunRow,
    end: RunEnd<'_>,
    review: Option<&str>,
    actor: &str,
) -> Result<()> {
    let (state, reason) = match end {
        RunEnd::Stopped(reason) => ("stopped", Some(reason)),
        RunEnd::NeedsReview(_) => ("needs_review", None),
    };
    audit(
        tx,
        actor,
        if state == "stopped" {
            "crew.background.run.stop"
        } else {
            "crew.background.run.review"
        },
        &run.background_id,
        json!({
            "run": run.id,
            "state": state,
            "reason": reason,
            "turns_spent": run.turns_spent,
            "minutes_spent": run.minutes_spent,
            "review": review.is_some(),
        }),
    )?;
    let stamp = now();
    tx.execute(
        "UPDATE crew_background_runs SET state = ?2, stop_reason = ?3, review_waiting = ?4, review_reason = ?5,
             turns_spent = ?7, minutes_spent = ?8, updated_at = ?6, ended_at = ?6 WHERE id = ?1 AND state = 'running'",
        params![
            run.id,
            state,
            reason,
            i64::from(review.is_some()),
            review,
            stamp,
            run.turns_spent,
            run.minutes_spent
        ],
    )?;
    Ok(())
}
