//! The watch half of background crews at rest: each watch's last check, its change history and the watches that ask for the person.
//! The crew and its runs stay in `crew_background`; this module only reads and writes the `crew_watch_*` tables.

use rusqlite::{OptionalExtension, Row, Transaction, params};

use super::Store;
use crate::error::Result;

/// The most watches one project may have: a watch runs a command on a timer, so a project gets a small, fixed handful.
pub const WATCHES_PER_PROJECT_MAX: u32 = 10;

/// One watch's last check as stored. Written only for a `watch` crew, by the watch tick; the tables hold which state the
/// person reads and no repository text beyond the redacted tail the writer cut.
#[derive(Clone, Debug, PartialEq)]
pub struct WatchStateRow {
    pub background_id: String,
    /// The last check that ran: `pass` or `fail`. None before one has.
    pub last_result: Option<String>,
    pub baseline_done: bool,
    pub error_streak: u32,
    pub last_checked_unix: Option<i64>,
    pub last_exit_code: Option<i64>,
    /// `not_checked`, `passing`, `failing` or `could_not_run`.
    pub last_state: String,
    /// Why the last check could not run, in the writer's fixed words; None when it ran.
    pub last_reason: Option<String>,
    /// The last check's output, redacted and cut by the writer.
    pub tail: Option<String>,
}

/// One change to write into a watch's history: its kind and action are the stored words (`baseline`, `failing`, `passing`,
/// `turned_off`; `needs_you`, `started_template`, `resolved`, `none`).
pub struct NewWatchChange<'a> {
    pub kind: &'a str,
    pub action: &'a str,
    /// Why a template start was refused, in the fixed codes `crate::crew::watch` owns; only a refused start carries one.
    pub reason_code: Option<&'a str>,
    /// The run a started template created; only a `started_template` row carries one.
    pub run_id: Option<&'a str>,
    pub at_unix: i64,
    pub exit_code: Option<i64>,
    pub tail: Option<&'a str>,
}

/// One row of a watch's change history as stored.
#[derive(Clone, Debug, PartialEq)]
pub struct WatchChangeRow {
    pub id: i64,
    pub kind: String,
    pub action: String,
    /// Why a template start was refused, in the fixed codes `crate::crew::watch` owns; None on every other row.
    pub reason_code: Option<String>,
    /// The run a started template created; None on every other row and on a row written before migration 94.
    pub run_id: Option<String>,
    pub at_unix: i64,
    pub exit_code: Option<i64>,
    pub tail: Option<String>,
}

/// A watch that asks for the person now, with the crew it belongs to and the newest change it wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct WatchRaisedRow {
    pub crew_id: String,
    pub project_id: String,
    /// `failing` or `could_not_run`.
    pub last_state: String,
    pub error_streak: u32,
    pub last_checked_unix: Option<i64>,
    pub last_reason: Option<String>,
    /// The newest result change row's kind and action (a `turned_off` row is not one), when there is one.
    pub change_kind: Option<String>,
    pub change_action: Option<String>,
    pub change_at: Option<i64>,
}

fn watch_state_row(row: &Row<'_>) -> rusqlite::Result<WatchStateRow> {
    Ok(WatchStateRow {
        background_id: row.get("background_id")?,
        last_result: row.get("last_result")?,
        baseline_done: row.get::<_, i64>("baseline_done")? == 1,
        error_streak: row.get("error_streak")?,
        last_checked_unix: row.get("last_checked_unix")?,
        last_exit_code: row.get("last_exit_code")?,
        last_state: row.get("last_state")?,
        last_reason: row.get("last_reason")?,
        tail: row.get("tail")?,
    })
}

fn watch_change_row(row: &Row<'_>) -> rusqlite::Result<WatchChangeRow> {
    Ok(WatchChangeRow {
        id: row.get("id")?,
        kind: row.get("kind")?,
        action: row.get("action")?,
        reason_code: row.get("reason_code")?,
        run_id: row.get("run_id")?,
        at_unix: row.get("at_unix")?,
        exit_code: row.get("exit_code")?,
        tail: row.get("tail")?,
    })
}

/// How many watches one project has, read inside the transaction that would add another.
pub(super) fn watches_in(tx: &Transaction<'_>, project: &str) -> Result<u32> {
    Ok(tx.query_row(
        "SELECT COUNT(*) FROM crew_background WHERE project_id = ?1 AND trigger_kind = 'watch'",
        [project],
        |row| row.get(0),
    )?)
}

impl Store {
    /// The newest watch window start (in unix seconds) this crew has checked (claimed), or none: the same rule as a
    /// schedule's start, so a watch checks once per window and a clock that moves back checks nothing again.
    pub fn latest_watch_bucket(&self, crew: &str) -> Result<Option<i64>> {
        self.latest_bucket("watch", crew)
    }

    /// One watch's last check, or none before one has run.
    pub fn watch_state(&self, crew: &str) -> Result<Option<WatchStateRow>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT * FROM crew_watch_state WHERE background_id = ?1",
                [crew],
                watch_state_row,
            )
            .optional()?)
    }

    /// Writes one check: the watch's state row and, when the check was a change, its history row, in one transaction. The caller
    /// has already decided both; this layer writes them as given.
    pub fn save_watch_check(
        &self,
        state: &WatchStateRow,
        change: Option<&NewWatchChange<'_>>,
    ) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO crew_watch_state
                    (background_id, last_result, baseline_done, error_streak, last_checked_unix, last_exit_code,
                     last_state, last_reason, tail)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(background_id) DO UPDATE SET
                    last_result = excluded.last_result, baseline_done = excluded.baseline_done,
                    error_streak = excluded.error_streak, last_checked_unix = excluded.last_checked_unix,
                    last_exit_code = excluded.last_exit_code, last_state = excluded.last_state,
                    last_reason = excluded.last_reason, tail = excluded.tail",
                params![
                    state.background_id,
                    state.last_result,
                    state.baseline_done,
                    state.error_streak,
                    state.last_checked_unix,
                    state.last_exit_code,
                    state.last_state,
                    state.last_reason,
                    state.tail,
                ],
            )?;
            if let Some(change) = change {
                tx.execute(
                    "INSERT INTO crew_watch_changes (background_id, kind, at_unix, exit_code, action, tail, reason_code, run_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        state.background_id,
                        change.kind,
                        change.at_unix,
                        change.exit_code,
                        change.action,
                        change.tail,
                        change.reason_code,
                        change.run_id,
                    ],
                )?;
            }
            Ok(())
        })
    }

    /// The newest change row of a watch that records a result (`baseline`, `failing` or `passing`), if it has one: what the state
    /// it is in came from. A `turned_off` row is history of the switch and says nothing about the result.
    pub fn latest_watch_result_change(&self, crew: &str) -> Result<Option<WatchChangeRow>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT * FROM crew_watch_changes WHERE background_id = ?1 AND kind <> 'turned_off' ORDER BY id DESC LIMIT 1",
                [crew],
                watch_change_row,
            )
            .optional()?)
    }

    /// One page of a watch's change history, newest first, and how many rows it has.
    pub fn watch_changes_page(
        &self,
        crew: &str,
        limit: u32,
        offset: u32,
    ) -> Result<(Vec<WatchChangeRow>, u32)> {
        let conn = self.reader();
        let total: u32 = conn.query_row(
            "SELECT COUNT(*) FROM crew_watch_changes WHERE background_id = ?1",
            [crew],
            |row| row.get(0),
        )?;
        let mut statement = conn.prepare(
            "SELECT * FROM crew_watch_changes WHERE background_id = ?1 ORDER BY id DESC LIMIT ?2 OFFSET ?3",
        )?;
        let rows = statement
            .query_map(params![crew, limit, offset], watch_change_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((rows, total))
    }

    /// The watches that ask for the person now, with the newest change each wrote: one whose last check could not run three
    /// times in a row, and one that turned failing and asked for the person. A failing watch stays raised through its first one
    /// or two checks that could not run (the last result that ran is still a failure and its last change asked for the person),
    /// and the could-not-run row takes over once the streak reaches three; a failing watch that started its template, or that
    /// only had a failing baseline (a first check never raises), asks for nothing. A watch that is off asks for nothing either,
    /// because nothing will check it until it is turned back on. `crew` and `project` narrow the query itself.
    pub fn watch_raised(
        &self,
        crew: Option<&str>,
        project: Option<&str>,
    ) -> Result<Vec<WatchRaisedRow>> {
        let mut sql = String::from(
            "SELECT s.background_id, c.project_id, s.last_state, s.error_streak, s.last_checked_unix, s.last_reason,
                    ch.kind AS change_kind, ch.action AS change_action, ch.at_unix AS change_at
             FROM crew_watch_state s
             JOIN crew_background c ON c.id = s.background_id
             LEFT JOIN crew_watch_changes ch
                ON ch.id = (SELECT MAX(id) FROM crew_watch_changes
                            WHERE background_id = s.background_id AND kind <> 'turned_off')
             WHERE c.trigger_kind = 'watch' AND c.enabled = 1
               AND ((s.last_state = 'could_not_run' AND s.error_streak >= 3)
                    OR (s.last_result = 'fail' AND ch.kind = 'failing' AND ch.action = 'needs_you'))",
        );
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(crew) = crew {
            sql.push_str(" AND s.background_id = ?");
            args.push(rusqlite::types::Value::Text(crew.to_owned()));
        }
        if let Some(project) = project {
            sql.push_str(" AND c.project_id = ?");
            args.push(rusqlite::types::Value::Text(project.to_owned()));
        }
        sql.push_str(" ORDER BY s.background_id");
        let conn = self.reader();
        let mut statement = conn.prepare(&sql)?;
        let rows = statement
            .query_map(rusqlite::params_from_iter(args.iter()), |row| {
                Ok(WatchRaisedRow {
                    crew_id: row.get(0)?,
                    project_id: row.get(1)?,
                    last_state: row.get(2)?,
                    error_streak: row.get(3)?,
                    last_checked_unix: row.get(4)?,
                    last_reason: row.get(5)?,
                    change_kind: row.get(6)?,
                    change_action: row.get(7)?,
                    change_at: row.get(8)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}
