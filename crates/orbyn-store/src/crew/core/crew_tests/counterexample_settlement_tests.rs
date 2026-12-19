//! Atomic Counterexamples settlement failure-injection tests.
use orbyn_contracts::{
    AgUiEvent, ComparisonState, CounterexampleFinding, CounterexampleRun, RunStatus,
};
use serde_json::json;

use super::{NewProject, NewThread, Store};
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

#[test]
fn failed_finding_event_insert_rolls_back_the_run_settlement_and_finding() {
    let (dir, store) = open();
    let project = add_project(&store, &dir);
    let thread = store
        .create_thread(NewThread {
            project_id: project.clone(),
            title: "chief".into(),
            engine: "alpha".into(),
            model: None,
            cwd: dir.path().to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    store
        .counterexample_insert_run(&run(&project, "run-1", "running", 1))
        .unwrap();
    store
        .writer()
        .execute_batch(
            "CREATE TRIGGER fail_event BEFORE INSERT ON thread_events
             BEGIN SELECT RAISE(ABORT, 'injected'); END;",
        )
        .unwrap();
    let mut finding = finding(&project, "find-1", 2);
    finding.thread_id = Some(thread.id.clone());
    let events = vec![
        AgUiEvent::Custom {
            name: "crew.counterexample_finding".into(),
            value: json!({"findingId": "find-1"}),
        },
        AgUiEvent::TextMessageStart {
            message_id: "m1".into(),
            role: "assistant".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: "m1".into(),
            delta: "finding".into(),
        },
        AgUiEvent::TextMessageEnd {
            message_id: "m1".into(),
        },
    ];
    let settle = |store: &Store| {
        store.counterexample_settle_run(
            &project,
            "run-1",
            "finish",
            |row| {
                if row.status == RunStatus::Running {
                    row.status = RunStatus::Failed;
                    row.finished_at = Some(at(3));
                }
                Ok(())
            },
            Some((&finding, events.clone())),
        )
    };
    let count = |store: &Store| -> i64 {
        store
            .reader()
            .query_row(
                "SELECT count(*) FROM thread_events WHERE thread_id=?1",
                [&thread.id],
                |row| row.get(0),
            )
            .unwrap()
    };
    let result = settle(&store);
    assert!(result.is_err(), "{result:?}");
    let after = store.counterexample_run(&project, "run-1").unwrap();
    assert_eq!(
        after.status,
        RunStatus::Running,
        "the run settles with its finding and events or not at all"
    );
    assert!(store.counterexample_finding(&project, "find-1").is_err());
    assert_eq!(count(&store), 0);
    store
        .writer()
        .execute_batch("DROP TRIGGER fail_event")
        .unwrap();
    settle(&store).unwrap();
    let after = store.counterexample_run(&project, "run-1").unwrap();
    assert_eq!(after.status, RunStatus::Failed);
    assert!(store.counterexample_finding(&project, "find-1").is_ok());
    assert_eq!(
        count(&store),
        4,
        "all four finding events commit with the finding"
    );
    settle(&store).unwrap();
    assert_eq!(store.counterexample_findings(&project).unwrap().len(), 1);
    assert_eq!(
        count(&store),
        4,
        "re-settling the same run adds no duplicate finding or events"
    );
}

#[test]
fn failed_event_insert_rolls_back_the_comparison_settlement() {
    let (dir, store) = super::comparison_tests::open();
    let project = super::comparison_tests::add_project(&store, &dir, "Trusted", true);
    let mut record = super::comparison_tests::comparison(&project, "cmp-rollback");
    record.state = ComparisonState::Running;
    store.counterexample_insert_comparison(&record).unwrap();
    let thread = store
        .create_thread(super::NewThread {
            project_id: project.clone(),
            title: "chief".into(),
            engine: "alpha".into(),
            model: None,
            cwd: dir.path().to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    store
        .writer()
        .execute_batch(
            "CREATE TRIGGER fail_event BEFORE INSERT ON thread_events
             BEGIN SELECT RAISE(ABORT, 'injected'); END;",
        )
        .unwrap();
    let events = vec![orbyn_contracts::AgUiEvent::TextMessageContent {
        message_id: "m1".into(),
        delta: "settled".into(),
    }];
    let result = store.counterexample_settle_comparison(
        &project,
        "cmp-rollback",
        "comparison.finish",
        |row| {
            row.state = ComparisonState::NoQuestion;
            Ok(())
        },
        Some((&thread.id, &events)),
    );
    assert!(result.is_err(), "{result:?}");
    let after = store
        .counterexample_comparison(&project, "cmp-rollback")
        .unwrap();
    assert_eq!(after.state, ComparisonState::Running);
}
