use std::sync::Arc;

use async_trait::async_trait;
use orbyn_harness::{
    AdmittedProviderPlan, AnthropicRequestOptions, AuthMode, CapabilitySnapshot,
    DeepSeekChatOptions, DeepSeekError, DeepSeekMessagesOptions, DeepSeekReasoningContinuation,
    DeepSeekRouteKind, DeepSeekToolChoice, HarnessEvent, HostPort, ModelTransport, ProviderProfile,
    ProviderProtocol, ToolDefinition, ToolOutcome, ToolProposal, ToolResult, TurnInput, TurnLimits,
    TurnOutcome, UsageDelta, VerificationState, compare_deepseek_routes,
    reconcile_deepseek_cache_usage, run_turn_with_host,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::openai_chat_tests::{MockServer, Resp};
use super::{AnthropicMessagesTransport, OpenAiChatTransport, TransportError};
use crate::agents::driver::harness::credentials::MemoryHarnessCredentialResolver;

fn ds_plan(protocol: ProviderProtocol, url: &str, model: &str) -> AdmittedProviderPlan {
    let profile = ProviderProfile {
        profile_id: format!("deepseek-local-{model}"),
        revision: 1,
        name: "DeepSeek Local Mock".into(),
        protocol,
        base_url: url.into(),
        normalized_route: String::new(),
        auth_mode: if protocol == ProviderProtocol::AnthropicMessages {
            AuthMode::AnthropicApiKey
        } else {
            AuthMode::BearerKey
        },
        credential_ref: Some("inst-a/DEEPSEEK_API_KEY".into()),
        model_id: model.into(),
        capabilities: CapabilitySnapshot {
            declared_tools: true,
            observed_tools: Some(true),
            ..Default::default()
        },
        verification: VerificationState::ToolsVerified,
        explicit_local_trust: true,
        extra_headers: std::collections::BTreeMap::new(),
    };
    AdmittedProviderPlan::from_profile(&profile, model, 0).expect("plan")
}

fn creds(plan: &AdmittedProviderPlan) -> Arc<MemoryHarnessCredentialResolver> {
    let c = Arc::new(MemoryHarnessCredentialResolver::new());
    c.put_bound(
        "inst-a/DEEPSEEK_API_KEY",
        &plan.normalized_route,
        plan.revision,
        "sk-ds-test-secret-0001",
    );
    c
}

fn fixture_input() -> TurnInput {
    TurnInput {
        run_id: "run-ds-qual-1".into(),
        thread_id: "thread-ds-qual-1".into(),
        user_prompt: "Read Cargo.toml and summarize the crate name.".into(),
        context: "You are a concise Rust engineer.".into(),
        model: None,
        limits: TurnLimits::default(),
        tool_results: Vec::new(),
    }
}

fn read_file_tool() -> ToolDefinition {
    ToolDefinition {
        name: "read_file".into(),
        description: "Read a file".into(),
        parameters: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
    }
}

fn sse(frames: &[&str]) -> Resp {
    Resp::Sse(
        frames
            .iter()
            .map(|f| format!("data: {f}\n\n").into_bytes())
            .collect(),
    )
}

struct FixtureHost;

#[async_trait]
impl HostPort for FixtureHost {
    async fn execute_tool(&self, p: ToolProposal, _cancel: CancellationToken) -> ToolOutcome {
        let path = p
            .arguments
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        ToolOutcome::Completed {
            content: format!("name = \"orbyn-harness\" (from {path})"),
            truncated: false,
        }
    }
}

async fn run_fixture(transport: Arc<dyn ModelTransport>) -> (Vec<HarnessEvent>, String) {
    let (tx, mut rx) = mpsc::channel(64);
    run_turn_with_host(
        fixture_input(),
        transport,
        Arc::new(FixtureHost),
        tx,
        CancellationToken::new(),
    )
    .await;
    let mut events = Vec::new();
    let mut text = String::new();
    while let Some(ev) = rx.recv().await {
        if let HarnessEvent::TextDelta { ref delta, .. } = ev {
            text.push_str(delta);
        }
        events.push(ev);
    }
    (events, text)
}

#[tokio::test]
async fn identical_fixture_task_qualified_across_deepseek_chat_and_messages_routes() {
    let chat_srv = MockServer::start(|idx, _| match idx {
        0 => sse(&[
            r#"{"choices":[{"index":0,"delta":{"reasoning_content":"PRIVATE_CHAT_"}}]}"#,
            r#"{"choices":[{"index":0,"delta":{"reasoning_content":"ALPHA_42","tool_calls":[{"index":0,"id":"call_ds_1","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"Cargo.toml\"}"}}]}}]}"#,
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":100,"completion_tokens":30,"total_tokens":130,"prompt_cache_hit_tokens":70,"prompt_cache_miss_tokens":30,"completion_tokens_details":{"reasoning_tokens":18}}}"#,
            "[DONE]",
        ]),
        _ => sse(&[
            r#"{"choices":[{"index":0,"delta":{"reasoning_content":"PRIVATE_STEP2"}}]}"#,
            r#"{"choices":[{"index":0,"delta":{"content":"Crate is orbyn-harness."}}]}"#,
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":150,"completion_tokens":20,"total_tokens":170,"prompt_cache_hit_tokens":120,"prompt_cache_miss_tokens":30,"completion_tokens_details":{"reasoning_tokens":8}}}"#,
            "[DONE]",
        ]),
    })
    .await;

    let chat_plan = ds_plan(
        ProviderProtocol::OpenAiChatCompletions,
        &chat_srv.url("/chat/completions"),
        "deepseek-reasoner",
    );
    let chat_t = Arc::new(
        OpenAiChatTransport::new(chat_plan.clone(), creds(&chat_plan), vec![read_file_tool()])
            .expect("chat init")
            .with_deepseek_options(DeepSeekChatOptions {
                tool_choice: Some(DeepSeekToolChoice::Auto),
                ..Default::default()
            }),
    );

    let (chat_events, chat_text) =
        run_fixture(Arc::clone(&chat_t) as Arc<dyn ModelTransport>).await;
    assert_eq!(
        chat_events.last(),
        Some(&HarnessEvent::Finished(TurnOutcome::Completed))
    );
    assert_eq!(chat_text, "Crate is orbyn-harness.");
    assert!(!chat_text.contains("PRIVATE_CHAT_"));

    let chat_reqs = chat_srv.recorded();
    assert_eq!(chat_reqs.len(), 2);
    assert_eq!(chat_reqs[0].path, "/chat/completions");
    let step2: Value = serde_json::from_str(&chat_reqs[1].body).expect("step2");
    assert_eq!(step2["tool_choice"], json!("auto"));
    let assistant = step2["messages"]
        .as_array()
        .expect("msgs")
        .iter()
        .find(|m| m["role"] == "assistant")
        .expect("assistant");
    assert_eq!(assistant["reasoning_content"], "PRIVATE_CHAT_ALPHA_42");
    let expected_usage = UsageDelta {
        input_tokens: Some(150),
        output_tokens: Some(20),
        cached_read_tokens: Some(120),
        cache_write_tokens: None,
        reasoning_tokens: Some(8),
        total_tokens: Some(170),
    };
    assert_eq!(chat_t.last_usage(), Some(expected_usage.clone()));
    assert_eq!(
        reconcile_deepseek_cache_usage(&json!({
            "prompt_tokens": 150, "completion_tokens": 20, "total_tokens": 170,
            "prompt_cache_hit_tokens": 120, "prompt_cache_miss_tokens": 30,
            "completion_tokens_details": {"reasoning_tokens": 8}
        })),
        expected_usage
    );

    let msg_srv = MockServer::start(|idx, _| match idx {
        0 => sse(&[
            r#"{"type":"message_start","message":{"id":"m1","usage":{"input_tokens":100,"output_tokens":1}}}"#,
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"PRIVATE_MSG_BETA"}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig-ds-1"}}"#,
            r#"{"type":"content_block_stop","index":0}"#,
            r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_ds_1","name":"read_file","input":{}}}"#,
            r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"Cargo.toml\"}"}}"#,
            r#"{"type":"content_block_stop","index":1}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":28}}"#,
            r#"{"type":"message_stop"}"#,
        ]),
        _ => sse(&[
            r#"{"type":"message_start","message":{"id":"m2","usage":{"input_tokens":140,"output_tokens":1}}}"#,
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Crate is orbyn-harness."}}"#,
            r#"{"type":"content_block_stop","index":0}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":14}}"#,
            r#"{"type":"message_stop"}"#,
        ]),
    })
    .await;

    let msg_plan = ds_plan(
        ProviderProtocol::AnthropicMessages,
        &msg_srv.url("/anthropic/v1/messages"),
        "deepseek-reasoner",
    );
    let msg_t = Arc::new(
        AnthropicMessagesTransport::new(msg_plan.clone(), creds(&msg_plan), vec![read_file_tool()])
            .expect("msg init")
            .with_deepseek_options(DeepSeekMessagesOptions {
                base: AnthropicRequestOptions::default(),
                tool_choice: Some(DeepSeekToolChoice::Auto),
            }),
    );

    let (msg_events, msg_text) = run_fixture(msg_t).await;
    assert_eq!(
        msg_events.last(),
        Some(&HarnessEvent::Finished(TurnOutcome::Completed))
    );
    assert_eq!(msg_text, chat_text);
    assert!(!msg_text.contains("PRIVATE_MSG_BETA"));

    let msg_reqs = msg_srv.recorded();
    assert_eq!(msg_reqs.len(), 2);
    assert_eq!(msg_reqs[0].path, "/anthropic/v1/messages");
    assert!(!msg_reqs[0].body.contains("cache_control"));
    assert!(!msg_reqs[1].body.contains("cache_control"));
    let msg_step2: Value = serde_json::from_str(&msg_reqs[1].body).expect("msg step2");
    assert_eq!(msg_step2["tool_choice"], json!({"type": "auto"}));
    assert_eq!(msg_step2["messages"][1]["content"][0]["type"], "thinking");
    assert_eq!(
        msg_step2["messages"][2]["content"][0]["type"],
        "tool_result"
    );
}

#[tokio::test]
async fn chat_thinking_fails_closed_on_interruption_and_model_switch() {
    let srv = MockServer::start(|_, _| {
        sse(&[
            r#"{"choices":[{"index":0,"delta":{"content":"nope"},"finish_reason":"stop"}]}"#,
            "[DONE]",
        ])
    })
    .await;

    let mut inp = fixture_input();
    inp.tool_results.push(ToolResult {
        call_id: "call_1".into(),
        name: "read_file".into(),
        arguments: Some(json!({"path": "Cargo.toml"})),
        outcome: ToolOutcome::Completed {
            content: "ok".into(),
            truncated: false,
        },
    });

    let reasoner = ds_plan(
        ProviderProtocol::OpenAiChatCompletions,
        &srv.url("/chat/completions"),
        "deepseek-reasoner",
    );
    let mut cont = DeepSeekReasoningContinuation::new();
    cont.record(
        &reasoner.normalized_route,
        "deepseek-reasoner",
        &inp.run_id,
        "SECRET_REASONING_NEVER_LEAK",
    );
    let dbg = format!("{cont:?}");
    assert!(dbg.contains("[REDACTED]") && !dbg.contains("SECRET_REASONING_NEVER_LEAK"));

    let t = OpenAiChatTransport::new(reasoner.clone(), creds(&reasoner), vec![read_file_tool()])
        .expect("init")
        .with_deepseek_options(DeepSeekChatOptions::default())
        .with_reasoning_continuation(cont.clone());
    t.clear_reasoning_continuation();
    assert!(!t.has_reasoning_continuation(&inp.run_id));

    let (tx, _rx) = mpsc::channel(8);
    let err = t
        .stream_turn_typed(&inp, tx, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        TransportError::DeepSeek(DeepSeekError::MissingReasoningContinuation { .. })
    ));

    let switched = ds_plan(
        ProviderProtocol::OpenAiChatCompletions,
        &srv.url("/chat/completions"),
        "deepseek-chat",
    );
    let switched_t =
        OpenAiChatTransport::new(switched.clone(), creds(&switched), vec![read_file_tool()])
            .expect("init switched")
            .with_deepseek_options(DeepSeekChatOptions {
                thinking_enabled: true,
                ..Default::default()
            })
            .with_reasoning_continuation(cont);
    let (tx, _rx) = mpsc::channel(8);
    let err = switched_t
        .stream_turn_typed(&inp, tx, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        TransportError::DeepSeek(DeepSeekError::MissingReasoningContinuation { ref reason, .. })
            if reason.contains("different route or model")
    ));
    assert!(!err.to_string().contains("SECRET_REASONING_NEVER_LEAK"));
    assert_eq!(srv.recorded().len(), 0);
}

#[tokio::test]
async fn unsupported_params_cache_control_rejection_and_feature_matrix() {
    let srv = MockServer::start(|_, _| {
        sse(&[
            r#"{"choices":[{"index":0,"delta":{"content":"ok"},"finish_reason":"stop"}]}"#,
            "[DONE]",
        ])
    })
    .await;

    let chat_plan = ds_plan(
        ProviderProtocol::OpenAiChatCompletions,
        &srv.url("/chat/completions"),
        "deepseek-reasoner",
    );
    let chat_bad =
        OpenAiChatTransport::new(chat_plan.clone(), creds(&chat_plan), vec![read_file_tool()])
            .expect("chat init")
            .with_deepseek_options(DeepSeekChatOptions {
                temperature: Some(0.6),
                ..Default::default()
            });
    let (tx, _rx) = mpsc::channel(8);
    assert!(matches!(
        chat_bad
            .stream_turn_typed(&fixture_input(), tx, CancellationToken::new())
            .await,
        Err(TransportError::DeepSeek(DeepSeekError::UnsupportedParameter { ref parameter, .. }))
            if parameter == "temperature"
    ));

    let msg_plan = ds_plan(
        ProviderProtocol::AnthropicMessages,
        &srv.url("/anthropic/v1/messages"),
        "deepseek-chat",
    );
    let msg_bad =
        AnthropicMessagesTransport::new(msg_plan.clone(), creds(&msg_plan), vec![read_file_tool()])
            .expect("msg init")
            .with_deepseek_options(DeepSeekMessagesOptions {
                base: AnthropicRequestOptions {
                    enable_cache_control: true,
                    ..Default::default()
                },
                tool_choice: Some(DeepSeekToolChoice::Required),
            });
    let (tx, _rx) = mpsc::channel(8);
    assert!(matches!(
        msg_bad
            .stream_turn_typed(&fixture_input(), tx, CancellationToken::new())
            .await,
        Err(TransportError::DeepSeek(DeepSeekError::UnsupportedFeature {
            route_kind: DeepSeekRouteKind::AnthropicMessages,
            ref feature,
            ..
        })) if feature == "cache_control"
    ));
    assert_eq!(srv.recorded().len(), 0);

    let chat_ok =
        OpenAiChatTransport::new(chat_plan.clone(), creds(&chat_plan), vec![read_file_tool()])
            .expect("chat init")
            .with_deepseek_options(DeepSeekChatOptions {
                tool_choice: Some(DeepSeekToolChoice::Function("read_file".into())),
                ..Default::default()
            });
    let (tx, mut rx) = mpsc::channel(8);
    chat_ok
        .stream_turn_typed(&fixture_input(), tx, CancellationToken::new())
        .await
        .expect("explicit tool_choice succeeds");
    while rx.recv().await.is_some() {}
    let sent: Value = serde_json::from_str(&srv.recorded()[0].body).expect("sent json");
    assert_eq!(
        sent["tool_choice"],
        json!({"type": "function", "function": {"name": "read_file"}})
    );

    let [chat_m, msg_m] = compare_deepseek_routes();
    assert!(chat_m.reasoning_content_required && chat_m.prompt_cache_hit_miss_counters);
    assert!(!msg_m.cache_control_supported && !chat_m.cache_control_supported);
}

#[tokio::test]
async fn stale_reasoning_cleared_before_send_and_gated_on_deepseek_mode() {
    let srv = MockServer::start(|idx, _| match idx {
        0 => sse(&[
            r#"{"choices":[{"index":0,"delta":{"reasoning_content":"STEP1_THOUGHT"}}]}"#,
            r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"a.rs\"}"}}]}}]}"#,
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
            "[DONE]",
        ]),
        // Step 2 omits reasoning_content (or interrupts) -> must not reuse STEP1_THOUGHT in step 3.
        1 => sse(&[
            r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_2","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"b.rs\"}"}}]}}]}"#,
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
            "[DONE]",
        ]),
        _ => sse(&[
            r#"{"choices":[{"index":0,"delta":{"reasoning_content":"IGNORED_NON_DS","content":"ok"}}]}"#,
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
            "[DONE]",
        ]),
    })
    .await;

    let plan = ds_plan(
        ProviderProtocol::OpenAiChatCompletions,
        &srv.url("/chat/completions"),
        "deepseek-reasoner",
    );
    let t = OpenAiChatTransport::new(plan.clone(), creds(&plan), vec![read_file_tool()])
        .expect("init")
        .with_deepseek_options(DeepSeekChatOptions::default());

    let mut inp = fixture_input();
    let (tx, mut rx) = mpsc::channel(8);
    t.stream_turn_typed(&inp, tx, CancellationToken::new())
        .await
        .expect("step 1");
    while rx.recv().await.is_some() {}
    assert!(t.has_reasoning_continuation(&inp.run_id));

    // Step 2 replays step 1 reasoning, then emits no reasoning -> stale entry cleared before send.
    inp.tool_results.push(ToolResult {
        call_id: "call_1".into(),
        name: "read_file".into(),
        arguments: Some(json!({"path": "a.rs"})),
        outcome: ToolOutcome::Completed {
            content: "a".into(),
            truncated: false,
        },
    });
    let (tx, mut rx) = mpsc::channel(8);
    t.stream_turn_typed(&inp, tx, CancellationToken::new())
        .await
        .expect("step 2");
    while rx.recv().await.is_some() {}
    assert!(!t.has_reasoning_continuation(&inp.run_id));

    // Step 3 must fail closed with MissingReasoningContinuation (0 extra HTTP calls).
    inp.tool_results.push(ToolResult {
        call_id: "call_2".into(),
        name: "read_file".into(),
        arguments: Some(json!({"path": "b.rs"})),
        outcome: ToolOutcome::Completed {
            content: "b".into(),
            truncated: false,
        },
    });
    let (tx, _rx) = mpsc::channel(8);
    let err = t
        .stream_turn_typed(&inp, tx, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        TransportError::DeepSeek(DeepSeekError::MissingReasoningContinuation { .. })
    ));
    assert_eq!(srv.recorded().len(), 2);

    // Plain OpenAiChatTransport (non-DeepSeek mode) does not record reasoning_content.
    let plain = OpenAiChatTransport::new(plan.clone(), creds(&plan), vec![read_file_tool()])
        .expect("plain init");
    let (tx, mut rx) = mpsc::channel(8);
    plain
        .stream_turn_typed(&fixture_input(), tx, CancellationToken::new())
        .await
        .expect("plain step");
    while rx.recv().await.is_some() {}
    assert!(!plain.has_reasoning_continuation(&fixture_input().run_id));
}

#[tokio::test]
async fn stream_usage_reconciles_cache_hit_miss_without_prompt_tokens() {
    let srv = MockServer::start(|_, _| {
        sse(&[
            r#"{"choices":[{"index":0,"delta":{"content":"done"}}]}"#,
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_cache_hit_tokens":75,"prompt_cache_miss_tokens":25,"completion_tokens":18}}"#,
            "[DONE]",
        ])
    })
    .await;

    let plan = ds_plan(
        ProviderProtocol::OpenAiChatCompletions,
        &srv.url("/chat/completions"),
        "deepseek-chat",
    );
    let t = OpenAiChatTransport::new(plan.clone(), creds(&plan), Vec::new())
        .expect("init")
        .with_deepseek_options(DeepSeekChatOptions::default());
    let (tx, mut rx) = mpsc::channel(8);
    t.stream_turn_typed(&fixture_input(), tx, CancellationToken::new())
        .await
        .expect("stream");
    while rx.recv().await.is_some() {}
    assert_eq!(
        t.last_usage(),
        Some(UsageDelta {
            input_tokens: Some(100),
            output_tokens: Some(18),
            cached_read_tokens: Some(75),
            cache_write_tokens: None,
            reasoning_tokens: None,
            total_tokens: Some(118),
        })
    );
}
