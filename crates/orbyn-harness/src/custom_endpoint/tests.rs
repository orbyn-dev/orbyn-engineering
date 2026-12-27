use std::collections::BTreeMap;

use crate::custom_endpoint::{
    CapabilitySupport, CustomEndpointCapabilities, CustomEndpointError, CustomEndpointSpec,
    EndpointUrlMode, resolve_custom_endpoint, validate_extra_headers,
};
use crate::provider::{
    AdmittedProviderPlan, AuthMode, ProviderProtocol, ProviderProtocol::*, ProviderValidationError,
    VerificationState,
};

fn base_spec(protocol: ProviderProtocol, endpoint_url: &str) -> CustomEndpointSpec {
    let auth_mode = match protocol {
        AnthropicMessages => AuthMode::AnthropicApiKey,
        _ => AuthMode::BearerKey,
    };
    CustomEndpointSpec {
        profile_id: "custom-gw".into(),
        name: "Custom Gateway".into(),
        protocol,
        url_mode: EndpointUrlMode::BaseUrl,
        endpoint_url: endpoint_url.into(),
        auth_mode,
        credential_ref: Some("inst-1/API_KEY".into()),
        model_id: "my-custom-alias".into(),
        explicit_local_trust: false,
        extra_headers: BTreeMap::new(),
    }
}

#[test]
fn base_url_preserves_prefix_and_avoids_duplicate_v1_for_all_protocols() {
    let gw = "https://gw.example.com";
    for (protocol, pfx, suffix) in [
        (OpenAiChatCompletions, "/proxy/openai", "/chat/completions"),
        (
            OpenAiChatCompletions,
            "/proxy/openai/v1/",
            "/chat/completions",
        ),
        (OpenAiResponses, "/proxy/openai", "/responses"),
        (OpenAiResponses, "/proxy/openai/v1", "/responses"),
        (AnthropicMessages, "/proxy/anthropic", "/messages"),
        (AnthropicMessages, "/proxy/anthropic/v1", "/messages"),
    ] {
        let base_pfx = pfx.trim_end_matches('/').trim_end_matches("/v1");
        let exp_final = format!("{gw}{base_pfx}/v1{suffix}");
        let exp_models = format!("{gw}{base_pfx}/v1/models");
        let (profile, preview) =
            resolve_custom_endpoint(&base_spec(protocol, &format!("{gw}{pfx}"))).expect("resolve");
        assert_eq!(preview.final_request_url, exp_final);
        assert_eq!(
            preview.models_probe_url.as_deref(),
            Some(exp_models.as_str())
        );
        assert!(!preview.final_request_url.contains("/v1/v1"));
        assert_eq!(profile.normalized_route, exp_final);
        assert_eq!(profile.verification, VerificationState::Configured);
        assert!(!preview.is_loopback && preview.is_gateway_recipient);
        assert_eq!(preview.data_recipient_host, "gw.example.com");
        assert!(!preview.warnings.is_empty());
    }

    let q_spec = base_spec(
        OpenAiChatCompletions,
        "https://gw.example.com/openai/v1/chat/completions?api-version=2024-10-21",
    );
    let (_, qp) = resolve_custom_endpoint(&q_spec).expect("resolve");
    assert_eq!(
        qp.final_request_url,
        "https://gw.example.com/openai/v1/chat/completions?api-version=2024-10-21"
    );
    assert_eq!(
        qp.models_probe_url.as_deref(),
        Some("https://gw.example.com/openai/v1/models?api-version=2024-10-21")
    );
}

#[test]
fn full_route_mode_and_first_party_host_classification() {
    let mut full = base_spec(
        ProviderProtocol::AnthropicMessages,
        "https://gw.example.com/custom/claude-route",
    );
    full.url_mode = EndpointUrlMode::FullRoute;
    full.auth_mode = AuthMode::BearerKey;
    let (profile, preview) = resolve_custom_endpoint(&full).expect("resolve");
    assert_eq!(
        preview.final_request_url,
        "https://gw.example.com/custom/claude-route"
    );
    assert_eq!(profile.normalized_route, preview.final_request_url);
    assert_eq!(preview.models_probe_url, None);
    assert_eq!(
        preview.capabilities.model_listing,
        CapabilitySupport::Unsupported
    );
    assert!(preview.warnings.iter().any(|w| w.contains("Full-route")));

    let (_, oa) = resolve_custom_endpoint(&base_spec(
        ProviderProtocol::OpenAiResponses,
        "https://api.openai.com/v1",
    ))
    .expect("resolve");
    assert!(!oa.is_gateway_recipient && oa.data_recipient_host == "api.openai.com");
    assert!(oa.warnings.is_empty());

    let (_, an) = resolve_custom_endpoint(&base_spec(
        ProviderProtocol::AnthropicMessages,
        "https://api.anthropic.com",
    ))
    .expect("resolve");
    assert!(!an.is_gateway_recipient && an.data_recipient_host == "api.anthropic.com");
    assert_eq!(
        an.final_request_url,
        "https://api.anthropic.com/v1/messages"
    );
}

#[test]
fn rejects_unsafe_destinations_traversal_and_auth_mismatches() {
    let bad_urls = [
        "http://gw.example.com/v1",
        "https://user:pass@gw.example.com/v1",
        "https://gw.example.com/v1?api_key=sk-secret",
        "https://gw.example.com/v1?token=abc",
        "https://gw.example.com/v1/../admin",
        "https://gw.example.com/v1/./chat",
        "https://gw.example.com/v1/%2e%2e/admin",
        "https://gw.example.com/v1/%2fadmin",
        "https://gw.example.com/v1/%5cadmin",
        "https://gw.example.com/v1\\admin",
        "file:///etc/passwd",
    ];
    for url in bad_urls {
        let spec = base_spec(ProviderProtocol::OpenAiChatCompletions, url);
        assert!(matches!(
            resolve_custom_endpoint(&spec),
            Err(CustomEndpointError::Validation(_))
        ));
    }

    let mut loopback = base_spec(
        ProviderProtocol::OpenAiChatCompletions,
        "http://127.0.0.1:8080/proxy",
    );
    assert_eq!(
        resolve_custom_endpoint(&loopback),
        Err(ProviderValidationError::InsecureRemoteEndpoint.into())
    );
    loopback.explicit_local_trust = true;
    loopback.auth_mode = AuthMode::NoneLocalTrusted;
    loopback.credential_ref = None;
    let (_, lp) = resolve_custom_endpoint(&loopback).expect("trusted loopback");
    assert!(lp.is_loopback && !lp.is_gateway_recipient);
    assert_eq!(
        lp.final_request_url,
        "http://127.0.0.1:8080/proxy/v1/chat/completions"
    );

    let mut bad_auth = base_spec(
        ProviderProtocol::OpenAiResponses,
        "https://gw.example.com/openai",
    );
    bad_auth.auth_mode = AuthMode::AnthropicApiKey;
    assert_eq!(
        resolve_custom_endpoint(&bad_auth),
        Err(CustomEndpointError::IncompatibleAuthMode {
            protocol: ProviderProtocol::OpenAiResponses,
            auth_mode: AuthMode::AnthropicApiKey,
        })
    );
}

#[test]
fn rejects_arbitrary_auth_headers_and_crlf_injection() {
    for header in [
        "Authorization",
        "X-API-Key",
        "Proxy-Authorization",
        "Cookie",
        "Host",
        "X-Forwarded-For",
        "X-Forwarded-Host",
        "X-Custom-Token",
        "X-Gateway-Secret",
        "X-Auth-User",
        "X-My-Key",
        "X-Bearer-Header",
        "Content-Type",
        "Accept",
        "Anthropic-Version",
    ] {
        let headers = BTreeMap::from([(header.to_owned(), "val".to_owned())]);
        assert!(matches!(
            validate_extra_headers(&headers),
            Err(CustomEndpointError::ForbiddenHeader(_))
        ));
    }

    let crlf = BTreeMap::from([("X-Tenant".into(), "a\r\nX-Injected: evil".into())]);
    let err = validate_extra_headers(&crlf).expect_err("reject CRLF");
    assert_eq!(
        err,
        CustomEndpointError::InvalidHeaderValue {
            header: "x-tenant".into()
        }
    );
    assert!(!err.to_string().contains("evil"));

    let non_ascii = BTreeMap::from([("X-Tenant".into(), "caf\u{00e9}".into())]);
    assert_eq!(
        validate_extra_headers(&non_ascii),
        Err(CustomEndpointError::InvalidHeaderValue {
            header: "x-tenant".into()
        })
    );

    let dup = BTreeMap::from([
        ("X-Tenant".into(), "a".into()),
        ("x-tenant".into(), "b".into()),
    ]);
    assert_eq!(
        validate_extra_headers(&dup),
        Err(CustomEndpointError::DuplicateHeaderName("x-tenant".into()))
    );

    let ok = BTreeMap::from([("X-Tenant-Id".into(), " acme ".into())]);
    let validated = validate_extra_headers(&ok).expect("safe headers");
    assert_eq!(
        validated.get("x-tenant-id").map(String::as_str),
        Some("acme")
    );
}

#[test]
fn capability_matrix_allows_text_verified_without_enabling_tools() {
    let spec = base_spec(
        ProviderProtocol::OpenAiChatCompletions,
        "https://gw.example.com/openai",
    );
    let (mut profile, preview) = resolve_custom_endpoint(&spec).expect("resolve");
    assert!(!preview.capabilities.tools_verified());

    let caps = CustomEndpointCapabilities {
        streaming: CapabilitySupport::Verified,
        tools: CapabilitySupport::Unverified,
        model_listing: CapabilitySupport::Unsupported,
    };
    profile.verification = VerificationState::TextVerified;
    profile.capabilities = caps.to_snapshot(Some(128_000));

    let plan = AdmittedProviderPlan::from_profile(&profile, &profile.model_id, 0)
        .expect("text-only admitted");
    assert!(!plan.tools_permitted);
    assert_eq!(
        AdmittedProviderPlan::from_profile(&profile, &profile.model_id, 1),
        Err(ProviderValidationError::ToolsNotVerified {
            profile_id: "custom-gw".into()
        })
    );
}

#[test]
fn versioned_prefixes_like_gemini_v1beta_openai_resolve_without_doubling_v1() {
    for (url, expected_final, expected_models) in [
        (
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
            "https://generativelanguage.googleapis.com/v1beta/openai/models",
        ),
        (
            "https://generativelanguage.googleapis.com/v1beta/openai/",
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
            "https://generativelanguage.googleapis.com/v1beta/openai/models",
        ),
        (
            "https://generativelanguage.googleapis.com/v1alpha/openai",
            "https://generativelanguage.googleapis.com/v1alpha/openai/chat/completions",
            "https://generativelanguage.googleapis.com/v1alpha/openai/models",
        ),
        (
            "https://gw.example.com/v1beta",
            "https://gw.example.com/v1beta/chat/completions",
            "https://gw.example.com/v1beta/models",
        ),
        (
            "https://openrouter.ai/api/v1",
            "https://openrouter.ai/api/v1/chat/completions",
            "https://openrouter.ai/api/v1/models",
        ),
    ] {
        let spec = base_spec(ProviderProtocol::OpenAiChatCompletions, url);
        let (profile, preview) = resolve_custom_endpoint(&spec).expect(url);
        assert_eq!(preview.final_request_url, expected_final, "{url}");
        assert_eq!(
            preview.models_probe_url.as_deref(),
            Some(expected_models),
            "{url}"
        );
        assert_eq!(profile.normalized_route, expected_final, "{url}");
        assert!(!preview.final_request_url.contains("/openai/v1/"), "{url}");
    }
}

#[test]
fn extra_headers_carry_onto_admitted_plan_and_strip_forbidden_headers_defensively() {
    let mut spec = base_spec(
        ProviderProtocol::OpenAiChatCompletions,
        "https://openrouter.ai/api/v1",
    );
    spec.extra_headers
        .insert("HTTP-Referer".into(), "https://orbyn.dev".into());
    spec.extra_headers.insert("X-Title".into(), "Orbyn".into());
    let (mut profile, _) = resolve_custom_endpoint(&spec).expect("resolve");
    assert_eq!(
        profile
            .extra_headers
            .get("http-referer")
            .map(String::as_str),
        Some("https://orbyn.dev")
    );
    assert_eq!(
        profile.extra_headers.get("x-title").map(String::as_str),
        Some("Orbyn")
    );
    // Even if a caller mutates ProviderProfile manually to smuggle an auth header,
    // AdmittedProviderPlan::from_profile strips it defensively.
    profile
        .extra_headers
        .insert("Authorization".into(), "Bearer smuggled".into());
    profile
        .extra_headers
        .insert("X-API-Key".into(), "smuggled".into());
    let plan = AdmittedProviderPlan::from_profile(&profile, &profile.model_id, 0).expect("plan");
    assert_eq!(
        plan.extra_headers.get("http-referer").map(String::as_str),
        Some("https://orbyn.dev")
    );
    assert_eq!(
        plan.extra_headers.get("x-title").map(String::as_str),
        Some("Orbyn")
    );
    assert!(!plan.extra_headers.contains_key("authorization"));
    assert!(!plan.extra_headers.contains_key("x-api-key"));
}

#[test]
fn deepseek_responses_uses_root_only_for_the_official_base() {
    for (base, suffix) in [
        ("https://api.deepseek.com", "/responses"),
        ("https://api.deepseek.com.example", "/v1/responses"),
        ("https://api.deepseek.com/v1", "/responses"),
    ] {
        let (_, preview) = resolve_custom_endpoint(&base_spec(OpenAiResponses, base)).unwrap();
        assert_eq!(preview.final_request_url, format!("{base}{suffix}"));
    }
}

#[test]
fn deepseek_messages_only_rewrites_the_official_base_root() {
    for (base, target, discovery) in [
        (
            "https://api.deepseek.com/",
            "https://api.deepseek.com/anthropic/v1/messages",
            "https://api.deepseek.com/models",
        ),
        (
            "https://api.deepseek.com.example",
            "https://api.deepseek.com.example/v1/messages",
            "https://api.deepseek.com.example/v1/models",
        ),
        (
            "https://api.deepseek.com/custom",
            "https://api.deepseek.com/custom/v1/messages",
            "https://api.deepseek.com/custom/v1/models",
        ),
    ] {
        let (profile, preview) =
            resolve_custom_endpoint(&base_spec(AnthropicMessages, base)).unwrap();
        assert_eq!(profile.normalized_route, target);
        assert_eq!(preview.final_request_url, target);
        assert_eq!(preview.models_probe_url.as_deref(), Some(discovery));
    }
    let mut full = base_spec(AnthropicMessages, "https://api.deepseek.com/v1/messages");
    full.url_mode = EndpointUrlMode::FullRoute;
    let (_, preview) = resolve_custom_endpoint(&full).unwrap();
    assert_eq!(preview.final_request_url, full.endpoint_url);
    assert_eq!(preview.models_probe_url, None);
}
