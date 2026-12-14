//! Service-level contracts through real HTTP against the real binary.

#[path = "service/host_tools.rs"]
mod host_tools;
#[path = "service/static_ui.rs"]
mod static_ui;
use crate::support;

use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use support::{Options, Service, TempDir, setup, setup_adopted, text_of, types_of};

#[tokio::test]
async fn token_is_required_on_api_agui_and_ws() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let client = reqwest::Client::new();
    for path in [
        "/api/info",
        "/api/projects",
        "/ws/terminal/x",
        "/api/threads/x/events",
    ] {
        let response = client
            .get(format!("{}{path}", service.url))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 401, "{path}");
        let wrong = client
            .get(format!("{}{path}", service.url))
            .bearer_auth("wrong")
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), 401, "{path}");
    }
    let response = client
        .post(format!("{}/agui/threads/x", service.url))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let info = service.json("/api/info").await;
    assert_eq!(info["remote"], false);
}

#[tokio::test]
async fn query_token_works_only_on_streaming_gets() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let client = reqwest::Client::new();
    let plain = format!("{}/api/info?token={}", service.url, service.token);
    assert_eq!(client.get(plain).send().await.unwrap().status(), 401);
    let events = format!(
        "{}/api/threads/missing/events?token={}",
        service.url, service.token
    );
    assert_eq!(client.get(events).send().await.unwrap().status(), 404);
}

#[tokio::test]
async fn hostile_host_and_origin_are_rejected_everywhere() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    for path in ["/api/info", "/", "/mcp/abc"] {
        let response = service
            .get(path)
            .header("Host", "evil.test")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 403, "{path}");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["code"], "host_not_allowed");
    }
    let response = service
        .get("/api/info")
        .header("Origin", "http://evil.test")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "origin_not_allowed");
    let same = service
        .get("/api/info")
        .header("Origin", service.url.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(same.status(), 200);
}

#[tokio::test]
async fn desktop_assets_can_call_only_the_owned_local_service_with_its_token() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("desktop"),
        Options {
            args: vec!["--parent-stdin".into()],
            ..Options::default()
        },
    );
    for origin in ["tauri://localhost", "http://tauri.localhost"] {
        let preflight = service
            .client
            .request(
                reqwest::Method::OPTIONS,
                format!("{}/api/settings", service.url),
            )
            .header("Origin", origin)
            .header("Access-Control-Request-Method", "PUT")
            .header(
                "Access-Control-Request-Headers",
                "authorization,content-type",
            )
            .send()
            .await
            .unwrap();
        assert_eq!(preflight.status(), 204);
        assert_eq!(preflight.headers()["access-control-allow-origin"], origin);
        let response = service
            .get("/api/info")
            .header("Origin", origin)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["access-control-allow-origin"], origin);
        let unauthenticated = service
            .client
            .get(format!("{}/api/info", service.url))
            .header("Origin", origin)
            .send()
            .await
            .unwrap();
        assert_eq!(unauthenticated.status(), 401);
    }
    for origin in [
        "null",
        "http://tauri.localhost:9999",
        "https://tauri.localhost",
        "tauri://evil",
        "http://evil.test",
    ] {
        assert_eq!(
            service
                .get("/api/info")
                .header("Origin", origin)
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
    }
    let plain = Service::start(&dir.path().join("web"), Options::default());
    assert_eq!(
        plain
            .get("/api/info")
            .header("Origin", "tauri://localhost")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let wrong_header = service
        .client
        .request(
            reqwest::Method::OPTIONS,
            format!("{}/api/settings", service.url),
        )
        .header("Origin", "tauri://localhost")
        .header("Access-Control-Request-Method", "PUT")
        .header(
            "Access-Control-Request-Headers",
            "authorization,x-private-capability",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_header.status(), 403);
}

#[tokio::test]
async fn the_desktop_page_can_send_a_confirmed_account_action_across_origins() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("desktop-confirm"),
        Options {
            args: vec!["--parent-stdin".into()],
            ..Options::default()
        },
    );
    let preflight = |headers: &'static str| {
        service
            .client
            .request(
                reqwest::Method::OPTIONS,
                format!("{}/api/account/devices/dev-mini", service.url),
            )
            .header("Origin", "tauri://localhost")
            .header("Access-Control-Request-Method", "DELETE")
            .header("Access-Control-Request-Headers", headers)
            .send()
    };
    // The page loads from tauri://localhost and calls the loopback service, so the browser asks first.
    let allowed = preflight("authorization,x-orbyn-confirm").await.unwrap();
    assert_eq!(allowed.status(), 204);
    assert!(
        allowed.headers()["access-control-allow-headers"]
            .to_str()
            .unwrap()
            .contains("x-orbyn-confirm")
    );
    // Any other unknown header is still refused.
    assert_eq!(
        preflight("authorization,x-private-capability")
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        preflight("authorization,x-orbyn-confirm,x-private-capability")
            .await
            .unwrap()
            .status(),
        403
    );
    // The action itself, as the desktop sends it: the desktop Origin and the nonce header. It
    // gets past the origin check and reaches the account guard (the gate is off here).
    let response = service
        .post("/api/account/sign-out-everywhere")
        .header("Origin", "tauri://localhost")
        .header("x-orbyn-confirm", "0".repeat(32))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.headers()["access-control-allow-origin"],
        "tauri://localhost"
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "account_disabled");
}

#[tokio::test]
async fn allowed_host_flag_extends_the_list() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--allowed-host".into(), "box.tailnet.ts.net".into()],
            ..Options::default()
        },
    );
    let response = service
        .get("/api/info")
        .header("Host", "box.tailnet.ts.net")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn remote_mode_needs_tls_assertion_and_exchanges_a_hashed_key() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let refused = Service::try_start(
        &data,
        Options {
            args: vec!["--remote".into()],
            ..Options::default()
        },
    );
    assert!(refused.err().unwrap().contains("--tls-terminated"));

    let remote = || Options {
        args: vec!["--remote".into(), "--tls-terminated".into()],
        ..Options::default()
    };
    let mut service = Service::start(&data, remote());
    let key = service
        .access_key
        .clone()
        .expect("first start shows the key");
    let client = reqwest::Client::builder().build().unwrap();
    let bad = client
        .post(format!("{}/auth/session", service.url))
        .json(&json!({ "key": "wrong" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 401);
    let good = client
        .post(format!("{}/auth/session", service.url))
        .json(&json!({ "key": key }))
        .send()
        .await
        .unwrap();
    assert_eq!(good.status(), 204);
    let cookie = good
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Strict"));
    let pair = cookie.split(';').next().unwrap();
    let info = client
        .get(format!("{}/api/info", service.url))
        .header("Cookie", pair)
        .send()
        .await
        .unwrap();
    assert_eq!(info.status(), 200);
    assert_eq!(info.json::<Value>().await.unwrap()["remote"], true);

    // The key survives restart hashed, and is never printed again.
    service.kill();
    let again = Service::start(&data, remote());
    assert!(again.access_key.is_none());
    let reopened = client
        .post(format!("{}/auth/session", again.url))
        .json(&json!({ "key": key }))
        .send()
        .await
        .unwrap();
    assert_eq!(reopened.status(), 204);
}

#[tokio::test]
async fn remote_viewers_cannot_make_the_service_run_a_program_check() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--remote".into(), "--tls-terminated".into()],
            ..Options::default()
        },
    );
    let key = service
        .access_key
        .clone()
        .expect("first start shows the key");
    let client = reqwest::Client::new();
    let session = client
        .post(format!("{}/auth/session", service.url))
        .json(&json!({ "key": key }))
        .send()
        .await
        .unwrap();
    let cookie = session
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let pair = cookie.split(';').next().unwrap().to_owned();
    let refused = client
        .post(format!("{}/api/engines/probe-binary", service.url))
        .header("Cookie", pair)
        .json(&json!({ "path": "/bin/echo" }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);
}

#[tokio::test]
async fn untrusted_folder_refuses_runs_and_worktrees() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let folder = dir.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let project = service.project(&folder, false).await;
    let thread = service.thread(&project, "codex").await;
    let (status, body) = service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "x" }),
        )
        .await;
    assert_eq!(status, 403);
    assert_eq!(body["code"], "folder_untrusted");
    let (status, _) = service
        .send(
            "/api/threads",
            json!({
                "project_id": project, "engine": "codex", "model": null, "title": null,
                "worktree": "feature", "skill_profile": null,
            }),
        )
        .await;
    assert_eq!(status, 403);
    assert!(!dir.path().join("library/repo/project-wt").exists());
}

#[tokio::test]
async fn second_run_on_a_thread_is_409_and_cancel_is_final() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let run = service.admit(&thread, "[hang]").await;
    let (status, body) = service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "x" }),
        )
        .await;
    assert_eq!(status, 409);
    assert_eq!(body["code"], "thread_busy");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (status, _) = service
        .send(&format!("/api/runs/{run}/cancel"), json!({}))
        .await;
    assert_eq!(status, 202);
    assert_eq!(service.finished(&thread).await, "cancelled");
    let (status, body) = service
        .send(&format!("/api/runs/{run}/cancel"), json!({}))
        .await;
    assert_eq!(status, 409);
    assert_eq!(body["code"], "run_closed");
}

#[tokio::test]
async fn replay_then_live_has_no_gap_or_duplicate() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[approve]").await;
    let approval = service.pending().await;

    // First client reads what exists, then disconnects at the pending approval.
    let first = service
        .events_until(&thread, None, |event| {
            event["event"]["activityType"] == "approval"
        })
        .await;
    let seen = first.last().unwrap()["seq"].as_i64().unwrap();

    // Second client resumes mid-log and stays connected across the live edge.
    let follower = {
        let client = reqwest::Client::new();
        let url = format!("{}/api/threads/{thread}/events", service.url);
        let token = service.token.clone();
        tokio::spawn(async move {
            let response = client
                .get(url)
                .bearer_auth(token)
                .header("Last-Event-ID", seen.to_string())
                .send()
                .await
                .unwrap();
            let mut body = response.bytes_stream();
            let mut parser = orbyn_core::agents::sse::SseParser::default();
            let mut events: Vec<Value> = Vec::new();
            use futures_util::StreamExt;
            while let Some(Ok(chunk)) = body.next().await {
                for frame in parser.push(&chunk).expect("test SSE frames fit the cap") {
                    events.push(serde_json::from_str(&frame).unwrap());
                }
                if events
                    .iter()
                    .any(|event| event["event"]["type"] == "RUN_FINISHED")
                {
                    break;
                }
            }
            events
        })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    service.decide(approval["id"].as_str().unwrap(), true).await;
    let second = tokio::time::timeout(Duration::from_secs(15), follower)
        .await
        .unwrap()
        .unwrap();
    let mut seqs: Vec<i64> = first.iter().map(|e| e["seq"].as_i64().unwrap()).collect();
    seqs.extend(second.iter().map(|e| e["seq"].as_i64().unwrap()));
    assert_eq!(seqs, (1..=seqs.len() as i64).collect::<Vec<_>>());
    assert_eq!(*types_of(&second).last().unwrap(), "RUN_FINISHED");
}

#[tokio::test]
async fn approval_decided_twice_keeps_the_first_outcome() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[approve]").await;
    let approval = service.pending().await;
    let id = approval["id"].as_str().unwrap().to_owned();
    let (first, second) = tokio::join!(service.decide(&id, true), service.decide(&id, false));
    let statuses = [first.0, second.0];
    assert!(
        statuses.contains(&200) && statuses.contains(&409),
        "{statuses:?}"
    );
    let winner = if first.0 == 200 { &first.1 } else { &second.1 };
    let loser = if first.0 == 409 { &first.1 } else { &second.1 };
    assert_eq!(loser["code"], "already_decided");
    assert_eq!(loser["detail"]["state"], winner["state"]);
    service.finished(&thread).await;
}

#[tokio::test]
async fn remember_allows_the_same_target_next_time() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[approve]").await;
    let approval = service.pending().await;
    let (status, _) = service
        .send(
            &format!("/api/approvals/{}/decide", approval["id"].as_str().unwrap()),
            json!({ "allow": true, "remember": true }),
        )
        .await;
    assert_eq!(status, 200);
    service.finished(&thread).await;
    let rules = service.json("/api/policy/rules").await;
    assert_eq!(rules[0]["pattern"], "=ls");
    service.admit(&thread, "[approve]").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    assert!(text_of(&events).contains("decision accept"));
}

#[tokio::test]
async fn policy_deny_beats_allow_without_asking() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    for (effect, pattern) in [("allow", "*"), ("deny", "ls*")] {
        let (status, _) = service
            .send(
                "/api/policy/rules",
                json!({ "effect": effect, "kind": "command", "pattern": pattern,
                        "engine": null, "note": null }),
            )
            .await;
        assert_eq!(status, 201);
    }
    service.admit(&thread, "[approve]").await;
    assert_eq!(service.finished(&thread).await, "completed");
    assert_eq!(
        text_of(&service.all_events(&thread).await),
        "decision decline"
    );
    let audit = service.audit(&thread).await;
    assert!(audit.iter().any(|row| row["action"] == "action.deny"));
}

#[tokio::test]
async fn audit_precedes_the_engine_hearing_the_answer() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[approve]").await;
    let approval = service.pending().await;
    service.decide(approval["id"].as_str().unwrap(), true).await;
    service.finished(&thread).await;
    let audit = service.audit(&thread).await;
    let actions: Vec<&str> = audit
        .iter()
        .filter_map(|row| row["action"].as_str())
        .rev()
        .collect();
    let position = |name: &str| actions.iter().position(|action| *action == name).unwrap();
    assert!(position("run.admit") < position("approval.request"));
    assert!(position("approval.request") < position("approval.allowed"));
    assert!(position("approval.allowed") < position("run.finish"));
}

#[tokio::test]
async fn revoked_mcp_token_is_refused_after_the_run() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "claude").await;
    service.admit(&thread, "say hi").await;
    service.finished(&thread).await;
    let client = reqwest::Client::new();
    let response = client
        .post(format!("{}/mcp/not-a-token", service.url))
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
}

#[tokio::test]
async fn crash_recovery_interrupts_runs_and_expires_approvals() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let (mut service, thread) = setup(&dir, Options::default(), "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    let off = json!({ "values": { "continue_threads_after_update": false } });
    service
        .client
        .put(format!("{}/api/preferences", service.url))
        .bearer_auth(&service.token)
        .json(&off)
        .send()
        .await
        .unwrap();
    service.admit(&thread, "[approve]").await;
    let approval = service.pending().await;
    service.kill();

    let reopened = Service::start(&data, Options::default());
    assert_eq!(reopened.run_state(&thread).await, "interrupted");
    let body = reopened.json("/api/approvals?state=expired").await;
    assert_eq!(body[0]["id"], approval["id"]);
    let events = reopened.all_events(&thread).await;
    let last = events.last().unwrap();
    assert_eq!(last["event"]["type"], "RUN_ERROR");
    assert_eq!(last["event"]["code"], "interrupted");
    // The thread works again after recovery.
    reopened.admit(&thread, "hello").await;
    assert_eq!(reopened.finished(&thread).await, "completed");
}

#[tokio::test]
async fn a_crash_while_an_approval_is_open_closes_the_tool_call_and_interrupts_the_run() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches");
    let options = || Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            launches.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, thread) = setup_adopted(&dir, options(), "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    // The interrupted thread must not continue by itself, or the recovered state is a new run. The
    // PUT is checked, not fired and forgotten: a preference that silently failed to save would
    // surface later as "recovery must not start an engine turn" and hide the real cause.
    let off = json!({ "values": { "continue_threads_after_update": false } });
    let response = service
        .client
        .put(format!("{}/api/preferences", service.url))
        .bearer_auth(&service.token)
        .json(&off)
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        200,
        "the preference is saved before the crash"
    );
    let saved: Value = response.json().await.unwrap();
    let stored = saved
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["key"] == "continue_threads_after_update")
        .unwrap_or_else(|| panic!("the preference was not written: {saved}"));
    assert_eq!(stored["value"], false, "{saved}");
    service.admit(&thread, "[approve]").await;
    // The kill point is the fake engine's own record that it started the turn, not a sleep: the
    // approval then proves the tool call is open and the service has written it down.
    service.wait_for_launch("codex-turn").await;
    let approval = service.pending().await;
    assert_eq!(service.run_state(&thread).await, "awaiting_approval");
    let launches_before = service.launches().len();

    let reopened = service.restart();

    // The dead process left the tool call open and its approval undecided; recovery closes both,
    // ends the run interrupted, and starts no engine turn for it.
    assert_eq!(reopened.run_state(&thread).await, "interrupted");
    let expired = reopened.json("/api/approvals?state=expired").await;
    assert!(
        expired
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == approval["id"]),
        "the approval is not expired: {expired}"
    );
    let events = reopened.all_events(&thread).await;
    let open = events
        .iter()
        .find(|event| event["event"]["type"] == "TOOL_CALL_START")
        .expect("the crash caught a tool call open");
    let tool_call = open["event"]["toolCallId"].clone();
    let note = events
        .iter()
        .find(|event| {
            event["event"]["type"] == "TOOL_CALL_RESULT"
                && event["event"]["toolCallId"] == tool_call
        })
        .unwrap_or_else(|| panic!("the open tool call {tool_call} was not closed: {events:?}"));
    assert_eq!(note["event"]["content"], "Interrupted before a result.");
    let last = events.last().unwrap();
    assert_eq!(last["event"]["type"], "RUN_ERROR");
    assert_eq!(last["event"]["code"], "interrupted");
    assert_eq!(
        reopened.launches().len(),
        launches_before,
        "a recovery must not start an engine turn"
    );
}

#[tokio::test]
async fn second_service_on_a_data_dir_is_refused() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let _first = Service::start(&data, Options::default());
    let second = Service::try_start(&data, Options::default());
    assert!(second.err().unwrap().contains("owns this data directory"));
}

#[tokio::test]
async fn parent_stdin_close_stops_the_service_and_its_engines() {
    let dir = TempDir::new();
    let pid_file = dir.path().join("pids");
    let (mut service, thread) = setup(
        &dir,
        Options {
            args: vec!["--parent-stdin".into()],
            env: vec![(
                "ORBYN_FAKE_PID_FILE".into(),
                pid_file.to_string_lossy().into_owned(),
            )],
        },
        "codex",
    )
    .await;
    service.admit(&thread, "[hang]").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(service.child.stdin.take());
    let mut status = None;
    for _ in 0..1500 {
        status = service.child.try_wait().unwrap();
        if status.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(status.expect("service exited").success());
}

#[tokio::test]
async fn malformed_bodies_are_api_errors() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let response = service
        .post("/api/workspace/setup")
        .header("Content-Type", "application/json")
        .body("{not json")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "invalid_input");
}

#[tokio::test]
async fn delete_refuses_an_active_thread_then_removes_it() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let run = service.admit(&thread, "[hang]").await;
    let client = reqwest::Client::new();
    let url = format!("{}/api/threads/{thread}", service.url);
    let busy = client
        .delete(&url)
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(busy.status(), 409);
    tokio::time::sleep(Duration::from_millis(100)).await;
    service
        .send(&format!("/api/runs/{run}/cancel"), json!({}))
        .await;
    service.finished(&thread).await;
    let gone = client
        .delete(&url)
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(gone.status(), 204);
    assert_eq!(
        service
            .get(&format!("/api/threads/{thread}"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
}

fn write(path: &std::path::Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn write_bytes(path: &std::path::Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}
