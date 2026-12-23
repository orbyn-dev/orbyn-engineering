//! Full-service `orbynd` product qualification suite for native `orbyn-harness`
//! coding, parallel Crew delegation, fault/revocation/reconciliation/rollback
//! behavior, and live local Ollama (`qwen3:0.6b`) qualification (#4403).

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use orbyn_core::agents::driver::harness::{canonical_request_digest, sha256_hex};
use orbyn_core::store::{
    Admission, HarnessReceiptKey, HarnessReceiptState, NewHarnessStepIntent, Store,
};
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::Barrier;

use super::harness_coding::{
    HARNESS_ENGINE, extract_revision, openai_call_tool, text_reply, tool_messages,
};
use super::routing_mock::{
    LoopbackProviderServer, MockReply, RecordedReq, is_probe_req, openai_chunk, openai_done,
};
use crate::support::{Options, Service, TempDir, run_git, text_of};

const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };
const BUGGY_APP_PY: &str = "def add(a, b):\n    return a - b\n";
const FIXED_APP_PY: &str = "def add(a, b):\n    return a + b\n";
const TEST_APP_PY: &str = "import unittest\nfrom app import add\n\nclass TestApp(unittest.TestCase):\n    def test_add(self):\n        self.assertEqual(add(2, 3), 5)\n";

fn init_py_repo(repo: &Path) {
    std::fs::create_dir_all(repo).expect("mkdir repo");
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.email", "t@example.com"]);
    run_git(repo, &["config", "user.name", "T"]);
    std::fs::write(repo.join("app.py"), BUGGY_APP_PY).expect("write app.py");
    std::fs::write(repo.join("test_app.py"), TEST_APP_PY).expect("write test_app.py");
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-q", "-m", "init"]);
}

fn py_unittest_ok(repo: &Path, test_file: &str) -> bool {
    Command::new(PYTHON)
        .args(["-m", "unittest", test_file])
        .current_dir(repo)
        .output()
        .expect("spawn python unittest")
        .status
        .success()
}

fn qual_opts(crew: bool, verify_profiles: Value) -> Options {
    let mut env = vec![
        ("ORBYN_HARNESS_BETA".into(), "1".into()),
        ("ORBYN_HARNESS_CODING_MODE".into(), "1".into()),
        (
            "ORBYN_HARNESS_VERIFY_PROFILES".into(),
            verify_profiles.to_string(),
        ),
    ];
    if crew {
        env.push(("ORBYN_HARNESS_CREW_DELEGATION".into(), "1".into()));
    }
    Options {
        env,
        args: Vec::new(),
    }
}

fn rd(r: &Path, f: &str) -> String {
    std::fs::read_to_string(r.join(f)).expect("read file")
}

fn has_all(hay: &str, ns: &[&str]) {
    for n in ns {
        assert!(hay.contains(n), "missing {n}");
    }
}

fn py_profile(id: &str, test_file: &str, max_bytes: u64) -> Value {
    json!([{"profile_id": id, "executable": PYTHON, "args": ["-m", "unittest", test_file], "timeout_ms": 10_000, "max_output_bytes": max_bytes}])
}

async fn put_effective(svc: &Service, id: &str) {
    let url = format!("{}/api/harness/effective-model", svc.url);
    let r = svc
        .client
        .request(Method::PUT, url)
        .bearer_auth(&svc.token)
        .json(&json!({"profile_id": id}))
        .send()
        .await
        .expect("PUT effective-model");
    assert_eq!(r.status().as_u16(), 200);
}

async fn setup_verified_profile(svc: &Service, id: &str, url: &str, model: &str) -> (Value, u128) {
    let payload = json!({
        "profile_id": id, "name": format!("Qualification {id}"),
        "protocol": "open_ai_chat_completions", "url_mode": "base_url",
        "endpoint_url": url, "auth_mode": "none_local_trusted",
        "model_id": model, "explicit_local_trust": true,
    });
    let (st, created) = svc.send("/api/harness/profiles", payload).await;
    assert_eq!(st, 200, "create profile {id}: {created}");

    let t0 = Instant::now();
    let probe_path = format!("/api/harness/profiles/{id}/test");
    let (pst, probe) = svc
        .send(&probe_path, json!({"allow_metered_tool_probe": true}))
        .await;
    let probe_ms = t0.elapsed().as_millis();
    assert_eq!(pst, 200, "probe profile {id}: {probe}");
    assert_eq!(probe["status"], "tools_verified", "probe: {probe}");
    assert_eq!(probe["profile"]["tools_permitted"], true);

    put_effective(svc, id).await;
    assert_eq!(
        svc.json("/api/harness/effective-model").await["effective"]["profile_id"],
        id
    );
    (probe, probe_ms)
}

async fn supervised_thread(svc: &Service, project: &str) -> String {
    let thread = svc.thread(project, HARNESS_ENGINE).await;
    let (st, body) = svc
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    assert_eq!(st, 200, "set supervised mode: {body}");
    thread
}

async fn approve_kind(svc: &Service, expected_kind: &str) -> Value {
    let req = svc.pending().await;
    assert_eq!(req["kind"], expected_kind, "unexpected approval: {req}");
    let id = req["id"].as_str().expect("approval id");
    assert_eq!(svc.decide(id, true).await.0, 200);
    req
}

fn task_id_of(req: &RecordedReq) -> Option<String> {
    let sys = req.body["messages"]
        .as_array()?
        .iter()
        .find(|m| m["role"] == "system")?["content"]
        .as_str()?;
    Some(
        sys.split_once("task_id=")?
            .1
            .split_whitespace()
            .next()?
            .to_owned(),
    )
}

fn assert_no_crew_workers(data: &Path) {
    let Ok(entries) = std::fs::read_dir(data.join("runs")) else {
        return;
    };
    for entry in entries.flatten() {
        let cw = entry.path().join("crew-workers");
        if let Ok(mut kids) = std::fs::read_dir(&cw) {
            assert!(kids.next().is_none(), "leftover worker in {}", cw.display());
        }
    }
}

fn barrier_edit(path: &str, old: &str, new: &str, t: &[String], b: Arc<Barrier>) -> MockReply {
    match t.len() {
        0 => {
            let args = json!({ "path": path }).to_string();
            let tc = json!({"index":0,"id":format!("r_{path}"),"type":"function","function":{"name":"read_file","arguments":args}});
            let frames = vec![
                openai_chunk(
                    path,
                    json!({"role":"assistant","tool_calls":[tc]}),
                    None,
                    None,
                ),
                openai_chunk(path, json!({}), Some("tool_calls"), None),
                openai_done(),
            ];
            MockReply::BarrierSse { barrier: b, frames }
        }
        1 => {
            let rev = extract_revision(&t[0]).unwrap_or_default();
            let a = json!({"path":path,"expected_revision":rev,"old_text":old,"new_text":new});
            openai_call_tool(path, &format!("e_{path}"), "edit_file", a)
        }
        _ => text_reply(path, &format!("{path}-fixed")),
    }
}

#[tokio::test]
async fn journey1_settings_read_approved_edit_confined_verify_and_transcript() {
    let server = LoopbackProviderServer::start(|_idx, req| {
        if is_probe_req(req) {
            return MockReply::Json(200, json!({ "id": "probe-ok", "data": [] }));
        }
        let tools = tool_messages(req);
        match tools.len() {
            0 => openai_call_tool("j1-0", "c_r", "read_file", json!({ "path": "app.py" })),
            1 => {
                let rev = extract_revision(&tools[0]).unwrap_or_default();
                let a = json!({"path":"app.py","expected_revision":rev,"old_text":"return a - b","new_text":"return a + b"});
                openai_call_tool("j1-1", "c_e", "edit_file", a)
            }
            2 => openai_call_tool(
                "j1-2",
                "c_v",
                "run_verification",
                json!({ "profile_id": "py-unittest" }),
            ),
            _ => text_reply("j1-3", &format!("journey1-complete: {}", tools[2])),
        }
    })
    .await;

    let dir = TempDir::new();
    let (repo, data) = (dir.path().join("repo"), dir.path().join("data"));
    init_py_repo(&repo);
    assert!(!py_unittest_ok(&repo, "test_app.py"));

    let profiles = py_profile("py-unittest", "test_app.py", 16384);
    let svc = Service::start(&data, qual_opts(false, profiles));
    setup_verified_profile(&svc, "qual-j1", &server.url(""), "qual-j1-model").await;

    let project = svc.project(&repo, true).await;
    let thread = supervised_thread(&svc, &project).await;
    let run_id = svc.admit(&thread, "Fix add() in app.py and verify.").await;

    assert_eq!(
        approve_kind(&svc, "file_change").await["detail"]["path"],
        "app.py"
    );
    assert_eq!(
        approve_kind(&svc, "command").await["detail"]["profile_id"],
        "py-unittest"
    );
    assert_eq!(svc.finished(&thread).await, "completed");

    assert_eq!(rd(&repo, "app.py"), FIXED_APP_PY);
    assert_eq!(rd(&repo, "test_app.py"), TEST_APP_PY);
    assert!(py_unittest_ok(&repo, "test_app.py"));

    let text = text_of(&svc.all_events(&thread).await);
    has_all(
        &text,
        &[
            "journey1-complete",
            "\"exit_code\":0",
            "\"status\":\"passed\"",
            "OK",
        ],
    );
    svc.stop().await;

    let store = Store::open(&data.join("orbyn.sqlite3"), "inspect-j1").expect("open store");
    let receipts = store.list_harness_receipts(&run_id).expect("receipts");
    assert_eq!(receipts.len(), 2);
    assert!(
        receipts
            .iter()
            .all(|r| r.state == HarnessReceiptState::Completed)
    );
}

#[tokio::test]
async fn journey2_parallel_crew_builders_and_dependent_verification() {
    let barrier = Arc::new(Barrier::new(2));
    let plan = json!({
        "tasks": [
            {"task_id":"builder-calc","kind":"edit","allowed_write_paths":["calc.py"]},
            {"task_id":"builder-greet","kind":"edit","allowed_write_paths":["greet.py"]},
            {"task_id":"verify-suite","kind":"verify","verify_profile_id":"py-suite","depends_on":["builder-calc","builder-greet"]}
        ]
    });

    let server = LoopbackProviderServer::start(move |_idx, req| {
        if is_probe_req(req) {
            return MockReply::Json(200, json!({ "id": "probe-ok", "data": [] }));
        }
        let t = tool_messages(req);
        match task_id_of(req).as_deref() {
            None if t.is_empty() => openai_call_tool("l0", "c_crew", "delegate_crew", plan.clone()),
            None => text_reply("l1", &format!("journey2-crew-done: {}", t[0])),
            Some("builder-calc") => barrier_edit(
                "calc.py",
                "return a - b",
                "return a + b",
                &t,
                Arc::clone(&barrier),
            ),
            Some("builder-greet") => barrier_edit(
                "greet.py",
                "return 'bye ' + name",
                "return 'hello ' + name",
                &t,
                Arc::clone(&barrier),
            ),
            Some("verify-suite") if t.is_empty() => openai_call_tool(
                "v0",
                "c_v",
                "run_verification",
                json!({"profile_id":"py-suite"}),
            ),
            Some("verify-suite") => text_reply("v1", &format!("verify-suite-ok: {}", t[0])),
            _ => text_reply("u", "unexpected"),
        }
    })
    .await;

    let dir = TempDir::new();
    let (repo, data) = (dir.path().join("repo"), dir.path().join("data"));
    init_py_repo(&repo);
    std::fs::write(repo.join("calc.py"), BUGGY_APP_PY).expect("calc");
    std::fs::write(
        repo.join("greet.py"),
        "def hi(name):\n    return 'bye ' + name\n",
    )
    .expect("g");
    std::fs::write(
        repo.join("test_suite.py"),
        "import unittest\nfrom calc import add\nfrom greet import hi\nclass T(unittest.TestCase):\n    def test_both(self):\n        self.assertEqual(add(2,3),5)\n        self.assertEqual(hi('orbyn'),'hello orbyn')\n",
    )
    .expect("suite");
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "crew-suite"]);
    assert!(!py_unittest_ok(&repo, "test_suite.py"));

    let profiles = py_profile("py-suite", "test_suite.py", 16384);
    let svc = Service::start(&data, qual_opts(true, profiles));
    setup_verified_profile(&svc, "qual-j2", &server.url(""), "qual-j2-model").await;

    let project = svc.project(&repo, true).await;
    let thread = supervised_thread(&svc, &project).await;
    let _ = svc
        .admit(&thread, "Fix calc.py and greet.py in parallel.")
        .await;

    approve_kind(&svc, "file_change").await;
    approve_kind(&svc, "file_change").await;
    approve_kind(&svc, "command").await;
    assert_eq!(svc.finished(&thread).await, "completed");

    assert!(py_unittest_ok(&repo, "test_suite.py"));
    assert_no_crew_workers(&data);

    let text = text_of(&svc.all_events(&thread).await);
    has_all(
        &text,
        &[
            "journey2-crew-done",
            "\"measured_max_concurrent\":2",
            "\"workers_spawned\":3",
            "\"all_succeeded\":true",
            "calc.py",
            "greet.py",
        ],
    );
    let items = svc
        .json(&format!("/api/threads/{thread}/items"))
        .await
        .to_string();
    has_all(
        &items,
        &[
            "crewDelegationPlan",
            "crewWorker",
            "crewDelegationSummary",
            "builder-calc",
            "builder-greet",
            "verify-suite",
        ],
    );
    svc.stop().await;
}

#[tokio::test]
async fn journey3_faults_revoked_credential_restart_and_engine_rollback() {
    let server = LoopbackProviderServer::start(|_idx, req| {
        if is_probe_req(req) {
            return MockReply::Json(200, json!({ "id": "probe-ok", "data": [] }));
        }
        let tools = tool_messages(req);
        if req.body.to_string().contains("FAIL_VERIFY") {
            return if tools.is_empty() {
                openai_call_tool(
                    "v0",
                    "c_fv",
                    "run_verification",
                    json!({ "profile_id": "py-unittest" }),
                )
            } else {
                text_reply("v1", &format!("failed-test-observed: {}", tools[0]))
            };
        }
        match tools.len() {
            0 => openai_call_tool("r0", "c_r", "read_file", json!({ "path": "app.py" })),
            1 => {
                let rev = extract_revision(&tools[0]).unwrap_or_default();
                let a = json!({"path":"app.py","expected_revision":rev,"old_text":"return a - b","new_text":"return a + b"});
                openai_call_tool("e0", "c_e", "edit_file", a)
            }
            _ => text_reply("d0", &format!("denied-observed: {}", tools[1])),
        }
    })
    .await;

    let dir = TempDir::new();
    let (repo, data) = (dir.path().join("repo"), dir.path().join("data"));
    init_py_repo(&repo);

    let profiles = py_profile("py-unittest", "test_app.py", 4096);
    let svc = Service::start(&data, qual_opts(false, profiles));
    setup_verified_profile(&svc, "qual-j3", &server.url(""), "qual-j3-model").await;
    let project = svc.project(&repo, true).await;

    // 1. Edit denial -> zero disk mutation.
    let deny_t = supervised_thread(&svc, &project).await;
    let _ = svc.admit(&deny_t, "DENY_EDIT app.py").await;
    let req = svc.pending().await;
    assert_eq!(req["kind"], "file_change");
    assert_eq!(
        svc.decide(req["id"].as_str().expect("id"), false).await.0,
        200
    );
    assert_eq!(svc.finished(&deny_t).await, "completed");
    assert_eq!(rd(&repo, "app.py"), BUGGY_APP_PY);
    let deny_text = text_of(&svc.all_events(&deny_t).await);
    assert!(deny_text.contains("denied-observed") && deny_text.contains("denied:"));

    // 2. Failed verification -> non-zero exit + bounded output surfaced cleanly.
    let fail_t = supervised_thread(&svc, &project).await;
    let _ = svc.admit(&fail_t, "FAIL_VERIFY test_app.py").await;
    approve_kind(&svc, "command").await;
    assert_eq!(svc.finished(&fail_t).await, "completed");
    let fail_text = text_of(&svc.all_events(&fail_t).await);
    assert!(fail_text.contains("failed-test-observed") && fail_text.contains("exit_failed"));

    // 3. Mid-approval cancellation -> cancelled cleanly, zero disk mutation.
    let can_t = supervised_thread(&svc, &project).await;
    let can_run = svc.admit(&can_t, "CANCEL_EDIT app.py").await;
    assert_eq!(svc.pending().await["kind"], "file_change");
    assert_eq!(
        svc.send(&format!("/api/runs/{can_run}/cancel"), json!({}))
            .await
            .0,
        202
    );
    assert_eq!(svc.finished(&can_t).await, "cancelled");
    assert_eq!(rd(&repo, "app.py"), BUGGY_APP_PY);

    // 4. Revoked bearer-key credential -> fail closed, zero upstream POSTs, zero secret leak.
    let sentinel = "sk-qual-sentinel-secret-999";
    let keyed = json!({
        "profile_id": "qual-j3-keyed", "name": "Keyed Revoke Profile",
        "protocol": "open_ai_chat_completions", "url_mode": "base_url",
        "endpoint_url": server.url(""), "auth_mode": "bearer_key",
        "credential_ref": format!("qual-inst/{sentinel}"),
        "model_id": "qual-j3-model", "explicit_local_trust": true,
    });
    assert_eq!(svc.send("/api/harness/profiles", keyed).await.0, 200);
    put_effective(&svc, "qual-j3-keyed").await;
    let (rst, rbody) = svc
        .send("/api/harness/profiles/qual-j3-keyed/revoke", json!({}))
        .await;
    assert_eq!(
        (rst, rbody["credential_revoked"].as_bool()),
        (200, Some(true))
    );
    let posts_before = server.post_requests().len();
    let rev_t = supervised_thread(&svc, &project).await;
    let _ = svc.admit(&rev_t, "Should fail closed on revoked").await;
    assert_eq!(svc.finished(&rev_t).await, "failed");
    assert_eq!(server.post_requests().len(), posts_before);
    let rev_ev = serde_json::to_string(&svc.all_events(&rev_t).await).expect("json");
    assert!(rev_ev.to_ascii_lowercase().contains("revoked"));
    assert!(!rev_ev.contains("Bearer ") && !rev_ev.contains(sentinel));
    svc.stop().await;

    // 5. Inject orphaned Dispatched receipt -> restart reconciles to Unknown without replay.
    let rev = sha256_hex(BUGGY_APP_PY.as_bytes());
    let orphaned_run = {
        let store = Store::open(&data.join("orbyn.sqlite3"), "crash-j3").expect("store");
        let run = store
            .admit_run(Admission {
                thread_id: &deny_t,
                prompt: "interrupted",
                actor: "test",
            })
            .expect("admit");
        let args = json!({"path":"app.py","expected_revision":rev,"old_text":"return a - b","new_text":"return a + b"});
        let key = HarnessReceiptKey {
            run_id: run.id.clone(),
            step_index: 0,
            call_id: "c_orph".into(),
        };
        let digest = canonical_request_digest("edit_file", &args, 1, Some(&rev));
        store
            .record_harness_intent(&NewHarnessStepIntent {
                key: key.clone(),
                tool_name: "edit_file".into(),
                request_digest: digest.clone(),
                capability_version: 1,
                target_revision: Some(rev),
            })
            .expect("intent");
        store
            .mark_harness_dispatched(&key, &digest)
            .expect("dispatched");
        run.id
    };

    // 6. Restart with ORBYN_HARNESS_BETA=0 -> rollback verification.
    let rb = Service::start(
        &data,
        Options {
            env: vec![("ORBYN_HARNESS_BETA".into(), "0".into())],
            args: Vec::new(),
        },
    );
    let engines = rb.json("/api/engines").await;
    let list = engines.as_array().expect("engines");
    assert!(!list.iter().any(|e| e["id"] == HARNESS_ENGINE));
    assert!(list.iter().any(|e| e["id"] == "claude"));
    assert_eq!(
        rb.json(&format!("/api/threads/{deny_t}")).await["engine"],
        HARNESS_ENGINE
    );
    assert!(text_of(&rb.all_events(&deny_t).await).contains("denied-observed"));
    let (refused_st, _) = rb
        .send(
            &format!("/api/threads/{deny_t}/runs"),
            json!({ "prompt": "blocked" }),
        )
        .await;
    assert!((400..500).contains(&refused_st), "got {refused_st}");

    let claude_t = rb.thread(&project, "claude").await;
    let _ = rb.admit(&claude_t, "hello claude").await;
    assert_eq!(rb.finished(&claude_t).await, "completed");
    rb.stop().await;

    assert_eq!(rd(&repo, "app.py"), BUGGY_APP_PY);
    let store = Store::open(&data.join("orbyn.sqlite3"), "verify-j3").expect("store");
    let receipts = store
        .list_harness_receipts(&orphaned_run)
        .expect("receipts");
    assert_eq!(
        (receipts.len(), receipts[0].state),
        (1, HarnessReceiptState::Unknown)
    );
}

#[tokio::test]
#[ignore = "requires local Ollama on http://127.0.0.1:11434 with model qwen3:0.6b (#4403)"]
async fn harness_live_local_ollama_qualification() {
    let dir = TempDir::new();
    let (repo, data) = (dir.path().join("repo"), dir.path().join("data"));
    init_py_repo(&repo);

    let svc = Service::start(&data, qual_opts(false, json!([])));
    let (probe, probe_ms) = setup_verified_profile(
        &svc,
        "local-ollama",
        "http://127.0.0.1:11434/v1",
        "qwen3:0.6b",
    )
    .await;
    let project = svc.project(&repo, true).await;
    let thread = svc.thread(&project, HARNESS_ENGINE).await;

    let turn_t0 = Instant::now();
    let _ = svc
        .admit(
            &thread,
            "Reply with the single word QUALIFIED and nothing else.",
        )
        .await;
    let outcome = svc.finished(&thread).await;
    let turn_ms = turn_t0.elapsed().as_millis();
    assert_eq!(outcome, "completed", "live local Ollama turn failed");

    let reply = text_of(&svc.all_events(&thread).await);
    let usage = svc.json(&format!("/api/threads/{thread}/usage")).await;
    let evidence = json!({
        "profile_id": "local-ollama", "model_id": probe["profile"]["model_id"],
        "revision": probe["profile"]["revision"], "verification": probe["verification"],
        "probe_status": probe["status"], "tools_permitted": probe["profile"]["tools_permitted"],
        "probe_duration_ms": probe_ms, "turn_duration_ms": turn_ms, "outcome": outcome,
        "reply_len": reply.len(), "reply_preview": reply.chars().take(160).collect::<String>(),
        "usage_total_tokens": usage["total_tokens"],
    });
    println!("LIVE_OLLAMA_QUALIFICATION_EVIDENCE={evidence}");
    assert!(!reply.trim().is_empty(), "expected non-empty response");
    svc.stop().await;
}
