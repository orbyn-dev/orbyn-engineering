//! Atomic Counterexamples settlement failure-injection tests.
use orbyn_contracts::{CounterexampleFinding, CounterexampleRun, RunStatus};
use serde_json::json;

use super::{NewProject, Store};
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
            name: "Settlement",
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

fn finding(project: &str, id: &str, offset: u32) -> CounterexampleFinding {
    serde_json::from_value(json!({
        "id": id,
        "projectId": project,
        "scenarioId": "scenario-1",
        "scenarioVersion": 1,
        "scenarioDigest": "a".repeat(64),
        "runId": "run-1",
        "digest": format!("digest-{id}"),
        "title": "Switching reviews keeps the detail",
        "state": "open",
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

#[test]
fn failed_finding_insert_rolls_back_the_run_settlement() {
    let (dir, store) = open();
    let project = add_project(&store, &dir);
    store
        .counterexample_insert_run(&run(&project, "run-1", "running", 1))
        .unwrap();
    store
        .writer()
        .execute_batch(
            "CREATE TRIGGER fail_finding BEFORE INSERT ON crew_counterexample_findings
             BEGIN SELECT RAISE(ABORT, 'injected'); END;",
        )
        .unwrap();
    let finding = finding(&project, "find-1", 2);
    let result = store.counterexample_settle_run(
        &project,
        "run-1",
        "finish",
        |row| {
            row.status = RunStatus::Failed;
            row.finished_at = Some(at(3));
            Ok(())
        },
        Some((&finding, vec![])),
    );
    assert!(result.is_err(), "{result:?}");
    let after = store.counterexample_run(&project, "run-1").unwrap();
    assert_eq!(after.status, RunStatus::Running);
    assert!(store.counterexample_finding(&project, "find-1").is_err());
}
