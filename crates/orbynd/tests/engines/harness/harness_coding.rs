//! Real-service `orbynd` integration tests for governed coding mode
//! (`read_file` -> approved `edit_file` -> confined `run_verification` -> report),
//! approval denial, stale revision rejection, disabled-mode fail-closed gating,
//! and baseline rollback.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use orbyn_core::agents::driver::harness::{revert_approved_edit, sha256_hex};
use orbyn_core::store::{HarnessReceiptState, Store};
use serde_json::{Value, json};

use super::routing_mock::{
    LoopbackProviderServer, MockReply, RecordedReq, is_probe_req, openai_chunk, openai_done,
    openai_text_step, probe_reply,
};
use crate::support::{Options, Service, TempDir, run_git, text_of};

pub(super) const HARNESS_ENGINE: &str = "orbyn-harness";
pub(super) const CODING_MODEL: &str = "local-coding-model";
pub(super) const INITIAL_FIXTURE: &str = "alpha-line\nold-token-4400\nomega-line\n";

pub(super) fn init_repo_with(repo: &Path, content: &str) {
    std::fs::create_dir_all(repo).expect("mkdir repo");
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.email", "t@example.com"]);
    run_git(repo, &["config", "user.name", "T"]);
    std::fs::write(repo.join("fixture.txt"), content).expect("write fixture");
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-q", "-m", "init"]);
}

pub(super) fn init_coding_repo(repo: &Path) {
    init_repo_with(repo, INITIAL_FIXTURE);
}

pub(super) fn coding_options(endpoint_url: &str, verify_profiles: Value) -> Options {
    Options {
        env: vec![
            ("ORBYN_HARNESS_READONLY_BETA".into(), "1".into()),
            ("ORBYN_HARNESS_LOCAL_ENDPOINT".into(), endpoint_url.into()),
            ("ORBYN_HARNESS_LOCAL_MODEL".into(), CODING_MODEL.into()),
            ("ORBYN_HARNESS_CODING_MODE".into(), "1".into()),
            (
                "ORBYN_HARNESS_VERIFY_PROFILES".into(),
                verify_profiles.to_string(),
            ),
        ],
        args: Vec::new(),
    }
}

pub(super) fn openai_call_tool(id: &str, call_id: &str, name: &str, args: Value) -> MockReply {
    let delta = json!({
        "role": "assistant",
        "tool_calls": [{
            "index": 0,
            "id": call_id,
            "type": "function",
            "function": {
                "name": name,
                "arguments": args.to_string()
            }
        }]
    });
    MockReply::Sse(vec![
        openai_chunk(id, delta, None, None),
        openai_chunk(id, json!({}), Some("tool_calls"), None),
        openai_done(),
    ])
}

pub(super) fn tool_messages(req: &RecordedReq) -> Vec<String> {
    req.body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "tool")
        .filter_map(|m| m["content"].as_str().map(str::to_owned))
        .collect()
}

pub(super) fn advertised_tool_names(req: &RecordedReq) -> Vec<String> {
    req.body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
        .collect()
}

pub(super) async fn start_coding_svc(
    endpoint_url: &str,
    verify_profiles: Value,
) -> (
    TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    Service,
    String,
) {
    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    let data = dir.path().join("data");
    init_coding_repo(&repo);
    let svc = Service::start(&data, coding_options(endpoint_url, verify_profiles));
    let project = svc.project(&repo, true).await;
    let thread = svc.thread(&project, HARNESS_ENGINE).await;
    let (st, body) = svc
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    assert_eq!(st, 200, "set supervised mode: {body}");
    (dir, data, repo, svc, thread)
}

pub(super) fn text_reply(id: &str, text: &str) -> MockReply {
    openai_text_step(
        id,
        text,
        json!({ "prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15 }),
    )
}

pub(super) fn extract_revision(tool_content: &str) -> Option<String> {
    serde_json::from_str::<Value>(tool_content)
        .ok()
        .and_then(|v| v["revision"].as_str().map(str::to_owned))
}

#[tokio::test]
async fn full_coding_loop_read_approved_edit_confined_verify_and_report() {
    let server = LoopbackProviderServer::start(|_idx, req| {
        let tools = tool_messages(req);
        match tools.len() {
            0 => openai_call_tool(
                "s0",
                "call_read_1",
                "read_file",
                json!({ "path": "fixture.txt" }),
            ),
            1 => {
                let rev = extract_revision(&tools[0]).unwrap_or_default();
                openai_call_tool(
                    "s1",
                    "call_edit_1",
                    "edit_file",
                    json!({
                        "path": "fixture.txt",
                        "expected_revision": rev,
                        "old_text": "old-token-4400",
                        "new_text": "new-token-4400",
                    }),
                )
            }
            2 => openai_call_tool(
                "s2",
                "call_verify_1",
                "run_verification",
                json!({ "profile_id": "git-status" }),
            ),
            _ => text_reply(
                "s3",
                &format!(
                    "coding-loop-complete: {}",
                    tools.last().cloned().unwrap_or_default()
                ),
            ),
        }
    })
    .await;

    let profiles = json!([{
        "profile_id": "git-status",
        "executable": "git",
        "args": ["status", "--short"],
        "timeout_ms": 10_000,
        "max_output_bytes": 16384
    }]);
    let (_dir, data, repo, svc, thread) =
        start_coding_svc(&server.url("/v1/chat/completions"), profiles).await;
    let run_id = svc
        .admit(&thread, "Update fixture.txt and verify with git-status.")
        .await;

    // 1. Approve edit_file.
    let edit_approval = svc.pending().await;
    assert_eq!(edit_approval["kind"], "file_change");
    assert_eq!(edit_approval["detail"]["path"], "fixture.txt");
    assert!(
        edit_approval["detail"]["binding_digest"]
            .as_str()
            .is_some_and(|s| s.len() == 64),
        "expected sha256 binding_digest: {edit_approval}"
    );
    let edit_id = edit_approval["id"].as_str().expect("edit approval id");
    assert_eq!(svc.decide(edit_id, true).await.0, 200);

    // 2. Approve run_verification (macOS/Linux confined).
    let verify_approval = svc.pending().await;
    assert_eq!(verify_approval["kind"], "command");
    assert_eq!(verify_approval["detail"]["profile_id"], "git-status");
    let verify_id = verify_approval["id"].as_str().expect("verify approval id");
    assert_eq!(svc.decide(verify_id, true).await.0, 200);

    assert_eq!(svc.finished(&thread).await, "completed");

    // Verify advertised tools included read_file, edit_file, run_verification.
    let reqs = server.post_requests();
    assert!(
        reqs.len() >= 4,
        "expected 4 model steps, got {}",
        reqs.len()
    );
    assert_eq!(
        advertised_tool_names(&reqs[0]),
        vec![
            "read_file",
            "edit_file",
            "run_verification",
            "delegate_crew"
        ]
    );

    // Verify real disk diff!
    let updated = std::fs::read_to_string(repo.join("fixture.txt")).expect("read");
    assert_eq!(updated, "alpha-line\nnew-token-4400\nomega-line\n");

    // Verify chat transcript contains tool results and final report with exit_code 0 & fixture.txt.
    let events = svc.all_events(&thread).await;
    let text = text_of(&events);
    assert!(text.contains("coding-loop-complete"), "text: {text}");
    assert!(text.contains("\"exit_code\":0"), "text: {text}");
    assert!(text.contains("fixture.txt"), "text: {text}");

    // Stop service and verify durable step receipts in SQLite.
    svc.stop().await;
    let store = Store::open(&data.join("orbyn.sqlite3"), "inspect-epoch").expect("open store");
    let receipts = store.list_harness_receipts(&run_id).expect("receipts");
    assert_eq!(
        receipts.len(),
        2,
        "expected edit + verify receipts: {receipts:?}"
    );
    assert!(
        receipts
            .iter()
            .all(|r| r.state == HarnessReceiptState::Completed),
        "expected all completed receipts: {receipts:?}"
    );
}

#[tokio::test]
async fn edit_denial_leaves_disk_untouched_and_surfaces_in_chat() {
    let server = LoopbackProviderServer::start(|_idx, req| {
        let tools = tool_messages(req);
        match tools.len() {
            0 => openai_call_tool(
                "d0",
                "call_read_d",
                "read_file",
                json!({ "path": "fixture.txt" }),
            ),
            1 => {
                let rev = extract_revision(&tools[0]).unwrap_or_default();
                openai_call_tool(
                    "d1",
                    "call_edit_d",
                    "edit_file",
                    json!({
                        "path": "fixture.txt",
                        "expected_revision": rev,
                        "old_text": "old-token-4400",
                        "new_text": "should-never-write",
                    }),
                )
            }
            _ => text_reply(
                "d2",
                &format!(
                    "observed-denial: {}",
                    tools.last().cloned().unwrap_or_default()
                ),
            ),
        }
    })
    .await;

    let (_dir, _data, repo, svc, thread) =
        start_coding_svc(&server.url("/v1/chat/completions"), json!([])).await;
    let _run = svc.admit(&thread, "Try editing fixture.txt.").await;

    let approval = svc.pending().await;
    assert_eq!(approval["kind"], "file_change");
    let id = approval["id"].as_str().expect("approval id");
    assert_eq!(svc.decide(id, false).await.0, 200);

    assert_eq!(svc.finished(&thread).await, "completed");

    // Disk MUST remain untouched!
    let content = std::fs::read_to_string(repo.join("fixture.txt")).expect("read");
    assert_eq!(content, INITIAL_FIXTURE);

    let events = svc.all_events(&thread).await;
    let text = text_of(&events);
    assert!(text.contains("observed-denial"), "text: {text}");
    assert!(text.contains("denied:"), "text: {text}");
    svc.stop().await;
}

#[tokio::test]
async fn stale_edit_rejected_when_file_changes_after_read() {
    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    init_coding_repo(&repo);
    let file_path = repo.join("fixture.txt");
    let mutated = Arc::new(AtomicBool::new(false));
    let mutated_c = Arc::clone(&mutated);
    let file_for_server = file_path.clone();

    let server = LoopbackProviderServer::start(move |_idx, req| {
        let tools = tool_messages(req);
        match tools.len() {
            0 => openai_call_tool(
                "st0",
                "call_read_s",
                "read_file",
                json!({ "path": "fixture.txt" }),
            ),
            1 => {
                // Mutate file on disk between read_file and edit_file!
                if !mutated_c.swap(true, Ordering::SeqCst) {
                    std::fs::write(
                        &file_for_server,
                        "alpha-line\nexternal-change\nomega-line\n",
                    )
                    .expect("external write");
                }
                let stale_rev = extract_revision(&tools[0]).unwrap_or_default();
                openai_call_tool(
                    "st1",
                    "call_edit_s",
                    "edit_file",
                    json!({
                        "path": "fixture.txt",
                        "expected_revision": stale_rev,
                        "old_text": "old-token-4400",
                        "new_text": "stale-overwrite",
                    }),
                )
            }
            _ => text_reply(
                "st2",
                &format!(
                    "stale-rejected: {}",
                    tools.last().cloned().unwrap_or_default()
                ),
            ),
        }
    })
    .await;

    let svc = Service::start(
        &dir.path().join("data"),
        coding_options(&server.url("/v1/chat/completions"), json!([])),
    );
    let project = svc.project(&repo, true).await;
    let thread = svc.thread(&project, HARNESS_ENGINE).await;
    assert_eq!(
        svc.patch(&thread, json!({ "permission_mode": "supervised" }))
            .await
            .0,
        200
    );
    let _run = svc.admit(&thread, "Edit fixture.txt.").await;
    assert_eq!(svc.finished(&thread).await, "completed");

    // External change preserved, stale edit NOT applied!
    let content = std::fs::read_to_string(&file_path).expect("read");
    assert_eq!(content, "alpha-line\nexternal-change\nomega-line\n");

    let events = svc.all_events(&thread).await;
    let text = text_of(&events);
    assert!(text.contains("stale-rejected"), "text: {text}");
    assert!(
        text.to_ascii_lowercase().contains("revision") || text.contains("changed"),
        "expected stale revision message in chat: {text}"
    );
    svc.stop().await;
}

#[tokio::test]
async fn disabled_coding_mode_hides_and_rejects_mutations_and_rollback_restores_baseline() {
    let baseline_rev = sha256_hex(INITIAL_FIXTURE.as_bytes());
    let rev_c = baseline_rev.clone();

    let server = LoopbackProviderServer::start(move |_idx, req| {
        let tools = tool_messages(req);
        match tools.len() {
            0 => openai_call_tool(
                "ro0",
                "call_unadv_edit",
                "edit_file",
                json!({
                    "path": "fixture.txt",
                    "expected_revision": rev_c,
                    "old_text": "old-token-4400",
                    "new_text": "unauthorized-write",
                }),
            ),
            1 => openai_call_tool(
                "ro1",
                "call_unadv_verify",
                "run_verification",
                json!({ "profile_id": "git-status" }),
            ),
            _ => text_reply("ro2", &format!("ro-blocked: {}", tools.join(" | "))),
        }
    })
    .await;

    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    init_coding_repo(&repo);
    let svc = Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![
                ("ORBYN_HARNESS_READONLY_BETA".into(), "1".into()),
                ("ORBYN_HARNESS_CODING_MODE".into(), "0".into()),
                (
                    "ORBYN_HARNESS_LOCAL_ENDPOINT".into(),
                    server.url("/v1/chat/completions"),
                ),
                ("ORBYN_HARNESS_LOCAL_MODEL".into(), CODING_MODEL.into()),
            ],
            args: Vec::new(),
        },
    );
    let project = svc.project(&repo, true).await;
    let thread = svc.thread(&project, HARNESS_ENGINE).await;
    let _run = svc.admit(&thread, "Try editing without coding mode.").await;
    assert_eq!(svc.finished(&thread).await, "completed");

    // Verify ONLY read_file was advertised (no edit_file, no run_verification).
    let reqs = server.post_requests();
    assert_eq!(advertised_tool_names(&reqs[0]), vec!["read_file"]);

    // Disk untouched!
    let content = std::fs::read_to_string(repo.join("fixture.txt")).expect("read");
    assert_eq!(content, INITIAL_FIXTURE);

    let events = svc.all_events(&thread).await;
    let text = text_of(&events);
    assert!(text.contains("ro-blocked"), "text: {text}");
    assert!(text.contains("denied:"), "text: {text}");
    svc.stop().await;

    // Rollback/revert helper restores baseline cleanly after a simulated mutation.
    let mutated_bytes = b"alpha-line\nmutated\nomega-line\n";
    std::fs::write(repo.join("fixture.txt"), mutated_bytes).expect("write mutated");
    let reverted_rev = revert_approved_edit(
        &repo,
        "fixture.txt",
        &sha256_hex(mutated_bytes),
        INITIAL_FIXTURE.as_bytes(),
    )
    .expect("revert succeeds");
    assert_eq!(reverted_rev, baseline_rev);
    assert_eq!(
        std::fs::read_to_string(repo.join("fixture.txt")).expect("read restored"),
        INITIAL_FIXTURE
    );
}

#[tokio::test]
async fn default_startup_enables_harness_coding_and_crew_and_opt_out_disables_cleanly() {
    let server = LoopbackProviderServer::start(|_idx, req| {
        if is_probe_req(req) {
            return probe_reply(req);
        }
        text_reply("def0", "default-on-ready")
    })
    .await;

    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    let data = dir.path().join("data");
    init_coding_repo(&repo);

    // Zero ORBYN_HARNESS_* env vars: harness, coding mode, and Crew delegation are all ON.
    let svc = Service::start(&data, Options::default());
    let engines = svc.json("/api/engines").await;
    let harness = engines
        .as_array()
        .expect("engines array")
        .iter()
        .find(|entry| entry["id"] == HARNESS_ENGINE)
        .expect("orbyn-harness listed by default with no env vars");
    assert_eq!(harness["name"], "Orbyn Harness");
    assert_eq!(harness["installed"], true);
    assert_eq!(harness["version"], "native");
    assert_eq!(harness["capabilities"]["approvals"], true);
    assert_eq!(harness["capabilities"]["managed"], true);

    // Configure a verified profile and run a turn to confirm coding + Crew tools are advertised.
    let (st, created) = svc
        .send(
            "/api/harness/profiles",
            json!({
                "profile_id": "def-local", "name": "Default Local",
                "protocol": "open_ai_chat_completions", "url_mode": "base_url",
                "endpoint_url": server.url("/v1"), "auth_mode": "none_local_trusted",
                "model_id": CODING_MODEL, "explicit_local_trust": true
            }),
        )
        .await;
    assert_eq!(st, 200, "upsert profile: {created}");
    let (pst, probe) = svc
        .send(
            "/api/harness/profiles/def-local/test",
            json!({ "allow_metered_tool_probe": true }),
        )
        .await;
    assert_eq!(pst, 200, "probe profile: {probe}");
    let r = svc
        .client
        .put(format!("{}/api/harness/effective-model", svc.url))
        .bearer_auth(&svc.token)
        .json(&json!({ "profile_id": "def-local" }))
        .send()
        .await
        .expect("set effective model");
    assert_eq!(r.status().as_u16(), 200);

    let project = svc.project(&repo, true).await;
    let thread = svc.thread(&project, HARNESS_ENGINE).await;
    assert_eq!(
        svc.patch(&thread, json!({ "permission_mode": "supervised" }))
            .await
            .0,
        200
    );
    let _run = svc.admit(&thread, "Verify default harness tools.").await;
    assert_eq!(svc.finished(&thread).await, "completed");

    let turn_req = server
        .post_requests()
        .into_iter()
        .find(|req| !is_probe_req(req))
        .expect("turn request");
    let tools = advertised_tool_names(&turn_req);
    assert!(tools.contains(&"read_file".to_owned()), "tools: {tools:?}");
    assert!(tools.contains(&"edit_file".to_owned()), "tools: {tools:?}");
    assert!(
        tools.contains(&"delegate_crew".to_owned()),
        "tools: {tools:?}"
    );
    svc.stop().await;

    // Explicit ORBYN_HARNESS_BETA=0 rollback disables orbyn-harness cleanly.
    let disabled = Service::start(
        &data,
        Options {
            env: vec![("ORBYN_HARNESS_BETA".into(), "0".into())],
            args: Vec::new(),
        },
    );
    let engines_after = disabled.json("/api/engines").await;
    assert!(
        !engines_after
            .as_array()
            .expect("engines array")
            .iter()
            .any(|entry| entry["id"] == HARNESS_ENGINE),
        "ORBYN_HARNESS_BETA=0 must remove orbyn-harness: {engines_after}"
    );
    disabled.stop().await;
}
