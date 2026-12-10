//! Watch crews at rest: the migrations that add and reshape the watch tables keep their rows, and a watch turned off writes its one
//! change row in the same transaction as the switch. The table-level rules of every background crew stay in `crew_background_tests`.

use rusqlite::Connection;
use serde_json::json;

use super::crew_background_tests::{new_crew, refused_by_table, store};
use super::*;
use crate::testing::TempDir;

#[test]
fn migration_77_keeps_background_rows_and_adds_the_watch_tables() {
    let versions: Vec<i64> = migrations::MIGRATIONS.iter().map(|(v, _)| *v).collect();
    assert!(versions.contains(&77));
    let before = *versions
        .iter()
        .filter(|version| **version < 77)
        .max()
        .unwrap();

    let dir = TempDir::new();
    let path = dir.path().join("old.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON; CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at TEXT NOT NULL)").unwrap();
    for (version, sql) in migrations::MIGRATIONS.iter().filter(|(v, _)| *v < 77) {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1,'fixture')",
            [version],
        )
        .unwrap();
    }
    // A crew from before the slice, with a run and its daily row.
    conn.execute(
        "INSERT INTO crew_background (id, project_id, name, template, trigger_kind, trigger_settings,
         budget_turns, budget_minutes, enabled, created_at, updated_at, daily_runs, daily_turns, utc_offset_minutes)
         VALUES ('old', 'project-1', 'Old', 'fix_failing_ci', 'schedule', '{\"every_hours\":6}',
                 10, 30, 1, 'created', 'updated', 2, 40, 600)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO crew_background_runs (id, background_id, state, stop_reason, turns_spent, minutes_spent,
         budget_turns, budget_minutes, review_waiting, review_reason, started_at, updated_at, ended_at)
         VALUES ('run-1', 'old', 'stopped', 'budget', 10, 30, 10, 30, 1, 'budget', 'started', 'updated', 'ended')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO crew_background_daily (background_id, run_id, day, engine, turns_spent)
         VALUES ('old', 'run-1', '2026-11-01', 'claude', 10)",
        [],
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&path, "watch-upgrade").unwrap();
    let upgrade = store.upgrade().expect("an upgrade");
    assert_eq!(
        (upgrade.from, upgrade.to),
        (before, *versions.last().unwrap()),
        "every later migration is applied too"
    );

    // Every column and row of the rebuilt table survived.
    let crew = store.background_crew("old").unwrap().unwrap();
    assert_eq!(crew.project_id, "project-1");
    assert_eq!(crew.name, "Old");
    assert_eq!(crew.template, "fix_failing_ci");
    assert_eq!(crew.trigger_kind, "schedule");
    assert_eq!(crew.trigger_settings, json!({ "every_hours": 6 }));
    assert_eq!((crew.budget_turns, crew.budget_minutes), (10, 30));
    assert_eq!((crew.daily_runs, crew.daily_turns), (2, 40));
    assert_eq!(crew.utc_offset_minutes, 600);
    assert!(crew.enabled);
    assert_eq!(
        (crew.created_at.as_str(), crew.updated_at.as_str()),
        ("created", "updated")
    );
    let run = store.background_run("run-1").unwrap().unwrap();
    assert_eq!(
        (
            run.background_id.as_str(),
            run.state.as_str(),
            run.stop_reason.as_deref(),
            run.turns_spent,
            run.minutes_spent,
            run.budget_turns,
            run.budget_minutes,
            run.review_waiting,
            run.review_reason.as_deref(),
            run.started_at.as_str(),
            run.updated_at.as_str(),
            run.ended_at.as_deref(),
        ),
        (
            "old",
            "stopped",
            Some("budget"),
            10,
            30,
            10,
            30,
            true,
            Some("budget"),
            "started",
            "updated",
            Some("ended"),
        )
    );
    let daily: u32 = store
        .reader()
        .query_row(
            "SELECT turns_spent FROM crew_background_daily WHERE background_id = 'old' AND run_id = 'run-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(daily, 10);

    // The rebuilt parent takes a watch, and its CHECK still refuses an unknown kind.
    store
        .writer()
        .execute(
            "INSERT INTO crew_background (id, project_id, name, template, trigger_kind, trigger_settings,
             budget_turns, budget_minutes, created_at, updated_at)
             VALUES ('watch', 'project-1', 'Watch', 'fix_failing_ci', 'watch',
                     '{\"command\":\"cargo test\",\"every_hours\":6,\"on_failing\":\"needs_you\"}', 1, 1, 'c', 'u')",
            [],
        )
        .unwrap();
    refused_by_table(
        store.writer().execute(
            "INSERT INTO crew_background (id, project_id, name, template, trigger_kind, trigger_settings,
             budget_turns, budget_minutes, created_at, updated_at)
             VALUES ('bad', 'project-1', 'Bad', 'fix_failing_ci', 'webhook', '{}', 1, 1, 'c', 'u')",
            [],
        ),
        "a webhook trigger has its own kind",
    );

    // The two tables exist, with the index later slices read.
    let exists = |name: &str| -> bool {
        store
            .reader()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = ?1)",
                [name],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert!(exists("crew_watch_state") && exists("crew_watch_changes"));
    assert!(exists("crew_watch_changes_by_crew"));
    store
        .writer()
        .execute(
            "INSERT INTO crew_watch_state (background_id, last_result, baseline_done, error_streak, last_state)
             VALUES ('watch', 'pass', 1, 2, 'passing')",
            [],
        )
        .unwrap();
    store
        .writer()
        .execute(
            "INSERT INTO crew_watch_changes (background_id, kind, at_unix, exit_code, action, tail)
             VALUES ('watch', 'baseline', 1, 0, 'none', 'ok')",
            [],
        )
        .unwrap();

    // The table's own rules still hold: the budget trigger and the case-folded name index.
    refused_by_table(
        store.writer().execute(
            "UPDATE crew_background SET budget_turns = 99 WHERE id = 'old'",
            [],
        ),
        "the budget it was given cannot be changed",
    );
    refused_by_table(
        store.writer().execute(
            "INSERT INTO crew_background (id, project_id, name, template, trigger_kind, trigger_settings,
             budget_turns, budget_minutes, created_at, updated_at)
             VALUES ('same-name', 'project-1', 'OLD', 'fix_failing_ci', 'schedule', '{}', 1, 1, 'c', 'u')",
            [],
        ),
        "the name index is case-folded",
    );

    // Deleting a crew cascades its runs, its daily rows and its watch rows.
    store
        .writer()
        .execute("DELETE FROM crew_background WHERE id = 'old'", [])
        .unwrap();
    store
        .writer()
        .execute("DELETE FROM crew_background WHERE id = 'watch'", [])
        .unwrap();
    for table in [
        "crew_background_runs",
        "crew_background_daily",
        "crew_watch_state",
        "crew_watch_changes",
    ] {
        let left: u32 = store
            .reader()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(left, 0, "{table}");
    }
}

#[test]
fn migration_82_keeps_background_rows_and_lets_a_run_never_start() {
    let versions: Vec<i64> = migrations::MIGRATIONS.iter().map(|(v, _)| *v).collect();
    assert!(versions.contains(&82));
    let before = *versions
        .iter()
        .filter(|version| **version < 82)
        .max()
        .unwrap();

    let dir = TempDir::new();
    let path = dir.path().join("old.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON; CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at TEXT NOT NULL)").unwrap();
    for (version, sql) in migrations::MIGRATIONS.iter().filter(|(v, _)| *v < 82) {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1,'fixture')",
            [version],
        )
        .unwrap();
    }
    // A crew from before the slice, with a run and its daily row.
    conn.execute(
        "INSERT INTO crew_background (id, project_id, name, template, trigger_kind, trigger_settings,
         budget_turns, budget_minutes, enabled, created_at, updated_at, daily_runs, daily_turns, utc_offset_minutes)
         VALUES ('old', 'project-1', 'Old', 'fix_failing_ci', 'schedule', '{\"every_hours\":6}',
                 10, 30, 1, 'created', 'updated', 2, 40, 600)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO crew_background_runs (rowid, id, background_id, state, stop_reason, turns_spent, minutes_spent,
         budget_turns, budget_minutes, review_waiting, review_reason, started_at, updated_at, ended_at)
         VALUES (7, 'run-1', 'old', 'stopped', 'budget', 10, 30, 10, 30, 1, 'budget', 'started', 'updated', 'ended')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO crew_background_daily (background_id, run_id, day, engine, turns_spent)
         VALUES ('old', 'run-1', '2026-11-01', 'claude', 10)",
        [],
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&path, "not-started-upgrade").unwrap();
    let upgrade = store.upgrade().expect("an upgrade");
    assert_eq!(
        (upgrade.from, upgrade.to),
        (before, *versions.last().unwrap()),
        "every later migration is applied too"
    );

    // Every column and row of the rebuilt run table survived, with no code attached to a run that stopped.
    let run = store.background_run("run-1").unwrap().unwrap();
    assert_eq!(
        (
            run.background_id.as_str(),
            run.state.as_str(),
            run.stop_reason.as_deref(),
            run.reason_code.as_deref(),
            run.turns_spent,
            run.minutes_spent,
            run.budget_turns,
            run.budget_minutes,
            run.review_waiting,
            run.review_reason.as_deref(),
            run.started_at.as_str(),
            run.ended_at.as_deref(),
        ),
        (
            "old",
            "stopped",
            Some("budget"),
            None,
            10,
            30,
            10,
            30,
            true,
            Some("budget"),
            "started",
            Some("ended"),
        )
    );
    assert_eq!(run.updated_at, "updated");
    let rowid: i64 = store
        .reader()
        .query_row(
            "SELECT rowid FROM crew_background_runs WHERE id = 'run-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        rowid, 7,
        "the runs page's tie-break rowid survived the rebuild"
    );
    // The daily ledger's run link survived the rebuild of both tables, and still cascades.
    let daily: u32 = store
        .reader()
        .query_row(
            "SELECT turns_spent FROM crew_background_daily WHERE background_id = 'old' AND run_id = 'run-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(daily, 10);
    store
        .writer()
        .execute("DELETE FROM crew_background_runs WHERE id = 'run-1'", [])
        .unwrap();
    let left: u32 = store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM crew_background_daily WHERE run_id = 'run-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(left, 0, "the recreated ledger link still cascades");

    // A run that never started is stopped with the code alone: no stop reason, nothing spent, nobody waiting.
    store
        .writer()
        .execute(
            "INSERT INTO crew_background_runs (id, background_id, state, reason_code, budget_turns, budget_minutes,
             started_at, updated_at, ended_at)
             VALUES ('run-2', 'old', 'stopped', 'disk_low', 10, 30, 's', 's', 's')",
            [],
        )
        .unwrap();
    let never = store.background_run("run-2").unwrap().unwrap();
    assert_eq!(
        (
            never.state.as_str(),
            never.stop_reason.as_deref(),
            never.reason_code.as_deref(),
            never.review_waiting,
            never.turns_spent,
            never.ended_at.is_some(),
        ),
        ("stopped", None, Some("disk_low"), false, 0, true)
    );
    // The table's own rules still hold: a stopped row needs one of the two reasons and never both, a running row has
    // neither, and the budget it was given cannot be changed.
    for (name, sql) in [
        (
            "stopped with neither",
            "INSERT INTO crew_background_runs (id, background_id, state, budget_turns, budget_minutes, started_at,
             updated_at, ended_at) VALUES ('bad-1', 'old', 'stopped', 10, 30, 's', 's', 's')",
        ),
        (
            "stopped with both",
            "INSERT INTO crew_background_runs (id, background_id, state, stop_reason, reason_code, budget_turns,
             budget_minutes, started_at, updated_at, ended_at)
             VALUES ('bad-2', 'old', 'stopped', 'budget', 'disk_low', 10, 30, 's', 's', 's')",
        ),
        (
            "running with a code",
            "INSERT INTO crew_background_runs (id, background_id, state, reason_code, budget_turns, budget_minutes,
             started_at, updated_at) VALUES ('bad-3', 'old', 'running', 'disk_low', 10, 30, 's', 's')",
        ),
    ] {
        refused_by_table(store.writer().execute(sql, []), name);
    }
    refused_by_table(
        store.writer().execute(
            "UPDATE crew_background_runs SET budget_turns = 99 WHERE id = 'run-2'",
            [],
        ),
        "the budget a run was given cannot be changed",
    );

    // The rebuilt index and link still hold: only one run of a crew runs, and deleting the crew cascades both tables.
    store
        .writer()
        .execute(
            "INSERT INTO crew_background_runs (id, background_id, state, budget_turns, budget_minutes, started_at,
             updated_at) VALUES ('run-3', 'old', 'running', 10, 30, 'r', 'r')",
            [],
        )
        .unwrap();
    refused_by_table(
        store.writer().execute(
            "INSERT INTO crew_background_runs (id, background_id, state, budget_turns, budget_minutes, started_at,
             updated_at) VALUES ('run-4', 'old', 'running', 10, 30, 'r', 'r')",
            [],
        ),
        "two runs of one crew ran at once",
    );
    // A ledger row of the live run, so the crew's own delete has something to cascade (run-1's was removed above).
    store
        .writer()
        .execute(
            "INSERT INTO crew_background_daily (background_id, run_id, day, engine, turns_spent)
             VALUES ('old', 'run-3', '2026-11-02', 'claude', 5)",
            [],
        )
        .unwrap();
    store
        .writer()
        .execute("DELETE FROM crew_background WHERE id = 'old'", [])
        .unwrap();
    for table in ["crew_background_runs", "crew_background_daily"] {
        let left: u32 = store
            .reader()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(left, 0, "{table}");
    }
}

#[test]
fn a_watch_turned_off_writes_one_turned_off_row_in_the_switch() {
    let dir = TempDir::new();
    let store = store(&dir);
    let settings = json!({ "command": "cargo test", "every_hours": 6, "on_failing": "needs_you" });
    let crew = store
        .create_background_crew(
            &NewBackground {
                project_id: "project-1",
                name: "Watch",
                template: "fix_failing_ci",
                trigger_kind: "watch",
                trigger_settings: &settings,
                budget_turns: 10,
                budget_minutes: 30,
                daily_runs: 4,
                daily_turns: 40,
                utc_offset_minutes: 600,
            },
            "user",
        )
        .unwrap();
    assert!(!crew.enabled);

    // An off crew turned off again, or an on crew turned on, writes nothing.
    store
        .set_background_enabled(&crew.id, false, "user")
        .unwrap();
    store
        .set_background_enabled(&crew.id, true, "user")
        .unwrap();
    assert_eq!(store.watch_changes_page(&crew.id, 10, 0).unwrap().1, 0);
    // Enabled again while already enabled: still nothing.
    store
        .set_background_enabled(&crew.id, true, "user")
        .unwrap();
    assert_eq!(store.watch_changes_page(&crew.id, 10, 0).unwrap().1, 0);

    // The person's Off writes one turned_off row in the same transaction as the switch.
    store
        .set_background_enabled(&crew.id, false, "user")
        .unwrap();
    let (rows, total) = store.watch_changes_page(&crew.id, 10, 0).unwrap();
    assert_eq!(total, 1);
    assert_eq!(
        (rows[0].kind.as_str(), rows[0].action.as_str()),
        ("turned_off", "none")
    );
    assert_eq!(rows[0].exit_code, None);
    assert_eq!(rows[0].tail, None);

    // A second off writes no second row, and a crew that is not a watch gets no watch row.
    store
        .set_background_enabled(&crew.id, false, "user")
        .unwrap();
    assert_eq!(store.watch_changes_page(&crew.id, 10, 0).unwrap().1, 1);
    let plain = store
        .create_background_crew(&new_crew("Plain", &json!({})), "user")
        .unwrap();
    store
        .set_background_enabled(&plain.id, true, "user")
        .unwrap();
    store
        .set_background_enabled(&plain.id, false, "user")
        .unwrap();
    assert_eq!(store.watch_changes_page(&plain.id, 10, 0).unwrap().1, 0);
}
