//! The Solo preview began at 119, 120, 121, 122 or 123 as the shipped prefix grew.
//! Goals, Futures, thread parent attribution and Crew decisions own 119–122.
//! Move only recognized plan and watch markers, preserving their original
//! application times. The caller installs missing versions in this same IMMEDIATE
//! transaction.
use rusqlite::{Transaction, params};

use super::{CoreError, Result};

pub(super) const WINDOW: std::ops::RangeInclusive<i64> = 119..=126;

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

// Migration 121 extends an existing table. Its index alone cannot attest the
// column: SQLite also permits indexes on a different table or expression.
fn parent_run_installed(tx: &Transaction<'_>) -> Result<bool> {
    let index = installed(
        tx,
        include_str!("sql/threads/thread_parent_run.sql"),
        &["threads_by_parent_run"],
    )?;
    let (present, valid): (bool, bool) = tx.query_row(
        r#"SELECT COUNT(*) = 1,
                  COUNT(*) FILTER (WHERE name = 'parent_run_id' AND type = 'TEXT'
                    AND "notnull" = 0 AND dflt_value IS NULL AND pk = 0 AND hidden = 0) = 1
           FROM pragma_table_xinfo('threads') WHERE name = 'parent_run_id' COLLATE NOCASE"#,
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if present != index || present != valid {
        return Err(inconsistent());
    }
    if present {
        // xinfo omits CHECK, COLLATE and REFERENCES. Until the next migration
        // this ALTER is the final column, so verify its entire declaration too.
        let sql: String = tx.query_row(
            "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = 'threads'",
            [],
            |row| row.get(0),
        )?;
        if sql.rsplit_once(',').map(|(_, tail)| tail.trim()) != Some("parent_run_id TEXT)") {
            return Err(inconsistent());
        }
    }
    Ok(present)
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
        include_str!("sql/crew_planning/crew_goals.sql"),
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
        include_str!("sql/crew_planning/crew_futures.sql"),
        &[
            "crew_futures_settings",
            "crew_futures_experiments",
            "crew_futures_by_project",
        ],
    )?;
    let parent_run = parent_run_installed(tx)?;
    let decisions = installed(
        tx,
        include_str!("sql/crew_planning/crew_decisions.sql"),
        &[
            "crew_decisions",
            "crew_decisions_by_project",
            "crew_decision_versions",
            "crew_decision_versions_by_state",
            "crew_decision_scopes",
            "crew_decision_scopes_lookup",
            "crew_decision_evidence",
            "crew_decision_evidence_latest",
            "crew_run_skill_ledger",
            "crew_run_skill_ledger_by_run",
        ],
    )?;
    let plans = installed(
        tx,
        include_str!("sql/threads/session_plan_revisions.sql"),
        &["session_plan_revisions"],
    )?;
    let steps = installed(
        tx,
        include_str!("sql/crew_planning/crew_plan_steps.sql"),
        &["crew_plan_steps", "crew_plan_steps_by_source"],
    )?;
    let links = installed(
        tx,
        include_str!("sql/threads/session_plan_continuations.sql"),
        &["session_plan_continuations"],
    )?;
    let watches = installed(
        tx,
        include_str!("sql/threads/step_watches.sql"),
        &[
            "step_watches",
            "step_watch_owner",
            "step_watch_project",
            "step_watch_pending",
        ],
    )?;
    // A prefix of [goals, futures, parent_run, decisions] followed by a prefix of
    // [plans, steps, links]. Watch came last: after steps at 121 (shipped 0),
    // after links at 123 (shipped 1), 124 (shipped 2), 125 (shipped 3), or 126
    // with all four shipped migrations.
    let shipped =
        i64::from(goals) + i64::from(futures) + i64::from(parent_run) + i64::from(decisions);
    let preview = i64::from(plans) + i64::from(steps) + i64::from(links);
    if (futures && !goals)
        || (parent_run && !futures)
        || (decisions && !parent_run)
        || (steps && !plans)
        || (links && !steps)
        || (watches && !matches!((shipped, preview), (0, 2) | (1..=4, 3)))
        || shipped + preview + i64::from(watches) != recorded
    {
        return Err(inconsistent());
    }
    if shipped < 4 {
        for version in (119 + shipped..=latest).rev() {
            // Move the watch marker first. The oldest Watch preview skipped
            // continuations, so its marker shifts one more place than its plans.
            let target = if watches && version == latest {
                126
            } else {
                version + 4 - shipped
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
