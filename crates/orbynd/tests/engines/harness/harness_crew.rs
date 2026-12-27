//! Real-service `orbynd` integration tests for automatic lead-only Crew
//! delegation: concurrent isolated edits via `Barrier` + dependent verification
//! (with real `ApprovalGate` enforcement), conflict serialization, worker
//! failure, parent cancellation + temp cleanup, and restart `Unknown` replay.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use orbyn_core::agents::driver::harness::canonical_request_digest;
use orbyn_core::store::{
    Admission, HarnessReceiptKey, HarnessReceiptState, NewHarnessStepIntent, Store,
};
use serde_json::{Value, json};
use tokio::sync::{Barrier, Notify};

use super::harness_coding::{
    HARNESS_ENGINE, advertised_tool_names, coding_options, extract_revision, init_coding_repo,
    openai_call_tool, text_reply, tool_messages,
};
use super::routing_mock::{
    LoopbackProviderServer, MockReply, RecordedReq, openai_chunk, openai_done,
};
use crate::support::{Options, Service, TempDir, run_git, text_of};

fn pj(s: &str) -> Value {
    serde_json::from_str(s).expect("json")
}
pub(super) fn rd(r: &Path, f: &str) -> String {
    std::fs::read_to_string(r.join(f)).expect("read")
}
fn call(id: &str, tool: &str, args: &str) -> MockReply {
    openai_call_tool(id, id, tool, pj(args))
}
pub(super) fn has_all(hay: &str, ns: &[&str]) {
    for n in ns {
        assert!(hay.contains(n), "missing {n}");
    }
}

fn crew_opts(url: &str, profiles: &str) -> Options {
    let mut opts = coding_options(url, pj(profiles));
    opts.env
        .push(("ORBYN_HARNESS_CREW_DELEGATION".into(), "1".into()));
    opts
}

pub(super) fn task_id_of(req: &RecordedReq) -> Option<String> {
    let msgs = req.body["messages"].as_array()?;
    let sys = msgs.iter().find(|m| m["role"] == "system")?["content"].as_str()?;
    Some(
        sys.split_once("task_id=")?
            .1
            .split_whitespace()
            .next()?
            .to_owned(),
    )
}

pub(super) async fn supervised_thread(svc: &Service, proj: &str) -> String {
    let tid = svc.thread(proj, HARNESS_ENGINE).await;
    let body = pj(r#"{"permission_mode":"supervised"}"#);
    assert_eq!(svc.patch(&tid, body).await.0, 200);
    tid
}

async fn start_svc(
    url: &str,
    profiles: &str,
) -> (TempDir, PathBuf, PathBuf, Service, String, String) {
    let dir = TempDir::new();
    let (repo, data) = (dir.path().join("repo"), dir.path().join("data"));
    init_coding_repo(&repo);
    let (a, b, c) = ("alpha-old\n", "beta-old\n", "v0\n");
    std::fs::write(repo.join("alpha.txt"), a).expect("w");
    std::fs::write(repo.join("beta.txt"), b).expect("w");
    std::fs::write(repo.join("shared.txt"), c).expect("w");
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "crew-files"]);
    let svc = Service::start(&data, crew_opts(url, profiles));
    let proj = svc.project(&repo, true).await;
    let thread = supervised_thread(&svc, &proj).await;
    (dir, data, repo, svc, proj, thread)
}

pub(super) async fn approve(svc: &Service, kind: &str) -> Value {
    let req = svc.pending().await;
    assert_eq!(req["kind"], kind, "unexpected approval: {req}");
    let id = req["id"].as_str().expect("id");
    assert_eq!(svc.decide(id, true).await.0, 200);
    req
}

pub(super) fn assert_no_workers(data: &Path) {
    let Ok(entries) = std::fs::read_dir(data.join("runs")) else {
        return;
    };
    for e in entries.flatten() {
        let cw = e.path().join("crew-workers");
        if let Ok(mut kids) = std::fs::read_dir(&cw) {
            assert!(
                kids.next().is_none(),
                "leftover worker dir in {}",
                cw.display()
            );
        }
    }
}

pub(super) fn edit_step(
    path: &str,
    old: &str,
    new: &str,
    t: &[String],
    b: Option<Arc<Barrier>>,
) -> MockReply {
    match t.len() {
        0 => {
            let args = json!({"path": path}).to_string();
            let tc = json!({"index": 0, "id": format!("r_{path}"), "type": "function", "function": {"name": "read_file", "arguments": args}});
            let f0 = openai_chunk(
                path,
                json!({"role": "assistant", "tool_calls": [tc]}),
                None,
                None,
            );
            let frames = vec![
                f0,
                openai_chunk(path, json!({}), Some("tool_calls"), None),
                openai_done(),
            ];
            match b {
                Some(barrier) => MockReply::BarrierSse { barrier, frames },
                None => MockReply::Sse(frames),
            }
        }
        1 => {
            let rev = extract_revision(&t[0]).unwrap_or_default();
            let a =
                json!({"path": path, "expected_revision": rev, "old_text": old, "new_text": new});
            openai_call_tool(path, &format!("e_{path}"), "edit_file", a)
        }
        _ => text_reply(path, &format!("{path}-done")),
    }
}

#[tokio::test]
async fn parallel_isolated_edits_with_barrier_and_dependent_verification_reconciled() {
    let bc = Arc::new(Barrier::new(2));
    let par = r#"{"tasks":[{"task_id":"builder-a","kind":"edit","allowed_write_paths":["alpha.txt"]},{"task_id":"builder-b","kind":"edit","allowed_write_paths":["beta.txt"]},{"task_id":"verify-all","kind":"verify","verify_profile_id":"git-status","depends_on":["builder-a","builder-b"]}]}"#;
    let server = LoopbackProviderServer::start(move |_, req| {
        let t = tool_messages(req);
        match task_id_of(req).as_deref() {
            None if t.is_empty() => call("l0", "delegate_crew", par),
            None => text_reply("l1", &format!("crew-parallel-done: {}", t[0])),
            Some("builder-a") => {
                edit_step("alpha.txt", "alpha-old", "alpha-new", &t, Some(bc.clone()))
            }
            Some("builder-b") => {
                edit_step("beta.txt", "beta-old", "beta-new", &t, Some(bc.clone()))
            }
            Some("verify-all") if t.is_empty() => {
                call("v0", "run_verification", r#"{"profile_id":"git-status"}"#)
            }
            Some("verify-all") => text_reply("v1", &format!("verify-all-ok: {}", t[0])),
            _ => text_reply("u", "unexpected"),
        }
    })
    .await;

    let profs = r#"[{"profile_id":"git-status","executable":"git","args":["status","--short"],"timeout_ms":10000,"max_output_bytes":16384}]"#;
    let (_d, data, repo, svc, _proj, thread) =
        start_svc(&server.url("/v1/chat/completions"), profs).await;
    let run_id = svc
        .admit(&thread, "Delegate alpha and beta concurrently then verify.")
        .await;
    if cfg!(windows) {
        super::verification::assert_batch_refused(
            svc,
            &thread,
            &run_id,
            &data,
            &server,
            0,
            "crew-parallel-done",
        )
        .await;
        assert_eq!(rd(&repo, "alpha.txt"), "alpha-old\n");
        assert_eq!(rd(&repo, "beta.txt"), "beta-old\n");
        return;
    }
    approve(&svc, "file_change").await;
    approve(&svc, "file_change").await;
    approve(&svc, "command").await;
    assert_eq!(svc.finished(&thread).await, "completed");
    let (a, b) = (rd(&repo, "alpha.txt"), rd(&repo, "beta.txt"));
    assert_eq!((a.as_str(), b.as_str()), ("alpha-new\n", "beta-new\n"));
    assert_no_workers(&data);

    let reqs = server.post_requests();
    let lead = reqs.iter().find(|r| task_id_of(r).is_none()).expect("lead");
    assert!(advertised_tool_names(lead).contains(&"delegate_crew".into()));
    let kids_ok = reqs
        .iter()
        .filter(|r| task_id_of(r).is_some())
        .all(|c| !advertised_tool_names(c).contains(&"delegate_crew".into()));
    assert!(kids_ok);

    let text = text_of(&svc.all_events(&thread).await);
    let want = [
        "crew-parallel-done",
        "\"measured_max_concurrent\":2",
        "\"workers_spawned\":3",
        "\"all_succeeded\":true",
        "alpha.txt",
        "beta.txt",
    ];
    has_all(&text, &want);
    let url = format!("/api/threads/{thread}/items");
    let resp = svc.get(&url).send().await.expect("items");
    assert_eq!(resp.status().as_u16(), 200);
    let items = resp.json::<Value>().await.expect("json").to_string();
    let want_items = [
        "crewDelegationPlan",
        "crewWorker",
        "crewDelegationSummary",
        "builder-a",
        "builder-b",
        "verify-all",
    ];
    has_all(&items, &want_items);
    svc.stop().await;
    let store = Store::open(&data.join("orbyn.sqlite3"), "inspect-epoch").expect("store");
    let rs = store.list_harness_receipts(&run_id).expect("r");
    let crew_rs: Vec<_> = rs
        .into_iter()
        .filter(|r| r.tool_name == "crew_delegate")
        .collect();
    assert_eq!(crew_rs.len(), 3);
    assert!(
        crew_rs
            .iter()
            .all(|r| r.state == HarnessReceiptState::Completed)
    );
}

#[tokio::test]
async fn conflicting_writes_serialize_and_worker_failure_surfaces() {
    let ser = r#"{"tasks":[{"task_id":"w1","kind":"edit","allowed_write_paths":["shared.txt"]},{"task_id":"w2","kind":"edit","allowed_write_paths":["shared.txt"]}]}"#;
    let fail = r#"{"tasks":[{"task_id":"bad-verify","kind":"verify","verify_profile_id":"git-bad-ref"},{"task_id":"after-bad","kind":"read_only","depends_on":["bad-verify"]}]}"#;
    let server = LoopbackProviderServer::start(move |_, req| {
        let (t, body) = (tool_messages(req), req.body.to_string());
        match task_id_of(req).as_deref() {
            None if t.is_empty() && body.contains("Serialize") => call("s0", "delegate_crew", ser),
            None if t.is_empty() => call("f0", "delegate_crew", fail),
            None if body.contains("Serialize") => {
                text_reply("s1", &format!("serialized-done: {}", t[0]))
            }
            None => text_reply("f1", &format!("observed-worker-failure: {}", t[0])),
            Some("w1") => edit_step("shared.txt", "v0", "v1", &t, None),
            Some("w2") => edit_step("shared.txt", "v1", "v2", &t, None),
            Some("bad-verify") if t.is_empty() => {
                call("bv0", "run_verification", r#"{"profile_id":"git-bad-ref"}"#)
            }
            _ => text_reply("bv1", "done"),
        }
    })
    .await;
    let profs = r#"[{"profile_id":"git-bad-ref","executable":"git","args":["rev-parse","--verify","refs/heads/nonexistent-4401"],"timeout_ms":10000,"max_output_bytes":4096}]"#;
    let (_d, data, repo, svc, proj, t1) =
        start_svc(&server.url("/v1/chat/completions"), profs).await;
    let _ = svc.admit(&t1, "Serialize conflicting writes.").await;
    approve(&svc, "file_change").await;
    approve(&svc, "file_change").await;
    assert_eq!(svc.finished(&t1).await, "completed");
    assert_eq!(rd(&repo, "shared.txt"), "v2\n");
    let ev1 = text_of(&svc.all_events(&t1).await);
    has_all(
        &ev1,
        &[
            "serialized-done",
            "\"measured_max_concurrent\":1",
            "\"mode\":\"serial\"",
        ],
    );

    let t2 = supervised_thread(&svc, &proj).await;
    let prior = server.post_requests().len();
    let run = svc.admit(&t2, "Delegate failing verification.").await;
    if cfg!(windows) {
        super::verification::assert_batch_refused(
            svc,
            &t2,
            &run,
            &data,
            &server,
            prior,
            "observed-worker-failure",
        )
        .await;
        assert_eq!(rd(&repo, "shared.txt"), "v2\n");
        return;
    }
    approve(&svc, "command").await;
    assert_eq!(svc.finished(&t2).await, "completed");
    let ev2 = text_of(&svc.all_events(&t2).await);
    has_all(
        &ev2,
        &[
            "observed-worker-failure",
            "\"all_succeeded\":false",
            "bad-verify",
            "after-bad",
        ],
    );
    assert_no_workers(&data);
    svc.stop().await;
}

#[tokio::test]
async fn parent_cancellation_and_restart_unknown_replay_prevention() {
    let (started, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let (sc, rc) = (Arc::clone(&started), Arc::clone(&release));
    let can = r#"{"tasks":[{"task_id":"slow","kind":"edit","allowed_write_paths":["alpha.txt"]}]}"#;
    let s_can = LoopbackProviderServer::start(move |_, req| match task_id_of(req).as_deref() {
        None => call("c0", "delegate_crew", can),
        Some("slow") => {
            sc.notify_waiters();
            let d = pj(r#"{"role":"assistant","content":"working"}"#);
            let first = openai_chunk("sw0", d, None, None);
            let rest = vec![
                openai_chunk("sw0", json!({}), Some("stop"), None),
                openai_done(),
            ];
            MockReply::HoldSse {
                first,
                rest,
                release: Arc::clone(&rc),
            }
        }
        _ => text_reply("u", "unexpected"),
    })
    .await;
    let (_d, data, repo, svc, _proj, thread) =
        start_svc(&s_can.url("/v1/chat/completions"), "[]").await;
    let run_id = svc.admit(&thread, "Cancel mid-delegation.").await;
    started.notified().await;
    let cancel_path = format!("/api/runs/{run_id}/cancel");
    assert_eq!(svc.send(&cancel_path, json!({})).await.0, 202);
    release.notify_waiters();
    assert_eq!(svc.finished(&thread).await, "cancelled");
    let after = svc
        .all_events(&thread)
        .await
        .last()
        .and_then(|e| e["seq"].as_i64());
    assert_eq!(rd(&repo, "alpha.txt"), "alpha-old\n");
    assert_no_workers(&data);
    svc.stop().await;

    let orphaned = {
        let store = Store::open(&data.join("orbyn.sqlite3"), "crash-epoch").expect("store");
        let adm = Admission {
            thread_id: &thread,
            prompt: "interrupted",
            actor: "t",
        };
        let run = store.admit_run(adm).expect("admit");
        let key = HarnessReceiptKey {
            run_id: run.id.clone(),
            step_index: 0,
            call_id: "task_dup".into(),
        };
        let args = pj(
            r#"{"task_id":"task_dup","owner_preset":"builder","branch":"crew/task_dup","allowed_write_paths":["alpha.txt"],"depends_on":[]}"#,
        );
        let digest = canonical_request_digest("crew_delegate", &args, 1, None);
        let intent = NewHarnessStepIntent {
            key: key.clone(),
            tool_name: "crew_delegate".into(),
            request_digest: digest.clone(),
            capability_version: 1,
            target_revision: None,
        };
        store.record_harness_intent(&intent).expect("intent");
        store
            .mark_harness_dispatched(&key, &digest)
            .expect("dispatched");
        run.id
    };
    let cc = Arc::new(AtomicUsize::new(0));
    let dup =
        r#"{"tasks":[{"task_id":"task_dup","kind":"edit","allowed_write_paths":["alpha.txt"]}]}"#;
    let cc2 = Arc::clone(&cc);
    let s2 = LoopbackProviderServer::start(move |_, req| {
        if task_id_of(req).is_some() {
            cc2.fetch_add(1, Ordering::SeqCst);
            return text_reply("dc", "no");
        }
        let t = tool_messages(req);
        if t.is_empty() {
            call("r0", "delegate_crew", dup)
        } else {
            text_reply("r1", &format!("reconciled-crew-unknown: {}", t[0]))
        }
    })
    .await;
    let svc2 = Service::start(&data, crew_opts(&s2.url("/v1/chat/completions"), "[]"));
    let _ = svc2.admit(&thread, "Resume after crash.").await;
    assert_eq!(svc2.finished(&thread).await, "completed");
    assert_eq!(cc.load(Ordering::SeqCst), 0);
    assert_eq!(rd(&repo, "alpha.txt"), "alpha-old\n");
    let first_req = s2.post_requests()[0].body.to_string();
    has_all(&first_req, &["harness:reconciliation", "state=unknown"]);
    let evs = svc2
        .events_until(&thread, after, |ev| ev["event"]["type"] == "RUN_FINISHED")
        .await;
    has_all(&text_of(&evs), &["reconciled-crew-unknown", "Unknown"]);
    svc2.stop().await;
    let store = Store::open(&data.join("orbyn.sqlite3"), "verify-epoch").expect("store");
    let rs = store.list_harness_receipts(&orphaned).expect("r");
    assert_eq!((rs.len(), rs[0].state), (1, HarnessReceiptState::Unknown));
}
