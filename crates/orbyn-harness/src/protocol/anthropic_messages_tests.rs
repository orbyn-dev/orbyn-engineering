use serde_json::json;

use crate::event::{TurnInput, TurnLimits};
use crate::model::ModelChunk;
use crate::protocol::anthropic_messages::{
    AnthropicMessagesStreamParser, AnthropicRequestOptions, AnthropicSignedBlock,
    DEFAULT_ANTHROPIC_VERSION, build_anthropic_request,
};
use crate::protocol::{ProtocolError, ToolDefinition, UsageDelta};
use crate::provider::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, ProviderProfile, ProviderProtocol,
    VerificationState,
};
use crate::tools::{ToolOutcome, ToolProposal, ToolResult};

fn anthropic_plan(tools: bool) -> AdmittedProviderPlan {
    let profile = ProviderProfile {
        profile_id: "anthropic-direct".into(),
        revision: 1,
        name: "Anthropic Direct".into(),
        protocol: ProviderProtocol::AnthropicMessages,
        base_url: "https://api.anthropic.com/v1/messages".into(),
        normalized_route: String::new(),
        auth_mode: AuthMode::AnthropicApiKey,
        credential_ref: Some("inst-1/ANTHROPIC_API_KEY".into()),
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
        explicit_local_trust: false,
        extra_headers: std::collections::BTreeMap::new(),
    };
    AdmittedProviderPlan::from_profile(&profile, "claude-sonnet-4-5", 0).expect("valid plan")
}

fn turn_input() -> TurnInput {
    TurnInput {
        images: Vec::new(),
        run_id: "run-1".into(),
        thread_id: "thread-1".into(),
        user_prompt: "summarize README".into(),
        context: "You are concise.".into(),
        model: Some("ignored-override-model".into()),
        limits: TurnLimits::default(),
        tool_results: Vec::new(),
    }
}

fn read_file_tool() -> ToolDefinition {
    ToolDefinition {
        name: "read_file".into(),
        description: "Read a file inside checkout".into(),
        parameters: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
    }
}

fn feed_sse(raw: &str) -> Result<(Vec<ModelChunk>, AnthropicMessagesStreamParser), ProtocolError> {
    let mut parser = AnthropicMessagesStreamParser::new();
    let mut chunks = parser.push_bytes(raw.as_bytes())?;
    chunks.extend(parser.finish()?);
    Ok((chunks, parser))
}

#[test]
fn request_builder_enforces_protocol_tools_system_cache_control_and_input_schema() {
    let mut wrong = anthropic_plan(false);
    wrong.protocol = ProviderProtocol::OpenAiChatCompletions;
    let defaults = AnthropicRequestOptions::default();
    assert_eq!(defaults.max_tokens, 4096);
    assert_eq!(defaults.anthropic_version, DEFAULT_ANTHROPIC_VERSION);
    assert!(!defaults.enable_cache_control);

    assert_eq!(
        build_anthropic_request(&wrong, &turn_input(), &[], &defaults).unwrap_err(),
        ProtocolError::ProtocolMismatch {
            expected: ProviderProtocol::AnthropicMessages,
            actual: ProviderProtocol::OpenAiChatCompletions,
        }
    );
    assert_eq!(
        build_anthropic_request(
            &anthropic_plan(false),
            &turn_input(),
            &[read_file_tool()],
            &defaults
        )
        .unwrap_err(),
        ProtocolError::ToolsNotPermitted {
            profile_id: "anthropic-direct".into(),
        }
    );

    let plan = anthropic_plan(true);
    let body =
        build_anthropic_request(&plan, &turn_input(), &[read_file_tool()], &defaults).expect("ok");
    assert_eq!(body["model"], "claude-sonnet-4-5");
    assert_eq!(body["max_tokens"], 4096);
    assert_eq!(body["stream"], true);
    assert_eq!(body["system"][0]["text"], "You are concise.");
    assert!(body["system"][0].get("cache_control").is_none());
    assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
    assert!(body["tools"][0].get("parameters").is_none());

    let cached_opts = AnthropicRequestOptions {
        enable_cache_control: true,
        max_tokens: 1024,
        ..Default::default()
    };
    let cached = build_anthropic_request(&plan, &turn_input(), &[read_file_tool()], &cached_opts)
        .expect("cached");
    assert_eq!(cached["max_tokens"], 1024);
    assert_eq!(
        cached["system"][0]["cache_control"],
        json!({"type": "ephemeral"})
    );
    assert!(body.get("thinking").is_none());

    let thinking_opts = AnthropicRequestOptions {
        thinking_budget_tokens: Some(4096),
        ..Default::default()
    };
    let thinking =
        build_anthropic_request(&plan, &turn_input(), &[], &thinking_opts).expect("thinking");
    assert_eq!(
        thinking["thinking"],
        json!({ "type": "enabled", "budget_tokens": 4096 })
    );
    assert_eq!(thinking["max_tokens"], 8192);
}

#[test]
fn adaptive_messages_use_native_effort_without_inflating_max_tokens() {
    let plan = anthropic_plan(true);
    let build =
        |opts: &AnthropicRequestOptions| build_anthropic_request(&plan, &turn_input(), &[], opts);
    let mut opts = AnthropicRequestOptions::default();
    assert!(build(&opts).unwrap().get("output_config").is_none());
    opts.adaptive_thinking = Some(false);
    assert_eq!(
        build(&opts).unwrap()["thinking"],
        json!({"type":"disabled"})
    );
    opts.adaptive_thinking = Some(true);
    for level in ["max", "xhigh"] {
        opts.output_effort = Some(level.into());
        let value = build(&opts).unwrap();
        assert_eq!(value["thinking"], json!({"type":"adaptive"}));
        assert_eq!(value["output_config"], json!({"effort":level}));
        assert_eq!(value["max_tokens"], 4096);
    }
    opts.thinking_budget_tokens = Some(4096);
    assert!(build(&opts).is_err());
    opts.thinking_budget_tokens = None;
    opts.output_effort = Some("turbo".into());
    assert!(build(&opts).is_err());
}

#[test]
fn signed_block_redacts_debug_binds_route_model_and_orders_tool_results_first() {
    let plan = anthropic_plan(true);
    let valid = AnthropicSignedBlock::new(
        &plan.normalized_route,
        &plan.requested_model,
        "thinking",
        json!({"type": "thinking", "thinking": "private chain", "signature": "sig_secret"}),
    );
    let dbg = format!("{valid:?}");
    assert!(dbg.contains("[REDACTED]"));
    assert!(!dbg.contains("private chain") && !dbg.contains("sig_secret"));
    assert!(valid.is_valid_for(&plan.normalized_route, &plan.requested_model));
    assert!(!valid.is_valid_for("https://other.example/v1/messages", &plan.requested_model));
    assert!(!valid.is_valid_for(&plan.normalized_route, "claude-opus-4-1"));

    let wrong_route = AnthropicSignedBlock::new(
        "https://other.example/v1/messages",
        &plan.requested_model,
        "thinking",
        json!({"type": "thinking", "thinking": "leaked", "signature": "sig_bad"}),
    );
    let mut input = turn_input();
    input.tool_results.push(ToolResult {
        call_id: "toolu_01".into(),
        name: "read_file".into(),
        arguments: Some(json!({"path": "README.md"})),
        outcome: ToolOutcome::Completed {
            content: "hello".into(),
            truncated: false,
        },
    });
    input.tool_results.push(ToolResult {
        call_id: "toolu_02".into(),
        name: "read_file".into(),
        arguments: Some(json!({"path": "Cargo.toml"})),
        outcome: ToolOutcome::Denied {
            reason: "outside checkout".into(),
        },
    });
    let opts = AnthropicRequestOptions {
        signed_continuation: vec![valid, wrong_route],
        ..Default::default()
    };

    let body = build_anthropic_request(&plan, &input, &[read_file_tool()], &opts).expect("builds");
    let asst = body["messages"][1]["content"].as_array().expect("asst");
    assert_eq!(asst.len(), 3);
    assert_eq!(asst[0]["type"], "thinking");
    assert_eq!(asst[0]["signature"], "sig_secret");
    assert_eq!(asst[1]["id"], "toolu_01");
    assert_eq!(asst[1]["input"], json!({"path": "README.md"}));
    assert_eq!(asst[2]["id"], "toolu_02");

    let results = body["messages"][2]["content"].as_array().expect("results");
    assert_eq!(results[0]["type"], "tool_result");
    assert_eq!(results[0]["tool_use_id"], "toolu_01");
    assert!(results[0].get("is_error").is_none());
    assert_eq!(results[1]["type"], "tool_result");
    assert_eq!(results[1]["tool_use_id"], "toolu_02");
    assert_eq!(results[1]["is_error"], true);
}

#[test]
fn parser_streams_text_captures_thinking_privately_and_merges_usage_once() {
    let sse = concat!(
        ": comment\nevent: ping\ndata: {\"type\":\"ping\"}\n\n",
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"usage\":{\"input_tokens\":120,\"cache_creation_input_tokens\":40,\"cache_read_input_tokens\":80,\"output_tokens\":1}}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\",\"signature\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"secret thought\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig_123\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"redacted_thinking\",\"data\":\"enc_blob\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":2,\ndata: \"delta\":{\"type\":\"text_delta\",\"text\":\"Hello \"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"text_delta\",\"text\":\"world\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":2}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":25}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    );

    let mut parser = AnthropicMessagesStreamParser::new();
    let mut chunks = Vec::new();
    for piece in sse.as_bytes().chunks(3) {
        chunks.extend(parser.push_bytes(piece).expect("chunk"));
    }
    chunks.extend(parser.finish().expect("finish"));

    assert_eq!(
        chunks,
        vec![
            ModelChunk::TextDelta("Hello ".into()),
            ModelChunk::TextDelta("world".into()),
            ModelChunk::Complete,
        ]
    );
    assert_eq!(
        parser.usage(),
        Some(&UsageDelta {
            input_tokens: Some(120),
            output_tokens: Some(25),
            cached_read_tokens: Some(80),
            cache_write_tokens: Some(40),
            reasoning_tokens: None,
            total_tokens: Some(265),
        })
    );
    let signed = parser.take_signed_blocks("https://api.anthropic.com/v1/messages", "claude");
    assert_eq!(signed.len(), 2);
    assert_eq!(signed[0].block_type(), "thinking");
    assert_eq!(signed[1].block_type(), "redacted_thinking");
}

#[test]
fn parser_buffers_parallel_tool_calls_and_blocks_partial_dispatch_on_faults() {
    let ok_sse = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_a\",\"name\":\"read_file\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"a.rs\\\"}\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_b\",\"name\":\"list_files\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    let (chunks, _) = feed_sse(ok_sse).expect("parallel tools");
    assert_eq!(
        chunks,
        vec![
            ModelChunk::ToolCall(ToolProposal {
                call_id: "toolu_a".into(),
                name: "read_file".into(),
                arguments: json!({"path": "a.rs"}),
            }),
            ModelChunk::ToolCall(ToolProposal {
                call_id: "toolu_b".into(),
                name: "list_files".into(),
                arguments: json!({}),
            }),
            ModelChunk::Complete,
        ]
    );

    let max_tokens = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"read_file\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\\\"cut\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    assert_eq!(
        feed_sse(max_tokens).unwrap_err(),
        ProtocolError::Truncated {
            finish_reason: "max_tokens".into()
        }
    );

    let refusal = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t2\",\"name\":\"read_file\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"refusal\"}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    assert!(matches!(
        feed_sse(refusal).unwrap_err(),
        ProtocolError::Refusal(_)
    ));

    let err_ev =
        "event: error\ndata: {\"type\":\"error\",\"error\":{\"message\":\"Overloaded\"}}\n\n";
    assert_eq!(
        feed_sse(err_ev).unwrap_err(),
        ProtocolError::ProviderError("Overloaded".into())
    );

    let eof = "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"x\"}}\n\n";
    assert_eq!(
        feed_sse(eof).unwrap_err(),
        ProtocolError::Truncated {
            finish_reason: "eof".into()
        }
    );
}

#[test]
fn parser_rejects_malformed_tool_blocks_late_deltas_and_redacts_debug() {
    // 1. Duplicate tool_use IDs
    let dup_ids = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"dup_1\",\"name\":\"read_file\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"dup_1\",\"name\":\"read_file\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    assert!(matches!(
        feed_sse(dup_ids).unwrap_err(),
        ProtocolError::InvalidToolCall { call_id, .. } if call_id == "dup_1"
    ));

    // 2. Non-object JSON tool arguments
    let non_obj = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t_arr\",\"name\":\"read_file\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"[1,2,3]\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    assert!(matches!(
        feed_sse(non_obj).unwrap_err(),
        ProtocolError::InvalidToolCall { call_id, .. } if call_id == "t_arr"
    ));

    // 3. Unclosed tool_use block before message_stop
    let unclosed = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t_open\",\"name\":\"read_file\",\"input\":{}}}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    assert!(matches!(
        feed_sse(unclosed).unwrap_err(),
        ProtocolError::InvalidToolCall { call_id, .. } if call_id == "t_open"
    ));

    // 4. Truncated input_json_delta with stop_reason: "tool_use"
    let truncated_json = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t_bad\",\"name\":\"read_file\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    assert!(matches!(
        feed_sse(truncated_json).unwrap_err(),
        ProtocolError::InvalidToolCall { call_id, .. } if call_id == "t_bad"
    ));

    // 5. Late input_json_delta after content_block_stop
    let late_delta = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t_late\",\"name\":\"read_file\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{}\"}}\n\n",
    );
    assert!(matches!(
        feed_sse(late_delta).unwrap_err(),
        ProtocolError::InvalidToolCall { call_id, .. } if call_id == "t_late"
    ));

    // 6. Debug output redacts thinking text, signature, and redacted_thinking data
    let mut parser = AnthropicMessagesStreamParser::new();
    let mid = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"TOP_SECRET_THOUGHT\",\"signature\":\"TOP_SECRET_SIG\"}}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"redacted_thinking\",\"data\":\"TOP_SECRET_ENC\"}}\n\n",
    );
    parser.push_bytes(mid.as_bytes()).expect("mid");
    let dbg_mid = format!("{parser:?}");
    assert!(dbg_mid.contains("[REDACTED]"));
    assert!(!dbg_mid.contains("TOP_SECRET_THOUGHT"));
    assert!(!dbg_mid.contains("TOP_SECRET_SIG"));
    assert!(!dbg_mid.contains("TOP_SECRET_ENC"));

    let end = concat!(
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
    );
    parser.push_bytes(end.as_bytes()).expect("end");
    let dbg_after = format!("{parser:?}");
    assert!(dbg_after.contains("[REDACTED]"));
    assert!(!dbg_after.contains("TOP_SECRET_THOUGHT"));
    assert!(!dbg_after.contains("TOP_SECRET_SIG"));
    assert!(!dbg_after.contains("TOP_SECRET_ENC"));
}
