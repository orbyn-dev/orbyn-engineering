use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use orbyn_harness::{
    AuthMode, CapabilitySupport, CustomEndpointError, CustomEndpointSpec, EndpointUrlMode,
    ProviderProtocol, ProviderProtocol::*, ProviderValidationError, VerificationState,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use super::{ProbePolicy, ProbeStatus, discover_models_for_endpoint, probe_custom_endpoint};
use crate::agents::driver::harness::credentials::{
    MemoryHarnessCredentialResolver, RedactedSecret,
};

#[derive(Clone, Debug)]
struct Req {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
}

enum Reply {
    Json(u16, Value),
    Redirect(u16, &'static str),
}

struct MockSrv {
    addr: std::net::SocketAddr,
    reqs: Arc<Mutex<Vec<Req>>>,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl MockSrv {
    async fn start<F: Fn(&Req) -> Reply + Send + Sync + 'static>(handler: F) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let reqs = Arc::new(Mutex::new(Vec::new()));
        let (rc_outer, h, stop) = (
            Arc::clone(&reqs),
            Arc::new(handler),
            CancellationToken::new(),
        );
        let stop_c = stop.clone();
        let task = tokio::spawn(async move {
            loop {
                let acc = tokio::select! {
                    biased;
                    _ = stop_c.cancelled() => break,
                    r = listener.accept() => r,
                };
                let Ok((mut s, _)) = acc else { break };
                let (rc, hc) = (Arc::clone(&rc_outer), Arc::clone(&h));
                tokio::spawn(async move {
                    let Some(req) = read_req(&mut s).await else {
                        return;
                    };
                    if let Ok(mut g) = rc.lock() {
                        g.push(req.clone());
                    }
                    let (head, body) = match hc(&req) {
                        Reply::Json(st, val) => {
                            let b = val.to_string();
                            let h = format!(
                                "HTTP/1.1 {st} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                b.len()
                            );
                            (h, b)
                        }
                        Reply::Redirect(st, loc) => (
                            format!(
                                "HTTP/1.1 {st} Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            ),
                            String::new(),
                        ),
                    };
                    let _ = s.write_all(head.as_bytes()).await;
                    let _ = s.write_all(body.as_bytes()).await;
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

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.addr.port())
    }

    fn recorded(&self) -> Vec<Req> {
        self.reqs.lock().unwrap().clone()
    }
}

impl Drop for MockSrv {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}

async fn read_req(stream: &mut tokio::net::TcpStream) -> Option<Req> {
    let (mut buf, mut tmp) = (Vec::new(), [0u8; 2048]);
    let head_end = loop {
        let n = stream.read(&mut tmp).await.ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]);
    let mut lines = head.lines();
    let mut parts = lines.next()?.split_whitespace();
    let (method, path) = (parts.next()?.to_owned(), parts.next()?.to_owned());
    let (mut headers, mut content_len) = (BTreeMap::new(), 0usize);
    for (k, v) in lines.filter_map(|l| l.split_once(':')) {
        let (kl, vt) = (k.trim().to_ascii_lowercase(), v.trim().to_owned());
        if kl == "content-length" {
            content_len = vt.parse().unwrap_or(0);
        }
        headers.insert(kl, vt);
    }
    let mut body = buf[head_end..].to_vec();
    while body.len() < content_len {
        let Ok(n) = stream.read(&mut tmp).await else {
            break;
        };
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_len);
    Some(Req {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn spec_for(protocol: ProviderProtocol, url: String) -> CustomEndpointSpec {
    CustomEndpointSpec {
        profile_id: "probe-test".into(),
        name: "Probe Test".into(),
        protocol,
        url_mode: EndpointUrlMode::BaseUrl,
        endpoint_url: url,
        auth_mode: AuthMode::NoneLocalTrusted,
        credential_ref: None,
        model_id: "test-model".into(),
        explicit_local_trust: true,
        extra_headers: BTreeMap::new(),
    }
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
            out.to_capability_snapshot(None).observed_tools,
            Some(false),
            "{protocol:?}"
        );
        assert!(
            !out.to_capability_snapshot(None)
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
        assert_eq!(out.to_capability_snapshot(None).observed_tools, Some(true));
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
                    { "id": "gemini-2.5-pro" },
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
    let items: Vec<Value> = (0..260)
        .map(|i| json!({ "id": format!("provider/model-{i:03}"), "description": padding }))
        .collect();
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
    assert_eq!(res.discovered_models.len(), 260);
    assert_eq!(res.discovered_models[0], "provider/model-000");
    assert_eq!(res.discovered_models[259], "provider/model-259");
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
