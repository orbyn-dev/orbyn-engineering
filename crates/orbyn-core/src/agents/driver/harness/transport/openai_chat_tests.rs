mod dictation;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use orbyn_contracts::CreateThread;
use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, HarnessEvent, ModelChunk, ProtocolError,
    ProviderProfile, ProviderProtocol, ProviderValidationError, ToolDefinition, ToolOutcome,
    TurnInput, TurnLimits, TurnOutcome, UsageDelta, VerificationState, run_turn_with_host,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use super::{OpenAiChatTransport, TransportError};
use crate::Core;
use crate::agents::driver::harness::SCRIPTED_HARNESS_ID;
use crate::agents::driver::harness::credentials::MemoryHarnessCredentialResolver;
use crate::agents::driver::harness::host_port::ReadOnlyHostPort;
use crate::app::CoreConfig;
use crate::store::Admission;
use crate::testing::TempDir;

#[derive(Clone, Debug)]
pub(super) struct Req {
    pub(super) path: String,
    pub(super) headers: BTreeMap<String, String>,
    pub(super) body: String,
}

pub(super) enum Resp {
    Raw(u16, Vec<(&'static str, String)>, Vec<u8>),
    Sse(Vec<Vec<u8>>),
    Hold(Vec<u8>, Arc<Notify>),
}

pub(super) struct MockServer {
    addr: std::net::SocketAddr,
    reqs: Arc<Mutex<Vec<Req>>>,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl MockServer {
    pub(super) async fn start<F: Fn(usize, &Req) -> Resp + Send + Sync + 'static>(h: F) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let reqs = Arc::new(Mutex::new(Vec::new()));
        let reqs_c = Arc::clone(&reqs);
        let h = Arc::new(h);
        let calls = Arc::new(AtomicUsize::new(0));
        let stop = CancellationToken::new();
        let stop_c = stop.clone();
        let task = tokio::spawn(async move {
            loop {
                let acc = tokio::select! {
                    biased;
                    _ = stop_c.cancelled() => break,
                    r = listener.accept() => r,
                };
                let Ok((mut s, _)) = acc else { break };
                let (rc, hc, cc) = (Arc::clone(&reqs_c), Arc::clone(&h), Arc::clone(&calls));
                tokio::spawn(async move {
                    let Some(rec) = read_req(&mut s).await else {
                        return;
                    };
                    let idx = cc.fetch_add(1, Ordering::SeqCst);
                    if let Ok(mut g) = rc.lock() {
                        g.push(rec.clone());
                    }
                    write_resp(&mut s, hc(idx, &rec)).await;
                });
            }
        });
        Self {
            addr,
            reqs,
            stop,
            task,
        }
    }
    pub(super) fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.addr.port())
    }
    pub(super) fn recorded(&self) -> Vec<Req> {
        self.reqs.lock().expect("lock").clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}

async fn write_resp(s: &mut tokio::net::TcpStream, resp: Resp) {
    const SSE_HEAD: &[u8] =
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
    match resp {
        Resp::Raw(st, hdrs, body) => {
            let mut h = format!(
                "HTTP/1.1 {st} Mock\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (k, v) in hdrs {
                h.push_str(&format!("{k}: {v}\r\n"));
            }
            h.push_str("\r\n");
            let _ = s.write_all(h.as_bytes()).await;
            let _ = s.write_all(&body).await;
        }
        Resp::Sse(chunks) => {
            let _ = s.write_all(SSE_HEAD).await;
            for c in chunks {
                if s.write_all(&c).await.is_err() {
                    break;
                }
                let _ = s.flush().await;
            }
        }
        Resp::Hold(first, rel) => {
            let _ = s.write_all(SSE_HEAD).await;
            let _ = s.write_all(&first).await;
            let _ = s.flush().await;
            rel.notified().await;
        }
    }
}

async fn read_req(s: &mut tokio::net::TcpStream) -> Option<Req> {
    let (mut buf, mut tmp) = (Vec::new(), [0u8; 2048]);
    let end = loop {
        let n = s.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]);
    let mut lines = head.lines();
    let path = lines.next()?.split_whitespace().nth(1)?.to_owned();
    let (mut headers, mut len) = (BTreeMap::new(), 0usize);
    for (k, v) in lines.filter_map(|l| l.split_once(':')) {
        let (key, val) = (k.trim().to_ascii_lowercase(), v.trim().to_owned());
        if key == "content-length" {
            len = val.parse().unwrap_or(0);
        }
        headers.insert(key, val);
    }
    let mut body = buf[end..].to_vec();
    while body.len() < len {
        let n = s.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(len);
    Some(Req {
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn sse(p: &str) -> Vec<u8> {
    format!("data: {p}\n\n").into_bytes()
}

fn plan(url: String, tools: bool, auth: AuthMode) -> AdmittedProviderPlan {
    let caps = CapabilitySnapshot {
        declared_tools: tools,
        observed_tools: Some(tools),
        ..Default::default()
    };
    let p = ProviderProfile {
        profile_id: "local-openai".into(),
        revision: 1,
        name: "Local".into(),
        protocol: ProviderProtocol::OpenAiChatCompletions,
        base_url: url,
        normalized_route: String::new(),
        auth_mode: auth,
        credential_ref: (auth != AuthMode::NoneLocalTrusted).then(|| "inst-1/KEY".into()),
        model_id: "qwen2.5-coder:7b".into(),
        capabilities: caps,
        verification: if tools {
            VerificationState::ToolsVerified
        } else {
            VerificationState::TextVerified
        },
        explicit_local_trust: true,
        extra_headers: std::collections::BTreeMap::new(),
    };
    AdmittedProviderPlan::from_profile(&p, "qwen2.5-coder:7b", 0).expect("plan")
}

fn input() -> TurnInput {
    TurnInput {
        images: Vec::new(),
        run_id: "run-1".into(),
        thread_id: "thread-1".into(),
        user_prompt: "read notes.txt".into(),
        context: "Be brief.".into(),
        model: None,
        limits: TurnLimits::default(),
        tool_results: Vec::new(),
    }
}

fn read_tool() -> ToolDefinition {
    ToolDefinition {
        name: "read_file".into(),
        description: "Read file".into(),
        parameters: json!({"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}),
    }
}

fn local_t(url: String, tools: Vec<ToolDefinition>) -> OpenAiChatTransport {
    let p = plan(url, !tools.is_empty(), AuthMode::NoneLocalTrusted);
    let r = Arc::new(MemoryHarnessCredentialResolver::new());
    OpenAiChatTransport::new(p, r, tools).expect("transport")
}

fn bearer_t(url: String, secret: &str) -> OpenAiChatTransport {
    let p = plan(url, false, AuthMode::BearerKey);
    let r = Arc::new(MemoryHarnessCredentialResolver::new());
    r.put_bound("inst-1/KEY", &p.normalized_route, p.revision, secret);
    OpenAiChatTransport::new(p, r, Vec::new()).expect("transport")
}

async fn run_sse(
    chunks: Vec<Vec<u8>>,
    tools: Vec<ToolDefinition>,
) -> (
    Result<(), TransportError>,
    Vec<ModelChunk>,
    Option<UsageDelta>,
) {
    let srv = MockServer::start(move |_, _| Resp::Sse(chunks.clone())).await;
    let t = local_t(srv.url("/v1/chat/completions"), tools);
    let (tx, mut rx) = mpsc::channel(16);
    let res = t
        .stream_turn_typed(&input(), tx, CancellationToken::new())
        .await;
    let mut out = Vec::new();
    while let Ok(c) = rx.try_recv() {
        out.push(c);
    }
    (res, out, t.last_usage())
}

async fn expect_err(t: &OpenAiChatTransport) -> TransportError {
    let (tx, _rx) = mpsc::channel(8);
    t.stream_turn_typed(&input(), tx, CancellationToken::new())
        .await
        .unwrap_err()
}

#[tokio::test]
async fn loopback_no_tool_round_trip_with_none_local_trusted_and_usage_only_chunk() {
    let srv = MockServer::start(|_, _| {
        Resp::Sse(vec![
            sse(r#"{"choices":[{"index":0,"delta":{"content":"Hello "}}]}"#),
            sse(r#"{"choices":[{"index":0,"delta":{"content":"local!"}}]}"#),
            sse(r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#),
            sse(r#"{"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":8,"prompt_tokens_details":{"cached_tokens":12},"total_tokens":50}}"#),
            sse("[DONE]"),
        ])
    })
    .await;
    let url = srv.url("/v1/chat/completions");
    let t = local_t(url.clone(), Vec::new());
    assert_eq!(t.final_request_url(), url);

    let (tx, mut rx) = mpsc::channel(16);
    t.stream_turn_typed(&input(), tx, CancellationToken::new())
        .await
        .expect("ok");
    let mut chunks = Vec::new();
    while let Some(c) = rx.recv().await {
        chunks.push(c);
    }
    assert_eq!(
        chunks,
        vec![
            ModelChunk::TextDelta("Hello ".into()),
            ModelChunk::TextDelta("local!".into()),
            ModelChunk::Complete,
        ]
    );
    assert_eq!(
        t.last_usage(),
        Some(UsageDelta {
            input_tokens: Some(42),
            output_tokens: Some(8),
            cached_read_tokens: Some(12),
            cache_write_tokens: None,
            reasoning_tokens: None,
            total_tokens: Some(50),
        })
    );
    let rec = srv.recorded();
    assert_eq!(rec.len(), 1);
    assert_eq!(rec[0].path, "/v1/chat/completions");
    assert!(!rec[0].headers.contains_key("authorization"));
}

#[tokio::test]
async fn fragmented_tool_call_dispatches_via_read_only_host_port_and_completes_step_two() {
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    cfg.engines.harness_scripted_test = true;
    let core = Core::open(cfg).expect("core");
    let ws = orbyn_contracts::WorkspaceSetup {
        url: None,
        adopt_path: Some(root.to_string_lossy().into_owned()),
    };
    core.workspace.setup(ws).await.expect("setup");
    let proj = core
        .new_project("chat-transport", false, None)
        .await
        .expect("proj");
    core.store.trust_project(&proj.id, "t").expect("trust");
    let th = core
        .create_thread(CreateThread {
            project_id: Some(proj.id.clone()),
            engine: SCRIPTED_HARNESS_ID.into(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            branch_name_seed: None,
            effort: None,
            options: BTreeMap::new(),
        })
        .await
        .expect("thread");
    let checkout = PathBuf::from(&th.cwd);
    std::fs::write(checkout.join("notes.txt"), "loopback file body").expect("write");
    let adm = Admission {
        thread_id: &th.id,
        prompt: "read notes.txt",
        actor: "t",
    };
    let run = core.store.admit_run(adm).expect("run");

    let host = Arc::new(ReadOnlyHostPort::new(
        Arc::clone(&core.store),
        proj.id,
        run.id.clone(),
        th.id.clone(),
        checkout,
    ));
    let srv = MockServer::start(|step, _| {
        if step == 0 {
            Resp::Sse(vec![
                sse(r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"read_","arguments":"{\"path\":"}}]}}]}"#),
                sse(r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"name":"file","arguments":"\"notes.txt\"}"}}]}}]}"#),
                sse(r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#),
                sse("[DONE]"),
            ])
        } else {
            Resp::Sse(vec![
                sse(r#"{"choices":[{"index":0,"delta":{"content":"File says: loopback file body"}}]}"#),
                sse(r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#),
                sse("[DONE]"),
            ])
        }
    })
    .await;

    let transport = Arc::new(local_t(srv.url("/v1/chat/completions"), vec![read_tool()]));
    let mut inp = input();
    inp.run_id = run.id;
    inp.thread_id = th.id;
    let (tx, mut rx) = mpsc::channel(32);
    run_turn_with_host(inp, transport, host, tx, CancellationToken::new()).await;
    let mut evs = Vec::new();
    while let Some(ev) = rx.recv().await {
        evs.push(ev);
    }

    assert!(evs.iter().any(|e| matches!(
        e,
        HarnessEvent::ToolResult { call_id, name, outcome: ToolOutcome::Completed { content, truncated: false } }
            if call_id == "call_1" && name == "read_file" && content == "loopback file body"
    )));
    assert!(evs.iter().any(|e| matches!(
        e,
        HarnessEvent::TextDelta { delta, .. } if delta == "File says: loopback file body"
    )));
    assert_eq!(
        evs.last(),
        Some(&HarnessEvent::Finished(TurnOutcome::Completed))
    );

    let rec = srv.recorded();
    assert_eq!(rec.len(), 2);
    let step2: Value = serde_json::from_str(&rec[1].body).expect("json");
    let msgs = step2["messages"].as_array().expect("msgs");
    let asst = msgs
        .iter()
        .find(|m| m["role"] == "assistant")
        .expect("asst");
    assert_eq!(
        asst["tool_calls"][0]["function"]["arguments"],
        r#"{"path":"notes.txt"}"#
    );
    let tm = msgs.iter().find(|m| m["role"] == "tool").expect("tool");
    assert_eq!(tm["tool_call_id"], "call_1");
    assert_eq!(tm["content"], "loopback file body");
}

#[tokio::test]
async fn refusal_truncation_invalid_json_missing_usage_and_malformed_utf8_fail_safely() {
    let (res, _, usage) = run_sse(
        vec![
            sse(r#"{"choices":[{"index":0,"delta":{"content":"ok"}}]}"#),
            sse("[DONE]"),
        ],
        Vec::new(),
    )
    .await;
    assert!(res.is_ok() && usage.is_none());

    let tc = sse(
        r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"read_file","arguments":"{\"path\":\"a.txt\"}"}}]}}]}"#,
    );
    let (res, chunks, _) = run_sse(
        vec![
            tc,
            sse(r#"{"choices":[{"index":0,"delta":{},"finish_reason":"length"}]}"#),
            sse("[DONE]"),
        ],
        vec![read_tool()],
    )
    .await;
    assert!(
        matches!(
            res,
            Err(TransportError::Protocol(ProtocolError::Truncated { .. }))
        ) && chunks.is_empty()
    );

    let bad = sse(
        r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"read_file","arguments":"{bad"}}]}}]}"#,
    );
    let (res, chunks, _) = run_sse(
        vec![
            bad,
            sse(r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#),
            sse("[DONE]"),
        ],
        vec![read_tool()],
    )
    .await;
    assert!(
        matches!(
            res,
            Err(TransportError::Protocol(
                ProtocolError::InvalidToolCall { .. }
            ))
        ) && chunks.is_empty()
    );

    let (res, _, _) = run_sse(
        vec![
            sse(r#"{"choices":[{"index":0,"delta":{"refusal":"no"}}]}"#),
            sse("[DONE]"),
        ],
        Vec::new(),
    )
    .await;
    assert!(matches!(
        res,
        Err(TransportError::Protocol(ProtocolError::Refusal(_)))
    ));

    let (res, _, _) = run_sse(vec![b"data: \xFF\xFE\n\n".to_vec()], Vec::new()).await;
    assert!(matches!(
        res,
        Err(TransportError::Protocol(ProtocolError::InvalidUtf8))
    ));
}

#[tokio::test]
async fn mid_stream_cancellation_http_429_redirect_rejection_and_error_redaction() {
    let rel = Arc::new(Notify::new());
    let rel_c = Arc::clone(&rel);
    let first = sse(r#"{"choices":[{"index":0,"delta":{"content":"part1"}}]}"#);
    let hold = MockServer::start(move |_, _| Resp::Hold(first.clone(), Arc::clone(&rel_c))).await;
    let t = Arc::new(local_t(hold.url("/v1/chat/completions"), Vec::new()));
    let cancel = CancellationToken::new();
    let (tx, mut rx) = mpsc::channel(8);
    let (t2, c2) = (Arc::clone(&t), cancel.clone());
    let h = tokio::spawn(async move { t2.stream_turn_typed(&input(), tx, c2).await });
    assert_eq!(rx.recv().await, Some(ModelChunk::TextDelta("part1".into())));
    cancel.cancel();
    let res = h.await.expect("join");
    rel.notify_one();
    assert_eq!(res, Err(TransportError::Cancelled));

    let rl =
        MockServer::start(|_, _| Resp::Raw(429, vec![("Retry-After", "7".into())], b"{}".to_vec()))
            .await;
    let err = expect_err(&local_t(rl.url("/v1/chat/completions"), Vec::new())).await;
    assert_eq!(
        err,
        TransportError::RateLimited {
            retry_after_secs: Some(7)
        }
    );

    let target = MockServer::start(|_, _| Resp::Raw(200, Vec::new(), Vec::new())).await;
    let t_url = target.url("/steal");
    let redir = MockServer::start(move |_, _| {
        Resp::Raw(302, vec![("Location", t_url.clone())], Vec::new())
    })
    .await;
    let t = bearer_t(
        redir.url("/v1/chat/completions"),
        "sk-secret-do-not-forward-12345678",
    );
    assert_eq!(
        expect_err(&t).await,
        TransportError::RedirectRejected { status: 302 }
    );
    assert!(target.recorded().is_empty());

    let secret = "sk-live-super-secret-value-999999";
    let body = format!("{{\"error\":{{\"message\":\"invalid {secret}\"}}}}").into_bytes();
    let err_srv = MockServer::start(move |_, _| Resp::Raw(401, Vec::new(), body.clone())).await;
    let err = expect_err(&bearer_t(err_srv.url("/v1/chat/completions"), secret)).await;
    assert!(matches!(
        err,
        TransportError::HttpStatus { status: 401, .. }
    ));
    assert!(!err.to_string().contains(secret));

    // Constructor rejects non-loopback http:// route and protocol mismatch.
    let mut bad_route = plan(
        err_srv.url("/v1/chat/completions"),
        false,
        AuthMode::BearerKey,
    );
    bad_route.normalized_route = "http://remote.example.com/v1/chat/completions".into();
    let r = Arc::new(MemoryHarnessCredentialResolver::new());
    assert!(matches!(
        OpenAiChatTransport::new(bad_route, Arc::clone(&r) as _, Vec::new()),
        Err(TransportError::InvalidRoute(
            ProviderValidationError::InsecureRemoteEndpoint
        ))
    ));
    let mut bad_proto = plan(
        err_srv.url("/v1/chat/completions"),
        false,
        AuthMode::BearerKey,
    );
    bad_proto.protocol = ProviderProtocol::AnthropicMessages;
    assert!(matches!(
        OpenAiChatTransport::new(bad_proto, r, Vec::new()),
        Err(TransportError::Protocol(
            ProtocolError::ProtocolMismatch { .. }
        ))
    ));
}
