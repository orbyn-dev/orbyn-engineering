//! Slice C dispatch-intent index: atomic reserve/release, bounded retention, crash recovery and
//! fail-closed store errors. This is an index, not a task ledger.

use rusqlite::params;

use super::*;
use crate::crew::{
    DISPATCH_KEY_RETENTION_SECS, DispatchReservation, MAX_DISPATCH_KEYS_PER_PROJECT,
};

fn fresh() -> (TempDir, Store) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("dispatch-intents.sqlite3"), "epoch").unwrap();
    store
        .commit(|tx, _| {
            for (id, path) in [("proj-1", "/proj-1"), ("proj-cap", "/proj-cap")] {
                tx.execute(
                    "INSERT INTO projects (id, name, path, trusted, is_git, created_at)
                     VALUES (?1, 'repo', ?2, 1, 1, '2026-01-01T00:00:00Z')",
                    params![id, path],
                )?;
            }
            tx.execute(
                "INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at)
                 VALUES ('th-1', 'proj-1', 't', 'claude', '/proj-1', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    (dir, store)
}

#[test]
fn fresh_database_records_latest_migration_and_creates_the_index() {
    let (_dir, store) = fresh();
    let version: i64 = store
        .reader()
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(version, crate::migrations::MIGRATIONS.last().unwrap().0);
    let recorded: i64 = store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 143",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(recorded, 1);
    let has_table: bool = store
        .reader()
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'crew_dispatch_intents')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(has_table);
}

#[test]
fn reserve_is_atomic_and_release_deletes_only_the_matching_task() {
    let (_dir, store) = fresh();
    let first = store
        .reserve_crew_dispatch(
            "key-a",
            "proj-1",
            "th-1",
            "task-1",
            Some("goal-1"),
            Some("step-a"),
            "builder",
            1_000,
        )
        .unwrap();
    assert_eq!(first, DispatchReservation::Reserved);
    let record = store.crew_dispatch_intent("key-a").unwrap().unwrap();
    assert_eq!(record.task_id, "task-1");
    assert_eq!(record.goal_id.as_deref(), Some("goal-1"));
    assert_eq!(record.step_id.as_deref(), Some("step-a"));
    assert_eq!(record.created_at, 1_000);

    let duplicate = store
        .reserve_crew_dispatch(
            "key-a", "proj-1", "th-1", "task-2", None, None, "builder", 1_001,
        )
        .unwrap();
    assert_eq!(
        duplicate,
        DispatchReservation::Existing {
            task_id: "task-1".to_owned(),
            created_at: 1_000,
        }
    );
    assert_eq!(store.crew_dispatch_intent_count("proj-1").unwrap(), 1);

    assert!(!store.release_crew_dispatch("key-a", "other-task").unwrap());
    assert!(store.release_crew_dispatch("key-a", "task-1").unwrap());
    assert!(store.crew_dispatch_intent("key-a").unwrap().is_none());
    let again = store
        .reserve_crew_dispatch(
            "key-a", "proj-1", "th-1", "task-2", None, None, "builder", 1_002,
        )
        .unwrap();
    assert_eq!(again, DispatchReservation::Reserved);
}

#[test]
fn retention_prunes_old_keys_before_they_can_block_new_dispatch() {
    let (_dir, store) = fresh();
    store
        .reserve_crew_dispatch(
            "old", "proj-1", "th-1", "task-old", None, None, "builder", 1_000,
        )
        .unwrap();
    let later = 1_000 + DISPATCH_KEY_RETENTION_SECS + 1;
    store
        .reserve_crew_dispatch(
            "new", "proj-1", "th-1", "task-new", None, None, "builder", later,
        )
        .unwrap();
    assert!(store.crew_dispatch_intent("old").unwrap().is_none());
    assert_eq!(store.crew_dispatch_intent_count("proj-1").unwrap(), 1);
    assert_eq!(
        store.crew_dispatch_intent("new").unwrap().unwrap().task_id,
        "task-new"
    );
}

#[test]
fn per_project_cap_prunes_oldest_keys_and_keeps_the_new_reservation() {
    let (_dir, store) = fresh();
    let total = MAX_DISPATCH_KEYS_PER_PROJECT as usize;
    store
        .commit(|tx, _| {
            for index in 0..total {
                tx.execute(
                    "INSERT INTO crew_dispatch_intents
                     (dispatch_key, project_id, thread_id, task_id, goal_id, step_id, bot_id, created_at)
                     VALUES (?1, 'proj-cap', 'th-1', ?2, NULL, NULL, 'builder', ?3)",
                    params![format!("old-{index}"), format!("task-old-{index}"), index as i64],
                )?;
            }
            Ok(())
        })
        .unwrap();
    let now = total as i64 + 10;
    store
        .reserve_crew_dispatch(
            "newest", "proj-cap", "th-1", "task-new", None, None, "builder", now,
        )
        .unwrap();
    assert_eq!(
        store.crew_dispatch_intent_count("proj-cap").unwrap(),
        MAX_DISPATCH_KEYS_PER_PROJECT
    );
    assert!(store.crew_dispatch_intent("old-0").unwrap().is_none());
    assert!(store.crew_dispatch_intent("old-1").unwrap().is_some());
    assert!(store.crew_dispatch_intent("newest").unwrap().is_some());
}

#[test]
fn crash_recovery_repoints_only_the_stale_task_and_never_steals_a_newer_mapping() {
    let (_dir, store) = fresh();
    store
        .reserve_crew_dispatch(
            "key",
            "proj-1",
            "th-1",
            "task-stale",
            Some("goal"),
            Some("step"),
            "builder",
            1_000,
        )
        .unwrap();
    let recovered = store
        .recover_crew_dispatch(
            "key",
            "task-stale",
            "proj-1",
            "th-1",
            "task-fresh",
            Some("goal"),
            Some("step"),
            "builder",
            2_000,
        )
        .unwrap();
    assert_eq!(recovered, DispatchReservation::Reserved);
    assert_eq!(
        store.crew_dispatch_intent("key").unwrap().unwrap().task_id,
        "task-fresh"
    );
    let raced = store
        .recover_crew_dispatch(
            "key",
            "task-stale",
            "proj-1",
            "th-1",
            "task-loser",
            Some("goal"),
            Some("step"),
            "builder",
            2_001,
        )
        .unwrap();
    assert_eq!(
        raced,
        DispatchReservation::Existing {
            task_id: "task-fresh".to_owned(),
            created_at: 2_000,
        }
    );
    assert_eq!(
        store.crew_dispatch_intent("key").unwrap().unwrap().task_id,
        "task-fresh"
    );
    let inserted = store
        .recover_crew_dispatch(
            "missing-key",
            "task-stale",
            "proj-1",
            "th-1",
            "task-new",
            None,
            None,
            "builder",
            2_002,
        )
        .unwrap();
    assert_eq!(inserted, DispatchReservation::Reserved);
    assert_eq!(
        store
            .crew_dispatch_intent("missing-key")
            .unwrap()
            .unwrap()
            .task_id,
        "task-new"
    );
}

#[test]
fn store_errors_fail_closed_when_the_index_is_missing() {
    let (_dir, store) = fresh();
    store
        .commit(|tx, _| {
            tx.execute("DROP TABLE crew_dispatch_intents", [])?;
            Ok(())
        })
        .unwrap();
    assert!(
        store
            .reserve_crew_dispatch(
                "key", "proj-1", "th-1", "task", None, None, "builder", 1_000
            )
            .is_err(),
        "a missing index must fail closed, never dispatch without reservation"
    );
}
