use orbyn_harness::{
    AuthMode, CapabilitySupport, CustomEndpointError, CustomEndpointSpec, ProviderProtocol,
    ProviderProtocol::*, ProviderValidationError, VerificationState,
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::tests::{GatewayMock as MockSrv, MockResp as Reply, local_spec};
use super::{ProbePolicy, ProbeStatus, discover_models_for_endpoint, probe_custom_endpoint};
use crate::agents::driver::harness::credentials::{
    MemoryHarnessCredentialResolver, RedactedSecret,
};

fn spec_for(protocol: ProviderProtocol, url: String) -> CustomEndpointSpec {
    let mut spec = local_spec(protocol, url, "test-model");
    spec.profile_id = "probe-test".into();
    spec.name = "Probe Test".into();
    spec.extra_headers.clear();
    spec
}

#[tokio::test]
async fn tool_probe_requires_actual_tool_call_across_all_three_protocols() {
    let text_only_srv = MockSrv::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", _) => Reply::Json(200, json!({ "data": [{ "id": "test-model" }] })),
        ("POST", "/v1/chat/completions") => Reply::Json(
            200,
            json!({ "id": "c1", "choices": [{ "message": { "role": "assistant", "content": "pong" } }] }),
        ),
        ("POST", "/v1/responses") => Reply::Json(
            200,
            json!({ "id": "r1", "status": "completed", "output": [{ "type": "message", "content": [{ "type": "output_text", "text": "pong" }] }] }),
        ),
        ("POST", "/v1/messages") => Reply::Json(
            200,
            json!({ "id": "m1", "type": "message", "content": [{ "type": "text", "text": "pong" }] }),
        ),
        _ => Reply::Json(404, json!({})),
    })
    .await;

    let resolver = MemoryHarnessCredentialResolver::new();
    for protocol in [OpenAiChatCompletions, OpenAiResponses, AnthropicMessages] {
        let spec = spec_for(protocol, text_only_srv.url("/v1"));
        let out = probe_custom_endpoint(
            &spec,
            &resolver,
            &ProbePolicy::metered_tools(),
            CancellationToken::new(),
        )
        .await
        .expect("probe ok");
        assert_eq!(out.status, ProbeStatus::TextVerified, "{protocol:?}");
        assert_eq!(
            out.verification_state,
            VerificationState::TextVerified,
            "{protocol:?}"
        );
        assert_eq!(
            out.capabilities.tools,
            CapabilitySupport::Unsupported,
            "{protocol:?}"
        );
        assert_eq!(
            out.capabilities.to_snapshot(None).observed_tools,
            Some(false),
            "{protocol:?}"
        );
        assert!(
            !out.capabilities
                .to_snapshot(None)
                .tools_verified(out.verification_state),
            "{protocol:?}"
        );
        assert!(
            out.diagnostic
                .as_deref()
                .is_some_and(|d| d.contains("did not invoke the test tool")),
            "{protocol:?}: {:?}",
            out.diagnostic
        );
    }

    let tool_srv = MockSrv::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", _) => Reply::Json(200, json!({ "data": [{ "id": "test-model" }] })),
        ("POST", "/v1/chat/completions") => Reply::Json(
            200,
            json!({
                "id": "c2",
                "choices": [{
                    "message": {
                        "role": "assistant",
                        "content": null,
                        "tool_calls": [{
                            "id": "call_1",
                            "type": "function",
                            "function": { "name": "ping", "arguments": "{}" }
                        }]
                    }
                }]
            }),
        ),
        ("POST", "/v1/responses") => Reply::Json(
            200,
            json!({
                "id": "r2",
                "status": "completed",
                "output": [{
                    "type": "function_call",
                    "id": "fc_1",
                    "call_id": "call_1",
                    "name": "ping",
                    "arguments": "{}"
                }]
            }),
        ),
        ("POST", "/v1/messages") => Reply::Json(
            200,
            json!({
                "id": "m2",
                "type": "message",
                "content": [{
                    "type": "tool_use",
                    "id": "toolu_1",
                    "name": "ping",
                    "input": {}
                }]
            }),
        ),
        _ => Reply::Json(404, json!({})),
    })
    .await;

    for protocol in [OpenAiChatCompletions, OpenAiResponses, AnthropicMessages] {
        let spec = spec_for(protocol, tool_srv.url("/v1"));
        let out = probe_custom_endpoint(
            &spec,
            &resolver,
            &ProbePolicy::metered_tools(),
            CancellationToken::new(),
        )
        .await
        .expect("probe ok");
        assert_eq!(out.status, ProbeStatus::ToolsVerified, "{protocol:?}");
        assert_eq!(
            out.verification_state,
            VerificationState::ToolsVerified,
            "{protocol:?}"
        );
        assert_eq!(out.capabilities.tools, CapabilitySupport::Verified);
        assert_eq!(
            out.capabilities.to_snapshot(None).observed_tools,
            Some(true)
        );
        assert!(out.diagnostic.is_none());
    }

    // Confirm tool probe requests sent explicit tool_choice and bounded token caps.
    let posts: Vec<Value> = tool_srv
        .recorded()
        .into_iter()
        .filter(|r| r.method == "POST")
        .map(|r| serde_json::from_str::<Value>(&r.body).expect("json"))
        .collect();
    assert_eq!(posts.len(), 3);
    assert_eq!(posts[0]["tool_choice"], "required");
    assert_eq!(posts[0]["max_tokens"], 64);
    assert_eq!(posts[1]["tool_choice"], "required");
    assert_eq!(posts[1]["max_output_tokens"], 64);
    assert_eq!(
        posts[2]["tool_choice"],
        json!({ "type": "tool", "name": "ping" })
    );
    assert_eq!(posts[2]["max_tokens"], 64);
}

#[tokio::test]
async fn discover_models_is_free_rejects_unsafe_urls_redirects_and_scrubs_secrets() {
    const SECRET: &str = "sk-discover-ephemeral-secret-7744";
    let srv = MockSrv::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/v1beta/openai/models") => Reply::Json(
            200,
            json!({
                "data": [
                    { "id": "gemini-2.5-pro","context_window":8192, "name": SECRET },
                    { "id": "gemini-2.5-flash" },
                    { "id": "gemini-2.5-pro" }
                ]
            }),
        ),
        ("GET", "/redir/v1/models") => Reply::Redirect(302, "https://evil.example/steal"),
        ("GET", "/err/v1/models") => Reply::Json(
            401,
            json!({ "error": { "message": format!("bad key {SECRET}") } }),
        ),
        _ => Reply::Json(404, json!({})),
    })
    .await;

    // 1. Free discovery on Gemini-style /v1beta/openai prefix returns deduplicated models with 0 POSTs.
    let mut gem = spec_for(OpenAiChatCompletions, srv.url("/v1beta/openai"));
    gem.auth_mode = AuthMode::BearerKey;
    gem.credential_ref = Some("discover/API_KEY".into());
    gem.extra_headers.insert("X-Title".into(), "Orbyn".into());
    let res = discover_models_for_endpoint(
        &gem,
        Some(RedactedSecret::new(SECRET)),
        CancellationToken::new(),
    )
    .await
    .expect("discover");
    assert_eq!(res.error, None);
    assert_eq!(
        res.models_probe_url.as_deref(),
        Some(srv.url("/v1beta/openai/models").as_str())
    );
    assert_eq!(
        res.discovered_models,
        vec!["gemini-2.5-pro", "gemini-2.5-flash"]
    );
    assert_eq!(res.model_details.len(), 2);
    assert_eq!(res.model_details[0].context_window, Some(8192));
    assert_eq!(res.model_details[0].name, None);
    assert_eq!(res.model_details[1].context_window, None);
    let recorded = srv.recorded();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].method, "GET");
    assert_eq!(
        recorded[0].headers.get("authorization").map(String::as_str),
        Some("Bearer sk-discover-ephemeral-secret-7744")
    );
    assert_eq!(
        recorded[0].headers.get("x-title").map(String::as_str),
        Some("Orbyn")
    );

    // 2. Rejects redirects without following.
    let redir = spec_for(OpenAiChatCompletions, srv.url("/redir"));
    let r_out = discover_models_for_endpoint(&redir, None, CancellationToken::new())
        .await
        .expect("redir result");
    assert!(r_out.discovered_models.is_empty());
    assert!(
        r_out
            .error
            .as_deref()
            .is_some_and(|e| e.contains("redirect rejected"))
    );

    // 3. Scrubs secret on HTTP error.
    let mut err_spec = spec_for(OpenAiChatCompletions, srv.url("/err"));
    err_spec.auth_mode = AuthMode::BearerKey;
    err_spec.credential_ref = Some("discover/API_KEY".into());
    let e_out = discover_models_for_endpoint(
        &err_spec,
        Some(RedactedSecret::new(SECRET)),
        CancellationToken::new(),
    )
    .await
    .expect("err result");
    let msg = e_out.error.expect("error message");
    assert!(!msg.contains(SECRET), "secret leaked: {msg}");
    assert!(msg.contains("[REDACTED]"), "{msg}");

    // 4. Rejects insecure remote HTTP URL and forbidden headers before opening any socket.
    let mut insecure = spec_for(OpenAiChatCompletions, "http://remote.example.com/v1".into());
    insecure.explicit_local_trust = false;
    assert!(matches!(
        discover_models_for_endpoint(&insecure, None, CancellationToken::new()).await,
        Err(CustomEndpointError::Validation(
            ProviderValidationError::InsecureRemoteEndpoint
        ))
    ));
    let mut bad_hdr = spec_for(OpenAiChatCompletions, srv.url("/v1"));
    bad_hdr
        .extra_headers
        .insert("Authorization".into(), "Bearer smuggled".into());
    assert!(matches!(
        discover_models_for_endpoint(&bad_hdr, None, CancellationToken::new()).await,
        Err(CustomEndpointError::ForbiddenHeader(_))
    ));
}

#[tokio::test]
async fn discover_models_handles_large_openrouter_scale_payloads_over_64kb() {
    // Build a >100 KB /models JSON payload (well above the 64 KB probe cap).
    let padding = "x".repeat(400);
    let mut items: Vec<Value> = (0..1000)
        .map(|i| json!({ "id": format!("provider/model-{i:03}"), "description": padding }))
        .collect();
    items[999] = json!({
        "id":"Provider/Last:free",
        "architecture":{"input_modalities":["text","image"],"output_modalities":["text"]},
        "supported_parameters":["tools","reasoning"],
        "context_length":131072,"top_provider":{"max_completion_tokens":8192}
    });
    let payload = json!({ "data": items });
    assert!(
        payload.to_string().len() > 100 * 1024,
        "fixture must exceed 64 KB"
    );

    let srv = MockSrv::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/v1/models") => Reply::Json(200, payload.clone()),
        _ => Reply::Json(404, json!({})),
    })
    .await;

    let spec = spec_for(OpenAiChatCompletions, srv.url("/v1"));
    let res = discover_models_for_endpoint(&spec, None, CancellationToken::new())
        .await
        .expect("large discover");
    assert_eq!(res.error, None);
    assert_eq!(res.discovered_models.len(), 1000);
    assert_eq!(res.discovered_models[0], "provider/model-000");
    assert_eq!(res.discovered_models[999], "Provider/Last:free");
    assert_eq!(res.model_details[998].supports_tools, None);
    let last = &res.model_details[999];
    assert_eq!(last.supports_tools, Some(true));
    assert_eq!(last.effort_levels, None);
    assert_eq!(last.max_output_tokens, Some(8192));
    assert_eq!(last.input_modalities.as_ref().unwrap(), &["text", "image"]);
}

#[tokio::test]
async fn tool_probe_rejects_unrelated_tool_name_that_is_not_ping() {
    let srv = MockSrv::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", p) if p.ends_with("/models") => Reply::Json(200, json!({ "data": [] })),
        ("POST", "/v1/chat/completions") => Reply::Json(
            200,
            json!({
                "id": "cmpl_wrong",
                "choices": [{
                    "message": {
                        "role": "assistant",
                        "content": null,
                        "tool_calls": [{
                            "id": "call_wrong",
                            "type": "function",
                            "function": { "name": "unrelated_tool", "arguments": "{}" }
                        }]
                    }
                }]
            }),
        ),
        _ => Reply::Json(404, json!({})),
    })
    .await;

    let spec = spec_for(OpenAiChatCompletions, srv.url("/v1"));
    let creds = MemoryHarnessCredentialResolver::new();
    let out = probe_custom_endpoint(
        &spec,
        &creds,
        &ProbePolicy::metered_tools(),
        CancellationToken::new(),
    )
    .await
    .expect("probe");
    assert_eq!(out.status, ProbeStatus::TextVerified);
    assert_eq!(out.verification_state, VerificationState::TextVerified);
    assert_eq!(out.capabilities.tools, CapabilitySupport::Unsupported);
    assert_eq!(
        out.diagnostic.as_deref(),
        Some(super::TEXT_ONLY_TOOL_PROBE_DIAGNOSTIC)
    );
}

#[tokio::test]
async fn models_probe_and_discovery_fail_on_invalid_json_response() {
    let srv = MockSrv::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", p) if p.ends_with("/models") => Reply::Text(200, "text/html", "<html>login</html>"),
        _ => Reply::Json(404, json!({})),
    })
    .await;

    let spec = spec_for(OpenAiChatCompletions, srv.url("/v1"));
    let creds = MemoryHarnessCredentialResolver::new();
    let out = probe_custom_endpoint(
        &spec,
        &creds,
        &ProbePolicy::non_generating(),
        CancellationToken::new(),
    )
    .await
    .expect("probe result");
    assert!(
        matches!(out.status, ProbeStatus::Failed(ref msg) if msg.contains("invalid JSON")),
        "invalid JSON /models response must fail probe, got {:?}",
        out.status
    );
    assert_eq!(
        out.capabilities.model_listing,
        CapabilitySupport::Unverified
    );

    let discovered = discover_models_for_endpoint(&spec, None, CancellationToken::new())
        .await
        .expect("discover result");
    assert!(discovered.discovered_models.is_empty());
    assert!(
        discovered
            .error
            .as_deref()
            .is_some_and(|msg| msg.contains("invalid JSON")),
        "invalid JSON /models response must report error, got {:?}",
        discovered.error
    );
}

#[tokio::test]
async fn messages_listing_pages_use_only_original_route_and_encoded_cursor() {
    let srv = MockSrv::start(|req| match req.path.as_str() {
        "/v1/models" => Reply::Json(200, json!({
            "data":[{"id":"a/b:1","max_input_tokens":1000}],
            "has_more":true, "last_id":"a/b:1", "next":"https://other.invalid/"
        })),
        "/v1/models?after_id=a%2Fb%3A1" => Reply::Json(200, json!({
            "data":[{"id":"a/b:1"},{"id":"test-model","max_input_tokens":2000}], "has_more":false
        })),
        _ => Reply::Json(404, json!({})),
    }).await;
    let spec = spec_for(AnthropicMessages, srv.url("/v1"));
    let result = discover_models_for_endpoint(&spec, None, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(result.discovered_models, ["a/b:1", "test-model"]);
    assert_eq!(result.model_details[0].max_input_tokens, Some(1000));
    assert_eq!(result.model_details[1].max_input_tokens, Some(2000));
    let probe = probe_custom_endpoint(
        &spec,
        &MemoryHarnessCredentialResolver::new(),
        &ProbePolicy::non_generating(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(probe.model_details, result.model_details);
    assert_eq!(srv.recorded().len(), 4);
}

#[tokio::test]
async fn cancelled_or_repeated_cursor_discards_partial_results() {
    let cancel = CancellationToken::new();
    let signal = cancel.clone();
    let srv = MockSrv::start(move |req| {
        if req.path.contains("after_id") {
            signal.cancel();
        }
        Reply::Json(
            200,
            json!({"data":[{"id":"a"}],"has_more":true,"last_id":"a"}),
        )
    })
    .await;
    let spec = spec_for(AnthropicMessages, srv.url("/v1"));
    let result = discover_models_for_endpoint(&spec, None, cancel)
        .await
        .unwrap();
    assert_eq!(result.error.as_deref(), Some("probe cancelled"));
    assert!(result.model_details.is_empty());
    let repeated = discover_models_for_endpoint(&spec, None, CancellationToken::new())
        .await
        .unwrap();
    assert!(repeated.error.unwrap().contains("repeated"));
    assert!(repeated.discovered_models.is_empty());
    assert_eq!(srv.recorded().len(), 4);
}

#[test]
fn only_trusted_local_ollama_library_qwen_gets_a_non_thinking_ping() {
    let mut spec = spec_for(OpenAiChatCompletions, "http://127.0.0.1:11434/v1".into());
    spec.model_id = "qwen3:0.6b".into();
    let route = "http://127.0.0.1:11434/v1/chat/completions";
    let page = super::listing::parse_page(
        r#"{"data":[{"id":"qwen3:0.6b","object":"model","owned_by":"library"}]}"#,
        None,
    )
    .unwrap();
    let payload = super::tool_probe_for_endpoint(&spec, route, page.library_qwen);
    assert_eq!(payload["reasoning_effort"], "none");
    assert_eq!(payload["max_tokens"], 64);
    spec.model_id = "  qwen3:0.6b  ".into();
    assert_eq!(super::tool_probe_for_endpoint(&spec, route, true), payload);
    spec.model_id = "qwen3:0.6b".into();
    let unchanged = |s: &CustomEndpointSpec, url, listed| {
        assert_eq!(
            super::tool_probe_for_endpoint(s, url, listed),
            super::build_synthetic_tool_probe_payload(s.protocol, &s.model_id)
        );
    };
    unchanged(&spec, route, false);
    unchanged(&spec, "https://gateway.example/v1/chat/completions", true);
    unchanged(&spec, "http://localhost:8000/v1/chat/completions", true);
    spec.model_id = "qwen3:8b".into();
    unchanged(&spec, route, true);
    spec.model_id = "qwen3:0.6b".into();
    spec.auth_mode = AuthMode::BearerKey;
    unchanged(&spec, route, true);
}

#[tokio::test]
async fn exhausted_tool_probe_is_inconclusive_and_never_retried() {
    let srv = MockSrv::start(|req| match req.method.as_str() {
        "GET" => Reply::Json(200, json!({"data":[{"id":"test-model"}]})),
        _ => Reply::Json(
            200,
            json!({"choices":[{"finish_reason":"length","message":{"content":""}}]}),
        ),
    })
    .await;
    let spec = spec_for(OpenAiChatCompletions, srv.url("/v1"));
    let out = probe_custom_endpoint(
        &spec,
        &MemoryHarnessCredentialResolver::new(),
        &ProbePolicy::metered_tools(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(matches!(out.status,ProbeStatus::Failed(ref msg) if msg.contains("token limit")));
    assert_eq!(out.capabilities.tools, CapabilitySupport::Unverified);
    assert_eq!(srv.recorded().len(), 2);
}
