//! Local Solo previews numbered their three migrations 119–121 before Crew goals
//! shipped at 119. Only the ledger moves. The caller installs every missing migration
//! through 122 in the same IMMEDIATE transaction as the ledger change.
use rusqlite::{Transaction, params};

use super::{CoreError, Result};

pub(super) const WINDOW: std::ops::RangeInclusive<i64> = 119..=122;

pub(super) fn align(tx: &Transaction<'_>) -> Result<()> {
    let latest: i64 = tx.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?;
    if !(119..=121).contains(&latest) {
        return Ok(());
    }
    let inconsistent =
        || CoreError::Internal("Unrecognized session plan migration history.".into());
    let recorded: i64 = tx.query_row(
        "SELECT COUNT(*) FROM schema_migrations WHERE version >= 119",
        [],
        |row| row.get(0),
    )?;
    if recorded != latest - 118 {
        return Err(inconsistent());
    }
    let goals: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'crew_goals')",
        [],
        |row| row.get(0),
    )?;
    // SQLite retains the originating checkout's line endings. Normalize only
    // CRLF on both sides and require the original DDL, including indexes.
    let plans = include_str!("session_plan_revisions.sql");
    let steps = include_str!("crew_plan_steps.sql");
    let links = include_str!("session_plan_continuations.sql");
    let upstream = include_str!("crew_goals.sql");
    let offset = i64::from(goals);
    for (name, sql, expected) in [
        ("crew_goals", upstream, goals),
        ("crew_goals_by_thread", upstream, goals),
        ("crew_goals_one_open", upstream, goals),
        ("crew_goal_candidates", upstream, goals),
        ("crew_goal_candidates_by_goal", upstream, goals),
        ("session_plan_revisions", plans, latest >= 119 + offset),
        ("crew_plan_steps", steps, latest >= 120 + offset),
        ("crew_plan_steps_by_source", steps, latest >= 120 + offset),
        ("session_plan_continuations", links, latest >= 121 + offset),
    ] {
        let (present, matches): (bool, bool) = tx.query_row(
            "SELECT COUNT(*), COALESCE(MAX(instr(?2,
                 replace(sql, char(13, 10), char(10)) || ';') > 0), 0)
             FROM sqlite_schema WHERE name = ?1",
            params![name, sql.replace("\r\n", "\n")],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if present != expected || (present && !matches) {
            return Err(inconsistent());
        }
    }
    if !goals {
        for version in (119..=latest).rev() {
            tx.execute(
                "UPDATE schema_migrations SET version = version + 1 WHERE version = ?1",
                [version],
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
