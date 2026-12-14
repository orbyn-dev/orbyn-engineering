//! End-to-end loopback HTTP+SSE roundtrip tests for `orbyn-native-app`'s live daemon
//! hydration, action dispatchers, and multiplexed `/api/stream` forwarding.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{
    AgUiEvent, CrewThreadMode, CrewWorkMode, ProjectCrewProfile, ProjectCrewProfileState,
};
use orbyn_native_app::shell::daemon::{
    LiveDaemonEvent, LiveDaemonHandle, ShellAction, spawn_live_daemon_worker_with_client,
};
use orbyn_native_client::OrbyndClient;
use orbyn_native_client::auth::AuthCredentials;
use orbyn_native_client::sse::StreamEvent;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: String,
}

#[derive(Clone)]
struct MockConfig {
    optional_404: bool,
    sse_tx: Arc<Mutex<Option<mpsc::UnboundedSender<String>>>>,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
}

async fn read_http_request(socket: &mut TcpStream) -> Option<RecordedRequest> {
    let (mut buf, mut tmp) = (Vec::with_capacity(4096), [0u8; 2048]);
    let header_end = loop {
        let n = socket.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let mut parts = lines.next()?.split_whitespace();
    let (method, target) = (parts.next()?.to_owned(), parts.next()?.to_owned());
    let (mut headers, mut content_len) = (Vec::new(), 0usize);
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let (key, val) = (k.trim().to_ascii_lowercase(), v.trim().to_owned());
            if key == "content-length" {
                content_len = val.parse().unwrap_or(0);
            }
            headers.push((key, val));
        }
    }
    while buf.len() < header_end + content_len {
        let n = socket.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = String::from_utf8_lossy(&buf[header_end..header_end + content_len]).to_string();
    Some(RecordedRequest {
        method,
        target,
        headers,
        body,
    })
}

async fn write_http(socket: &mut TcpStream, status: u16, body: Option<&Value>) {
    let resp = match body {
        Some(v) => {
            let raw = serde_json::to_string(v).expect("serialize mock json");
            let reason = if status == 404 { "Not Found" } else { "OK" };
            format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                raw.len(),
                raw
            )
        }
        None => "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
    };
    let _ = socket.write_all(resp.as_bytes()).await;
}

fn opt(optional_404: bool, val: Value) -> (u16, Option<Value>) {
    if optional_404 {
        (404, Some(json!({"error": "feature disabled"})))
    } else {
        (200, Some(val))
    }
}

fn route_response(method: &str, path: &str, body: &str, opt_404: bool) -> (u16, Option<Value>) {
    let ts = "2026-01-01T00:00:00Z";
    match (method, path) {
        ("GET", "/api/info") => (
            200,
            Some(
                json!({"version": "0.9.0-test", "remote": false, "platform": "macos", "environment_label": "Loopback Test", "crew_preview": !opt_404, "stream": 1}),
            ),
        ),
        ("GET", "/api/workspace") => (
            200,
            Some(
                json!({"configured": true, "default_url": "https://example.test/skills.git", "library": null, "targets": []}),
            ),
        ),
        ("GET", "/api/projects") => (
            200,
            Some(
                json!([{"id": "proj_1", "name": "orbyn", "path": "/tmp/orbyn", "trusted": true, "is_git": true, "created_at": ts}]),
            ),
        ),
        ("GET", "/api/threads") => (
            200,
            Some(
                json!([{"id": "thr_1", "project_id": "proj_1", "title": "Initial thread", "engine": "claude", "model": "claude-sonnet", "cwd": "/tmp/orbyn", "worktree": null, "skill_profile": null, "active_run": null, "last_run_state": null, "created_at": ts, "updated_at": ts}]),
            ),
        ),
        ("POST", "/api/threads") => {
            let req: Value = serde_json::from_str(body).unwrap_or_default();
            (
                200,
                Some(
                    json!({"id": "thr_new", "project_id": req.get("project_id").and_then(Value::as_str).unwrap_or("proj_1"), "title": req.get("title").and_then(Value::as_str).unwrap_or("Untitled"), "engine": req.get("engine").and_then(Value::as_str).unwrap_or("claude"), "model": req.get("model").cloned().unwrap_or(Value::Null), "cwd": "/tmp/orbyn", "worktree": null, "skill_profile": null, "active_run": null, "last_run_state": null, "created_at": ts, "updated_at": ts}),
                ),
            )
        }
        ("GET", "/api/engines") => (
            200,
            Some(
                json!([{"id": "claude", "name": "Claude Code", "tier": "native", "capabilities": {"streaming": true, "approvals": true, "resume": true, "mcp": true, "sandbox": true, "managed": true, "skill_delivery": []}, "installed": true, "path": "/usr/local/bin/claude", "version": "1.0.0", "auth": "logged_in", "installer": "npm", "latest": null, "support": "tested", "update_command": null, "manual_hint": null, "sign_in_command": null, "updating": false, "problem": null}]),
            ),
        ),
        ("GET", "/api/engines/claude/models") => (
            200,
            Some(
                json!({"engine": "claude", "source": "engine", "models": [{"id": "claude-sonnet-4", "label": "Sonnet 4", "description": null, "is_default": true, "custom": false, "options": []}], "error": null, "checked_at": ts}),
            ),
        ),
        ("GET", "/api/approvals") => (
            200,
            Some(
                json!([{"id": "apr_1", "thread_id": "thr_1", "run_id": "run_0", "kind": "command", "summary": "cargo test", "detail": {"cmd": "cargo test"}, "state": "pending", "decided_by": null, "decided_at": null, "created_at": ts, "via": null}]),
            ),
        ),
        ("GET", "/api/crew/settings") => opt(opt_404, json!({"default_thread_mode": "team"})),
        ("GET", "/api/crew/dashboard/projects") => opt(
            opt_404,
            json!({"days": 30, "as_of": 1700000000, "projects": [{"project": "proj_1", "merges": 4}], "truncated": false}),
        ),
        ("GET", "/api/crew/needs-you") => opt(
            opt_404,
            json!({"items": [{"id": "ny_1", "kind": "task_needs_person", "since": ts, "dismissible": false}], "count": 1}),
        ),
        ("GET", "/api/crew/projects/proj_1/profile") => {
            opt(opt_404, json!({"project_id": "proj_1", "state": "ready"}))
        }
        ("PUT", "/api/crew/projects/proj_1/profile") => {
            (200, Some(serde_json::from_str(body).unwrap_or_default()))
        }
        ("GET", "/api/pulls") => (
            200,
            Some(
                json!({"pulls": [{"project_id": "proj_1", "pull": {"number": 42, "title": "Wire live daemon", "url": "https://example.test/pr/42", "state": "open", "head": "fix/live", "base": "main", "author": "alice"}}], "failed": []}),
            ),
        ),
        ("GET", "/api/issues") => opt(
            opt_404,
            json!({"issues": [{"tracker": "github", "scope": "org/orbyn", "key": "7", "display_key": "#7", "title": "Hydrate issues", "url": "https://example.test/issues/7", "author": null, "state": {"category": "open", "name": "OPEN"}, "created_at": ts, "updated_at": ts, "assignees": [], "labels": [], "comment_count": 0}], "counts": {"open": 1, "closed": 0}, "failed": [], "next_cursors": {}}),
        ),
        ("GET", "/api/usage") => (
            200,
            Some(json!({"host_id": "mac-1", "scanned_at": ts, "engines": []})),
        ),
        ("GET", "/api/limits") => (
            200,
            Some(json!({"pooled": [], "engines": [], "unavailable": []})),
        ),
        ("GET", "/api/skills") => (
            200,
            Some(
                json!({"version": "v1", "digest": "abc123", "signature_valid": true, "source": null, "skills": []}),
            ),
        ),
        ("GET", "/api/skills/profiles") => (
            200,
            Some(json!([{"id": "sp_1", "name": "Default", "skills": ["tdd"]}])),
        ),
        ("GET", "/api/threads/thr_1") => (
            200,
            Some(
                json!({"id": "thr_1", "project_id": "proj_1", "title": "Initial thread", "engine": "claude", "model": "claude-sonnet", "cwd": "/tmp/orbyn", "worktree": null, "skill_profile": null, "active_run": null, "last_run_state": null, "created_at": ts, "updated_at": ts}),
            ),
        ),
        ("GET", "/api/threads/thr_1/messages") => (
            200,
            Some(
                json!([{"message_id": "msg_1", "seq": 1, "role": "user", "ts": ts, "text": "Hello"}]),
            ),
        ),
        ("GET", "/api/threads/thr_1/items") => (
            200,
            Some(
                json!([{"item_id": "item_1", "run_id": "run_0", "kind": "command", "raw": {"ok": true}, "exit_code": 0, "updated_at": ts}]),
            ),
        ),
        ("GET", "/api/threads/thr_1/session-plan") => (
            200,
            Some(
                json!({"revision": 2, "plan": {"id": "plan_1", "title": "Live Wire", "markdown": "Steps", "constraints": "Keep <= 600", "steps": []}}),
            ),
        ),
        ("POST", "/api/threads/thr_1/vcs/refresh-status") => (
            200,
            Some(
                json!({"branch": "main", "detached": false, "head": "1234567", "upstream": "origin/main", "ahead": 1, "behind": 0, "changed": 2, "untracked": 0, "conflicted": 0}),
            ),
        ),
        ("GET", "/api/threads/thr_1/diff") => (
            200,
            Some(
                json!([{"path": "src/lib.rs", "status": "modified", "additions": 10, "deletions": 2, "patch": "@@ -1 +1 @@"}]),
            ),
        ),
        ("GET", "/api/crew/threads/thr_1/bots") => (
            200,
            Some(json!({"thread_id": "thr_1", "state": "idle", "bots": []})),
        ),
        ("POST", "/api/threads/thr_1/runs") => (
            200,
            Some(
                json!({"id": "run_live_1", "thread_id": "thr_1", "state": "running", "error": null, "started_at": ts, "ended_at": null}),
            ),
        ),
        ("POST", "/api/runs/run_live_1/cancel") => (204, None),
        ("POST", "/api/approvals/apr_1/decide") => {
            let allow = serde_json::from_str::<Value>(body)
                .unwrap_or_default()
                .get("allow")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            (
                200,
                Some(
                    json!({"id": "apr_1", "thread_id": "thr_1", "run_id": "run_0", "kind": "command", "summary": "cargo test", "detail": {}, "state": if allow { "allowed" } else { "denied" }, "decided_by": "person", "decided_at": ts, "created_at": ts, "via": null}),
                ),
            )
        }
        ("GET", "/api/threads/thr_1/files") => (
            200,
            Some(
                json!([{"name": "Cargo.toml", "path": "Cargo.toml", "is_dir": false, "size": 128, "ignored": false}]),
            ),
        ),
        ("GET", "/api/threads/thr_1/files/content") => (
            200,
            Some(
                json!({"path": "Cargo.toml", "content": "[package]\nname=\"demo\"\n", "revision": "rev1", "size": 22, "binary": false, "truncated": false}),
            ),
        ),
        ("GET", "/api/projects/proj_1/worktrees") => (
            200,
            Some(
                json!({"project_id": "proj_1", "git": true, "worktrees": [{"id": "wt_main", "path": "/tmp/orbyn", "name": "orbyn", "branch": "main", "detached": false, "head": "1234567", "is_main": true, "is_subfolder": false, "read_only": false, "read_only_reason": null, "threads": [], "dirty": null}]}),
            ),
        ),
        ("GET", "/api/projects/proj_1/worktrees/wt_main/tree") => (
            200,
            Some(
                json!({"worktree_id": "wt_main", "path": "", "entries": [{"name": "src", "path": "src", "kind": "directory", "size": null, "ignored": false, "change": null, "has_changes": true}], "truncated": false, "total": 1, "total_at_least": false, "changes": "ready", "read_only": false}),
            ),
        ),
        ("GET", "/api/projects/proj_1/worktrees/wt_main/file") => (
            200,
            Some(
                json!({"worktree_id": "wt_main", "path": "README.md", "kind": "text", "content": "# Demo\n", "size": 7, "revision": "rev_r", "change": null, "read_only": false}),
            ),
        ),
        ("POST", p) if p.starts_with("/api/stream/") && p.ends_with("/subscribe") => (204, None),
        _ => (
            404,
            Some(json!({"error": format!("unhandled {method} {path}")})),
        ),
    }
}

async fn spawn_mock_server(optional_404: bool) -> (String, MockConfig) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let cfg = MockConfig {
        optional_404,
        sse_tx: Arc::new(Mutex::new(None)),
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    let cfg_clone = cfg.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let c = cfg_clone.clone();
            tokio::spawn(async move {
                let Some(req) = read_http_request(&mut socket).await else {
                    return;
                };
                c.requests.lock().expect("lock reqs").push(req.clone());
                let path = req.target.split('?').next().unwrap_or(&req.target);
                if req.method == "GET" && path == "/api/stream" {
                    let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
                    let hello = "event: hello\nid: 1\ndata: {\"stream_id\":\"stream-1\",\"version\":1,\"epoch\":\"ep-1\"}\n\n";
                    if socket.write_all(headers.as_bytes()).await.is_err()
                        || socket.write_all(hello.as_bytes()).await.is_err()
                    {
                        return;
                    }
                    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
                    *c.sse_tx.lock().expect("lock sse_tx") = Some(tx);
                    while let Some(frame) = rx.recv().await {
                        if socket.write_all(frame.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                    return;
                }
                let (status, payload) =
                    route_response(&req.method, path, &req.body, c.optional_404);
                write_http(&mut socket, status, payload.as_ref()).await;
            });
        }
    });
    (format!("http://{addr}"), cfg)
}

async fn next_matching<F>(
    rx: &mut mpsc::UnboundedReceiver<LiveDaemonEvent>,
    mut pred: F,
) -> LiveDaemonEvent
where
    F: FnMut(&LiveDaemonEvent) -> bool,
{
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let evt = rx.recv().await.expect("worker event channel closed");
            if pred(&evt) {
                return evt;
            }
        }
    })
    .await
    .expect("timed out waiting for expected LiveDaemonEvent")
}

macro_rules! expect_ev {
    ($rx:expr, $check:expr, $pat:pat => $body:expr) => {
        match next_matching(&mut $rx, $check).await {
            $pat => $body,
            _ => unreachable!(),
        }
    };
    ($rx:expr, $var:ident { $($fields:tt)* } => $body:expr) => {
        expect_ev!(
            $rx,
            |e| matches!(e, LiveDaemonEvent::$var { .. }),
            LiveDaemonEvent::$var { $($fields)* } => $body
        )
    };
}

#[test]
fn live_daemon_roundtrip_hydrates_dispatches_and_streams() {
    let rt = Arc::new(Runtime::new().expect("tokio runtime"));
    rt.block_on(async {
        let (endpoint, cfg) = spawn_mock_server(false).await;
        let creds = AuthCredentials::new("secret-tok-123", Some("person-key-9".to_owned()));
        let client = OrbyndClient::new(&endpoint, creds).expect("client");
        let (tx, mut rx) = mpsc::unbounded_channel();
        let handle: LiveDaemonHandle = spawn_live_daemon_worker_with_client(&rt, client, endpoint.clone(), tx);

        // 1. Connected + full Hydrated snapshot
        expect_ev!(rx, Connected { endpoint: ep, info } => {
            assert_eq!((ep, info.version.as_str()), (endpoint.clone(), "0.9.0-test"));
        });
        expect_ev!(rx, Hydrated { snapshot } => {
            assert!(snapshot.warnings.is_empty(), "warnings: {:?}", snapshot.warnings);
            assert_eq!((snapshot.projects.len(), snapshot.threads.len(), snapshot.model_catalog.entries.len()), (1, 1, 1));
            assert_eq!((snapshot.pending_approvals.len(), snapshot.skill_profiles.len()), (1, 1));
            assert!(snapshot.crew_settings.is_some() && snapshot.crew_profiles.contains_key("proj_1"));
            assert_eq!(snapshot.crew_projects.as_ref().expect("cp").projects.len(), 1);
            assert_eq!(snapshot.crew_needs_you.as_ref().expect("ny").count, 1);
            assert_eq!(snapshot.pulls.as_ref().expect("pulls").pulls.len(), 1);
            assert_eq!(snapshot.issues.as_ref().expect("issues").issues.len(), 1);
            assert!(snapshot.usage.is_some() && snapshot.limits.is_some() && snapshot.skills_status.is_some());
        });
        next_matching(&mut rx, |e| matches!(e, LiveDaemonEvent::StreamEvent { event } if matches!(**event, StreamEvent::Hello(_)))).await;

        // 2. LoadThread + automatic topic subscriptions
        handle.send(ShellAction::LoadThread { thread_id: "thr_1".into() }).expect("send LoadThread");
        expect_ev!(rx, ThreadLoaded { data } => {
            assert!(data.warnings.is_empty(), "thread warnings: {:?}", data.warnings);
            assert_eq!((data.thread_id.as_str(), data.messages.len(), data.items.len(), data.diff.len()), ("thr_1", 1, 1, 1));
            assert_eq!(data.session_plan.as_ref().expect("plan").revision, 2);
            assert_eq!(data.vcs_status.as_ref().expect("vcs").branch.as_deref(), Some("main"));
            assert_eq!(data.bots.as_ref().expect("bots").thread_id, "thr_1");
        });
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let (ok_t, ok_c) = {
                    let reqs = cfg.requests.lock().expect("reqs");
                    (
                        reqs.iter().any(|r| r.target == "/api/stream/stream-1/subscribe" && r.body.contains("thread:thr_1")),
                        reqs.iter().any(|r| r.target == "/api/stream/stream-1/subscribe" && r.body.contains("crew-channel:thr_1")),
                    )
                };
                if ok_t && ok_c {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.expect("expected thread and crew-channel subscribe calls");

        // 3. CreateThread -> ThreadCreated + auth headers verification
        handle.send(ShellAction::CreateThread {
            project_id: "proj_1".into(),
            title: Some("New Live Thread".into()),
            provider_id: "claude".into(),
            model_id: Some("claude-sonnet-4".into()),
            effort: Some("high".into()),
        }).expect("send CreateThread");
        expect_ev!(rx, ThreadCreated { thread } => {
            assert_eq!((thread.id.as_str(), thread.title.as_str()), ("thr_new", "New Live Thread"));
        });
        let create_req = cfg.requests.lock().expect("reqs").iter().find(|r| r.method == "POST" && r.target == "/api/threads").cloned().expect("POST /api/threads");
        assert!(create_req.headers.iter().any(|(k, v)| k == "authorization" && v == "Bearer secret-tok-123"));
        assert!(create_req.headers.iter().any(|(k, v)| k == "x-orbyn-person" && v == "person-key-9"));
        let create_json: Value = serde_json::from_str(&create_req.body).expect("create json");
        assert_eq!((&create_json["project_id"], &create_json["engine"], &create_json["model"], &create_json["effort"]), (&json!("proj_1"), &json!("claude"), &json!("claude-sonnet-4"), &json!("high")));

        // 4. SendTurn -> TurnStarted -> live SSE deltas -> CancelTurn
        handle.send(ShellAction::SendTurn {
            thread_id: "thr_1".into(),
            text: "Explain live wiring".into(),
            provider_id: Some("claude".into()),
            model_id: Some("claude-sonnet-4".into()),
            effort: Some("medium".into()),
            attachment_ids: vec![],
        }).expect("send SendTurn");
        expect_ev!(rx, TurnStarted { thread_id, run } => {
            assert_eq!((thread_id.as_str(), run.id.as_str()), ("thr_1", "run_live_1"));
        });
        let sse_sender = cfg.sse_tx.lock().expect("sse_tx").clone().expect("sse connected");
        let text_frame = json!({"topic": "thread:thr_1", "seq": 10, "event": {"seq": 10, "thread_id": "thr_1", "run_id": "run_live_1", "ts": "2026-01-01T00:00:01Z", "event": AgUiEvent::TextMessageContent { message_id: "m1".into(), delta: "Hello ".into() }}});
        let reasoning_frame = json!({"topic": "thread:thr_1", "seq": 11, "event": {"seq": 11, "thread_id": "thr_1", "run_id": "run_live_1", "ts": "2026-01-01T00:00:02Z", "event": AgUiEvent::ReasoningMessageContent { message_id: "r1".into(), delta: "Thinking...".into() }}});
        sse_sender.send(format!("event: topic\nid: 10\ndata: {text_frame}\n\nevent: topic\nid: 11\ndata: {reasoning_frame}\n\n")).expect("send sse deltas");

        expect_ev!(rx, |e| matches!(e, LiveDaemonEvent::StreamDelta { is_reasoning: false, .. }), LiveDaemonEvent::StreamDelta { thread_id, run_id, message_id, delta, .. } => {
            assert_eq!((thread_id.as_str(), run_id.as_deref(), message_id.as_str(), delta.as_str()), ("thr_1", Some("run_live_1"), "m1", "Hello "));
        });
        expect_ev!(rx, |e| matches!(e, LiveDaemonEvent::StreamDelta { is_reasoning: true, .. }), LiveDaemonEvent::StreamDelta { message_id, delta, .. } => {
            assert_eq!((message_id.as_str(), delta.as_str()), ("r1", "Thinking..."));
        });

        handle.send(ShellAction::CancelTurn { thread_id: "thr_1".into(), run_id: None }).expect("send CancelTurn");
        expect_ev!(rx, TurnCancelled { thread_id, run_id } => {
            assert_eq!((thread_id.as_str(), run_id.as_deref()), ("thr_1", Some("run_live_1")));
        });
        assert!(cfg.requests.lock().expect("reqs").iter().any(|r| r.method == "POST" && r.target == "/api/runs/run_live_1/cancel"));

        // 5. ResolveApproval (approve & deny)
        for (approved, expected_state) in [(true, "allowed"), (false, "denied")] {
            handle.send(ShellAction::ResolveApproval { request_id: "apr_1".into(), approved, remember: approved, feedback: Some("note".into()) }).expect("send ResolveApproval");
            expect_ev!(rx, ApprovalResolved { approval } => {
                assert_eq!(format!("{:?}", approval.state).to_ascii_lowercase(), expected_state);
            });
        }

        // 6. LoadExplorer (thread + project tree), ReadFile, SaveCrewSetup, Refresh
        handle.send(ShellAction::LoadExplorer { thread_id: Some("thr_1".into()), project_id: None, worktree_id: None, path: None }).expect("send LoadExplorer thread");
        expect_ev!(rx, |e| matches!(e, LiveDaemonEvent::ExplorerLoaded { tree: None, .. }), LiveDaemonEvent::ExplorerLoaded { thread_entries, .. } => assert_eq!(thread_entries.len(), 1));

        handle.send(ShellAction::LoadExplorer { thread_id: None, project_id: Some("proj_1".into()), worktree_id: None, path: None }).expect("send LoadExplorer tree");
        expect_ev!(rx, |e| matches!(e, LiveDaemonEvent::ExplorerLoaded { tree: Some(_), .. }), LiveDaemonEvent::ExplorerLoaded { tree: Some(t), .. } => assert_eq!(t.worktree_id, "wt_main"));

        handle.send(ShellAction::ReadFile { thread_id: Some("thr_1".into()), project_id: None, worktree_id: None, path: "Cargo.toml".into() }).expect("send ReadFile thread");
        expect_ev!(rx, |e| matches!(e, LiveDaemonEvent::FileLoaded { content: Some(_), .. }), LiveDaemonEvent::FileLoaded { path, content: Some(c), .. } => assert!((path == "Cargo.toml") && c.content.contains("demo")));

        handle.send(ShellAction::ReadFile { thread_id: None, project_id: Some("proj_1".into()), worktree_id: Some("wt_main".into()), path: "README.md".into() }).expect("send ReadFile explorer");
        expect_ev!(rx, |e| matches!(e, LiveDaemonEvent::FileLoaded { explorer_file: Some(_), .. }), LiveDaemonEvent::FileLoaded { explorer_file: Some(ef), .. } => assert_eq!(ef.content, "# Demo\n"));

        let mut profile = ProjectCrewProfile::unconfigured("proj_1");
        profile.state = ProjectCrewProfileState::Ready;
        profile.default_thread_mode = Some(CrewThreadMode::Team);
        profile.work_mode = CrewWorkMode::Isolated;
        handle.send(ShellAction::SaveCrewSetup { project_id: "proj_1".into(), profile: Box::new(profile) }).expect("send SaveCrewSetup");
        expect_ev!(rx, CrewSetupSaved { project_id, profile } => {
            assert_eq!((project_id.as_str(), profile.state), ("proj_1", ProjectCrewProfileState::Ready));
        });

        handle.send(ShellAction::Refresh).expect("send Refresh");
        next_matching(&mut rx, |e| matches!(e, LiveDaemonEvent::Hydrated { .. })).await;
        drop(handle);
    });
}

#[test]
fn hydration_tolerates_404_on_optional_crew_and_issues_without_warnings() {
    let rt = Arc::new(Runtime::new().expect("tokio runtime"));
    rt.block_on(async {
        let (endpoint, _cfg) = spawn_mock_server(true).await;
        let client = OrbyndClient::new(&endpoint, AuthCredentials::new("tok", None)).expect("client");
        let (tx, mut rx) = mpsc::unbounded_channel();
        let handle = spawn_live_daemon_worker_with_client(&rt, client, endpoint, tx);
        expect_ev!(rx, Hydrated { snapshot } => {
            assert!(snapshot.warnings.is_empty(), "unexpected warnings: {:?}", snapshot.warnings);
            assert!(snapshot.crew_settings.is_none() && snapshot.crew_projects.is_none() && snapshot.crew_profiles.is_empty());
            assert!(snapshot.crew_needs_you.is_none() && snapshot.issues.is_none() && snapshot.projects.len() == 1);
        });
        drop(handle);
    });
}
