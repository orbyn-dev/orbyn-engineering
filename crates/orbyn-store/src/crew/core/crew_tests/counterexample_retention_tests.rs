//! Counterexamples retention: table caps auto-prune terminal rows instead of wedging the
//! project.
use orbyn_contracts::{CounterexampleFinding, CounterexampleRun, CounterexampleScenario};
use rusqlite::params;
use serde_json::json;

use super::{CoreError, NewProject, Store};
use crate::testing::TempDir;

fn open() -> (TempDir, Store) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
    (dir, store)
}

fn add_project(store: &Store, dir: &TempDir) -> String {
    let project = store
        .add_project(NewProject {
            path: &dir.path().join("repo").to_string_lossy(),
            name: "Retention",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "test").unwrap();
    project.id
}

fn at(offset: u32) -> String {
    format!("2026-12-16T01:{:02}:{:02}Z", offset / 60, offset % 60)
}

fn scenario(
    project: &str,
    id: &str,
    version: u32,
    status: &str,
    offset: u32,
) -> CounterexampleScenario {
    serde_json::from_value(json!({
        "id": id,
        "projectId": project,
        "version": version,
        "title": "Switching reviews keeps the detail",
        "spec": {
            "fixture": "reviewsSwitchIdentity",
            "items": [
                { "key": "old", "label": "#41", "title": "First layer" },
                { "key": "new", "label": "#42", "title": "Second layer" }
            ],
            "rule": "identity",
            "steps": [
                { "kind": "open" },
                { "kind": "select", "item": "old" },
                { "kind": "select", "item": "new" }
            ],
            "cache": "cold"
        },
        "digest": format!("{id}-{version}-digest"),
        "fixtureDigest": "f".repeat(64),
        "status": status,
        "source": { "kind": "manual" },
        "createdAt": at(offset),
        "updatedAt": at(offset)
    }))
    .unwrap()
}

fn run(project: &str, id: &str, status: &str, offset: u32) -> CounterexampleRun {
    serde_json::from_value(json!({
        "id": id,
        "projectId": project,
        "scenarioId": "scenario-1",
        "scenarioVersion": 1,
        "digest": "a".repeat(64),
        "fixture": "reviewsSwitchIdentity",
        "fixtureDigest": "f".repeat(64),
        "revision": "runner",
        "status": status,
        "createdAt": at(offset),
        "updatedAt": at(offset)
    }))
    .unwrap()
}

fn finding(project: &str, id: &str, state: &str, offset: u32) -> CounterexampleFinding {
    serde_json::from_value(json!({
        "id": id,
        "projectId": project,
        "scenarioId": "scenario-1",
        "scenarioVersion": 1,
        "scenarioDigest": "a".repeat(64),
        "runId": format!("run-{id}"),
        "digest": format!("digest-{id}"),
        "title": "Switching reviews keeps the detail",
        "state": state,
        "confidence": "repeatable",
        "violation": "bodyMismatch",
        "summary": "The detail header named #42 while the visible body belonged to #41.",
        "attempts": 0,
        "sourceRevision": "runner",
        "createdAt": at(offset),
        "updatedAt": at(offset)
    }))
    .unwrap()
}

fn insert_record(store: &Store, sql: &str, params: impl rusqlite::Params) {
    store.writer().execute(sql, params).unwrap();
}

fn count(store: &Store, table: &str, project: &str) -> i64 {
    store
        .reader()
        .query_row(
            &format!("SELECT count(*) FROM {table} WHERE project_id=?1"),
            [project],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn table_caps_prune_terminal_rows_and_keep_the_newest_records() {
    let (dir, store) = open();
    let project = add_project(&store, &dir);
    for index in 0..200u32 {
        let record = serde_json::to_string(&scenario(
            &project,
            &format!("scn-{index}"),
            1,
            "superseded",
            index,
        ))
        .unwrap();
        insert_record(
            &store,
            "INSERT INTO crew_counterexample_scenarios
             (id, project_id, version, record, digest, status, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                format!("scn-{index}"),
                project,
                1i64,
                record,
                format!("scn-{index}-digest"),
                "superseded",
                at(index),
            ],
        );
    }
    for index in 0..200u32 {
        let record =
            serde_json::to_string(&run(&project, &format!("run-{index}"), "passed", index))
                .unwrap();
        insert_record(
            &store,
            "INSERT INTO crew_counterexample_runs
             (id, project_id, scenario_id, scenario_version, record, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                format!("run-{index}"),
                project,
                "scenario-1",
                1i64,
                record,
                at(index),
            ],
        );
    }
    let mut protected = finding(&project, "find-protected", "open", 5);
    protected.scenario_id = "scn-0".into();
    store.counterexample_insert_finding(&protected).unwrap();
    for index in 0..100u32 {
        let record = serde_json::to_string(&finding(
            &project,
            &format!("find-{index}"),
            "dismissed",
            index,
        ))
        .unwrap();
        insert_record(
            &store,
            "INSERT INTO crew_counterexample_findings
             (id, project_id, run_id, record, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                format!("find-{index}"),
                project,
                format!("run-find-{index}"),
                record,
                at(index),
            ],
        );
    }
    store
        .counterexample_add_scenario(&scenario(&project, "fresh", 1, "active", 999), None)
        .unwrap();
    store
        .counterexample_insert_run(&run(&project, "run-fresh", "passed", 999))
        .unwrap();
    store
        .counterexample_insert_finding(&finding(&project, "find-fresh", "open", 999))
        .unwrap();
    assert_eq!(
        count(&store, "crew_counterexample_scenarios", &project),
        200
    );
    assert_eq!(count(&store, "crew_counterexample_runs", &project), 200);
    assert_eq!(count(&store, "crew_counterexample_findings", &project), 100);
    assert!(
        store
            .counterexample_scenario(&project, "fresh", None)
            .is_ok()
    );
    assert!(
        store
            .counterexample_scenario(&project, "scn-0", None)
            .is_ok()
    );
    assert!(
        store
            .counterexample_scenario(&project, "scn-1", None)
            .is_err()
    );
    assert!(store.counterexample_run(&project, "run-fresh").is_ok());
    assert!(store.counterexample_finding(&project, "find-fresh").is_ok());
    assert!(store.counterexample_run(&project, "run-0").is_err());
    assert!(store.counterexample_finding(&project, "find-0").is_err());
    let audit = store.list_audit(None, 300).unwrap();
    for action in [
        "crew.counterexamples.scenario.prune",
        "crew.counterexamples.run.prune",
        "crew.counterexamples.finding.prune",
    ] {
        assert!(audit.iter().any(|row| row.action == action), "{action}");
    }
}
