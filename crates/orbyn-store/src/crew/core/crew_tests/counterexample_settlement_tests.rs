//! Atomic Counterexamples settlement failure-injection tests.
use orbyn_contracts::{AgUiEvent, ComparisonState, RunStatus};
use serde_json::json;

use super::comparison_tests::add_project;
use super::counterexample_retention_tests::{at, finding_in, run};
use super::{NewThread, Store, open};

#[test]
fn failed_finding_insert_rolls_back_the_run_settlement() {
    let (dir, store) = open();
    let project = add_project(&store, &dir, "Settlement", true);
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
    let finding = finding_in(&project, "find-1", "run-1", "open", 2);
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
    let project = add_project(&store, &dir, "Settlement", true);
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
    let mut finding = finding_in(&project, "find-1", "run-1", "open", 2);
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
    let (dir, store) = open();
    let project = add_project(&store, &dir, "Trusted", true);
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
