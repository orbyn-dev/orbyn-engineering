//! Independent oracle store and migration 115 tests.

use rusqlite::{Connection, params};

use super::*;
use crate::testing::TempDir;
use orbyn_util::util::primitives::crew_types::{ProjectOracleSettings, RunnerKind};

fn open() -> (TempDir, Store) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.db"), "oracle-test").unwrap();
    (dir, store)
}

fn project(store: &Store, path: &str) -> String {
    store
        .add_project(NewProject {
            path,
            name: "p",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap()
        .id
}

fn add_task(store: &Store, id: &str) {
    store
        .writer()
        .execute(
            "INSERT INTO crew_tasks (id, crew_id, run_id, created_at, updated_at)
             VALUES (?1, 'crew-1', ?2, 't', 't')",
            params![id, format!("run-{id}")],
        )
        .unwrap();
}

#[test]
fn migration_115_follows_114_and_applies_on_existing_db() {
    let versions: Vec<i64> = migrations::MIGRATIONS.iter().map(|(v, _)| *v).collect();
    assert!(versions.windows(2).all(|w| w[1] == w[0] + 1));
    assert!(versions.contains(&115));

    let dir = TempDir::new();
    let path = dir.path().join("at114.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON; CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at TEXT NOT NULL)").unwrap();
    for (version, sql) in migrations::MIGRATIONS.iter().filter(|(v, _)| *v <= 114) {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1,'fixture')",
            [version],
        )
        .unwrap();
    }
    drop(conn);

    let store = Store::open(&path, "oracle-upgrade").unwrap();
    let upgrade = store.upgrade().expect("an upgrade");
    assert_eq!(
        (upgrade.from, upgrade.to),
        (114, migrations::MIGRATIONS.last().unwrap().0)
    );
    assert_eq!(
        store.crew_oracle_settings("none").unwrap(),
        ProjectOracleSettings::default()
    );
    assert!(!store.crew_oracle_settings("none").unwrap().enabled);
    drop(store);
    assert!(
        Store::open(&path, "oracle-reopen")
            .unwrap()
            .upgrade()
            .is_none()
    );
}

#[test]
fn oracle_settings_default_off_save_roundtrip_and_audit() {
    let (_dir, store) = open();
    let p = project(&store, "/repo/oracle");
    let defaults = store.crew_oracle_settings(&p).unwrap();
    assert!(!defaults.enabled);
    assert!(!defaults.gate_enabled);
    assert_eq!(defaults.runner_kind, RunnerKind::MutationRunner);
    assert!(!store.crew_oracle_settings_saved(&p).unwrap());

    let err = store
        .set_crew_oracle_settings("missing", &defaults, 100)
        .unwrap_err();
    assert!(matches!(err, CoreError::NotFound(_)));

    let custom = ProjectOracleSettings {
        enabled: true,
        runner_kind: RunnerKind::SecondEngine,
        engine_id: Some("codex".into()),
        tool_command: None,
        gate_enabled: true,
        rounds: 3,
    };
    store.set_crew_oracle_settings(&p, &custom, 200).unwrap();
    assert!(store.crew_oracle_settings_saved(&p).unwrap());
    assert_eq!(store.crew_oracle_settings(&p).unwrap(), custom);

    let audit_count: i64 = store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM audit_events WHERE action = 'crew.oracle.settings' AND target = ?1",
            [&p],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(audit_count, 1);
}

#[test]
fn oracle_runs_record_and_query_by_task_commit_and_project() {
    let (_dir, store) = open();
    let p = project(&store, "/repo/runs");
    let task_id = format!("sha256:{:064x}", 7u32);
    add_task(&store, &task_id);

    let run = OracleRunRecord {
        id: "or-1".into(),
        project_id: p.clone(),
        task_id: task_id.clone(),
        commit_sha: "a".repeat(40),
        runner_kind: RunnerKind::MutationRunner,
        status: "failed".into(),
        tool_name: Some("cargo-mutants".into()),
        tool_version: Some("25.0.0".into()),
        author_engine: Some("codex".into()),
        author_family: Some("codex".into()),
        author_model: Some("GPT-5.5".into()),
        builder_engine: Some("claude".into()),
        builder_family: Some("claude".into()),
        builder_model: Some("Sonnet 5.5".into()),
        independence: Some("another_vendor".into()),
        made: 10,
        killed: 0,
        survived: 10,
        round: 1,
        max_rounds: 2,
        summary: "All 10 mutants survived.".into(),
        setup_hint: None,
        survivors: vec![crew_oracle::StoredOracleSurvivor {
            id: "m1".into(),
            file: "src/lib.rs".into(),
            line: 42,
            change: "x > 0 -> x >= 0".into(),
        }],
        checks: vec![crew_oracle::StoredOracleCheck {
            id: "c1".into(),
            text: "rejects zero".into(),
            file: "tests/lib.rs".into(),
            killed: 0,
        }],
        created_unix: 1_000,
        finished_unix: Some(1_010),
    };

    store.record_crew_oracle_run(&run).unwrap();
    let by_task = store.crew_oracle_runs_for_task(&task_id).unwrap();
    assert_eq!(by_task, vec![run.clone()]);
    let by_commit = store
        .crew_oracle_run_for_commit(&task_id, &"a".repeat(40))
        .unwrap();
    assert_eq!(by_commit, Some(run.clone()));
    assert!(
        store
            .crew_oracle_run_for_commit(&task_id, &"b".repeat(40))
            .unwrap()
            .is_none()
    );
    let by_project = store.crew_oracle_runs_for_project(&p, 500, 50).unwrap();
    assert_eq!(by_project, vec![run]);
    assert!(
        store
            .crew_oracle_runs_for_project(&p, 1_001, 50)
            .unwrap()
            .is_empty()
    );
}
