use std::sync::Arc;

use async_trait::async_trait;
use orbyn_harness::{
    AdmittedProviderPlan, AnthropicRequestOptions, AuthMode, CapabilitySnapshot,
    DEFAULT_ANTHROPIC_VERSION, HarnessEvent, HostPort, ModelChunk, ProtocolError, ProviderProfile,
    ProviderProtocol, ToolDefinition, ToolOutcome, ToolProposal, ToolResult, TurnInput, TurnLimits,
    TurnOutcome, UsageDelta, VerificationState, run_turn_with_host,
};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use super::openai_chat_tests::{MockServer, Resp};
use super::{AnthropicMessagesTransport, TransportError};
use crate::agents::driver::harness::credentials::{
    CredentialError, HarnessCredentialResolver, MemoryHarnessCredentialResolver, RedactedSecret,
};

fn anthropic_plan(url: &str, auth: AuthMode, tools: bool) -> AdmittedProviderPlan {
    let profile = ProviderProfile {
        profile_id: "anthropic-local".into(),
        revision: 1,
        name: "Anthropic Local Mock".into(),
        protocol: ProviderProtocol::AnthropicMessages,
        base_url: url.into(),
        normalized_route: String::new(),
        auth_mode: auth,
        credential_ref: (auth != AuthMode::NoneLocalTrusted)
            .then(|| "inst-a/ANTHROPIC_API_KEY".into()),
        model_id: "claude-sonnet-4-5".into(),
        capabilities: CapabilitySnapshot {
            declared_tools: tools,
            observed_tools: Some(tools),
            ..Default::default()
        },
        verification: if tools {
            VerificationState::ToolsVerified
        } else {
            VerificationState::TextVerified
        },
        explicit_local_trust: true,
        extra_headers: std::collections::BTreeMap::new(),
    };
    AdmittedProviderPlan::from_profile(&profile, "claude-sonnet-4-5", 0).expect("admitted plan")
}

fn turn_input() -> TurnInput {
    TurnInput {
        images: Vec::new(),
        run_id: "run-1".into(),
        thread_id: "thread-1".into(),
        user_prompt: "inspect two files".into(),
        context: "You are a careful engineer.".into(),
        model: None,
        limits: TurnLimits::default(),
        tool_results: Vec::new(),
    }
}

pub(super) fn read_file_tool() -> ToolDefinition {
    ToolDefinition {
        name: "read_file".into(),
        description: "Read a file".into(),
        parameters: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
    }
}

pub(super) fn sse(frames: &[&str]) -> Resp {
    Resp::Sse(
        frames
            .iter()
            .map(|f| format!("data: {f}\n\n").into_bytes())
            .collect(),
    )
}

struct EchoHost;

#[async_trait]
impl HostPort for EchoHost {
    async fn execute_tool(
        &self,
        proposal: ToolProposal,
        _cancel: CancellationToken,
    ) -> ToolOutcome {
        let path = proposal
            .arguments
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        ToolOutcome::Completed {
            content: format!("contents-of:{path}"),
            truncated: false,
        }
    }
}

#[tokio::test]
async fn native_headers_system_blocks_cache_control_and_usage_merge() {
    let srv = MockServer::start(|_, _| {
        sse(&[
            r#"{"type":"message_start","message":{"id":"m1","usage":{"input_tokens":100,"cache_creation_input_tokens":25,"cache_read_input_tokens":50,"output_tokens":1}}}"#,
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}}"#,
            r#"{"type":"content_block_stop","index":0}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":17}}"#,
            r#"{"type":"message_stop"}"#,
        ])
    })
    .await;

    let plan = anthropic_plan(&srv.url("/v1/messages"), AuthMode::AnthropicApiKey, false);
    let creds = Arc::new(MemoryHarnessCredentialResolver::new());
    creds.put_bound(
        "inst-a/ANTHROPIC_API_KEY",
        &plan.normalized_route,
        plan.revision,
        "sk-ant-test-secret-1234",
    );

    let t = AnthropicMessagesTransport::new(plan.clone(), creds.clone(), Vec::new()).expect("init");
    let (tx, mut rx) = mpsc::channel(16);
    t.stream_turn_typed(&turn_input(), tx, CancellationToken::new())
        .await
        .expect("ok");
    let mut chunks = Vec::new();
    while let Some(c) = rx.recv().await {
        chunks.push(c);
    }
    assert_eq!(
        chunks,
        vec![ModelChunk::TextDelta("ok".into()), ModelChunk::Complete]
    );
    assert_eq!(
        t.last_usage(),
        Some(UsageDelta {
            input_tokens: Some(100),
            output_tokens: Some(17),
            cached_read_tokens: Some(50),
            cache_write_tokens: Some(25),
            reasoning_tokens: None,
            total_tokens: Some(192),
        })
    );

    let cached = AnthropicMessagesTransport::new(plan, creds, Vec::new())
        .expect("cached")
        .with_request_options(AnthropicRequestOptions {
            enable_cache_control: true,
            ..Default::default()
        });
    let (tx2, _rx2) = mpsc::channel(16);
    cached
        .stream_turn_typed(&turn_input(), tx2, CancellationToken::new())
        .await
        .expect("ok");

    let reqs = srv.recorded();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].path, "/v1/messages");
    assert_eq!(
        reqs[0].headers.get("x-api-key").map(String::as_str),
        Some("sk-ant-test-secret-1234")
    );
    assert_eq!(
        reqs[0].headers.get("anthropic-version").map(String::as_str),
        Some(DEFAULT_ANTHROPIC_VERSION)
    );
    let body0: Value = serde_json::from_str(&reqs[0].body).expect("json 0");
    assert!(body0["system"][0].get("cache_control").is_none());
    let body1: Value = serde_json::from_str(&reqs[1].body).expect("json 1");
    assert_eq!(
        body1["system"][0]["cache_control"],
        json!({"type": "ephemeral"})
    );
}

#[tokio::test]
async fn parallel_tool_use_places_tool_results_first_and_preserves_signed_thinking() {
    let srv = MockServer::start(|call, _| {
        if call == 0 {
            sse(&[
                r#"{"type":"message_start","message":{"id":"m1","usage":{"input_tokens":20,"output_tokens":1}}}"#,
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}"#,
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"PRIVATE_THOUGHT"}}"#,
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"SIG_BOUND_OK"}}"#,
                r#"{"type":"content_block_stop","index":0}"#,
                r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_1","name":"read_file","input":{}}}"#,
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"a.txt\"}"}}"#,
                r#"{"type":"content_block_stop","index":1}"#,
                r#"{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_2","name":"read_file","input":{}}}"#,
                r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"b.txt\"}"}}"#,
                r#"{"type":"content_block_stop","index":2}"#,
                r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":30}}"#,
                r#"{"type":"message_stop"}"#,
            ])
        } else {
            sse(&[
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"done"}}"#,
                r#"{"type":"content_block_stop","index":0}"#,
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}"#,
                r#"{"type":"message_stop"}"#,
            ])
        }
    })
    .await;

    let plan = anthropic_plan(&srv.url("/v1/messages"), AuthMode::NoneLocalTrusted, true);
    let t = Arc::new(
        AnthropicMessagesTransport::new(
            plan,
            Arc::new(MemoryHarnessCredentialResolver::new()),
            vec![read_file_tool()],
        )
        .expect("t"),
    );

    let (tx, mut rx) = mpsc::channel(32);
    run_turn_with_host(
        turn_input(),
        t,
        Arc::new(EchoHost),
        tx,
        CancellationToken::new(),
    )
    .await;

    let mut public_text = String::new();
    let mut finished = None;
    while let Some(ev) = rx.recv().await {
        match ev {
            HarnessEvent::TextDelta { delta, .. } => public_text.push_str(&delta),
            HarnessEvent::Finished(outcome) => finished = Some(outcome),
            _ => {}
        }
    }
    assert_eq!(finished, Some(TurnOutcome::Completed));
    assert_eq!(public_text, "done");
    assert!(!public_text.contains("PRIVATE_THOUGHT"));
    assert!(!public_text.contains("SIG_BOUND_OK"));

    let step2: Value = serde_json::from_str(&srv.recorded()[1].body).expect("step2");
    let asst = step2["messages"][1]["content"].as_array().expect("asst");
    assert_eq!(asst[0]["type"], "thinking");
    assert_eq!(asst[0]["signature"], "SIG_BOUND_OK");
    assert_eq!(asst[1]["id"], "toolu_1");
    assert_eq!(asst[2]["id"], "toolu_2");

    let results = step2["messages"][2]["content"].as_array().expect("results");
    assert_eq!(results[0]["type"], "tool_result");
    assert_eq!(results[0]["tool_use_id"], "toolu_1");
    assert_eq!(results[0]["content"], "contents-of:a.txt");
    assert_eq!(results[1]["type"], "tool_result");
    assert_eq!(results[1]["tool_use_id"], "toolu_2");
    assert_eq!(results[1]["content"], "contents-of:b.txt");
}

#[tokio::test]
async fn signed_thinking_is_dropped_when_route_changes() {
    let srv1 = MockServer::start(|_, _| {
        sse(&[
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"t","signature":"sig_r1"}}"#,
            r#"{"type":"content_block_stop","index":0}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"}}"#,
            r#"{"type":"message_stop"}"#,
        ])
    })
    .await;
    let srv2 = MockServer::start(|_, _| {
        sse(&[
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"}}"#,
            r#"{"type":"message_stop"}"#,
        ])
    })
    .await;

    let creds = Arc::new(MemoryHarnessCredentialResolver::new());
    let t1 = AnthropicMessagesTransport::new(
        anthropic_plan(&srv1.url("/v1/messages"), AuthMode::NoneLocalTrusted, true),
        creds.clone(),
        Vec::new(),
    )
    .expect("t1");
    let (tx1, _rx1) = mpsc::channel(8);
    t1.stream_turn_typed(&turn_input(), tx1, CancellationToken::new())
        .await
        .expect("t1");
    let captured = t1.take_signed_continuation();
    assert_eq!(captured.len(), 1);

    let t2 = AnthropicMessagesTransport::new(
        anthropic_plan(&srv2.url("/v1/messages"), AuthMode::NoneLocalTrusted, true),
        creds,
        Vec::new(),
    )
    .expect("t2")
    .with_request_options(AnthropicRequestOptions {
        signed_continuation: captured,
        ..Default::default()
    });
    let mut followup = turn_input();
    followup.tool_results.push(ToolResult {
        call_id: "toolu_x".into(),
        name: "read_file".into(),
        arguments: Some(json!({"path": "x.rs"})),
        outcome: ToolOutcome::Completed {
            content: "ok".into(),
            truncated: false,
        },
    });
    let (tx2, _rx2) = mpsc::channel(8);
    t2.stream_turn_typed(&followup, tx2, CancellationToken::new())
        .await
        .expect("t2");

    let body: Value = serde_json::from_str(&srv2.recorded()[0].body).expect("body");
    let asst = body["messages"][1]["content"].as_array().expect("asst");
    assert_eq!(asst.len(), 1);
    assert_eq!(asst[0]["type"], "tool_use");
}

#[tokio::test]
async fn refusal_max_tokens_and_in_stream_error_fail_closed_with_zero_tools() {
    let srv = MockServer::start(|call, _| match call {
        0 => sse(&[
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"read_file","input":{}}}"#,
            r#"{"type":"content_block_stop","index":0}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"refusal"}}"#,
            r#"{"type":"message_stop"}"#,
        ]),
        1 => sse(&[
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t2","name":"read_file","input":{}}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\":"}}"#,
            r#"{"type":"content_block_stop","index":0}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"max_tokens"}}"#,
            r#"{"type":"message_stop"}"#,
        ]),
        _ => sse(&[
            r#"{"type":"message_start","message":{"id":"m_err"}}"#,
            r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
        ]),
    })
    .await;

    let t = AnthropicMessagesTransport::new(
        anthropic_plan(&srv.url("/v1/messages"), AuthMode::NoneLocalTrusted, true),
        Arc::new(MemoryHarnessCredentialResolver::new()),
        vec![read_file_tool()],
    )
    .expect("t");

    let (tx, mut rx) = mpsc::channel(8);
    assert!(matches!(
        t.stream_turn_typed(&turn_input(), tx, CancellationToken::new())
            .await
            .unwrap_err(),
        TransportError::Protocol(ProtocolError::Refusal(_))
    ));
    assert!(rx.try_recv().is_err());

    let (tx, mut rx) = mpsc::channel(8);
    assert_eq!(
        t.stream_turn_typed(&turn_input(), tx, CancellationToken::new())
            .await
            .unwrap_err(),
        TransportError::Protocol(ProtocolError::Truncated {
            finish_reason: "max_tokens".into()
        })
    );
    assert!(rx.try_recv().is_err());

    let (tx, mut rx) = mpsc::channel(8);
    assert_eq!(
        t.stream_turn_typed(&turn_input(), tx, CancellationToken::new())
            .await
            .unwrap_err(),
        TransportError::Protocol(ProtocolError::ProviderError("Overloaded".into()))
    );
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn mid_stream_cancellation_and_redirect_rejection() {
    let redir_srv = MockServer::start(|_, _| {
        Resp::Raw(
            302,
            vec![("Location", "https://evil.example/v1/messages".into())],
            Vec::new(),
        )
    })
    .await;
    let redir_t = AnthropicMessagesTransport::new(
        anthropic_plan(
            &redir_srv.url("/v1/messages"),
            AuthMode::NoneLocalTrusted,
            false,
        ),
        Arc::new(MemoryHarnessCredentialResolver::new()),
        Vec::new(),
    )
    .expect("redir t");
    let (tx, _rx) = mpsc::channel(8);
    assert_eq!(
        redir_t
            .stream_turn_typed(&turn_input(), tx, CancellationToken::new())
            .await
            .unwrap_err(),
        TransportError::RedirectRejected { status: 302 }
    );

    let release = Arc::new(Notify::new());
    let release_c = Arc::clone(&release);
    let first = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n",
    )
    .as_bytes()
    .to_vec();
    let hold_srv =
        MockServer::start(move |_, _| Resp::Hold(first.clone(), release_c.clone())).await;
    let hold_t = Arc::new(
        AnthropicMessagesTransport::new(
            anthropic_plan(
                &hold_srv.url("/v1/messages"),
                AuthMode::NoneLocalTrusted,
                false,
            ),
            Arc::new(MemoryHarnessCredentialResolver::new()),
            Vec::new(),
        )
        .expect("hold t"),
    );

    let (tx, mut rx) = mpsc::channel(8);
    let cancel = CancellationToken::new();
    let cancel_c = cancel.clone();
    let handle =
        tokio::spawn(async move { hold_t.stream_turn_typed(&turn_input(), tx, cancel_c).await });

    assert_eq!(rx.recv().await, Some(ModelChunk::TextDelta("hi".into())));
    cancel.cancel();
    let res = handle.await.expect("join");
    release.notify_one();
    assert_eq!(res, Err(TransportError::Cancelled));
}

struct NoneResolver;

impl HarnessCredentialResolver for NoneResolver {
    fn resolve(
        &self,
        _plan: &AdmittedProviderPlan,
    ) -> Result<Option<RedactedSecret>, CredentialError> {
        Ok(None)
    }
}

#[tokio::test]
async fn constructor_auth_errors_429_scrubbing_and_complete_before_eof() {
    let creds = Arc::new(MemoryHarnessCredentialResolver::new());
    let mut wrong_proto = anthropic_plan(
        "http://127.0.0.1:9/v1/messages",
        AuthMode::NoneLocalTrusted,
        false,
    );
    wrong_proto.protocol = ProviderProtocol::OpenAiChatCompletions;
    assert!(matches!(
        AnthropicMessagesTransport::new(wrong_proto, creds.clone(), Vec::new()),
        Err(TransportError::Protocol(
            ProtocolError::ProtocolMismatch { .. }
        ))
    ));

    let mut remote_http = anthropic_plan(
        "http://127.0.0.1:9/v1/messages",
        AuthMode::NoneLocalTrusted,
        false,
    );
    remote_http.normalized_route = "http://api.anthropic.com/v1/messages".into();
    assert!(matches!(
        AnthropicMessagesTransport::new(remote_http, creds.clone(), Vec::new()),
        Err(TransportError::InvalidRoute(_))
    ));

    for auth in [AuthMode::AnthropicApiKey, AuthMode::BearerKey] {
        let plan = anthropic_plan("http://127.0.0.1:9/v1/messages", auth, false);
        let t =
            AnthropicMessagesTransport::new(plan, Arc::new(NoneResolver), Vec::new()).expect("t");
        let (tx, _rx) = mpsc::channel(4);
        assert_eq!(
            t.stream_turn_typed(&turn_input(), tx, CancellationToken::new())
                .await
                .unwrap_err(),
            TransportError::Credential(CredentialError::Missing)
        );
    }

    let err_srv = MockServer::start(|call, _| {
        if call == 0 {
            Resp::Raw(
                429,
                vec![("Retry-After", "7".into())],
                b"rate limited".to_vec(),
            )
        } else {
            Resp::Raw(
                500,
                Vec::new(),
                br#"{"error":{"message":"bad key sk-ant-top-secret-999"}}"#.to_vec(),
            )
        }
    })
    .await;
    let err_plan = anthropic_plan(
        &err_srv.url("/v1/messages"),
        AuthMode::AnthropicApiKey,
        false,
    );
    creds.put_bound(
        "inst-a/ANTHROPIC_API_KEY",
        &err_plan.normalized_route,
        err_plan.revision,
        "sk-ant-top-secret-999",
    );
    let err_t = AnthropicMessagesTransport::new(err_plan, creds.clone(), Vec::new()).expect("t");
    let (tx, _rx) = mpsc::channel(4);
    assert_eq!(
        err_t
            .stream_turn_typed(&turn_input(), tx, CancellationToken::new())
            .await
            .unwrap_err(),
        TransportError::RateLimited {
            retry_after_secs: Some(7)
        }
    );
    let (tx, _rx) = mpsc::channel(4);
    let http_err = err_t
        .stream_turn_typed(&turn_input(), tx, CancellationToken::new())
        .await
        .unwrap_err();
    match http_err {
        TransportError::HttpStatus {
            status: 500,
            message,
        } => {
            assert!(message.contains("[REDACTED]"));
            assert!(!message.contains("sk-ant-top-secret-999"));
        }
        other => panic!("expected scrubbed HttpStatus 500, got {other:?}"),
    }

    // Complete-before-EOF (keep-alive socket stays open after message_stop) retains usage + signed blocks
    let release = Arc::new(Notify::new());
    let release_c = Arc::clone(&release);
    let body = concat!(
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"ka\",\"usage\":{\"input_tokens\":10,\"output_tokens\":1}}}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"ka\",\"signature\":\"sig_ka\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":9}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    )
    .as_bytes()
    .to_vec();
    let ka_srv = MockServer::start(move |_, _| Resp::Hold(body.clone(), release_c.clone())).await;
    let ka_t = AnthropicMessagesTransport::new(
        anthropic_plan(
            &ka_srv.url("/v1/messages"),
            AuthMode::NoneLocalTrusted,
            false,
        ),
        creds,
        Vec::new(),
    )
    .expect("ka t");
    let (tx, mut rx) = mpsc::channel(8);
    ka_t.stream_turn_typed(&turn_input(), tx, CancellationToken::new())
        .await
        .expect("returns before EOF");
    assert_eq!(rx.recv().await, Some(ModelChunk::Complete));
    assert_eq!(ka_t.last_usage().and_then(|u| u.output_tokens), Some(9));
    assert_eq!(ka_t.take_signed_continuation().len(), 1);
    release.notify_one();
}
