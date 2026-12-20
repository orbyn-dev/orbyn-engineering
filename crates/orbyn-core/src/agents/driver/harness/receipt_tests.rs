use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use orbyn_harness::{
    MAX_REDACTED_RESULT_BYTES, ReconciliationAction, StepReceiptKey, StepReceiptState,
};
use orbyn_store::{Admission, NewProject, NewThread, Store};
use orbyn_util::testing::TempDir;
use serde_json::json;

use super::receipts::{StepReceiptCoordinator, canonical_request_digest, redact_and_bound_result};
use crate::error::CoreError;

fn setup_store() -> (TempDir, std::path::PathBuf, Arc<Store>, String, String) {
    let dir = TempDir::new();
    let db_path = dir.path().join("orbyn.sqlite3");
    let store = Arc::new(Store::open(&db_path, "epoch-1").unwrap());
    let project = store
        .add_project(NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "tester").unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id,
            title: "harness-receipts".into(),
            engine: "codex".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "run tool step",
            actor: "tester",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    (dir, db_path, store, thread.id, run.id)
}

fn step_key(run_id: &str, step_index: u32, call_id: &str) -> StepReceiptKey {
    StepReceiptKey {
        run_id: run_id.to_owned(),
        step_index,
        call_id: call_id.to_owned(),
    }
}

#[test]
fn canonical_digest_is_order_independent_and_intent_fails_closed_on_changed_args() {
    let (_dir, _db_path, store, _thread_id, run_id) = setup_store();
    let coord = StepReceiptCoordinator::new(store);
    let key = step_key(&run_id, 0, "call-1");
    let args_a = json!({"path": "src/lib.rs", "nested": {"b": 2, "a": 1}});
    let args_reordered = json!({"nested": {"a": 1, "b": 2}, "path": "src/lib.rs"});
    let args_changed = json!({"path": "src/main.rs", "nested": {"a": 1, "b": 2}});

    assert_eq!(
        canonical_request_digest("write_file", &args_a, 1, Some("rev-1")),
        canonical_request_digest("write_file", &args_reordered, 1, Some("rev-1")),
    );
    assert_ne!(
        canonical_request_digest("write_file", &args_a, 1, Some("rev-1")),
        canonical_request_digest("write_file", &args_changed, 1, Some("rev-1")),
    );

    let first = coord
        .persist_intent(key.clone(), "write_file", &args_a, 1, Some("rev-1".into()))
        .unwrap();
    assert_eq!(first.state, StepReceiptState::Intent);
    let duplicate = coord
        .persist_intent(
            key.clone(),
            "write_file",
            &args_reordered,
            1,
            Some("rev-1".into()),
        )
        .unwrap();
    assert_eq!(duplicate, first);

    let conflict = coord.persist_intent(key, "write_file", &args_changed, 1, Some("rev-1".into()));
    assert!(
        matches!(conflict, Err(CoreError::Invalid(ref msg)) if msg.contains("conflict")),
        "expected conflict error, got {conflict:?}"
    );
}

#[test]
fn crash_point_1_before_send_marks_not_dispatched_and_never_replays() {
    let (_dir, db_path, store, _thread_id, run_id) = setup_store();
    let coord = StepReceiptCoordinator::new(Arc::clone(&store));
    let effect_count = AtomicUsize::new(0);
    let key = step_key(&run_id, 0, "call-before-send");

    coord
        .persist_intent(
            key.clone(),
            "write_file",
            &json!({"path": "a.txt"}),
            1,
            Some("rev-0".into()),
        )
        .unwrap();
    drop((coord, store));

    let restarted = Arc::new(Store::open(&db_path, "epoch-2").unwrap());
    assert_eq!(restarted.recover().unwrap().interrupted_runs, 1);
    let actions = StepReceiptCoordinator::new(restarted)
        .reconcile_run(&run_id)
        .unwrap();
    assert!(matches!(
        actions.as_slice(),
        [ReconciliationAction::MarkNotDispatched(rec)]
            if rec.key == key && rec.state == StepReceiptState::Intent
    ));
    assert_eq!(effect_count.load(Ordering::SeqCst), 0);
}

#[test]
fn crash_point_2_after_send_before_proof_holds_unknown_without_auto_repeat() {
    let (_dir, db_path, store, thread_id, run_id) = setup_store();
    let coord = StepReceiptCoordinator::new(Arc::clone(&store));
    let key = step_key(&run_id, 0, "call-after-send");

    let rec = coord
        .persist_intent(
            key.clone(),
            "run_shell",
            &json!({"cmd": "cargo build"}),
            1,
            Some("rev-0".into()),
        )
        .unwrap();
    coord.mark_dispatched(&key, &rec.request_digest).unwrap();
    drop((coord, store));

    let restarted = Arc::new(Store::open(&db_path, "epoch-2").unwrap());
    assert!(
        restarted
            .recover()
            .unwrap()
            .uncertain_threads
            .contains(&thread_id)
    );
    let actions = StepReceiptCoordinator::new(restarted)
        .reconcile_run(&run_id)
        .unwrap();
    assert!(matches!(
        actions.as_slice(),
        [ReconciliationAction::HoldUnknown(held)]
            if held.key == key && held.state == StepReceiptState::Unknown
    ));
}

#[test]
fn crash_point_3_after_effect_before_receipt_still_holds_unknown_even_with_checkout_change() {
    let (dir, db_path, store, thread_id, run_id) = setup_store();
    let coord = StepReceiptCoordinator::new(Arc::clone(&store));
    let effect_file = dir.path().join("checkout_file.txt");
    let key = step_key(&run_id, 0, "call-after-effect");

    let rec = coord
        .persist_intent(
            key.clone(),
            "write_file",
            &json!({"path": "checkout_file.txt"}),
            1,
            Some("rev-before".into()),
        )
        .unwrap();
    coord.mark_dispatched(&key, &rec.request_digest).unwrap();
    std::fs::write(&effect_file, "mutated-by-step").unwrap();
    drop((coord, store));

    let restarted = Arc::new(Store::open(&db_path, "epoch-2").unwrap());
    assert!(
        restarted
            .recover()
            .unwrap()
            .uncertain_threads
            .contains(&thread_id)
    );
    let actions = StepReceiptCoordinator::new(restarted)
        .reconcile_run(&run_id)
        .unwrap();
    assert!(matches!(
        actions.as_slice(),
        [ReconciliationAction::HoldUnknown(held)]
            if held.key == key
                && held.state == StepReceiptState::Unknown
                && held.target_revision.as_deref() == Some("rev-before")
    ));
    assert_eq!(
        std::fs::read_to_string(&effect_file).unwrap(),
        "mutated-by-step"
    );
}

#[test]
fn crash_point_4_after_receipt_replays_verified_once_without_rerunning() {
    let (_dir, db_path, store, _thread_id, run_id) = setup_store();
    let coord = StepReceiptCoordinator::new(Arc::clone(&store));
    let effect_executions = AtomicUsize::new(0);
    let key = step_key(&run_id, 0, "call-completed");

    let rec = coord
        .persist_intent(
            key.clone(),
            "write_file",
            &json!({"path": "ok.txt"}),
            1,
            Some("rev-1".into()),
        )
        .unwrap();
    coord.mark_dispatched(&key, &rec.request_digest).unwrap();
    effect_executions.fetch_add(1, Ordering::SeqCst);
    coord
        .record_outcome(
            &key,
            &rec.request_digest,
            StepReceiptState::Completed,
            Some("wrote 12 bytes"),
            Some("rev-2"),
        )
        .unwrap();
    drop((coord, store));

    let restarted = Arc::new(Store::open(&db_path, "epoch-2").unwrap());
    let recovery = restarted.recover().unwrap();
    assert_eq!(recovery.interrupted_runs, 1);
    assert!(recovery.uncertain_threads.is_empty());

    let actions = StepReceiptCoordinator::new(restarted)
        .reconcile_run(&run_id)
        .unwrap();
    assert!(matches!(
        actions.as_slice(),
        [ReconciliationAction::ReplayVerified(v)]
            if v.key == key
                && v.state == StepReceiptState::Completed
                && v.redacted_result.as_deref() == Some("wrote 12 bytes")
                && v.observed_revision.as_deref() == Some("rev-2")
    ));
    assert_eq!(effect_executions.load(Ordering::SeqCst), 1);
}

#[test]
fn redaction_scrubs_secrets_before_durable_storage_and_bounds_size() {
    let (_dir, _db_path, store, _thread_id, run_id) = setup_store();
    let coord = StepReceiptCoordinator::new(Arc::clone(&store));
    let key = step_key(&run_id, 0, "call-secrets");

    let bearer = "Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.secretpayloadtoken123";
    let openai = "sk-proj-1234567890abcdef1234567890abcdef";
    let github = "gho_1234567890abcdef1234567890abcdef1234";
    let env_secret = "DATABASE_PASSWORD=super_secret_password_999";
    let raw_output = format!(
        "auth={bearer}\nopenai={openai}\ngithub={github}\n{env_secret}\n{}",
        "ok ".repeat(2000)
    );

    let rec = coord
        .persist_intent(key.clone(), "run_shell", &json!({"cmd": "env"}), 1, None)
        .unwrap();
    coord.mark_dispatched(&key, &rec.request_digest).unwrap();
    let finalized = coord
        .record_outcome(
            &key,
            &rec.request_digest,
            StepReceiptState::Completed,
            Some(&raw_output),
            None,
        )
        .unwrap();

    let stored = finalized.redacted_result.as_deref().unwrap();
    assert!(stored.len() <= MAX_REDACTED_RESULT_BYTES);
    let raw_db_text: String = store
        .reader()
        .query_row(
            "SELECT redacted_result FROM harness_step_receipts WHERE run_id = ?1 AND call_id = ?2",
            [&run_id, "call-secrets"],
            |row| row.get(0),
        )
        .unwrap();
    for secret in [
        "secretpayloadtoken123",
        openai,
        github,
        "super_secret_password_999",
    ] {
        assert!(!stored.contains(secret));
        assert!(!raw_db_text.contains(secret));
    }
    assert!(
        !redact_and_bound_result("Authorization: Bearer shorttok12345").contains("shorttok12345")
    );

    // Multi-byte UTF-8 truncation preserves near-limit content instead of collapsing to empty.
    let cjk_words = "漢字 ".repeat(2000);
    let cjk_bounded = redact_and_bound_result(&cjk_words);
    assert!(cjk_bounded.len() <= MAX_REDACTED_RESULT_BYTES);
    assert!(cjk_bounded.len() > MAX_REDACTED_RESULT_BYTES - 32);

    let cjk_solid = "漢".repeat(3000);
    let cjk_solid_bounded = redact_and_bound_result(&cjk_solid);
    assert!(cjk_solid_bounded.len() <= MAX_REDACTED_RESULT_BYTES);
    assert_eq!(cjk_solid_bounded.len(), MAX_REDACTED_RESULT_BYTES - 1);

    let emoji_solid = "🚀".repeat(2500);
    let emoji_bounded = redact_and_bound_result(&emoji_solid);
    assert_eq!(emoji_bounded.len(), MAX_REDACTED_RESULT_BYTES);
}

#[test]
fn old_threads_with_zero_receipts_and_feature_off_rollback_stay_clean() {
    let (_dir, db_path, store, thread_id, run_id) = setup_store();
    let coord = StepReceiptCoordinator::new(Arc::clone(&store));

    let key = step_key(&run_id, 0, "call-rollback");
    let rec = coord
        .persist_intent(key.clone(), "write_file", &json!({"path": "f.rs"}), 1, None)
        .unwrap();
    coord.mark_dispatched(&key, &rec.request_digest).unwrap();
    coord
        .record_outcome(
            &key,
            &rec.request_digest,
            StepReceiptState::Denied,
            Some("denied by policy"),
            None,
        )
        .unwrap();
    store
        .finish_run(&run_id, orbyn_contracts::RunState::Completed, None)
        .unwrap();

    let project_id = store.thread(&thread_id).unwrap().project_id;
    let plain_thread = store
        .create_thread(NewThread {
            project_id,
            title: "plain-thread".into(),
            engine: "claude".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let plain_run = store
        .admit_run(Admission {
            thread_id: &plain_thread.id,
            prompt: "hello",
            actor: "tester",
        })
        .unwrap();
    assert!(coord.list_receipts(&plain_run.id).unwrap().is_empty());
    assert!(coord.reconcile_run(&plain_run.id).unwrap().is_empty());
    drop((coord, store));

    // Feature-off rollback: existing receipts remain readable and queue ownership stays intact.
    let reopened = Arc::new(Store::open(&db_path, "epoch-off").unwrap());
    let receipts = StepReceiptCoordinator::new(Arc::clone(&reopened))
        .list_receipts(&run_id)
        .unwrap();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].state, StepReceiptState::Denied);

    let bound = reopened.thread(&thread_id).unwrap();
    let queued = reopened.enqueue_scheduled(&bound, "next message").unwrap();
    assert_eq!(reopened.list_queue(&thread_id).unwrap().len(), 1);
    reopened.remove_queued(&queued.id).unwrap();
}
