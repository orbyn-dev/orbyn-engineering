use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, HarnessEvent, HostPort, ProviderProtocol,
    ProviderValidationError, ResponsesError, ResponsesToolDef, ToolOutcome, ToolProposal,
    TurnInput, TurnLimits, TurnOutcome, run_turn_with_host,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::MemoryHarnessCredentialResolver;

use super::{OpenAiResponsesTransport, ResponsesTransportError};

struct CapturedReq {
    path: String,
    auth: Option<String>,
    body: Value,
}

enum MockResp {
    Sse(Vec<String>, Option<(Arc<Notify>, Arc<Notify>)>),
    Redirect(&'static str),
    Status(u16, String),
}

async fn start_server(resps: Vec<MockResp>) -> (String, Arc<Mutex<Vec<CapturedReq>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let reqs = Arc::new(Mutex::new(Vec::new()));
    let queue = Arc::new(Mutex::new(VecDeque::from(resps)));
    let log = Arc::clone(&reqs);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let (log, next) = (Arc::clone(&log), queue.lock().unwrap().pop_front());
            tokio::spawn(async move {
                let req = read_req(&mut s).await;
                log.lock().unwrap().push(req);
                match next {
                    Some(MockResp::Sse(chunks, stall)) => {
                        let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n").await;
                        for c in chunks {
                            let _ = s.write_all(c.as_bytes()).await;
                            let _ = s.flush().await;
                        }
                        if let Some((sent, release)) = stall {
                            sent.notify_one();
                            release.notified().await;
                        }
                    }
                    Some(MockResp::Redirect(loc)) => {
                        let r = format!(
                            "HTTP/1.1 302 Found\r\nlocation: {loc}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                        );
                        let _ = s.write_all(r.as_bytes()).await;
                    }
                    Some(MockResp::Status(code, body)) => {
                        let r = format!(
                            "HTTP/1.1 {code} ERR\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = s.write_all(r.as_bytes()).await;
                    }
                    None => {}
                }
            });
        }
    });
    (base_url, reqs)
}

fn sse_resp(chunks: Vec<&str>) -> MockResp {
    MockResp::Sse(chunks.into_iter().map(str::to_owned).collect(), None)
}

async fn read_req(s: &mut tokio::net::TcpStream) -> CapturedReq {
    let (mut raw, mut buf) = (Vec::new(), [0u8; 4096]);
    loop {
        let n = s.read(&mut buf).await.unwrap_or(0);
        raw.extend_from_slice(&buf[..n]);
        let txt = String::from_utf8_lossy(&raw);
        if let Some((h, rest)) = txt.split_once("\r\n\r\n") {
            let len = h
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")?
                        .trim()
                        .parse()
                        .ok()
                })
                .unwrap_or(0);
            if rest.len() >= len || n == 0 {
                let path = h
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or_default()
                    .into();
                let auth = h.lines().find_map(|l| {
                    l.split_once(':')
                        .filter(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                        .map(|(_, v)| v.trim().into())
                });
                let body =
                    serde_json::from_str(&rest[..rest.len().min(len)]).unwrap_or(Value::Null);
                return CapturedReq { path, auth, body };
            }
        } else if n == 0 {
            return CapturedReq {
                path: String::new(),
                auth: None,
                body: Value::Null,
            };
        }
    }
}

fn mk_plan(
    route: &str,
    model: &str,
    protocol: ProviderProtocol,
    tools: bool,
) -> AdmittedProviderPlan {
    AdmittedProviderPlan {
        profile_id: "resp-prof".into(),
        revision: 1,
        protocol,
        normalized_route: route.into(),
        auth_mode: AuthMode::BearerKey,
        credential_ref: Some("inst/OPENAI_API_KEY".into()),
        requested_model: model.into(),
        capabilities: CapabilitySnapshot {
            observed_tools: Some(tools),
            ..Default::default()
        },
        capability_version: 1,
        tools_permitted: tools,
        extra_headers: std::collections::BTreeMap::new(),
    }
}

fn mk_transport(route: &str, model: &str, tools: bool) -> OpenAiResponsesTransport {
    let creds = Arc::new(MemoryHarnessCredentialResolver::new());
    creds.put_bound("inst/OPENAI_API_KEY", route, 1, "sk-test-secret");
    OpenAiResponsesTransport::new(
        mk_plan(route, model, ProviderProtocol::OpenAiResponses, tools),
        creds,
    )
    .unwrap()
}

fn input(prompt: &str) -> TurnInput {
    TurnInput {
        images: Vec::new(),
        run_id: "run-r".into(),
        thread_id: "thr-r".into(),
        user_prompt: prompt.into(),
        context: String::new(),
        model: Some("gpt-5".into()),
        limits: TurnLimits::default(),
        tool_results: Vec::new(),
    }
}

#[derive(Default)]
struct RecordingHost(Mutex<Vec<ToolProposal>>);

#[async_trait]
impl HostPort for RecordingHost {
    async fn execute_tool(&self, p: ToolProposal, _: CancellationToken) -> ToolOutcome {
        let content = format!("result-for-{}", p.call_id);
        self.0.lock().unwrap().push(p);
        ToolOutcome::Completed {
            content,
            truncated: false,
        }
    }
}

async fn run(
    prompt: &str,
    tr: &Arc<OpenAiResponsesTransport>,
    host: &Arc<RecordingHost>,
) -> Vec<HarnessEvent> {
    let (tx, mut rx) = mpsc::channel(64);
    let tr = tr.clone() as Arc<dyn orbyn_harness::ModelTransport>;
    let host = host.clone() as Arc<dyn HostPort>;
    run_turn_with_host(input(prompt), tr, host, tx, CancellationToken::new()).await;
    let mut out = Vec::new();
    while let Some(ev) = rx.recv().await {
        out.push(ev);
    }
    out
}

#[tokio::test]
async fn fragmented_parallel_tool_calls_correlate_three_ids_and_pair_call_ids() {
    let s1 = concat!(
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_0\",\"type\":\"function_call\",\"call_id\":\"call_alpha\",\"name\":\"read_file\"}}\n\n",
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_beta\",\"name\":\"grep\"}}\n\n",
        "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"item_id\":\"fc_1\",\"delta\":\"{\\\"q\\\":\\\"todo\\\"}\"}\n\n",
        "event: response.function_call_arguments.done\ndata: {\"type\":\"response.function_call_arguments.done\",\"output_index\":1,\"item_id\":\"fc_1\",\"arguments\":\"{\\\"q\\\":\\\"todo\\\"}\"}\n\n",
        "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"item_id\":\"fc_0\",\"delta\":\"{\\\"path\\\":\\\"lib.rs\\\"}\"}\n\n",
        "event: response.function_call_arguments.done\ndata: {\"type\":\"response.function_call_arguments.done\",\"output_index\":0,\"item_id\":\"fc_0\",\"arguments\":\"{\\\"path\\\":\\\"lib.rs\\\"}\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":80,\"output_tokens\":25}}}\n\n",
    );
    let s2 = concat!(
        "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"All done.\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":140,\"input_tokens_details\":{\"cached_tokens\":60},\"output_tokens\":30,\"output_tokens_details\":{\"reasoning_tokens\":10}}}}\n\n",
    );
    let mid = s1.len() / 2;
    let (base_url, reqs_log) = start_server(vec![
        sse_resp(vec![&s1[..mid], &s1[mid..]]),
        sse_resp(vec![s2]),
    ])
    .await;

    let tools = ["read_file", "grep"]
        .map(|n| ResponsesToolDef {
            name: n.into(),
            description: n.into(),
            parameters: json!({"type":"object"}),
        })
        .to_vec();
    let tr = Arc::new(mk_transport(&base_url, "gpt-5", true).with_tools(tools));
    assert_eq!(tr.final_request_url(), format!("{base_url}/responses"));

    let host = Arc::new(RecordingHost::default());
    assert_eq!(
        run("inspect", &tr, &host).await.last(),
        Some(&HarnessEvent::Finished(TurnOutcome::Completed))
    );

    let calls = host.0.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].call_id, "call_alpha");
    assert_eq!(calls[1].call_id, "call_beta");

    let reqs = reqs_log.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].path, "/v1/responses");
    assert_eq!(reqs[0].auth.as_deref(), Some("Bearer sk-test-secret"));
    assert_eq!(reqs[0].body["store"], json!(false));

    let outs: Vec<&Value> = reqs[1].body["input"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["type"] == "function_call_output")
        .collect();
    assert_eq!(outs.len(), 2);
    assert_eq!(outs[0]["call_id"], json!("call_alpha"));
    assert_eq!(outs[0]["output"], json!("result-for-call_alpha"));
    assert_eq!(outs[1]["call_id"], json!("call_beta"));
    assert_eq!(outs[1]["output"], json!("result-for-call_beta"));
    let u = tr.last_usage().unwrap();
    assert_eq!(u.input_tokens, Some(140));
    assert_eq!(u.output_tokens, Some(30));
    assert_eq!(u.cached_read_tokens, Some(60));
    assert_eq!(u.reasoning_tokens, Some(10));
    assert_eq!(u.total_tokens, None);
}

#[tokio::test]
async fn incomplete_failed_error_hosted_tool_and_redirect_fail_without_tool_execution() {
    let inc = concat!(
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"read_file\"}}\n\n",
        "event: response.incomplete\ndata: {\"type\":\"response.incomplete\",\"response\":{\"incomplete_details\":{\"reason\":\"max_output_tokens\"}}}\n\n",
    );
    let (base_url, _) = start_server(vec![
        sse_resp(vec![inc]),
        sse_resp(vec!["event: response.failed\ndata: {\"type\":\"response.failed\",\"response\":{\"error\":{\"message\":\"backend failure\"}}}\n\n"]),
        sse_resp(vec!["event: error\ndata: {\"type\":\"error\",\"error\":{\"message\":\"stream error\"}}\n\n"]),
        sse_resp(vec!["event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"ws_1\",\"type\":\"web_search_call\"}}\n\n"]),
        MockResp::Redirect("https://evil.example/steal"),
        MockResp::Status(401, r#"{"error":{"message":"invalid Authorization: Bearer sk-test-secret"}}"#.into()),
    ])
    .await;

    let tr = Arc::new(mk_transport(&base_url, "gpt-5", true));
    for substr in [
        "max_output_tokens",
        "backend failure",
        "stream error",
        "web_search_call",
        "redirect",
        "401",
    ] {
        let host = Arc::new(RecordingHost::default());
        let ev = run("go", &tr, &host).await;
        assert!(host.0.lock().unwrap().is_empty());
        let Some(HarnessEvent::Finished(TurnOutcome::Failed(m))) = ev.last() else {
            panic!("expected Failed({substr}), got {:?}", ev.last());
        };
        assert!(m.contains(substr), "{substr} not in {m}");
        assert!(!m.contains("sk-test-secret"), "secret leaked in error: {m}");
    }
    let bad = mk_plan(
        "https://api.openai.com/v1",
        "gpt-5",
        ProviderProtocol::OpenAiChatCompletions,
        true,
    );
    let err = OpenAiResponsesTransport::new(bad, Arc::new(MemoryHarnessCredentialResolver::new()))
        .unwrap_err();
    assert!(matches!(
        err,
        ResponsesTransportError::Protocol(ResponsesError::WrongProtocol(_))
    ));
    let insecure = mk_plan(
        "http://api.openai.com/v1",
        "gpt-5",
        ProviderProtocol::OpenAiResponses,
        false,
    );
    let err =
        OpenAiResponsesTransport::new(insecure, Arc::new(MemoryHarnessCredentialResolver::new()))
            .unwrap_err();
    assert!(matches!(
        err,
        ResponsesTransportError::Route(ProviderValidationError::InsecureRemoteEndpoint)
    ));
}

#[tokio::test]
async fn mid_stream_cancellation_aborts_immediately() {
    let (sent, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let (base_url, _) = start_server(vec![MockResp::Sse(
        vec!["event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"hello\"}\n\n".into()],
        Some((Arc::clone(&sent), Arc::clone(&release))),
    )])
    .await;

    let tr = Arc::new(mk_transport(&base_url, "gpt-5", false));
    let (tx, mut rx) = mpsc::channel(16);
    let cancel = CancellationToken::new();
    let host = Arc::new(RecordingHost::default());
    let h = tokio::spawn(run_turn_with_host(input("s"), tr, host, tx, cancel.clone()));

    sent.notified().await;
    let mut term = None;
    while let Some(ev) = rx.recv().await {
        match ev {
            HarnessEvent::TextDelta { .. } => cancel.cancel(),
            HarnessEvent::Finished(o) => term = Some(o),
            _ => {}
        }
    }
    h.await.unwrap();
    release.notify_one();
    assert_eq!(term, Some(TurnOutcome::Cancelled));
}

#[tokio::test]
async fn continuation_is_route_model_scoped_redacted_and_survives_compaction() {
    let t1 = concat!(
        "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"id\":\"rs_priv\",\"type\":\"reasoning\",\"encrypted_content\":\"TOP_SECRET_REASONING\"}}\n\n",
        "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":1,\"delta\":\"ok1\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":10,\"output_tokens\":5,\"total_tokens\":15}}}\n\n",
    );
    let ok = "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"ok\"}\n\nevent: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{}}\n\n";
    let mut resps = vec![sse_resp(vec![t1]), sse_resp(vec![t1])];
    resps.extend((0..3).map(|_| sse_resp(vec![ok])));
    let (base_url, reqs_log) = start_server(resps).await;

    let tr =
        Arc::new(mk_transport(&base_url, "gpt-5", false).with_include_encrypted_reasoning(true));
    let host = Arc::new(RecordingHost::default());

    let done = Some(HarnessEvent::Finished(TurnOutcome::Completed));
    let ev1 = run("t1", &tr, &host).await;
    assert_eq!(ev1.last(), done.as_ref());
    assert!(!format!("{ev1:?}").contains("TOP_SECRET_REASONING"));
    assert!(!format!("{tr:?}").contains("TOP_SECRET_REASONING"));
    assert_eq!(tr.continuation_len(), 1);
    assert_eq!(run("t2", &tr, &host).await.last(), done.as_ref());
    let saved_cont = tr.take_continuation();
    assert_eq!(saved_cont.len(), 1);

    // Re-seed and verify set_compacted_summary clears stale pre-compaction continuation.
    let tr =
        Arc::new(mk_transport(&base_url, "gpt-5", false).with_continuation(saved_cont.clone()));
    assert_eq!(tr.continuation_len(), 1);
    tr.set_compacted_summary(Some("compacted state v1".into()));
    assert_eq!(tr.continuation_len(), 0);
    assert_eq!(run("t3", &tr, &host).await.last(), done.as_ref());
    assert_eq!(run("t4", &tr, &host).await.last(), done.as_ref());

    let tr2 = Arc::new(mk_transport(&base_url, "gpt-5-mini", false).with_continuation(saved_cont));
    assert_eq!(run("t5", &tr2, &host).await.last(), done.as_ref());

    let reqs = reqs_log.lock().unwrap();
    assert_eq!(reqs.len(), 5);
    let body_str = |i: usize| serde_json::to_string(&reqs[i].body["input"]).unwrap();
    assert!(body_str(1).contains("TOP_SECRET_REASONING"));
    assert!(body_str(2).contains("compacted state v1"));
    assert!(body_str(3).contains("compacted state v1"));
    assert!(!body_str(4).contains("TOP_SECRET_REASONING"));
    assert!(reqs.iter().all(|r| r.body["store"] == json!(false)));
}

#[tokio::test]
async fn settings_follow_the_recorded_request_and_only_the_completed_reply() {
    let (route, requests) = start_server(vec![
        sse_resp(vec![
            r#"data: {"type":"response.completed","response":{"model":"served-v2","reasoning":{"effort":"low"},"usage":{"model":"irrelevant"}}}

"#,
        ]),
        sse_resp(vec![
            r#"data: {"type":"response.completed","response":{"usage":{"model":"fake","effort":"high"}}}

"#,
        ]),
        sse_resp(vec![
            r#"data: {"type":"response.completed","response":{"model":"sk-test-secret"}}

"#,
        ]),
        MockResp::Status(403, "denied".into()),
    ]).await;
    let tr = Arc::new(
        mk_transport(&route, "sent-alias", false).with_reasoning_effort(Some("high".into())),
    );
    let host = Arc::new(RecordingHost::default());
    for index in 0..3 {
        let events = run("private prompt", &tr, &host).await;
        assert!(matches!(
            events.last(),
            Some(HarnessEvent::Finished(TurnOutcome::Completed))
        ));
        let settings = tr.take_settings().unwrap();
        let seen = requests.lock().unwrap();
        let body = &seen[index].body;
        assert_eq!(settings.sent.model.as_deref(), body["model"].as_str());
        assert_eq!(
            settings.sent.effort.as_deref(),
            body["reasoning"]["effort"].as_str()
        );
        assert_eq!(settings.sent.model.as_deref(), Some("sent-alias"));
        assert_eq!(settings.sent.effort.as_deref(), Some("high"));
        if index == 0 {
            assert_eq!(settings.reported.model.as_deref(), Some("served-v2"));
            assert_eq!(settings.reported.effort.as_deref(), Some("low"));
        } else {
            assert_eq!(json!(settings.reported), json!({}));
        }
    }
    let events = run("refused", &tr, &host).await;
    assert!(matches!(
        events.last(),
        Some(HarnessEvent::Finished(TurnOutcome::Failed(_)))
    ));
    assert!(tr.take_settings().is_none());
}
