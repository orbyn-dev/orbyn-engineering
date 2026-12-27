use serde_json::json;

use crate::event::{TurnInput, TurnLimits};
use crate::model::ModelChunk;
use crate::protocol::openai_chat::{
    ChatCompletionsStreamParser, ChatRequestOptions, build_chat_request,
    build_chat_request_with_options,
};
use crate::protocol::{ProtocolError, SseLineDecoder, ToolDefinition, UsageDelta};
use crate::provider::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, ProviderProfile, ProviderProtocol,
    VerificationState,
};
use crate::tools::{ToolOutcome, ToolProposal, ToolResult};

fn chat_plan(tools: bool) -> AdmittedProviderPlan {
    let caps = CapabilitySnapshot {
        declared_tools: tools,
        observed_tools: Some(tools),
        ..Default::default()
    };
    let profile = ProviderProfile {
        profile_id: "local-chat".into(),
        revision: 1,
        name: "Local Chat".into(),
        protocol: ProviderProtocol::OpenAiChatCompletions,
        base_url: "http://127.0.0.1:11434/v1/chat/completions".into(),
        normalized_route: String::new(),
        auth_mode: AuthMode::NoneLocalTrusted,
        credential_ref: None,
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
    AdmittedProviderPlan::from_profile(&profile, "qwen2.5-coder:7b", 0).expect("valid plan")
}

fn turn_input() -> TurnInput {
    TurnInput {
        images: Vec::new(),
        run_id: "run-1".into(),
        thread_id: "thread-1".into(),
        user_prompt: "summarize README".into(),
        context: "You are concise.".into(),
        model: Some("different-model-ignored".into()),
        limits: TurnLimits::default(),
        tool_results: Vec::new(),
    }
}

fn read_file_tool() -> ToolDefinition {
    ToolDefinition {
        name: "read_file".into(),
        description: "Read a file inside checkout".into(),
        parameters: json!({"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}),
    }
}

fn feed_events(events: &[&str]) -> Result<(Vec<ModelChunk>, Option<UsageDelta>), ProtocolError> {
    let mut parser = ChatCompletionsStreamParser::new();
    let mut out = Vec::new();
    for ev in events {
        out.extend(parser.push_sse_line(ev)?);
        out.extend(parser.push_sse_line("")?);
    }
    out.extend(parser.finish()?);
    Ok((out, parser.into_usage()))
}

#[test]
fn request_builder_rejects_protocol_mismatch_and_unpermitted_tools() {
    let mut wrong = chat_plan(false);
    wrong.protocol = ProviderProtocol::AnthropicMessages;
    assert_eq!(
        build_chat_request(&wrong, &turn_input(), &[]).unwrap_err(),
        ProtocolError::ProtocolMismatch {
            expected: ProviderProtocol::OpenAiChatCompletions,
            actual: ProviderProtocol::AnthropicMessages,
        }
    );
    assert_eq!(
        build_chat_request(&chat_plan(false), &turn_input(), &[read_file_tool()]).unwrap_err(),
        ProtocolError::ToolsNotPermitted {
            profile_id: "local-chat".into(),
        }
    );
}

#[test]
fn request_builder_preserves_tool_arguments_and_never_substitutes_model() {
    let plan = chat_plan(true);
    let mut input = turn_input();
    input.tool_results.push(ToolResult {
        call_id: "call_1".into(),
        name: "read_file".into(),
        arguments: Some(json!({"path": "README.md"})),
        outcome: ToolOutcome::Completed {
            content: "hello world".into(),
            truncated: false,
        },
    });

    let body = build_chat_request(&plan, &input, &[read_file_tool()]).expect("builds");
    assert_eq!(body["model"], "qwen2.5-coder:7b");
    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"], json!({"include_usage": true}));
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][1]["role"], "user");
    assert_eq!(body["messages"][2]["role"], "assistant");
    assert_eq!(body["messages"][2]["tool_calls"][0]["id"], "call_1");
    assert_eq!(
        body["messages"][2]["tool_calls"][0]["function"]["arguments"],
        r#"{"path":"README.md"}"#
    );
    assert_eq!(body["messages"][3]["role"], "tool");
    assert_eq!(body["messages"][3]["tool_call_id"], "call_1");
    assert_eq!(body["messages"][3]["content"], "hello world");
    assert_eq!(body["tools"][0]["function"]["name"], "read_file");

    let opts = ChatRequestOptions {
        include_usage: false,
        reasoning_effort: None,
    };
    let local = build_chat_request_with_options(&plan, &input, &[], &opts).expect("builds");
    assert!(local.get("stream_options").is_none());
    assert!(local.get("tools").is_none());
    assert!(local.get("reasoning_effort").is_none());

    let effort_opts = ChatRequestOptions {
        include_usage: true,
        reasoning_effort: Some("high".into()),
    };
    let with_effort =
        build_chat_request_with_options(&plan, &input, &[], &effort_opts).expect("effort");
    assert_eq!(with_effort["reasoning_effort"], "high");
}

#[test]
fn sse_decoder_and_multiline_data_frame_assembly() {
    let mut dec = SseLineDecoder::new();
    let bytes = "data: 你好\r\n".as_bytes();
    assert!(dec.push(&bytes[..7]).expect("first").is_empty());
    assert_eq!(dec.push(&bytes[7..]).expect("second"), vec!["data: 你好"]);
    assert_eq!(dec.finish().expect("eof"), None);

    let mut bad = SseLineDecoder::new();
    assert_eq!(
        bad.push(b"data: \xFF\xFE\n").unwrap_err(),
        ProtocolError::InvalidUtf8
    );

    let mut trunc = SseLineDecoder::new();
    assert!(trunc.push(&[b'a', 0xE4, 0xBD]).expect("tail").is_empty());
    assert_eq!(trunc.finish().unwrap_err(), ProtocolError::InvalidUtf8);

    // Multi-line SSE data: event joined with '\n' and dispatched on blank line.
    let mut parser = ChatCompletionsStreamParser::new();
    let raw = concat!(
        "data: {\"choices\":[{\"index\":0,\n",
        "data: \"delta\":{\"content\":\"multi\"}}]}\n",
        "\n",
        "data: [DONE]\n",
        "\n"
    );
    let mut chunks = parser.push_bytes(raw.as_bytes()).expect("multiline parses");
    chunks.extend(parser.finish().expect("finish"));
    assert_eq!(
        chunks,
        vec![ModelChunk::TextDelta("multi".into()), ModelChunk::Complete]
    );
}

#[test]
fn parser_assembles_fragmented_tool_calls_across_choice_and_index() {
    let mut parser = ChatCompletionsStreamParser::new();
    let frames = [
        r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":1,"id":"call_b","function":{"name":"read_","arguments":"{\"path\":"}}]}}]}"#,
        r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_a","function":{"name":"read_file","arguments":"{\"path\":\"a.txt\"}"}}]}}]}"#,
        r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":1,"function":{"name":"file","arguments":"\"b.txt\"}"}}]}}]}"#,
        r#"data: {"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
        r#"data: {"choices":[],"usage":{"prompt_tokens":120,"completion_tokens":30,"prompt_tokens_details":{"cached_tokens":40},"completion_tokens_details":{"reasoning_tokens":10},"total_tokens":150}}"#,
    ];
    for frame in frames {
        assert!(parser.push_sse_line(frame).expect("line").is_empty());
        assert!(parser.push_sse_line("").expect("dispatch").is_empty());
    }
    parser.push_sse_line("data: [DONE]").expect("done line");
    let chunks = parser.push_sse_line("").expect("done dispatch");
    assert_eq!(
        chunks,
        vec![
            ModelChunk::ToolCall(ToolProposal {
                call_id: "call_a".into(),
                name: "read_file".into(),
                arguments: json!({"path": "a.txt"}),
            }),
            ModelChunk::ToolCall(ToolProposal {
                call_id: "call_b".into(),
                name: "read_file".into(),
                arguments: json!({"path": "b.txt"}),
            }),
            ModelChunk::Complete,
        ]
    );
    assert_eq!(
        parser.usage(),
        Some(&UsageDelta {
            input_tokens: Some(120),
            output_tokens: Some(30),
            cached_read_tokens: Some(40),
            cache_write_tokens: None,
            reasoning_tokens: Some(10),
            total_tokens: Some(150),
        })
    );
}

#[test]
fn parser_hardening_truncation_eof_bad_index_non_object_args_and_duplicate_ids() {
    let tc = r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"read_file","arguments":"{\"path\":\"a.txt\"}"}}]}}]}"#;
    let len0 = r#"data: {"choices":[{"index":0,"delta":{},"finish_reason":"length"}]}"#;
    let stop1 = r#"data: {"choices":[{"index":1,"delta":{},"finish_reason":"stop"}]}"#;
    let filt = r#"data: {"choices":[{"index":0,"delta":{},"finish_reason":"content_filter"}]}"#;
    let ref_l = r#"data: {"choices":[{"index":0,"delta":{"refusal":"Cannot assist","tool_calls":[{"index":0,"id":"c1","function":{"name":"read_file","arguments":"{}"}}]}}]}"#;
    let done_tc = r#"data: {"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#;

    // Sticky truncation across choices: choice 1's "stop" cannot mask choice 0's "length".
    assert_eq!(
        feed_events(&[tc, len0, stop1, "data: [DONE]"]).unwrap_err(),
        ProtocolError::Truncated {
            finish_reason: "length".into()
        }
    );
    assert_eq!(
        feed_events(&[tc, filt]).unwrap_err(),
        ProtocolError::Truncated {
            finish_reason: "content_filter".into()
        }
    );
    assert_eq!(
        feed_events(&[ref_l, "data: [DONE]"]).unwrap_err(),
        ProtocolError::Refusal("Cannot assist".into())
    );
    // Abrupt EOF on text-only stream without [DONE] or finish_reason fails closed.
    assert_eq!(
        feed_events(&[r#"data: {"choices":[{"index":0,"delta":{"content":"partial"}}]}"#])
            .unwrap_err(),
        ProtocolError::Truncated {
            finish_reason: "eof".into()
        }
    );
    // Explicit non-integer tool_calls[].index and empty tool_calls items fail closed.
    for bad_tc in [
        r#"{"index":"0","id":"c1","function":{"name":"read_file","arguments":"{}"}}"#,
        r#"{"index":true,"id":"c1","function":{"name":"read_file","arguments":"{}"}}"#,
        r#"{}"#,
    ] {
        let frame =
            format!(r#"data: {{"choices":[{{"index":0,"delta":{{"tool_calls":[{bad_tc}]}}}}]}}"#);
        assert!(matches!(
            feed_events(&[&frame, done_tc, "data: [DONE]"]).unwrap_err(),
            ProtocolError::InvalidToolCall { .. }
        ));
    }
    // Non-object JSON arguments fail closed.
    assert!(matches!(
        feed_events(&[
            r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"read_file","arguments":"[1,2]"}}]}}]}"#,
            done_tc,
            "data: [DONE]",
        ])
        .unwrap_err(),
        ProtocolError::InvalidToolCall { ref call_id, .. } if call_id == "c1"
    ));
    // Duplicate call_ids fail closed.
    assert!(matches!(
        feed_events(&[
            r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"dup","function":{"name":"read_file","arguments":"{}"}},{"index":1,"id":"dup","function":{"name":"read_file","arguments":"{}"}}]}}]}"#,
            done_tc,
            "data: [DONE]",
        ])
        .unwrap_err(),
        ProtocolError::InvalidToolCall { ref call_id, .. } if call_id == "dup"
    ));
}

#[test]
fn parser_preserves_missing_usage_and_never_double_counts_reasoning() {
    let (chunks, usage) = feed_events(&[
        r#"data: {"choices":[{"index":0,"delta":{"content":"hi"}}]}"#,
        "data: [DONE]",
    ])
    .expect("ok");
    assert_eq!(
        chunks,
        vec![ModelChunk::TextDelta("hi".into()), ModelChunk::Complete]
    );
    assert_eq!(usage, None);

    let (_, usage) = feed_events(&[
        r#"data: {"choices":[],"usage":{"prompt_tokens":50,"completion_tokens":20,"completion_tokens_details":{"reasoning_tokens":12}}}"#,
        "data: [DONE]",
    ])
    .expect("ok");
    assert_eq!(
        usage,
        Some(UsageDelta {
            input_tokens: Some(50),
            output_tokens: Some(20),
            cached_read_tokens: None,
            cache_write_tokens: None,
            reasoning_tokens: Some(12),
            total_tokens: Some(70),
        })
    );
}

#[test]
fn parser_does_not_combine_different_call_ids_at_one_index() {
    let first = r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"first","function":{"name":"read_","arguments":"{"}}]}}]}"#;
    let second = r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"second","function":{"name":"file","arguments":"}"}}]}}]}"#;
    let done = "data: [DONE]";
    assert!(matches!(
        feed_events(&[first, second, done]),
        Err(ProtocolError::InvalidToolCall { call_id, .. }) if call_id == "second"
    ));

    let continuation = second.replace("second", "first");
    let (chunks, _) = feed_events(&[first, &continuation, done]).expect("same ID can continue");
    assert_eq!(
        chunks,
        vec![
            ModelChunk::ToolCall(ToolProposal {
                call_id: "first".into(),
                name: "read_file".into(),
                arguments: json!({}),
            }),
            ModelChunk::Complete,
        ]
    );
}

#[test]
fn parser_accepts_gemini_openai_compat_tool_calls_omitting_index() {
    let done = r#"data: {"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#;
    let f1 = r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"id":"call_g1","type":"function","function":{"name":"delegate_task","arguments":"{\"prompt\":\"check tests\"}"}},{"id":"call_g2","type":"function","function":{"name":"task_status","arguments":"{}"}}]}}]}"#;
    let (chunks, _) = feed_events(&[f1, done, "data: [DONE]"]).expect("omitted index parses");
    let tp = |id: &str, name: &str, arguments| {
        ModelChunk::ToolCall(ToolProposal {
            call_id: id.into(),
            name: name.into(),
            arguments,
        })
    };
    assert_eq!(
        chunks,
        vec![
            tp("call_g1", "delegate_task", json!({"prompt": "check tests"})),
            tp("call_g2", "task_status", json!({})),
            ModelChunk::Complete,
        ]
    );
    let f2 = r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":null,"id":"call_g3","type":"function","function":{"name":"stop_task","arguments":"{}"}}]}}]}"#;
    let (null_idx, _) = feed_events(&[f2, done, "data: [DONE]"]).expect("null index parses");
    assert_eq!(null_idx[0], tp("call_g3", "stop_task", json!({})));
}
