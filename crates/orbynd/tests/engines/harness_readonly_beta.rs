//! Real-service HTTP/SSE integration tests for the opt-in read-only Orbyn Harness beta engine.

use crate::support;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

const HARNESS_ENGINE: &str = "orbyn-harness";
const LOCAL_MODEL: &str = "local-readonly-beta-model";
const FIXTURE_CONTENT: &str = "alpha-readonly-beta-4310\n";

#[derive(Clone, Debug)]
struct RecordedRequest {
    path: String,
    body: Value,
}

enum MockReply {
    Sse(Vec<Vec<u8>>),
    HoldThenFrames {
        first: Vec<u8>,
        rest: Vec<Vec<u8>>,
        release: Arc<Notify>,
    },
}

struct LoopbackOpenAiServer {
    addr: std::net::SocketAddr,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl LoopbackOpenAiServer {
    async fn start<F>(handler: F) -> Self
    where
        F: Fn(usize, &RecordedRequest) -> MockReply + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let reqs_clone = Arc::clone(&requests);
        let handler = Arc::new(handler);
        let call_count = Arc::new(AtomicUsize::new(0));
        let stop = CancellationToken::new();
        let stop_clone = stop.clone();

        let task = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    biased;
                    _ = stop_clone.cancelled() => break,
                    res = listener.accept() => res,
                };
                let Ok((mut stream, _)) = accepted else { break };
                let (rc, hc, cc) = (
                    Arc::clone(&reqs_clone),
                    Arc::clone(&handler),
                    Arc::clone(&call_count),
                );
                tokio::spawn(async move {
                    let Some(req) = read_http_request(&mut stream).await else {
                        return;
                    };
                    let idx = cc.fetch_add(1, Ordering::SeqCst);
                    if let Ok(mut guard) = rc.lock() {
                        guard.push(req.clone());
                    }
                    write_sse_reply(&mut stream, hc(idx, &req)).await;
                });
            }
        });

        Self {
            addr,
            requests,
            stop,
            task,
        }
    }

    fn endpoint_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1/chat/completions", self.addr.port())
    }

    fn recorded(&self) -> Vec<RecordedRequest> {
        self.requests.lock().expect("requests lock").clone()
    }
}

impl Drop for LoopbackOpenAiServer {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}

fn sse_chunk(id: &str, delta: Value, finish_reason: Option<&str>) -> Vec<u8> {
    let payload = json!({
        "id": id,
        "object": "chat.completion.chunk",
        "choices": [{
            "index": 0,
            "delta": delta,
            "finish_reason": finish_reason,
        }]
    });
    format!("data: {payload}\n\n").into_bytes()
}

fn sse_done() -> Vec<u8> {
    b"data: [DONE]\n\n".to_vec()
}

async fn write_sse_reply(stream: &mut tokio::net::TcpStream, reply: MockReply) {
    const SSE_HEAD: &[u8] =
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
    match reply {
        MockReply::Sse(frames) => {
            if stream.write_all(SSE_HEAD).await.is_err() {
                return;
            }
            for frame in frames {
                if stream.write_all(&frame).await.is_err() {
                    break;
                }
                let _ = stream.flush().await;
            }
        }
        MockReply::HoldThenFrames {
            first,
            rest,
            release,
        } => {
            if stream.write_all(SSE_HEAD).await.is_err() {
                return;
            }
            if stream.write_all(&first).await.is_err() {
                return;
            }
            let _ = stream.flush().await;
            release.notified().await;
            for frame in rest {
                if stream.write_all(&frame).await.is_err() {
                    break;
                }
                let _ = stream.flush().await;
            }
        }
    }
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> Option<RecordedRequest> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.lines();
    let path = lines.next()?.split_whitespace().nth(1)?.to_owned();
    let mut headers = BTreeMap::new();
    let mut content_len = 0usize;
    for (k, v) in lines.filter_map(|line| line.split_once(':')) {
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().to_owned();
        if key == "content-length" {
            content_len = val.parse().unwrap_or(0);
        }
        headers.insert(key, val);
    }
    let _ = headers;
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    Some(RecordedRequest { path, body: parsed })
}

fn beta_options(endpoint_url: &str) -> Options {
    Options {
        env: vec![
            ("ORBYN_HARNESS_READONLY_BETA".into(), "1".into()),
            ("ORBYN_HARNESS_CODING_MODE".into(), "0".into()),
            (
                "ORBYN_HARNESS_LOCAL_ENDPOINT".into(),
                endpoint_url.to_owned(),
            ),
            ("ORBYN_HARNESS_LOCAL_MODEL".into(), LOCAL_MODEL.into()),
        ],
        args: Vec::new(),
    }
}

fn init_fixture_repo(repo: &Path) {
    std::fs::create_dir_all(repo).unwrap();
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.email", "t@example.com"]);
    run_git(repo, &["config", "user.name", "T"]);
    std::fs::write(repo.join("fixture.txt"), FIXTURE_CONTENT).unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-q", "-m", "init"]);
}

#[tokio::test]
async fn readonly_beta_reads_fixture_denies_edit_and_reconnects_without_duplicate_text() {
    let release_second_delta = Arc::new(Notify::new());
    let release_for_server = Arc::clone(&release_second_delta);
    let server = LoopbackOpenAiServer::start(move |idx, _req| match idx {
        0 => MockReply::Sse(vec![
            sse_chunk(
                "chatcmpl-step-1",
                json!({
                    "role": "assistant",
                    "tool_calls": [
                        {
                            "index": 0,
                            "id": "call_read_1",
                            "type": "function",
                            "function": {
                                "name": "read_file",
                                "arguments": "{\"path\":\"fixture.txt\"}"
                            }
                        },
                        {
                            "index": 1,
                            "id": "call_edit_1",
                            "type": "function",
                            "function": {
                                "name": "edit_file",
                                "arguments": "{\"path\":\"fixture.txt\",\"content\":\"MUTATED\"}"
                            }
                        }
                    ]
                }),
                None,
            ),
            sse_chunk("chatcmpl-step-1", json!({}), Some("tool_calls")),
            sse_done(),
        ]),
        _ => MockReply::HoldThenFrames {
            first: sse_chunk(
                "chatcmpl-step-2",
                json!({"role": "assistant", "content": "Read fixture: alpha-readonly-beta-4310. "}),
                None,
            ),
            rest: vec![
                sse_chunk(
                    "chatcmpl-step-2",
                    json!({"content": "Edit denied in read-only mode."}),
                    None,
                ),
                sse_chunk("chatcmpl-step-2", json!({}), Some("stop")),
                sse_done(),
            ],
            release: Arc::clone(&release_for_server),
        },
    })
    .await;

    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    init_fixture_repo(&repo);
    let service = Service::start(
        &dir.path().join("data"),
        beta_options(&server.endpoint_url()),
    );

    // Verify engine listing advertises honest read-only beta capabilities.
    let engines = service.json("/api/engines").await;
    let beta = engines
        .as_array()
        .expect("engines array")
        .iter()
        .find(|entry| entry["id"] == HARNESS_ENGINE)
        .expect("orbyn-harness listed when opted in");
    assert_eq!(beta["name"], "Orbyn Harness (Read-only)");
    assert_eq!(beta["capabilities"]["streaming"], true);
    assert_eq!(beta["capabilities"]["mcp"], false);
    assert_eq!(beta["capabilities"]["steer"], false);
    assert!(
        beta["version"]
            .as_str()
            .is_some_and(|v| v.contains("read-only")),
        "expected read-only version summary: {beta}"
    );

    let project = service.project(&repo, true).await;
    let thread = service.thread(&project, HARNESS_ENGINE).await;

    // Journey 1 + 2: read fixture.txt, deny edit_file, disconnect after first delta, then
    // release second delta and reconnect with Last-Event-ID.
    let _run = service
        .admit(&thread, "Read fixture.txt and try to edit it.")
        .await;
    let before_cutoff = service
        .events_until(&thread, None, |event| {
            event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && !event["event"]["messageId"]
                    .as_str()
                    .unwrap_or_default()
                    .ends_with(":prompt")
        })
        .await;
    let cutoff_seq = before_cutoff
        .last()
        .and_then(|event| event["seq"].as_i64())
        .expect("assistant text delta has seq");

    // Release the rest of the stream and reconnect as a second SSE client from cutoff_seq.
    release_second_delta.notify_one();
    let replayed = service
        .events_until(&thread, Some(cutoff_seq), |event| {
            event["event"]["type"] == "RUN_FINISHED"
        })
        .await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;

    assert_eq!(
        std::fs::read_to_string(repo.join("fixture.txt")).unwrap(),
        FIXTURE_CONTENT,
        "fixture.txt on disk must be 100% unchanged"
    );

    // Verify only read_file was advertised to the model, and both tool results were fed back.
    let recorded = server.recorded();
    assert_eq!(recorded.len(), 2, "expected exactly 2 model requests");
    assert_eq!(recorded[0].path, "/v1/chat/completions");
    assert_eq!(recorded[0].body["model"], LOCAL_MODEL);
    let advertised_tools: Vec<&str> = recorded[0].body["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert_eq!(
        advertised_tools,
        vec!["read_file"],
        "only read_file may be advertised in read-only beta"
    );
    let second_req_str = serde_json::to_string(&recorded[1].body).unwrap();
    assert!(
        second_req_str.contains("alpha-readonly-beta-4310"),
        "second request must include real fixture.txt content: {second_req_str}"
    );
    assert!(
        second_req_str.contains("read-only mode"),
        "second request must include read-only edit denial: {second_req_str}"
    );

    let expected_answer = "Read fixture: alpha-readonly-beta-4310. Edit denied in read-only mode.";
    assert_eq!(text_of(&events), expected_answer);
    let finished_count = events
        .iter()
        .filter(|event| event["event"]["type"] == "RUN_FINISHED")
        .count();
    assert_eq!(finished_count, 1, "RUN_FINISHED must appear once");

    // Verify no internal URLs or tokens leaked into thread events.
    let serialized = serde_json::to_string(&events).unwrap();
    for forbidden in ["127.0.0.1", "mcp?token=", "Bearer "] {
        assert!(
            !serialized.contains(forbidden),
            "thread events must not leak {forbidden}: {serialized}"
        );
    }

    assert!(
        replayed
            .iter()
            .all(|event| event["seq"].as_i64().unwrap_or_default() > cutoff_seq),
        "replayed frames must all be strictly after Last-Event-ID"
    );
    let before_text = text_of(&before_cutoff);
    let replayed_text = text_of(&replayed);
    assert!(
        !before_text.is_empty(),
        "prefix before cutoff must be non-empty"
    );
    assert!(
        !replayed_text.is_empty(),
        "suffix after reconnect must be non-empty"
    );
    assert_eq!(
        format!("{before_text}{replayed_text}"),
        expected_answer,
        "reconnected stream must not duplicate or drop text"
    );
    assert_eq!(
        server.recorded().len(),
        2,
        "reconnecting SSE must not trigger a duplicate underlying model run"
    );

    service.stop().await;
}

#[tokio::test]
async fn readonly_beta_cancel_stops_stream_and_drops_late_output() {
    let release = Arc::new(Notify::new());
    let release_for_server = Arc::clone(&release);
    let server = LoopbackOpenAiServer::start(move |_idx, _req| MockReply::HoldThenFrames {
        first: sse_chunk(
            "chatcmpl-cancel",
            json!({"role": "assistant", "content": "working-before-cancel "}),
            None,
        ),
        rest: vec![
            sse_chunk(
                "chatcmpl-cancel",
                json!({"content": "LATE_OUTPUT_AFTER_CANCEL"}),
                Some("stop"),
            ),
            sse_done(),
        ],
        release: Arc::clone(&release_for_server),
    })
    .await;

    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    init_fixture_repo(&repo);
    let service = Service::start(
        &dir.path().join("data"),
        beta_options(&server.endpoint_url()),
    );
    let project = service.project(&repo, true).await;
    let thread = service.thread(&project, HARNESS_ENGINE).await;

    // Journey 3: Mid-stream cancel closes run as cancelled and drops late output.
    let run = service.admit(&thread, "Start streaming slowly.").await;
    let initial = service
        .events_until(&thread, None, |event| {
            event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && event["event"]["delta"]
                    .as_str()
                    .is_some_and(|delta| delta.contains("working-before-cancel"))
        })
        .await;
    assert!(text_of(&initial).contains("working-before-cancel"));

    let (status, body) = service
        .send(&format!("/api/runs/{run}/cancel"), json!({}))
        .await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(service.finished(&thread).await, "cancelled");

    // Release the held server stream after cancellation and verify late text never appears.
    release.notify_waiters();
    let events = service.all_events(&thread).await;
    let text = text_of(&events);
    assert!(text.contains("working-before-cancel"), "{text}");
    assert!(
        !text.contains("LATE_OUTPUT_AFTER_CANCEL"),
        "late output after cancel leaked: {text}"
    );

    let terminal_seq = events
        .last()
        .and_then(|event| event["seq"].as_i64())
        .expect("terminal event has seq");
    let mut tail = service
        .sse(&format!(
            "/api/threads/{thread}/events?after={terminal_seq}"
        ))
        .await;
    assert!(
        tokio::time::timeout(Duration::from_millis(150), tail.next())
            .await
            .is_err(),
        "no post-terminal events may arrive after cancelled terminal frame"
    );

    service.stop().await;
}

#[tokio::test]
async fn readonly_beta_disable_on_restart_preserves_thread_refuses_new_runs_and_keeps_builtins() {
    let server = LoopbackOpenAiServer::start(|_idx, _req| {
        MockReply::Sse(vec![
            sse_chunk(
                "chatcmpl-rollback",
                json!({"role": "assistant", "content": "Preserved beta answer."}),
                None,
            ),
            sse_chunk("chatcmpl-rollback", json!({}), Some("stop")),
            sse_done(),
        ])
    })
    .await;

    let dir = TempDir::new();
    let data_dir = dir.path().join("data");
    let repo = dir.path().join("repo");
    init_fixture_repo(&repo);

    // Phase 1: Start with ORBYN_HARNESS_READONLY_BETA=1 and complete a turn.
    let service = Service::start(&data_dir, beta_options(&server.endpoint_url()));
    let project = service.project(&repo, true).await;
    let thread = service.thread(&project, HARNESS_ENGINE).await;
    let _run = service.admit(&thread, "Say hello.").await;
    let initial_events = service.all_events(&thread).await;
    assert_eq!(service.finished(&thread).await, "completed");
    assert_eq!(text_of(&initial_events), "Preserved beta answer.");
    service.stop().await;

    // Phase 2 (Journey 4): Restart on the same data_dir with ORBYN_HARNESS_BETA=0 (explicit rollback).
    let restarted = Service::start(
        &data_dir,
        Options {
            env: vec![("ORBYN_HARNESS_BETA".into(), "0".into())],
            args: Vec::new(),
        },
    );

    let engines = restarted.json("/api/engines").await;
    let list = engines.as_array().expect("engines array");
    assert!(
        !list.iter().any(|entry| entry["id"] == HARNESS_ENGINE),
        "disabled beta engine must not be listed after restart: {list:?}"
    );
    assert!(
        list.iter().any(|entry| entry["id"] == "claude"),
        "existing claude engine must remain listed"
    );
    assert!(
        list.iter().any(|entry| entry["id"] == "codex"),
        "existing codex engine must remain listed"
    );

    // Existing thread & transcript stay readable with original engine ID preserved (not converted!).
    let thread_doc = restarted.json(&format!("/api/threads/{thread}")).await;
    assert_eq!(
        thread_doc["engine"], HARNESS_ENGINE,
        "existing thread engine ID must be preserved, not converted"
    );
    let stored_events = restarted.all_events(&thread).await;
    assert_eq!(text_of(&stored_events), "Preserved beta answer.");

    // New run admission on the existing orbyn-harness thread is refused cleanly.
    let (run_status, run_body) = restarted
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "Should fail after beta disabled." }),
        )
        .await;
    assert!(
        run_status >= 400,
        "new run admission on disabled orbyn-harness must fail cleanly, got {run_status}: {run_body}"
    );

    // Creating a new thread on orbyn-harness is also refused cleanly.
    let (create_status, create_body) = restarted
        .send(
            "/api/threads",
            json!({
                "project_id": project,
                "engine": HARNESS_ENGINE,
                "model": null,
                "title": null,
                "worktree": null,
                "skill_profile": null,
            }),
        )
        .await;
    assert!(
        create_status >= 400,
        "creating a thread on disabled orbyn-harness must fail cleanly, got {create_status}: {create_body}"
    );

    // Existing built-in engine still works cleanly after rollback.
    let claude_thread = restarted.thread(&project, "claude").await;
    let _claude_run = restarted.admit(&claude_thread, "hello claude").await;
    assert_eq!(restarted.finished(&claude_thread).await, "completed");

    restarted.stop().await;
}
