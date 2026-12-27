use serde_json::json;

use super::*;
use crate::event::{TurnInput, TurnLimits};
use crate::model::ModelChunk;
use crate::protocol::anthropic_messages::AnthropicRequestOptions;
use crate::protocol::openai_chat::ChatCompletionsStreamParser;
use crate::protocol::{ToolDefinition, UsageDelta};
use crate::provider::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, ProviderProfile, ProviderProtocol,
    VerificationState,
};
use crate::tools::{ToolOutcome, ToolResult};

fn ds_plan(protocol: ProviderProtocol, route: &str, model: &str) -> AdmittedProviderPlan {
    let profile = ProviderProfile {
        profile_id: format!("deepseek-{model}"),
        revision: 1,
        name: "DeepSeek Direct".into(),
        protocol,
        base_url: route.into(),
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
        explicit_local_trust: false,
        extra_headers: std::collections::BTreeMap::new(),
    };
    AdmittedProviderPlan::from_profile(&profile, model, 0).expect("plan")
}

fn tool() -> ToolDefinition {
    ToolDefinition {
        name: "read_file".into(),
        description: "Read a file".into(),
        parameters: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
    }
}

fn input(with_tool: bool) -> TurnInput {
    TurnInput {
        images: Vec::new(),
        run_id: "run-ds-1".into(),
        thread_id: "thread-ds-1".into(),
        user_prompt: "inspect README".into(),
        context: "You are a careful engineer.".into(),
        model: None,
        limits: TurnLimits::default(),
        tool_results: if with_tool {
            vec![ToolResult {
                call_id: "call_1".into(),
                name: "read_file".into(),
                arguments: Some(json!({"path": "README.md"})),
                outcome: ToolOutcome::Completed {
                    content: "hello".into(),
                    truncated: false,
                },
            }]
        } else {
            Vec::new()
        },
    }
}

#[test]
fn route_constants_feature_matrix_and_pinning() {
    assert_eq!(
        DEEPSEEK_CHAT_ROUTE,
        "https://api.deepseek.com/chat/completions"
    );
    assert_eq!(DEEPSEEK_MESSAGES_BASE, "https://api.deepseek.com/anthropic");
    assert_eq!(
        DEEPSEEK_MESSAGES_ROUTE,
        "https://api.deepseek.com/anthropic/v1/messages"
    );
    let [chat, msg] = compare_deepseek_routes();
    assert_eq!(chat.route_kind, DeepSeekRouteKind::ChatCompletions);
    assert!(chat.thinking_with_tools && chat.reasoning_content_required);
    assert!(chat.prompt_cache_hit_miss_counters && !chat.cache_control_supported);
    assert_eq!(msg.route_kind, DeepSeekRouteKind::AnthropicMessages);
    assert!(msg.thinking_with_tools && !msg.reasoning_content_required);
    assert!(!msg.prompt_cache_hit_miss_counters && !msg.cache_control_supported);

    let msg_plan = ds_plan(
        ProviderProtocol::AnthropicMessages,
        DEEPSEEK_MESSAGES_ROUTE,
        "deepseek-reasoner",
    );
    assert_eq!(
        build_deepseek_chat_request(
            &msg_plan,
            &input(false),
            &[tool()],
            &DeepSeekChatOptions::default(),
            &DeepSeekReasoningContinuation::new(),
        )
        .unwrap_err(),
        DeepSeekError::RouteProtocolMismatch {
            route_kind: DeepSeekRouteKind::ChatCompletions,
            expected: ProviderProtocol::OpenAiChatCompletions,
            actual: ProviderProtocol::AnthropicMessages,
        }
    );
    let chat_plan = ds_plan(
        ProviderProtocol::OpenAiChatCompletions,
        DEEPSEEK_CHAT_ROUTE,
        "deepseek-chat",
    );
    assert_eq!(
        build_deepseek_messages_request(
            &chat_plan,
            &input(false),
            &[tool()],
            &DeepSeekMessagesOptions::default(),
        )
        .unwrap_err(),
        DeepSeekError::RouteProtocolMismatch {
            route_kind: DeepSeekRouteKind::AnthropicMessages,
            expected: ProviderProtocol::AnthropicMessages,
            actual: ProviderProtocol::OpenAiChatCompletions,
        }
    );
}

#[test]
fn reasoning_continuation_is_private_redacted_and_fails_closed() {
    assert!(is_deepseek_thinking_model("deepseek-reasoner"));
    assert!(!is_deepseek_thinking_model("deepseek-chat"));

    let secret = "TOP_SECRET_THOUGHT_98765";
    let mut store = DeepSeekReasoningContinuation::new();
    store.record(DEEPSEEK_CHAT_ROUTE, "deepseek-reasoner", "run-ds-1", secret);
    assert!(store.has_for(DEEPSEEK_CHAT_ROUTE, "deepseek-reasoner", "run-ds-1"));
    assert!(!store.has_for(DEEPSEEK_CHAT_ROUTE, "deepseek-chat", "run-ds-1"));
    let dbg = format!("{store:?}");
    assert!(dbg.contains("[REDACTED]") && !dbg.contains(secret));

    let plan = ds_plan(
        ProviderProtocol::OpenAiChatCompletions,
        DEEPSEEK_CHAT_ROUTE,
        "deepseek-reasoner",
    );
    let inp = input(true);
    let opts = DeepSeekChatOptions::default();

    // Missing after interruption fails visibly.
    let err = build_deepseek_chat_request(
        &plan,
        &inp,
        &[tool()],
        &opts,
        &DeepSeekReasoningContinuation::new(),
    )
    .unwrap_err();
    assert!(matches!(
        err,
        DeepSeekError::MissingReasoningContinuation { .. }
    ));

    // Model switch fails visibly without leaking reasoning.
    let mut switched = DeepSeekReasoningContinuation::new();
    switched.record(DEEPSEEK_CHAT_ROUTE, "deepseek-chat", &inp.run_id, secret);
    let err = build_deepseek_chat_request(&plan, &inp, &[tool()], &opts, &switched).unwrap_err();
    assert!(matches!(
        err,
        DeepSeekError::MissingReasoningContinuation { ref reason, .. }
            if reason.contains("different route or model")
    ));
    assert!(!err.to_string().contains(secret));

    // Matching (route, model, turn_id) injects reasoning_content on assistant tool turn.
    let payload = build_deepseek_chat_request(&plan, &inp, &[tool()], &opts, &store).expect("ok");
    let assistant = payload["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|m| m["role"] == "assistant")
        .expect("assistant");
    assert_eq!(assistant["reasoning_content"], secret);

    let flash = ds_plan(
        ProviderProtocol::OpenAiChatCompletions,
        DEEPSEEK_CHAT_ROUTE,
        "deepseek-flash",
    );
    let explicit = DeepSeekChatOptions {
        thinking: DeepSeekThinking::High,
        ..Default::default()
    };
    assert!(matches!(
        build_deepseek_chat_request(&flash, &inp, &[tool()], &explicit, &store),
        Err(DeepSeekError::MissingReasoningContinuation { .. })
    ));
    switched.record(DEEPSEEK_CHAT_ROUTE, "deepseek-flash", &inp.run_id, secret);
    for option in [&opts, &explicit] {
        let body = build_deepseek_chat_request(&flash, &inp, &[tool()], option, &switched)
            .expect("matching continuation");
        assert!(
            body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|msg| msg["role"] == "assistant" && msg["reasoning_content"] == secret)
        );
    }
    let off = DeepSeekChatOptions {
        thinking: DeepSeekThinking::Off,
        ..Default::default()
    };
    let body =
        build_deepseek_chat_request(&flash, &inp, &[tool()], &off, &switched).expect("disabled");
    assert!(!body.to_string().contains(secret));

    // Whitespace-only clears entry.
    store.record(DEEPSEEK_CHAT_ROUTE, "deepseek-reasoner", "run-ds-1", "   ");
    assert!(store.is_empty());
}

#[test]
fn chat_thinking_params_tool_choice_and_messages_cache_control() {
    let chat_plan = ds_plan(
        ProviderProtocol::OpenAiChatCompletions,
        DEEPSEEK_CHAT_ROUTE,
        "deepseek-chat",
    );
    let bad = DeepSeekChatOptions {
        thinking_enabled: true,
        temperature: Some(0.7),
        ..Default::default()
    };
    assert!(matches!(
        build_deepseek_chat_request(
            &chat_plan,
            &input(false),
            &[tool()],
            &bad,
            &DeepSeekReasoningContinuation::new()
        ),
        Err(DeepSeekError::UnsupportedParameter { ref parameter, .. }) if parameter == "temperature"
    ));

    let ok = DeepSeekChatOptions {
        thinking_enabled: true,
        tool_choice: Some(DeepSeekToolChoice::Function("read_file".into())),
        ..Default::default()
    };
    let body = build_deepseek_chat_request(
        &chat_plan,
        &input(false),
        &[tool()],
        &ok,
        &DeepSeekReasoningContinuation::new(),
    )
    .expect("valid");
    assert_eq!(body["thinking"], json!({"type": "enabled"}));
    assert_eq!(
        body["tool_choice"],
        json!({"type": "function", "function": {"name": "read_file"}})
    );

    let msg_plan = ds_plan(
        ProviderProtocol::AnthropicMessages,
        DEEPSEEK_MESSAGES_ROUTE,
        "deepseek-chat",
    );
    let bad_msg = DeepSeekMessagesOptions {
        thinking: Default::default(),
        base: AnthropicRequestOptions {
            enable_cache_control: true,
            ..Default::default()
        },
        tool_choice: None,
    };
    assert!(matches!(
        build_deepseek_messages_request(&msg_plan, &input(false), &[tool()], &bad_msg),
        Err(DeepSeekError::UnsupportedFeature {
            route_kind: DeepSeekRouteKind::AnthropicMessages,
            ref feature,
            ..
        }) if feature == "cache_control"
    ));

    let ok_msg = DeepSeekMessagesOptions {
        thinking: Default::default(),
        base: AnthropicRequestOptions::default(),
        tool_choice: Some(DeepSeekToolChoice::Required),
    };
    let msg_body = build_deepseek_messages_request(&msg_plan, &input(false), &[tool()], &ok_msg)
        .expect("valid");
    assert_eq!(msg_body["tool_choice"], json!({"type": "any"}));
    assert!(!msg_body.to_string().contains("cache_control"));
}

#[test]
fn usage_reconciliation_and_private_stream_reasoning_capture() {
    let full = json!({
        "prompt_tokens": 120,
        "completion_tokens": 45,
        "total_tokens": 165,
        "prompt_cache_hit_tokens": 90,
        "prompt_cache_miss_tokens": 30,
        "completion_tokens_details": {"reasoning_tokens": 25}
    });
    assert_eq!(
        reconcile_deepseek_cache_usage(&full),
        UsageDelta {
            input_tokens: Some(120),
            output_tokens: Some(45),
            cached_read_tokens: Some(90),
            cache_write_tokens: None,
            reasoning_tokens: Some(25),
            total_tokens: Some(165),
        }
    );
    let partial = json!({
        "prompt_cache_hit_tokens": 80,
        "prompt_cache_miss_tokens": 20,
        "completion_tokens": 15
    });
    assert_eq!(
        reconcile_deepseek_cache_usage(&partial),
        UsageDelta {
            input_tokens: Some(100),
            output_tokens: Some(15),
            cached_read_tokens: Some(80),
            cache_write_tokens: None,
            reasoning_tokens: None,
            total_tokens: Some(115),
        }
    );
    assert!(reconcile_deepseek_cache_usage(&json!({})).is_empty());

    let sse = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"SECRET_A_\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"B\",\"content\":\"visible\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":20,\"total_tokens\":120,\"prompt_cache_hit_tokens\":60,\"prompt_cache_miss_tokens\":40,\"completion_tokens_details\":{\"reasoning_tokens\":12}}}\n\n",
        "data: [DONE]\n\n"
    );
    let mut parser = ChatCompletionsStreamParser::new();
    let mut chunks = parser.push_bytes(sse.as_bytes()).expect("push");
    chunks.extend(parser.finish().expect("finish"));
    assert_eq!(
        chunks,
        vec![
            ModelChunk::TextDelta("visible".into()),
            ModelChunk::Complete
        ]
    );
    let dbg = format!("{parser:?}");
    assert!(dbg.contains("[REDACTED]") && !dbg.contains("SECRET_A_"));
    assert_eq!(
        parser.take_reasoning_content().as_deref(),
        Some("SECRET_A_B")
    );
    assert_eq!(parser.take_reasoning_content(), None);
    assert_eq!(parser.usage().and_then(|u| u.cached_read_tokens), Some(60));
}

#[test]
fn images_stay_on_the_user_message_across_tool_continuations() {
    use crate::TurnImage;
    use crate::responses::{ResponsesRequestOptions, build_responses_request};
    let chat = ds_plan(
        ProviderProtocol::OpenAiChatCompletions,
        DEEPSEEK_CHAT_ROUTE,
        "deepseek-flash",
    );
    let messages = ds_plan(
        ProviderProtocol::AnthropicMessages,
        DEEPSEEK_MESSAGES_ROUTE,
        "deepseek-flash",
    );
    let mut responses = chat.clone();
    responses.protocol = ProviderProtocol::OpenAiResponses;
    for continued in [false, true] {
        let mut turn = input(continued);
        turn.images = vec![
            TurnImage::from_bytes(b"GIF89aONE".to_vec()).unwrap(),
            TurnImage::from_bytes(b"GIF89aTWO".to_vec()).unwrap(),
        ];
        let chat_body = build_deepseek_chat_request(
            &chat,
            &turn,
            &[tool()],
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
        let messages_body =
            build_deepseek_messages_request(&messages, &turn, &[tool()], &Default::default())
                .unwrap();
        let responses_body =
            build_responses_request(&responses, &turn, &[], &ResponsesRequestOptions::default())
                .unwrap();
        for (body, path) in [
            (&chat_body, "/messages/1/content"),
            (&messages_body, "/messages/0/content"),
            (&responses_body, "/input/1/content"),
        ] {
            let parts = body.pointer(path).unwrap().as_array().unwrap();
            assert_eq!(parts.len(), 3);
            assert_eq!(parts[0]["text"], turn.user_prompt);
            for (index, marker) in [(1, "R0lGODlhT05F"), (2, "R0lGODlhVFdP")] {
                assert_eq!(body.to_string().matches(marker).count(), 1);
                let url = format!("data:image/gif;base64,{marker}");
                let expected = match path {
                    "/messages/1/content" => json!({"type":"image_url","image_url":{"url":url}}),
                    "/messages/0/content" => {
                        json!({"type":"image","source":{"type":"base64","media_type":"image/gif","data":marker}})
                    }
                    _ => json!({"type":"input_image","image_url":url}),
                };
                assert_eq!(parts[index], expected);
            }
        }
    }
}
