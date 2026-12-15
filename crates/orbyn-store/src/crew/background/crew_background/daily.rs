//! Daily budget tracking, run end variants, and review acknowledgements.

use rusqlite::{OptionalExtension, params};
use serde_json::json;

use super::super::Store;
use super::{BackgroundRunRow, RunEnd, audit, daily_in, end_run, run_row};
use crate::error::{CoreError, Result};
use crate::util::now;

impl Store {
    /// What one engine has spent on a crew in a day: `(runs, turns)`. The runs are the ledger's rows, one per run the engine
    /// worked that day, so an engine's count never touches another's.
    pub fn background_daily_spent(
        &self,
        crew: &str,
        day: &str,
        engine: &str,
    ) -> Result<(u32, u32)> {
        Ok(self.reader().query_row(
            "SELECT COUNT(*), COALESCE(SUM(turns_spent), 0) FROM crew_background_daily
             WHERE background_id = ?1 AND day = ?2 AND engine = ?3",
            params![crew, day, engine],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    }

    /// Whether any engine has reached this crew's daily budget (`runs` or `turns`) on `day`.
    pub fn background_daily_cap_reached(
        &self,
        crew: &str,
        day: &str,
        daily_runs: u32,
        daily_turns: u32,
    ) -> Result<bool> {
        if daily_runs == 0 && daily_turns == 0 {
            return Ok(false);
        }
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT COUNT(*), COALESCE(SUM(turns_spent), 0) FROM crew_background_daily
             WHERE background_id = ?1 AND day = ?2 GROUP BY engine",
        )?;
        let rows = statement.query_map(params![crew, day], |row| {
            Ok((row.get::<_, u32>(0)?, row.get::<_, u32>(1)?))
        })?;
        for row in rows {
            let (runs, turns) = row?;
            if (daily_runs > 0 && runs >= daily_runs) || (daily_turns > 0 && turns >= daily_turns) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// One engine turn of one run of the crew: the run's row for `(day, engine)` gains a turn, made when it does not exist yet.
    /// Audited in the same transaction. Returns what the engine has spent on the crew that day: `(runs, turns)`.
    pub fn add_background_daily_turn(
        &self,
        crew: &str,
        run: &str,
        day: &str,
        engine: &str,
    ) -> Result<(u32, u32)> {
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO crew_background_daily (background_id, run_id, day, engine, turns_spent)
                 VALUES (?1, ?2, ?3, ?4, 1)
                 ON CONFLICT (run_id, day, engine) DO UPDATE SET turns_spent = turns_spent + 1",
                params![crew, run, day, engine],
            )?;
            let spent = daily_in(tx, crew, day, engine)?;
            audit(
                tx,
                "crew",
                "crew.background.daily.spend",
                crew,
                json!({
                    "run": run,
                    "day": day,
                    "engine": engine,
                    "runs": spent.0,
                    "turns": spent.1,
                }),
            )?;
            Ok(spent)
        })
    }

    /// A new event of a crew refused because an engine's daily budget is spent: the audit row that reads beside the refusal, with
    /// the engine and when the person's day turns.
    pub fn audit_background_daily_refusal(
        &self,
        crew: &str,
        engine: &str,
        day: &str,
        resets_at: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            audit(
                tx,
                "crew",
                "crew.background.daily.refused",
                crew,
                json!({
                    "engine": engine,
                    "day": day,
                    "reason": format!("daily budget spent: {engine}"),
                    "resets_at": resets_at,
                }),
            )
        })
    }

    /// One engine turn of a running run, counted as it happens: the run's `turns_spent` gains one and its `minutes_spent` becomes
    /// the wall minutes given. A run that is not running is left alone (a late turn after its end counts for the day, not the run).
    /// Audited in the same transaction.
    pub fn count_background_run_turn(&self, run: &str, minutes: u32) -> Result<()> {
        self.commit(|tx, _| {
            let Some(current) = tx
                .query_row(
                    "SELECT * FROM crew_background_runs WHERE id = ?1",
                    [run],
                    run_row,
                )
                .optional()?
            else {
                return Ok(());
            };
            if current.state != "running" {
                return Ok(());
            }
            audit(
                tx,
                "crew",
                "crew.background.run.turn",
                &current.background_id,
                json!({
                    "run": run,
                    "turns_spent": current.turns_spent + 1,
                    "minutes_spent": minutes,
                }),
            )?;
            tx.execute(
                "UPDATE crew_background_runs SET turns_spent = ?2, minutes_spent = ?3, updated_at = ?4
                 WHERE id = ?1 AND state = 'running'",
                params![run, current.turns_spent + 1, minutes, now()],
            )?;
            Ok(())
        })
    }

    /// Ends a running run at its crew's daily cap, stopped `budget` and waiting for the person with the sentence given, which carries
    /// the engine, what it spent that day (an overshoot is shown, never clamped) and when the day turns. `spent` replaces the run's
    /// totals in the same write. Audited in the same transaction.
    pub fn end_background_run_daily(
        &self,
        run: &str,
        review: &str,
        spent: (u32, u32),
    ) -> Result<BackgroundRunRow> {
        self.commit(|tx, _| {
            let current = tx
                .query_row(
                    "SELECT * FROM crew_background_runs WHERE id = ?1",
                    [run],
                    run_row,
                )
                .optional()?
                .ok_or_else(|| CoreError::NotFound("background run".into()))?;
            if current.state != "running" {
                return Err(CoreError::RunClosed);
            }
            let current = BackgroundRunRow {
                turns_spent: spent.0,
                minutes_spent: spent.1,
                ..current
            };
            end_run(
                tx,
                &current,
                RunEnd::Stopped("budget"),
                Some(review),
                "crew",
            )?;
            Ok(tx.query_row(
                "SELECT * FROM crew_background_runs WHERE id = ?1",
                [run],
                run_row,
            )?)
        })
    }

    /// `end_background_run`, recording what the run spent in the same write: `(turns, minutes)` replace the totals. Unlike
    /// `add_background_spend` it never stops the run by itself, so a run that passed on its last turn is not recorded as over budget.
    pub fn end_background_run_spent(
        &self,
        run: &str,
        end: RunEnd<'_>,
        spent: Option<(u32, u32)>,
    ) -> Result<BackgroundRunRow> {
        self.commit(|tx, _| {
            let current = tx
                .query_row(
                    "SELECT * FROM crew_background_runs WHERE id = ?1",
                    [run],
                    run_row,
                )
                .optional()?
                .ok_or_else(|| CoreError::NotFound("background run".into()))?;
            if current.state != "running" {
                return Err(CoreError::RunClosed);
            }
            let current = match spent {
                Some((turns_spent, minutes_spent)) => BackgroundRunRow {
                    turns_spent,
                    minutes_spent,
                    ..current
                },
                None => current,
            };
            let review = match end {
                RunEnd::NeedsReview(reason) => Some(reason),
                // A run that stopped for its budget always waits for the person, whoever ended it.
                RunEnd::Stopped("budget") => Some("The run reached its budget and stopped."),
                RunEnd::Stopped(_) => None,
            };
            end_run(tx, &current, end, review, "crew")?;
            Ok(tx.query_row(
                "SELECT * FROM crew_background_runs WHERE id = ?1",
                [run],
                run_row,
            )?)
        })
    }

    /// The person's acknowledgement of one waiting review: the wait is cleared in the same transaction as its audit row, and
    /// nothing else changes. The run keeps why it waited (`review_reason`), its state, its stop reason and its spend, so the
    /// record still says what the person settled. A review that is not waiting is refused plainly and nothing is written.
    pub fn acknowledge_background_review(
        &self,
        run: &str,
        actor: &str,
    ) -> Result<BackgroundRunRow> {
        self.commit(|tx, _| {
            let current = tx
                .query_row(
                    "SELECT * FROM crew_background_runs WHERE id = ?1",
                    [run],
                    run_row,
                )
                .optional()?
                .ok_or_else(|| CoreError::NotFound("background run".into()))?;
            if !current.review_waiting {
                return Err(CoreError::Invalid(
                    "this run is not waiting for the person's review".into(),
                ));
            }
            audit(
                tx,
                actor,
                "crew.background.run.acknowledge",
                &current.background_id,
                json!({
                    "run": run,
                    "state": current.state,
                    "stop_reason": current.stop_reason,
                    "review_reason": current.review_reason,
                }),
            )?;
            tx.execute(
                "UPDATE crew_background_runs SET review_waiting = 0, updated_at = ?2 WHERE id = ?1 AND review_waiting = 1",
                params![run, now()],
            )?;
            Ok(tx.query_row(
                "SELECT * FROM crew_background_runs WHERE id = ?1",
                [run],
                run_row,
            )?)
        })
    }
}
