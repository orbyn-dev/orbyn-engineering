use serde_json::json;

use crate::event::{TurnInput, TurnLimits};
use crate::model::ModelChunk;
use crate::provider::{AdmittedProviderPlan, AuthMode, CapabilitySnapshot, ProviderProtocol};
use crate::tools::{ToolOutcome, ToolProposal, ToolResult};

use super::{
    OpaqueContinuationItem, ResponsesError, ResponsesRequestOptions, ResponsesStreamParser,
    ResponsesToolDef, build_responses_request,
};

fn plan(protocol: ProviderProtocol, tools: bool) -> AdmittedProviderPlan {
    AdmittedProviderPlan {
        profile_id: "p1".into(),
        revision: 1,
        protocol,
        normalized_route: "https://api.openai.com/v1".into(),
        auth_mode: AuthMode::BearerKey,
        credential_ref: Some("inst/KEY".into()),
        requested_model: "gpt-5".into(),
        capabilities: CapabilitySnapshot {
            observed_tools: Some(tools),
            ..Default::default()
        },
        capability_version: 1,
        tools_permitted: tools,
        extra_headers: std::collections::BTreeMap::new(),
    }
}

#[test]
fn opaque_continuation_and_request_builder_enforce_all_invariants() {
    let route = "https://api.openai.com/v1";
    let item = OpaqueContinuationItem::new(
        route,
        "gpt-5",
        "reasoning",
        json!({"type": "reasoning", "id": "rs_ok", "encrypted_content": "SECRET_BLOB"}),
    );
    let dbg = format!("{item:?}");
    assert!(dbg.contains("[REDACTED]") && !dbg.contains("SECRET_BLOB"));
    assert!(item.is_valid_for(route, "gpt-5"));
    assert!(!item.is_valid_for("https://other.example/v1", "gpt-5"));
    assert!(!item.is_valid_for(route, "gpt-4.1"));

    let input = TurnInput {
        images: Vec::new(),
        run_id: "r1".into(),
        thread_id: "t1".into(),
        user_prompt: "summarize".into(),
        context: "ctx".into(),
        model: Some("gpt-5".into()),
        limits: TurnLimits::default(),
        tool_results: vec![ToolResult {
            call_id: "call_42".into(),
            name: "rf".into(),
            arguments: None,
            outcome: ToolOutcome::Completed {
                content: "ok".into(),
                truncated: false,
            },
        }],
    };
    let tool = ResponsesToolDef {
        name: "rf".into(),
        description: "rf".into(),
        parameters: json!({"type": "object"}),
    };
    let empty = ResponsesRequestOptions::default();
    let chat = plan(ProviderProtocol::OpenAiChatCompletions, true);
    let err = build_responses_request(&chat, &input, &[], &empty).unwrap_err();
    assert_eq!(
        err,
        ResponsesError::WrongProtocol(ProviderProtocol::OpenAiChatCompletions)
    );
    let no_tools = plan(ProviderProtocol::OpenAiResponses, false);
    let err = build_responses_request(&no_tools, &input, std::slice::from_ref(&tool), &empty)
        .unwrap_err();
    assert_eq!(
        err,
        ResponsesError::ToolsNotPermitted {
            profile_id: "p1".into()
        }
    );

    let ok_plan = plan(ProviderProtocol::OpenAiResponses, true);
    let opts = ResponsesRequestOptions {
        instructions: Some("brief".into()),
        continuation: vec![
            item,
            OpaqueContinuationItem::new(
                "https://foreign/v1",
                "gpt-5",
                "reasoning",
                json!({"id":"bad_r"}),
            ),
            OpaqueContinuationItem::new(route, "other", "reasoning", json!({"id":"bad_m"})),
        ],
        compacted_summary: Some("summary".into()),
        include_encrypted_reasoning: true,
        reasoning_effort: None,
    };
    let body = build_responses_request(&ok_plan, &input, &[tool], &opts).unwrap();
    assert!(body.get("reasoning").is_none());
    let effort_opts = ResponsesRequestOptions {
        reasoning_effort: Some("medium".into()),
        ..Default::default()
    };
    let effort_body = build_responses_request(&ok_plan, &input, &[], &effort_opts).unwrap();
    assert_eq!(effort_body["reasoning"], json!({ "effort": "medium" }));
    assert_eq!(body["store"], json!(false));
    assert_eq!(body["stream"], json!(true));
    assert_eq!(body["model"], json!("gpt-5"));
    assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
    assert_eq!(body["tools"][0]["type"], json!("function"));
    let items = body["input"].as_array().unwrap();
    let raw = serde_json::to_string(items).unwrap();
    assert!(raw.contains("summary") && raw.contains("rs_ok"));
    assert!(!raw.contains("bad_r") && !raw.contains("bad_m"));
    assert_eq!(
        items.last().unwrap(),
        &json!({"type":"function_call_output","call_id":"call_42","output":"ok"})
    );

    let hosted_payload = OpaqueContinuationItem::new(
        route,
        "gpt-5",
        "reasoning",
        json!({"type": "web_search_call", "id": "ws_smuggled"}),
    );
    let hosted_opts = ResponsesRequestOptions {
        continuation: vec![hosted_payload],
        ..Default::default()
    };
    assert_eq!(
        build_responses_request(&ok_plan, &input, &[], &hosted_opts).unwrap_err(),
        ResponsesError::RemoteHostedToolRejected("web_search_call".into())
    );
}

#[test]
fn parser_handles_utf8_private_reasoning_parallel_tools_and_error_paths() {
    let s1 = concat!(
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"rs_1\",\"type\":\"reasoning\"}}\n\n",
        "event: response.reasoning_summary_text.delta\ndata: {\"type\":\"response.reasoning_summary_text.delta\",\"output_index\":0,\"delta\":\"PRIVATE\"}\n\n",
        "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"id\":\"rs_1\",\"type\":\"reasoning\",\"encrypted_content\":\"ENC\"}}\n\n",
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"id\":\"m1\",\"type\":\"message\"}}\n\n",
        "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":1,\"delta\":\"Hi 🚀\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":100,\"input_tokens_details\":{\"cached_tokens\":25},\"output_tokens\":40,\"output_tokens_details\":{\"reasoning_tokens\":12}}}}\n\n",
    );
    let mut p = ResponsesStreamParser::new();
    let mut out = Vec::new();
    for b in s1.as_bytes() {
        out.extend(p.feed(&[*b]).unwrap());
    }
    out.extend(p.finish().unwrap());
    assert_eq!(
        out,
        vec![ModelChunk::TextDelta("Hi 🚀".into()), ModelChunk::Complete]
    );
    let u = p.usage().unwrap();
    assert_eq!(u.input_tokens, Some(100));
    assert_eq!(u.output_tokens, Some(40));
    assert_eq!(u.cached_read_tokens, Some(25));
    assert_eq!(u.reasoning_tokens, Some(12));
    assert_eq!(u.total_tokens, None);
    let cont = p.take_continuation_items("https://api.openai.com/v1", "gpt-5");
    assert_eq!(cont.len(), 1);
    assert!(!format!("{cont:?}").contains("ENC"));

    let s2 = concat!(
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_a\",\"type\":\"function_call\",\"call_id\":\"c1\",\"name\":\"rf\"}}\n\n",
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"id\":\"fc_b\",\"type\":\"function_call\",\"call_id\":\"c2\",\"name\":\"grep\"}}\n\n",
        "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"item_id\":\"fc_b\",\"delta\":\"{\\\"q\\\":\\\"rs\\\"}\"}\n\n",
        "event: response.function_call_arguments.done\ndata: {\"type\":\"response.function_call_arguments.done\",\"output_index\":1,\"item_id\":\"fc_b\",\"arguments\":\"{\\\"q\\\":\\\"rs\\\"}\"}\n\n",
        "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"item_id\":\"fc_a\",\"delta\":\"{\\\"p\\\":\\\"a\\\"}\"}\n\n",
        "event: response.function_call_arguments.done\ndata: {\"type\":\"response.function_call_arguments.done\",\"output_index\":0,\"item_id\":\"fc_a\",\"arguments\":\"{\\\"p\\\":\\\"a\\\"}\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{}}\n\n",
    );
    let chunks = ResponsesStreamParser::new().feed(s2.as_bytes()).unwrap();
    let expected = vec![
        ModelChunk::ToolCall(ToolProposal {
            call_id: "c1".into(),
            name: "rf".into(),
            arguments: json!({"p": "a"}),
        }),
        ModelChunk::ToolCall(ToolProposal {
            call_id: "c2".into(),
            name: "grep".into(),
            arguments: json!({"q": "rs"}),
        }),
        ModelChunk::Complete,
    ];
    assert_eq!(chunks, expected);

    let err = |s: &str| ResponsesStreamParser::new().feed(s.as_bytes()).unwrap_err();
    let inc = concat!(
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"c1\",\"name\":\"rf\"}}\n\n",
        "event: response.incomplete\ndata: {\"type\":\"response.incomplete\",\"response\":{\"incomplete_details\":{\"reason\":\"max_output_tokens\"}}}\n\n",
    );
    assert_eq!(
        err(inc),
        ResponsesError::ResponseIncomplete("max_output_tokens".into())
    );
    let bad = concat!(
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_2\",\"type\":\"function_call\",\"call_id\":\"c2\",\"name\":\"rf\"}}\n\n",
        "event: response.function_call_arguments.done\ndata: {\"type\":\"response.function_call_arguments.done\",\"output_index\":0,\"item_id\":\"fc_2\",\"arguments\":\"{\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{}}\n\n",
    );
    assert!(matches!(
        err(bad),
        ResponsesError::IncompleteToolArguments { .. }
    ));
    for h in [
        "web_search_call",
        "file_search_call",
        "code_interpreter_call",
    ] {
        let f = format!(
            "event: response.output_item.added\ndata: {{\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{{\"id\":\"h\",\"type\":\"{h}\"}}}}\n\n"
        );
        assert_eq!(err(&f), ResponsesError::RemoteHostedToolRejected(h.into()));
    }
    let failed = "event: response.failed\ndata: {\"type\":\"response.failed\",\"response\":{\"error\":{\"message\":\"overloaded\"}}}\n\n";
    assert_eq!(
        err(failed),
        ResponsesError::ResponseFailed("overloaded".into())
    );
    let se =
        "event: error\ndata: {\"type\":\"error\",\"error\":{\"message\":\"rate limited\"}}\n\n";
    assert_eq!(err(se), ResponsesError::StreamError("rate limited".into()));
    assert_eq!(
        ResponsesStreamParser::new().finish().unwrap_err(),
        ResponsesError::UnexpectedEof
    );

    let multiline = concat!(
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\n",
        "data: \"output_index\":0,\"delta\":\"multi\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{}}\n\n",
    );
    assert_eq!(
        ResponsesStreamParser::new()
            .feed(multiline.as_bytes())
            .unwrap(),
        vec![ModelChunk::TextDelta("multi".into()), ModelChunk::Complete]
    );

    let non_obj = concat!(
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_n\",\"type\":\"function_call\",\"call_id\":\"c_n\",\"name\":\"rf\"}}\n\n",
        "event: response.function_call_arguments.done\ndata: {\"type\":\"response.function_call_arguments.done\",\"output_index\":0,\"item_id\":\"fc_n\",\"arguments\":\"[1,2]\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{}}\n\n",
    );
    assert!(matches!(
        err(non_obj),
        ResponsesError::IncompleteToolArguments { .. }
    ));

    let dup = concat!(
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_d1\",\"type\":\"function_call\",\"call_id\":\"dup\",\"name\":\"rf\",\"arguments\":\"{}\"}}\n\n",
        "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"id\":\"fc_d1\",\"type\":\"function_call\",\"call_id\":\"dup\",\"name\":\"rf\",\"arguments\":\"{}\"}}\n\n",
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"id\":\"fc_d2\",\"type\":\"function_call\",\"call_id\":\"dup\",\"name\":\"rf\",\"arguments\":\"{}\"}}\n\n",
        "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":1,\"item\":{\"id\":\"fc_d2\",\"type\":\"function_call\",\"call_id\":\"dup\",\"name\":\"rf\",\"arguments\":\"{}\"}}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{}}\n\n",
    );
    assert!(
        matches!(err(dup), ResponsesError::MalformedFrame(m) if m.contains("duplicate call_id"))
    );

    let mismatch = concat!(
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_m\",\"type\":\"function_call\",\"call_id\":\"c_orig\",\"name\":\"rf\"}}\n\n",
        "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"id\":\"fc_m\",\"type\":\"function_call\",\"call_id\":\"c_other\",\"name\":\"rf\",\"arguments\":\"{}\"}}\n\n",
    );
    assert!(
        matches!(err(mismatch), ResponsesError::MalformedFrame(m) if m.contains("mismatched call_id"))
    );
}
