use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, CapabilitySupport, CustomEndpointError, CustomEndpointSpec,
    EndpointUrlMode, HarnessEvent, NoToolsHost, ProviderProtocol, ProviderProtocol::*,
    ProviderValidationError, TurnInput, TurnLimits, TurnOutcome, VerificationState,
    resolve_custom_endpoint, run_turn_with_host,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{ProbeOutcome, ProbePolicy, ProbeStatus, probe_custom_endpoint};
use crate::agents::driver::harness::credentials::{
    CredentialError, HarnessCredentialResolver, MemoryHarnessCredentialResolver, RedactedSecret,
};
use crate::agents::driver::harness::transport::OpenAiChatTransport;

#[derive(Clone, Debug)]
pub(super) struct RecordedReq {
    pub(super) method: String,
    pub(super) path: String,
    pub(super) headers: BTreeMap<String, String>,
    pub(super) body: String,
}

pub(super) enum MockResp {
    Json(u16, Value),
    Text(u16, &'static str, &'static str),
    Redirect(u16, &'static str),
    Sse(&'static [&'static str]),
}

pub(super) struct GatewayMock {
    addr: std::net::SocketAddr,
    reqs: Arc<Mutex<Vec<RecordedReq>>>,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl GatewayMock {
    pub(super) async fn start<F: Fn(&RecordedReq) -> MockResp + Send + Sync + 'static>(
        handler: F,
    ) -> Self {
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
                    let Some(req) = read_http_req(&mut s).await else {
                        return;
                    };
                    if let Ok(mut g) = rc.lock() {
                        g.push(req.clone());
                    }
                    write_http_resp(&mut s, hc(&req)).await;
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

    pub(super) fn recorded(&self) -> Vec<RecordedReq> {
        self.reqs.lock().expect("lock").clone()
    }
}

impl Drop for GatewayMock {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}

async fn read_http_req(stream: &mut tokio::net::TcpStream) -> Option<RecordedReq> {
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
    Some(RecordedReq {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

async fn write_http_resp(stream: &mut tokio::net::TcpStream, resp: MockResp) {
    let (head, body): (String, Vec<u8>) = match resp {
        MockResp::Json(st, val) => {
            let b = val.to_string().into_bytes();
            let h = format!(
                "HTTP/1.1 {st} Mock\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                b.len()
            );
            (h, b)
        }
        MockResp::Text(st, ct, text) => {
            let b = text.as_bytes().to_vec();
            let h = format!(
                "HTTP/1.1 {st} Mock\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                b.len()
            );
            (h, b)
        }
        MockResp::Redirect(st, loc) => (
            format!(
                "HTTP/1.1 {st} Redirect\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
            Vec::new(),
        ),
        MockResp::Sse(chunks) => (
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
                .into(),
            chunks.concat().into_bytes(),
        ),
    };
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(&body).await;
}

pub(super) fn local_spec(
    protocol: ProviderProtocol,
    url: String,
    model: &str,
) -> CustomEndpointSpec {
    CustomEndpointSpec {
        profile_id: "gw-profile".into(),
        name: "Local Gateway".into(),
        protocol,
        url_mode: EndpointUrlMode::BaseUrl,
        endpoint_url: url,
        auth_mode: AuthMode::NoneLocalTrusted,
        credential_ref: None,
        model_id: model.into(),
        explicit_local_trust: true,
        extra_headers: BTreeMap::from([("X-Tenant".into(), "acme".into())]),
    }
}

async fn run_probe(
    spec: &CustomEndpointSpec,
    resolver: &MemoryHarnessCredentialResolver,
    policy: ProbePolicy,
) -> Result<ProbeOutcome, CustomEndpointError> {
    probe_custom_endpoint(spec, resolver, &policy, CancellationToken::new()).await
}

#[tokio::test]
async fn all_three_protocols_preserve_prefix_avoid_v1_duplication_and_distinguish_probes() {
    let gw = GatewayMock::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/proxy/openai/v1/models") | ("GET", "/proxy/anthropic/v1/models") => {
            MockResp::Json(200, json!({ "data": [{ "id": "custom-model-1" }] }))
        }
        ("POST", "/proxy/openai/v1/chat/completions") => {
            MockResp::Json(200, json!({ "id": "cmpl-1", "choices": [] }))
        }
        ("POST", "/proxy/openai/v1/responses") => {
            MockResp::Json(200, json!({ "id": "resp-1", "status": "completed" }))
        }
        ("POST", "/proxy/anthropic/v1/messages") => {
            MockResp::Json(200, json!({ "id": "msg-1", "type": "message" }))
        }
        _ => MockResp::Json(404, json!({ "error": { "message": "not found" } })),
    })
    .await;

    let cases = [
        (
            OpenAiChatCompletions,
            "/proxy/openai",
            "/proxy/openai/v1/chat/completions",
            AuthMode::BearerKey,
            "inst/OPENAI_KEY",
            "sk-live-openai-secret",
        ),
        (
            OpenAiResponses,
            "/proxy/openai/v1",
            "/proxy/openai/v1/responses",
            AuthMode::BearerKey,
            "inst/RESP_KEY",
            "sk-live-resp-secret",
        ),
        (
            AnthropicMessages,
            "/proxy/anthropic/v1",
            "/proxy/anthropic/v1/messages",
            AuthMode::AnthropicApiKey,
            "inst/ANTH_KEY",
            "sk-ant-live-secret",
        ),
    ];

    for (protocol, base_path, expected_path, auth_mode, cred_ref, secret) in cases {
        let mut hosted = local_spec(protocol, format!("https://gw.example.com{base_path}"), "m1");
        hosted.explicit_local_trust = false;
        hosted.auth_mode = auth_mode;
        hosted.credential_ref = Some(cred_ref.into());
        let (_, hp) = resolve_custom_endpoint(&hosted).expect("hosted resolve");
        assert!(hp.is_gateway_recipient && hp.data_recipient_host == "gw.example.com");
        assert_eq!(
            hp.final_request_url,
            format!("https://gw.example.com{expected_path}")
        );

        let mut spec = local_spec(protocol, gw.url(base_path), "custom-model-1");
        spec.auth_mode = auth_mode;
        spec.credential_ref = Some(cred_ref.into());
        let before = gw.recorded().len();
        let (profile, preview) = resolve_custom_endpoint(&spec).expect("resolve");
        assert_eq!(gw.recorded().len(), before);
        assert_eq!(preview.final_request_url, gw.url(expected_path));
        assert!(!preview.final_request_url.contains("/v1/v1"));

        let resolver = MemoryHarnessCredentialResolver::new();
        resolver.put_bound(
            cred_ref,
            &profile.normalized_route,
            profile.revision,
            secret,
        );

        // Non-generating probe hits /models only and never claims ToolsVerified.
        let non_gen = run_probe(&spec, &resolver, ProbePolicy::default())
            .await
            .expect("probe");
        assert_eq!(non_gen.status, ProbeStatus::Reachable);
        assert!(
            !non_gen.metered_tokens_sent && non_gen.discovered_models == vec!["custom-model-1"]
        );
        assert_eq!(
            non_gen.capabilities.model_listing,
            CapabilitySupport::Verified
        );
        assert_eq!(non_gen.capabilities.tools, CapabilitySupport::Unverified);

        // Explicit metered text probe sends fixed synthetic "ping" with max_tokens=1.
        let metered = run_probe(&spec, &resolver, ProbePolicy::metered_text())
            .await
            .expect("probe");
        assert_eq!(metered.status, ProbeStatus::TextVerified);
        assert!(
            metered.metered_tokens_sent
                && metered.capabilities.tools == CapabilitySupport::Unverified
        );
        assert_eq!(metered.verification_state, VerificationState::TextVerified);

        let recorded = gw.recorded();
        let post = recorded
            .iter()
            .rev()
            .find(|r| r.method == "POST" && r.path == expected_path)
            .expect("POST");
        assert_eq!(
            post.headers.get("x-tenant").map(String::as_str),
            Some("acme")
        );
        let body: Value = serde_json::from_str(&post.body).expect("json");
        assert_eq!(body["model"], "custom-model-1");
        assert_eq!(body["stream"], false);
        match protocol {
            OpenAiChatCompletions => {
                assert_eq!(body["messages"][0]["content"], "ping");
                assert_eq!(body["max_tokens"], 1);
            }
            OpenAiResponses => {
                assert_eq!(body["input"][0]["content"], "ping");
                assert_eq!(body["max_output_tokens"], 16);
            }
            AnthropicMessages => {
                assert_eq!(body["messages"][0]["content"], "ping");
                assert_eq!(body["max_tokens"], 1);
                assert!(post.headers.contains_key("anthropic-version"));
                assert_eq!(
                    post.headers.get("x-api-key").map(String::as_str),
                    Some(secret)
                );
            }
        }
    }
}

#[tokio::test]
async fn full_route_mode_and_missing_models_fallback_with_manual_alias() {
    let gw = GatewayMock::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/no-models/v1/models") => {
            MockResp::Json(404, json!({ "error": { "message": "disabled" } }))
        }
        ("POST", "/no-models/v1/chat/completions") => MockResp::Json(200, json!({ "id": "ok" })),
        ("OPTIONS", "/exact/custom-route") => MockResp::Json(405, json!({})),
        ("POST", "/exact/custom-route") => MockResp::Json(200, json!({ "id": "ok" })),
        _ => MockResp::Json(404, json!({})),
    })
    .await;
    let resolver = MemoryHarnessCredentialResolver::new();

    let base_spec = local_spec(
        OpenAiChatCompletions,
        gw.url("/no-models"),
        "manual-alias-70b",
    );
    let out = run_probe(&base_spec, &resolver, ProbePolicy::metered_text())
        .await
        .expect("probe");
    assert_eq!(out.status, ProbeStatus::TextVerified);
    assert!(
        out.manual_model_fallback
            && out.capabilities.model_listing == CapabilitySupport::Unsupported
    );

    let mut full = local_spec(
        AnthropicMessages,
        gw.url("/exact/custom-route"),
        "claude-alias",
    );
    full.url_mode = EndpointUrlMode::FullRoute;
    let non_gen = run_probe(&full, &resolver, ProbePolicy::non_generating())
        .await
        .expect("probe");
    assert_eq!(non_gen.status, ProbeStatus::Reachable);
    assert!(
        !non_gen.metered_tokens_sent
            && non_gen.models_probe_url.is_none()
            && non_gen.manual_model_fallback
    );

    let metered = run_probe(&full, &resolver, ProbePolicy::metered_text())
        .await
        .expect("probe");
    assert_eq!(metered.status, ProbeStatus::TextVerified);
    assert!(
        metered.metered_tokens_sent && metered.final_request_url == gw.url("/exact/custom-route")
    );
}

#[tokio::test]
async fn rejects_unsafe_destination_auth_headers_and_redirects_and_scrubs_secrets() {
    let gw = GatewayMock::start(|req| match req.path.as_str() {
        "/redir/v1/models" => MockResp::Redirect(302, "https://evil.example.com/steal"),
        "/err/v1/models" => MockResp::Json(
            401,
            json!({ "error": { "message": "bad sk-top-secret-999" } }),
        ),
        _ => MockResp::Json(200, json!({ "data": [] })),
    })
    .await;
    let (res, pol) = (
        MemoryHarnessCredentialResolver::new(),
        ProbePolicy::default(),
    );

    let mut bad_hdr = local_spec(OpenAiChatCompletions, gw.url("/ok"), "m1");
    bad_hdr
        .extra_headers
        .insert("Authorization".into(), "Bearer x".into());
    assert!(matches!(
        run_probe(&bad_hdr, &res, pol.clone()).await,
        Err(CustomEndpointError::ForbiddenHeader(_))
    ));
    let bad_url = local_spec(
        OpenAiChatCompletions,
        format!("{}?api_key=x", gw.url("/ok")),
        "m1",
    );
    assert!(matches!(
        run_probe(&bad_url, &res, pol.clone()).await,
        Err(CustomEndpointError::Validation(
            ProviderValidationError::CredentialQueryParam(_)
        ))
    ));
    assert!(gw.recorded().is_empty());

    let redir = local_spec(OpenAiChatCompletions, gw.url("/redir"), "m1");
    let out = run_probe(&redir, &res, pol.clone()).await.expect("outcome");
    assert!(matches!(out.status, ProbeStatus::Failed(ref m) if m.contains("redirect rejected")));

    let mut err_spec = local_spec(OpenAiChatCompletions, gw.url("/err"), "m1");
    err_spec.auth_mode = AuthMode::BearerKey;
    err_spec.credential_ref = Some("inst/ERR_KEY".into());
    let (p, _) = resolve_custom_endpoint(&err_spec).expect("resolve");
    res.put_bound(
        "inst/ERR_KEY",
        &p.normalized_route,
        p.revision,
        "sk-top-secret-999",
    );
    let out = run_probe(&err_spec, &res, pol).await.expect("outcome");
    assert!(matches!(
        out.status,
        ProbeStatus::Failed(ref m) if !m.contains("sk-top-secret-999") && m.contains("[REDACTED]")
    ));
}

#[tokio::test]
async fn text_only_endpoint_succeeds_on_chat_without_enabling_tools() {
    let gw = GatewayMock::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/text-only/v1/models") => {
            MockResp::Json(404, json!({ "error": { "message": "none" } }))
        }
        ("POST", "/text-only/v1/chat/completions") => {
            let parsed: Value = serde_json::from_str(&req.body).unwrap_or_default();
            if parsed.get("stream").and_then(Value::as_bool) == Some(true) {
                assert!(
                    parsed.get("tools").is_none(),
                    "text-only turn must not send tools"
                );
                MockResp::Sse(&[
                    "data: {\"choices\":[{\"delta\":{\"content\":\"Hello from gateway\"}}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                    "data: [DONE]\n\n",
                ])
            } else {
                MockResp::Json(200, json!({ "id": "ping-ok" }))
            }
        }
        _ => MockResp::Json(404, json!({})),
    })
    .await;

    let spec = local_spec(
        OpenAiChatCompletions,
        gw.url("/text-only"),
        "text-only-alias",
    );
    let (mut profile, _) = resolve_custom_endpoint(&spec).expect("resolve");
    let resolver = Arc::new(MemoryHarnessCredentialResolver::new());

    let probe = run_probe(&spec, resolver.as_ref(), ProbePolicy::metered_text())
        .await
        .expect("probe");
    assert_eq!(probe.status, ProbeStatus::TextVerified);
    assert_eq!(probe.capabilities.tools, CapabilitySupport::Unverified);

    profile.verification = probe.verification_state;
    profile.capabilities = probe.capabilities.to_snapshot(None);
    assert_eq!(
        AdmittedProviderPlan::from_profile(&profile, &profile.model_id, 1),
        Err(ProviderValidationError::ToolsNotVerified {
            profile_id: "gw-profile".into()
        })
    );

    let plan = AdmittedProviderPlan::from_profile(&profile, &profile.model_id, 0).expect("plan");
    assert!(!plan.tools_permitted);
    let transport =
        Arc::new(OpenAiChatTransport::new(plan, resolver, Vec::new()).expect("transport"));
    let (tx, mut rx) = mpsc::channel(16);
    let input = TurnInput {
        images: Vec::new(),
        run_id: "run-1".into(),
        thread_id: "thread-1".into(),
        user_prompt: "Say hello".into(),
        context: String::new(),
        model: Some("text-only-alias".into()),
        limits: TurnLimits::default(),
        tool_results: Vec::new(),
    };
    run_turn_with_host(
        input,
        transport,
        Arc::new(NoToolsHost),
        tx,
        CancellationToken::new(),
    )
    .await;

    let (mut text, mut finished) = (String::new(), None);
    while let Some(ev) = rx.recv().await {
        match ev {
            HarnessEvent::TextDelta { delta, .. } => text.push_str(&delta),
            HarnessEvent::Finished(outcome) => finished = Some(outcome),
            _ => {}
        }
    }
    assert_eq!(text, "Hello from gateway");
    assert_eq!(finished, Some(TurnOutcome::Completed));
}

struct NoneKeyResolver;

impl HarnessCredentialResolver for NoneKeyResolver {
    fn resolve(
        &self,
        _plan: &AdmittedProviderPlan,
    ) -> Result<Option<RedactedSecret>, CredentialError> {
        Ok(None)
    }
}

#[tokio::test]
async fn fails_closed_on_ok_none_keyed_secret_and_http_200_error_body() {
    let gw = GatewayMock::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/ok-err/v1/models") => MockResp::Json(404, json!({})),
        ("POST", "/ok-err/v1/chat/completions") => MockResp::Json(
            200,
            json!({ "error": { "message": "upstream failure for sk-secret-200" } }),
        ),
        _ => MockResp::Json(200, json!({ "data": [] })),
    })
    .await;

    // Keyed auth MUST fail closed without sending any HTTP request when resolver returns Ok(None).
    for auth_mode in [AuthMode::BearerKey, AuthMode::AnthropicApiKey] {
        let protocol = match auth_mode {
            AuthMode::AnthropicApiKey => AnthropicMessages,
            _ => OpenAiChatCompletions,
        };
        let mut spec = local_spec(protocol, gw.url("/ok-err"), "m1");
        spec.auth_mode = auth_mode;
        spec.credential_ref = Some("inst/KEY".into());
        let out = probe_custom_endpoint(
            &spec,
            &NoneKeyResolver,
            &ProbePolicy::metered_text(),
            CancellationToken::new(),
        )
        .await
        .expect("outcome");
        assert!(
            matches!(out.status, ProbeStatus::Failed(ref m) if m.contains("credential is missing"))
        );
    }
    assert!(gw.recorded().is_empty());

    // HTTP 200 JSON with non-null "error" must fail closed and scrub the secret.
    let mut spec = local_spec(OpenAiChatCompletions, gw.url("/ok-err"), "m1");
    spec.auth_mode = AuthMode::BearerKey;
    spec.credential_ref = Some("inst/KEY".into());
    let (profile, _) = resolve_custom_endpoint(&spec).expect("resolve");
    let resolver = MemoryHarnessCredentialResolver::new();
    resolver.put_bound(
        "inst/KEY",
        &profile.normalized_route,
        profile.revision,
        "sk-secret-200",
    );
    let out = run_probe(&spec, &resolver, ProbePolicy::metered_text())
        .await
        .expect("outcome");
    assert!(matches!(
        out.status,
        ProbeStatus::Failed(ref m) if !m.contains("sk-secret-200") && m.contains("[REDACTED]")
    ));
}
