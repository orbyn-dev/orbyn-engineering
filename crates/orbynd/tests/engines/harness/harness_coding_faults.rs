//! Real-service `orbynd` integration tests for coding mode faults:
//! verification failure (non-zero exit), verification timeout (process-tree kill),
//! mid-run cancellation without late mutation, and crash/restart reconciliation
//! (`Dispatched -> Unknown`) without replaying writes or commands.

use orbyn_core::agents::driver::harness::{canonical_request_digest, sha256_hex};
use orbyn_core::store::{
    Admission, HarnessReceiptKey, HarnessReceiptState, NewHarnessStepIntent, Store,
};
use serde_json::json;

use super::harness_coding::{
    HARNESS_ENGINE, INITIAL_FIXTURE, coding_options, extract_revision, init_coding_repo,
    openai_call_tool, start_coding_svc, text_reply, tool_messages,
};
use super::routing_mock::LoopbackProviderServer;
use crate::support::{Service, TempDir, text_of};

#[tokio::test]
async fn verification_failure_surfaces_nonzero_exit_and_bounded_output() {
    let server = LoopbackProviderServer::start(|_idx, req| {
        let tools = tool_messages(req);
        if tools.is_empty() {
            openai_call_tool(
                "vf0",
                "call_verify_fail",
                "run_verification",
                json!({ "profile_id": "git-bad-ref" }),
            )
        } else {
            text_reply("vf1", &format!("verify-failed-report: {}", tools[0]))
        }
    })
    .await;

    let profiles = json!([{
        "profile_id": "git-bad-ref",
        "executable": "git",
        "args": ["rev-parse", "--verify", "refs/heads/does-not-exist-4400"],
        "timeout_ms": 10_000,
        "max_output_bytes": 4096
    }]);
    let (_dir, _data, _repo, svc, thread) =
        start_coding_svc(&server.url("/v1/chat/completions"), profiles).await;
    let _run = svc.admit(&thread, "Run failing verification.").await;

    let approval = svc.pending().await;
    assert_eq!(approval["kind"], "command");
    let id = approval["id"].as_str().expect("id");
    assert_eq!(svc.decide(id, true).await.0, 200);

    assert_eq!(svc.finished(&thread).await, "completed");

    let events = svc.all_events(&thread).await;
    let text = text_of(&events);
    assert!(text.contains("verify-failed-report"), "text: {text}");
    assert!(text.contains("exit_failed"), "text: {text}");
    assert!(text.contains("exit_code"), "text: {text}");
    svc.stop().await;
}

#[tokio::test]
async fn verification_timeout_kills_process_tree_and_surfaces_timeout() {
    let server = LoopbackProviderServer::start(|_idx, req| {
        let tools = tool_messages(req);
        if tools.is_empty() {
            openai_call_tool(
                "vt0",
                "call_verify_timeout",
                "run_verification",
                json!({ "profile_id": "py-hang" }),
            )
        } else {
            text_reply("vt1", &format!("verify-timeout-report: {}", tools[0]))
        }
    })
    .await;

    // Non-shell python3 process that blocks in select() until killed by bounded timeout.
    let profiles = json!([{
        "profile_id": "py-hang",
        "executable": "python3",
        "args": ["-c", "import select; select.select([], [], [], 30)"],
        "timeout_ms": 250,
        "max_output_bytes": 4096
    }]);
    let (_dir, _data, _repo, svc, thread) =
        start_coding_svc(&server.url("/v1/chat/completions"), profiles).await;
    let _run = svc.admit(&thread, "Run hanging verification.").await;

    let approval = svc.pending().await;
    assert_eq!(approval["kind"], "command");
    let id = approval["id"].as_str().expect("id");
    assert_eq!(svc.decide(id, true).await.0, 200);

    assert_eq!(svc.finished(&thread).await, "completed");

    let events = svc.all_events(&thread).await;
    let text = text_of(&events);
    assert!(text.contains("verify-timeout-report"), "text: {text}");
    assert!(text.contains("timed_out"), "text: {text}");
    svc.stop().await;
}

#[tokio::test]
async fn cancellation_mid_approval_stops_cleanly_without_late_mutation() {
    let server = LoopbackProviderServer::start(|_idx, req| {
        let tools = tool_messages(req);
        match tools.len() {
            0 => openai_call_tool(
                "c0",
                "call_read_c",
                "read_file",
                json!({ "path": "fixture.txt" }),
            ),
            _ => {
                let rev = extract_revision(&tools[0]).unwrap_or_default();
                openai_call_tool(
                    "c1",
                    "call_edit_c",
                    "edit_file",
                    json!({
                        "path": "fixture.txt",
                        "expected_revision": rev,
                        "old_text": "old-token-4400",
                        "new_text": "late-mutation-must-not-happen",
                    }),
                )
            }
        }
    })
    .await;

    let (_dir, _data, repo, svc, thread) =
        start_coding_svc(&server.url("/v1/chat/completions"), json!([])).await;
    let run_id = svc.admit(&thread, "Edit fixture.txt.").await;

    // Wait until the edit approval is pending, then cancel the run!
    let approval = svc.pending().await;
    assert_eq!(approval["kind"], "file_change");
    let (cancel_st, _) = svc
        .send(&format!("/api/runs/{run_id}/cancel"), json!({}))
        .await;
    assert_eq!(cancel_st, 202);

    assert_eq!(svc.finished(&thread).await, "cancelled");
    let content = std::fs::read_to_string(repo.join("fixture.txt")).expect("read");
    assert_eq!(content, INITIAL_FIXTURE);
    svc.stop().await;
}

#[tokio::test]
async fn restart_between_dispatched_and_result_reconciles_unknown_without_replay() {
    let baseline_rev = sha256_hex(INITIAL_FIXTURE.as_bytes());
    let edit_args = json!({
        "path": "fixture.txt",
        "expected_revision": baseline_rev,
        "old_text": "old-token-4400",
        "new_text": "replayed-write-forbidden",
    });

    let dir = TempDir::new();
    let data = dir.path().join("data");
    let repo = dir.path().join("repo");
    init_coding_repo(&repo);

    // Phase 1: Start service once to initialize project + thread, then stop it.
    let server1 =
        LoopbackProviderServer::start(|_idx, _req| text_reply("p1", "initial-ready")).await;
    let svc1 = Service::start(
        &data,
        coding_options(&server1.url("/v1/chat/completions"), json!([])),
    );
    let project = svc1.project(&repo, true).await;
    let thread = svc1.thread(&project, HARNESS_ENGINE).await;
    svc1.stop().await;

    // Phase 2: Inject an orphaned active run with a `Dispatched` edit receipt
    // (simulating a hard crash between mark_dispatched and result).
    let orphaned_run_id = {
        let store = Store::open(&data.join("orbyn.sqlite3"), "crashed-epoch").expect("open store");
        let run = store
            .admit_run(Admission {
                thread_id: &thread,
                prompt: "interrupted edit",
                actor: "test",
            })
            .expect("admit crashed run");
        let key = HarnessReceiptKey {
            run_id: run.id.clone(),
            step_index: 0,
            call_id: "call_crashed_edit".into(),
        };
        let digest = canonical_request_digest("edit_file", &edit_args, 1, Some(&baseline_rev));
        store
            .record_harness_intent(&NewHarnessStepIntent {
                key: key.clone(),
                tool_name: "edit_file".into(),
                request_digest: digest.clone(),
                capability_version: 1,
                target_revision: Some(baseline_rev.clone()),
            })
            .expect("persist intent");
        store
            .mark_harness_dispatched(&key, &digest)
            .expect("mark dispatched");
        run.id
    };

    // Phase 3: Restart orbynd on the same data_dir.
    // Startup recovery moves `Dispatched -> Unknown`.
    // Resumed turn attempts to replay the exact same edit and MUST be blocked!
    let args_for_mock = edit_args.clone();
    let server2 = LoopbackProviderServer::start(move |_idx, req| {
        let tools = tool_messages(req);
        if tools.is_empty() {
            openai_call_tool(
                "r0",
                "call_replay_attempt",
                "edit_file",
                args_for_mock.clone(),
            )
        } else {
            text_reply("r1", &format!("reconciled-unknown: {}", tools[0]))
        }
    })
    .await;

    let svc2 = Service::start(
        &data,
        coding_options(&server2.url("/v1/chat/completions"), json!([])),
    );
    let _resumed = svc2.admit(&thread, "Resume after crash.").await;
    assert_eq!(svc2.finished(&thread).await, "completed");

    // Verify model received the `[harness:reconciliation]` notice in context!
    let reqs = server2.post_requests();
    let first_req_str = reqs[0].body.to_string();
    assert!(
        first_req_str.contains("harness:reconciliation") && first_req_str.contains("state=unknown"),
        "expected reconciliation notice in resumed turn request: {first_req_str}"
    );

    // Verify replay was blocked, disk untouched, and Unknown surfaced in chat!
    let content = std::fs::read_to_string(repo.join("fixture.txt")).expect("read");
    assert_eq!(content, INITIAL_FIXTURE);
    let events = svc2
        .events_until(&thread, None, |ev| ev["event"]["type"] == "RUN_FINISHED")
        .await;
    let text = text_of(&events);
    assert!(text.contains("reconciled-unknown"), "text: {text}");
    assert!(text.contains("Unknown"), "text: {text}");

    // Verify orphaned run's receipt in SQLite is now `Unknown`.
    svc2.stop().await;
    let store = Store::open(&data.join("orbyn.sqlite3"), "verify-epoch").expect("open store");
    let receipts = store
        .list_harness_receipts(&orphaned_run_id)
        .expect("list receipts");
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].state, HarnessReceiptState::Unknown);
}
