//! Background crew CRUD, paging, and review queue reads.

use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use super::super::Store;
use super::super::crew_background_watch::{WATCHES_PER_PROJECT_MAX, watches_in};
use super::{
    BackgroundReviewRow, BackgroundRow, BackgroundRunRow, NewBackground, PER_PROJECT_MAX, RunEnd,
    audit, crew_in, end_run, name_taken, row, run_row, running_in,
};
use crate::error::{CoreError, Result};
use crate::util::{new_id, now, unix_now};

impl Store {
    /// Adds a background crew, off. Audited in the same transaction.
    pub fn create_background_crew(
        &self,
        new: &NewBackground<'_>,
        actor: &str,
    ) -> Result<BackgroundRow> {
        let id = new_id();
        let stamp = now();
        let settings = serde_json::to_string(new.trigger_settings)?;
        self.commit(|tx, _| {
            let held: u32 = tx.query_row(
                "SELECT COUNT(*) FROM crew_background WHERE project_id = ?1",
                [new.project_id],
                |row| row.get(0),
            )?;
            if held >= PER_PROJECT_MAX {
                return Err(CoreError::Invalid(format!(
                    "a project has at most {PER_PROJECT_MAX} background crews"
                )));
            }
            if new.trigger_kind == "watch" && watches_in(tx, new.project_id)? >= WATCHES_PER_PROJECT_MAX
            {
                return Err(CoreError::Invalid(format!(
                    "A project can have {WATCHES_PER_PROJECT_MAX} watches."
                )));
            }
            if name_taken(tx, new.project_id, new.name, None)? {
                return Err(CoreError::Invalid(
                    "this project already has a background crew with that name".into(),
                ));
            }
            audit(
                tx,
                actor,
                "crew.background.create",
                &id,
                json!({
                    "project": new.project_id,
                    "name": new.name,
                    "template": new.template,
                    "trigger": new.trigger_kind,
                    "budget_turns": new.budget_turns,
                    "budget_minutes": new.budget_minutes,
                    "daily_runs": new.daily_runs,
                    "daily_turns": new.daily_turns,
                    "utc_offset_minutes": new.utc_offset_minutes,
                }),
            )?;
            tx.execute(
                "INSERT INTO crew_background
                 (id, project_id, name, template, trigger_kind, trigger_settings, budget_turns, budget_minutes,
                  daily_runs, daily_turns, utc_offset_minutes, enabled, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, ?12, ?12)",
                params![
                    id,
                    new.project_id,
                    new.name,
                    new.template,
                    new.trigger_kind,
                    settings,
                    new.budget_turns,
                    new.budget_minutes,
                    new.daily_runs,
                    new.daily_turns,
                    new.utc_offset_minutes,
                    stamp
                ],
            )?;
            crew_in(tx, &id)
        })
    }

    /// Changes the name and, or, the trigger. Nothing else of a crew can change here. Audited in the same transaction.
    pub fn update_background_crew(
        &self,
        id: &str,
        name: Option<&str>,
        trigger: Option<(&str, &Value)>,
        actor: &str,
    ) -> Result<BackgroundRow> {
        self.commit(|tx, _| {
            let current = crew_in(tx, id)?;
            if let Some(name) = name
                && name_taken(tx, &current.project_id, name, Some(id))?
            {
                return Err(CoreError::Invalid(
                    "this project already has a background crew with that name".into(),
                ));
            }
            let (kind, settings) = match trigger {
                Some((kind, settings)) => (kind.to_owned(), serde_json::to_string(settings)?),
                None => (
                    current.trigger_kind.clone(),
                    serde_json::to_string(&current.trigger_settings)?,
                ),
            };
            // A trigger that turns a crew into a watch takes one of the project's ten places, checked in the same transaction.
            if kind == "watch"
                && current.trigger_kind != "watch"
                && watches_in(tx, &current.project_id)? >= WATCHES_PER_PROJECT_MAX
            {
                return Err(CoreError::Invalid(format!(
                    "A project can have {WATCHES_PER_PROJECT_MAX} watches."
                )));
            }
            audit(
                tx,
                actor,
                "crew.background.update",
                id,
                json!({
                    "name": name,
                    "trigger": trigger.map(|(kind, _)| kind),
                    "was_enabled": current.enabled,
                }),
            )?;
            let name = name.unwrap_or(&current.name);
            tx.execute(
                "UPDATE crew_background SET name = ?2, trigger_kind = ?3, trigger_settings = ?4, updated_at = ?5 WHERE id = ?1",
                params![id, name, kind, settings, now()],
            )?;
            crew_in(tx, id)
        })
    }

    /// Turns a crew on or off. Turning it off stops a run in progress with the reason `disabled`, its stop row written as `actor`
    /// (the person who turned it off), and writes one `turned_off` row to a watch's change history (`action` = `none`), so the
    /// history says the checks stopped. A repeat turn-off writes nothing. Audited in the same transaction.
    pub fn set_background_enabled(
        &self,
        id: &str,
        enabled: bool,
        actor: &str,
    ) -> Result<BackgroundRow> {
        self.commit(|tx, _| {
            let current = crew_in(tx, id)?;
            audit(
                tx,
                actor,
                if enabled {
                    "crew.background.enable"
                } else {
                    "crew.background.disable"
                },
                id,
                json!({ "name": current.name, "was_enabled": current.enabled }),
            )?;
            if !enabled && let Some(run) = running_in(tx, id)? {
                end_run(tx, &run, RunEnd::Stopped("disabled"), None, actor)?;
            }
            tx.execute(
                "UPDATE crew_background SET enabled = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, i64::from(enabled), now()],
            )?;
            // A watch's history records the turn-off, once per enabled-to-off step, in this transaction with the switch and
            // its audit. The state row is left as the last check wrote it: nothing ran.
            if !enabled && current.enabled && current.trigger_kind == "watch" {
                tx.execute(
                    "INSERT INTO crew_watch_changes (background_id, kind, at_unix, action)
                     VALUES (?1, 'turned_off', ?2, 'none')",
                    params![id, unix_now()],
                )?;
            }
            crew_in(tx, id)
        })
    }

    /// Deletes a crew and its runs. Refused only while a run is in progress. Waiting reviews go with the crew; the audit row stays and
    /// records how many runs, and how many waiting reviews, the delete removed.
    pub fn delete_background_crew(&self, id: &str, actor: &str) -> Result<()> {
        self.commit(|tx, _| {
            let current = crew_in(tx, id)?;
            if running_in(tx, id)?.is_some() {
                return Err(CoreError::RunsActive);
            }
            // A run that ended while its task still runs (the crew was turned off) is not gone: the worker is still spending.
            let live: u32 = tx.query_row(
                "SELECT COUNT(*) FROM crew_tasks WHERE state NOT IN ('passed', 'stopped', 'cancelled')
                   AND crew_id IN (SELECT id FROM crew_background_runs WHERE background_id = ?1)",
                [id],
                |row| row.get(0),
            )?;
            if live > 0 {
                return Err(CoreError::RunsActive);
            }
            let (runs, waiting): (u32, u32) = tx.query_row(
                "SELECT COUNT(*), COALESCE(SUM(review_waiting), 0) FROM crew_background_runs WHERE background_id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            audit(
                tx,
                actor,
                "crew.background.delete",
                id,
                json!({
                    "name": current.name,
                    "project": current.project_id,
                    "runs_removed": runs,
                    "reviews_waiting_removed": waiting,
                }),
            )?;
            tx.execute("DELETE FROM crew_background WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    pub fn background_crew(&self, id: &str) -> Result<Option<BackgroundRow>> {
        Ok(self
            .reader()
            .query_row("SELECT * FROM crew_background WHERE id = ?1", [id], row)
            .optional()?)
    }

    /// One page of crews, by name, and how many there are. `project` narrows it to one project.
    pub fn background_crews_page(
        &self,
        project: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> Result<(Vec<BackgroundRow>, u32)> {
        let conn = self.reader();
        let total: u32 = conn.query_row(
            "SELECT COUNT(*) FROM crew_background WHERE (?1 IS NULL OR project_id = ?1)",
            [project],
            |row| row.get(0),
        )?;
        let mut statement = conn.prepare(
            "SELECT * FROM crew_background WHERE (?1 IS NULL OR project_id = ?1)
             ORDER BY name COLLATE NOCASE, id LIMIT ?2 OFFSET ?3",
        )?;
        let rows = statement
            .query_map(params![project, limit, offset], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((rows, total))
    }

    /// One page of a crew's runs, newest first, and how many there are.
    pub fn background_runs_page(
        &self,
        crew: &str,
        limit: u32,
        offset: u32,
    ) -> Result<(Vec<BackgroundRunRow>, u32)> {
        let conn = self.reader();
        let total: u32 = conn.query_row(
            "SELECT COUNT(*) FROM crew_background_runs WHERE background_id = ?1",
            [crew],
            |row| row.get(0),
        )?;
        let mut statement = conn.prepare(
            "SELECT * FROM crew_background_runs WHERE background_id = ?1
             ORDER BY started_at DESC, rowid DESC LIMIT ?2 OFFSET ?3",
        )?;
        let rows = statement
            .query_map(params![crew, limit, offset], run_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((rows, total))
    }

    /// The runs that wait for the person, oldest first, each with the crew it belongs to: every run whose review is waiting
    /// (`review_waiting`, whether it finished with work, stopped for its budget or waited on a person), and a run that stopped for
    /// a failure, which has nothing to review but still tells the person what happened. A review the person acknowledged clears
    /// `review_waiting` and drops the run from this list, while the run keeps why it waited. A run stopped by the person's own
    /// switch (`disabled`) needs nothing from them, and a running run is not waiting. `crew` and `project` narrow the
    /// query itself, so a read scoped to one crew or one repository never loads another's.
    pub fn background_reviews(
        &self,
        crew: Option<&str>,
        project: Option<&str>,
    ) -> Result<Vec<BackgroundReviewRow>> {
        let mut sql = String::from(
            "SELECT r.*, c.name AS crew_name, c.project_id AS crew_project, c.template AS crew_template
             FROM crew_background_runs r JOIN crew_background c ON c.id = r.background_id
             WHERE (r.review_waiting = 1
                OR (r.state = 'stopped' AND COALESCE(r.stop_reason, '') IN ('repeated_failure', 'engine_error')))",
        );
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(crew) = crew {
            sql.push_str(" AND r.background_id = ?");
            args.push(rusqlite::types::Value::Text(crew.to_owned()));
        }
        if let Some(project) = project {
            sql.push_str(" AND c.project_id = ?");
            args.push(rusqlite::types::Value::Text(project.to_owned()));
        }
        sql.push_str(" ORDER BY r.started_at ASC, r.rowid ASC");
        let conn = self.reader();
        let mut statement = conn.prepare(&sql)?;
        let rows = statement
            .query_map(rusqlite::params_from_iter(args.iter()), |row| {
                Ok(BackgroundReviewRow {
                    run: run_row(row)?,
                    crew_name: row.get("crew_name")?,
                    project_id: row.get("crew_project")?,
                    template: row.get("crew_template")?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The newest run of a crew, and how many of its runs wait for review.
    pub fn background_standing(&self, crew: &str) -> Result<(Option<BackgroundRunRow>, u32)> {
        let conn = self.reader();
        let newest = conn
            .query_row(
                "SELECT * FROM crew_background_runs WHERE background_id = ?1
                 ORDER BY started_at DESC, rowid DESC LIMIT 1",
                [crew],
                run_row,
            )
            .optional()?;
        let waiting: u32 = conn.query_row(
            "SELECT COUNT(*) FROM crew_background_runs WHERE background_id = ?1 AND review_waiting = 1",
            [crew],
            |row| row.get(0),
        )?;
        Ok((newest, waiting))
    }

    /// The background crews of one trigger kind, by name. The listeners' observation set: the schedule timer, the CI
    /// watch, the watch timer and the two issue-reader ticks read the enabled crews of their kind.
    pub fn background_crews_of_kind(&self, kind: &str) -> Result<Vec<BackgroundRow>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT * FROM crew_background WHERE trigger_kind = ?1 ORDER BY name COLLATE NOCASE, id",
        )?;
        let rows = statement
            .query_map([kind], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}
