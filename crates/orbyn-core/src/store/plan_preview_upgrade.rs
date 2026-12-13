//! The Solo preview's plan sequence started at 119, then 120 after Crew goals.
//! Goals and Futures now own 119 and 120. Move only recognized preview markers.
//! The caller installs missing versions in this same IMMEDIATE transaction.
use rusqlite::{Transaction, params};

use super::{CoreError, Result};

pub(super) const WINDOW: std::ops::RangeInclusive<i64> = 119..=124;

fn inconsistent() -> CoreError {
    CoreError::Internal("Unrecognized session plan migration history.".into())
}

// A version owns its entire set of tables and named indexes, or none of them.
// sqlite_schema retains internal comments and the originating checkout's line
// endings. Normalize only CRLF and compare the complete stored CREATE statement.
fn installed(tx: &Transaction<'_>, ddl: &str, names: &[&str]) -> Result<bool> {
    let ddl = ddl.replace("\r\n", "\n");
    let mut found = 0;
    for name in names {
        let (count, definition): (i64, Option<String>) = tx.query_row(
            "SELECT COUNT(*), MAX(sql) FROM sqlite_schema WHERE name = ?1 COLLATE NOCASE",
            [name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if count == 0 {
            continue;
        }
        let sql = definition.ok_or_else(inconsistent)?.replace("\r\n", "\n");
        if count != 1 || !ddl.contains(&format!("{sql};")) {
            return Err(inconsistent());
        }
        found += 1;
    }
    if found != 0 && found != names.len() {
        return Err(inconsistent());
    }
    Ok(found != 0)
}

pub(super) fn align(tx: &Transaction<'_>) -> Result<()> {
    let (latest, recorded): (i64, i64) = tx.query_row(
        "SELECT COALESCE(MAX(version), ?1 - 1), COUNT(*) FILTER (WHERE version <= ?2)
         FROM schema_migrations WHERE version >= ?1",
        params![WINDOW.start(), WINDOW.end()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if recorded != latest.min(*WINDOW.end()) - WINDOW.start() + 1 {
        return Err(inconsistent());
    }
    // A later migration may legitimately change this DDL. Never align its ledger.
    // Store::open independently refuses versions newer than the running binary.
    if latest > *WINDOW.end() {
        return Ok(());
    }
    let goals = installed(
        tx,
        include_str!("crew_goals.sql"),
        &[
            "crew_goals",
            "crew_goals_by_thread",
            "crew_goals_one_open",
            "crew_goal_candidates",
            "crew_goal_candidates_by_goal",
        ],
    )?;
    let futures = installed(
        tx,
        include_str!("crew_futures.sql"),
        &[
            "crew_futures_settings",
            "crew_futures_experiments",
            "crew_futures_by_project",
        ],
    )?;
    let plans = installed(
        tx,
        include_str!("session_plan_revisions.sql"),
        &["session_plan_revisions"],
    )?;
    let steps = installed(
        tx,
        include_str!("crew_plan_steps.sql"),
        &["crew_plan_steps", "crew_plan_steps_by_source"],
    )?;
    let links = installed(
        tx,
        include_str!("session_plan_continuations.sql"),
        &["session_plan_continuations"],
    )?;
    let watches = installed(
        tx,
        include_str!("step_watches.sql"),
        &[
            "step_watches",
            "step_watch_owner",
            "step_watch_project",
            "step_watch_pending",
        ],
    )?;
    // A prefix of [goals, futures] followed by a prefix of [plans, steps, links].
    // Watch came last: after steps at 121 before goals, after links at 123
    // with goals, or after links at 124 with both shipped migrations.
    let shipped = i64::from(goals) + i64::from(futures);
    let preview = i64::from(plans) + i64::from(steps) + i64::from(links);
    if (futures && !goals)
        || (steps && !plans)
        || (links && !steps)
        || (watches && !matches!((shipped, preview), (0, 2) | (1 | 2, 3)))
        || shipped + preview + i64::from(watches) != recorded
    {
        return Err(inconsistent());
    }
    if shipped < 2 {
        for version in (119 + shipped..=latest).rev() {
            // Move the watch marker first. The oldest Watch preview skipped
            // continuations, so its marker shifts one more place than its plans.
            let target = if watches && version == latest {
                124
            } else {
                version + 2 - shipped
            };
            let changed = tx.execute(
                "UPDATE schema_migrations SET version = ?2 WHERE version = ?1",
                params![version, target],
            )?;
            if changed != 1 {
                return Err(inconsistent());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
