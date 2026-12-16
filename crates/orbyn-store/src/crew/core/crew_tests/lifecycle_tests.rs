//! Crew task lifecycle transitions, messages, and thread mode persistence tests.

use orbyn_contracts::{CrewObject, CrewThreadMode};
use orbyn_util::util::primitives::crew_lifecycle::Next;

use super::*;

#[test]
fn creating_a_task_again_needs_the_same_key_and_run() {
    let (_dir, store) = open();
    let id = task(&store);
    // A corrected key (a different id) is refused, and the stored one stays.
    let mut corrected = key();
    corrected
        .protected_paths
        .push(orbyn_contracts::CrewPathPattern::new("extra/**").unwrap());
    corrected.id = CrewObject::AnswerKey(corrected.clone())
        .computed_id()
        .unwrap();
    let error = store
        .create_crew_task(&brief(), &corrected, "run-01")
        .unwrap_err();
    assert!(
        error.to_string().contains("different answer key"),
        "{error}"
    );
    assert_eq!(store.crew_answer_key(&id).unwrap(), Some(key()));
    // The same key under another run is refused too.
    let error = store
        .create_crew_task(&brief(), &key(), "run-02")
        .unwrap_err();
    assert!(error.to_string().contains("different run"), "{error}");
    assert_eq!(store.crew_task(&id).unwrap().unwrap().run_id, "run-01");
}

#[test]
fn a_worker_reads_the_brief_and_messages_but_nothing_with_the_checks() {
    let (_dir, store) = open();
    let id = task(&store);
    for text in [
        example!("message.valid.question"),
        example!("message.valid.blocker-to-lead"),
        example!("evidence.valid.test-pass"),
        example!("gate.valid.checks-by-code"),
        example!("result.valid.passed"),
    ] {
        store.add_crew_object(&id, &object(text)).unwrap();
    }
    let evidence = store.crew_evidence(&id).unwrap();
    assert!(
        evidence[0].command.as_str().contains("cargo test"),
        "the stored evidence names the command"
    );
    let shown = store.crew_worker_objects(&id, "worker-02").unwrap();
    let kinds: Vec<_> = shown
        .iter()
        .map(|o| CrewObject::from(o.clone()).type_name())
        .collect();
    assert_eq!(
        kinds,
        ["brief", "message"],
        "no evidence, gate, result or message to the lead"
    );
    let wire = serde_json::to_string(&shown).unwrap();
    for (label, secret) in [
        ("check command", evidence[0].command.as_str()),
        ("answer key id", key().id.as_str()),
        ("protected paths field", "protected_paths"),
        ("check id", "chk-tests"),
    ] {
        assert!(!wire.contains(secret), "a worker was shown the {label}");
    }
}

/// A message restated with another recipient, under its own content address.
fn message_to(to: &str, body: &str) -> CrewObject {
    let CrewObject::Message(mut message) = object(example!("message.valid.question")) else {
        unreachable!()
    };
    message.to = orbyn_contracts::CrewAddressee::new(to).unwrap();
    message.body = orbyn_contracts::CrewLongText::new(body).unwrap();
    message.wait_seconds = None;
    message.id = CrewObject::Message(message.clone()).computed_id().unwrap();
    CrewObject::Message(message)
}

#[test]
fn a_worker_sees_only_messages_to_all_or_to_itself() {
    let (_dir, store) = open();
    let id = task(&store);
    for (to, body) in [
        ("worker-01", "for A"),
        ("worker-02", "for B"),
        ("lead", "for the lead"),
        ("all", "for everyone"),
    ] {
        store.add_crew_object(&id, &message_to(to, body)).unwrap();
    }
    let bodies = |reader: &str| -> Vec<String> {
        store
            .crew_worker_objects(&id, reader)
            .unwrap()
            .into_iter()
            .filter_map(|o| match o {
                orbyn_contracts::WorkerObject::Message(m) => Some(m.body.to_string()),
                _ => None,
            })
            .collect()
    };
    // The example's author is worker-01, so its own broadcast is not shown back to it.
    assert_eq!(bodies("worker-01"), ["for A"]);
    assert_eq!(bodies("worker-02"), ["for B", "for everyone"]);
    assert_eq!(bodies("worker-03"), ["for everyone"]);
}

/// Migration 32: a task has a run row, and the task moves only along the lifecycle (H13).
#[test]
fn a_task_moves_only_along_the_lifecycle_and_a_pass_needs_evidence() {
    let (_dir, store) = open();
    let id = task(&store);
    store.add_crew_run(&id, "lead-thread", "worker-1").unwrap();
    let run = store.crew_run(&id).unwrap().unwrap();
    assert_eq!((run.attempts, run.worker_thread_id), (0, None));

    let state = |store: &Store| store.crew_task(&id).unwrap().unwrap().state;
    let refused =
        |to: &str, reason: Option<&str>| store.move_crew_task(&id, to, reason).unwrap_err();
    let transition_refused = |error: CoreError| {
        assert!(
            matches!(error, CoreError::InvalidTransition { .. }),
            "{error}"
        );
    };
    let reason_refused = |error: CoreError| {
        assert_eq!(
            refused_invalid(error),
            "a stopped task names its reason, and no other state has one"
        );
    };
    // `briefed` goes to `routed`, and not straight to `running`.
    transition_refused(refused("running", None));
    transition_refused(refused("verifying", None));
    assert_eq!(
        store.move_crew_task(&id, "routed", None).unwrap().state,
        "routed"
    );
    store
        .set_crew_worker(&id, "worker-thread", "/work", Some("abc"))
        .unwrap();
    assert_eq!(
        store.move_crew_task(&id, "running", None).unwrap().state,
        "running"
    );
    assert_eq!(
        store
            .crew_task_for_worker("worker-thread")
            .unwrap()
            .unwrap()
            .0
            .id,
        id
    );
    // Only `stopped` names a reason, and nothing passes without Evidence (H8).
    reason_refused(refused("stopped", None));
    reason_refused(refused("needs_person", Some("budget")));
    transition_refused(refused("passed", None));
    assert_eq!(state(&store), "running");

    // A report counts the attempt; a failure goes through `failed` to what the guard names.
    let attempt = |store: &Store, n: u32| {
        store
            .begin_crew_verification(&id, &format!("engine-run-{n}"), None)
            .unwrap();
        assert_eq!(state(store), "verifying");
    };
    attempt(&store, 1);
    let (moved, next) = store.fail_crew_verification(&id, "f1").unwrap();
    assert_eq!((moved.state.as_str(), next), ("running", Next::Retry));
    attempt(&store, 2);
    let (moved, next) = store.fail_crew_verification(&id, "f1").unwrap();
    assert_eq!(
        (moved.state.as_str(), next),
        ("changed_approach", Next::ChangeApproach)
    );
    // Only the core resumes the worker after a change of approach.
    assert!(matches!(
        store.begin_crew_verification(&id, "engine-run-x", None),
        Err(CoreError::InvalidTransition { .. })
    ));
    store.move_crew_task(&id, "running", None).unwrap();
    attempt(&store, 3);
    let (moved, next) = store.fail_crew_verification(&id, "f1").unwrap();
    assert_eq!((moved.state.as_str(), next), ("stopped", Next::Stop));
    let ended = store.crew_task(&id).unwrap().unwrap();
    assert_eq!(ended.stop_reason.as_deref(), Some("repeated_failure"));
    let run = store.crew_run(&id).unwrap().unwrap();
    assert_eq!(
        (run.failures, run.guard.streak, run.guard.approach_changed),
        (3, 3, true)
    );
    // A final task goes nowhere.
    for to in ["running", "passed", "cancelled", "needs_person"] {
        transition_refused(refused(to, None));
    }
    assert_eq!(
        refused_invalid(
            store
                .create_crew_task(&brief(), &key(), "run-02")
                .unwrap_err()
        ),
        format!("crew task {id} already exists with a different run"),
        "the same brief is one task with one run"
    );
}

/// KC8: a second death keeps `engine_error` for old readers and adds the typed detail; a person's re-run
/// answers the wait and clears the detail, while the reason every old reader sees stays.
#[test]
fn a_later_move_clears_the_stop_reason_and_its_detail() {
    let (_dir, store) = open();
    let id = task(&store);
    store.add_crew_run(&id, "lead-1", "worker-01").unwrap();
    for to in ["routed", "running"] {
        store.move_crew_task(&id, to, None).unwrap();
    }
    store
        .stop_crew_after_restart(&id, "already_resumed")
        .unwrap()
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE crew_tasks SET state = 'running' WHERE id = ?1",
            [&id],
        )
        .unwrap();

    let moved = store.move_crew_task(&id, "verifying", None).unwrap();
    assert_eq!(moved.state, "verifying");
    assert_eq!(
        (moved.stop_reason.as_deref(), moved.stop_detail.as_deref()),
        (None, None)
    );
}

/// H8: a pass names the Evidence this attempt made, and each id must be the task's.
#[test]
fn a_pass_needs_the_attempts_own_evidence() {
    let (_dir, store) = open();
    let id = task(&store);
    store.add_crew_run(&id, "lead-thread", "worker-1").unwrap();
    store.move_crew_task(&id, "routed", None).unwrap();
    store.move_crew_task(&id, "running", None).unwrap();
    store
        .begin_crew_verification(&id, "engine-run-1", None)
        .unwrap();
    let evidence = object(example!("evidence.valid.test-pass"));
    store.add_crew_object(&id, &evidence).unwrap();
    // Evidence from nowhere, or none, is not enough, and neither is any move to `passed`.
    for error in [
        store.pass_crew_task(&id, &[]).unwrap_err(),
        store
            .pass_crew_task(&id, &[format!("sha256:{}", "1".repeat(64))])
            .unwrap_err(),
        store.move_crew_task(&id, "passed", None).unwrap_err(),
    ] {
        assert_eq!(
            refused_invalid(error),
            "gate_needs_evidence: a task passes only with Evidence"
        );
    }
    assert_eq!(store.crew_task(&id).unwrap().unwrap().state, "verifying");
    let ids = [evidence.id().as_str().to_owned()];
    assert_eq!(store.pass_crew_task(&id, &ids).unwrap().state, "passed");
}

/// An explicit Solo turn survives a restart and is forgotten with its thread.
#[test]
fn a_crew_thread_mode_survives_a_restart_and_is_deleted_with_its_thread() {
    let dir = TempDir::new();
    let path = dir.path().join("orbyn.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    let project = store
        .add_project(NewProject {
            path: dir.path().to_str().unwrap(),
            name: "Project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Solo thread".into(),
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

    assert_eq!(store.crew_thread_mode(&thread.id).unwrap(), None);
    store
        .set_crew_thread_mode(&thread.id, CrewThreadMode::Solo)
        .unwrap();
    drop(store);

    let store = Store::open(&path, "epoch-b").unwrap();
    assert_eq!(
        store.crew_thread_mode(&thread.id).unwrap(),
        Some(CrewThreadMode::Solo)
    );
    store.delete_thread(&thread.id, "test").unwrap();
    assert_eq!(store.crew_thread_mode(&thread.id).unwrap(), None);
}
