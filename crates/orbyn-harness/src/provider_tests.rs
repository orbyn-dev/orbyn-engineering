use crate::provider::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, ProviderProfile, ProviderProtocol,
    ProviderValidationError, VerificationState, is_loopback_route, normalize_and_validate_route,
    validate_redirect_target,
};

fn sample_https_profile() -> ProviderProfile {
    ProviderProfile {
        profile_id: "openai-prod".into(),
        revision: 3,
        name: "OpenAI Production".into(),
        protocol: ProviderProtocol::OpenAiResponses,
        base_url: "HTTPS://API.OpenAI.com:443/v1/".into(),
        normalized_route: "https://api.openai.com/v1".into(),
        auth_mode: AuthMode::BearerKey,
        credential_ref: Some("openai-prod/OPENAI_API_KEY".into()),
        model_id: "gpt-5.4".into(),
        capabilities: CapabilitySnapshot {
            declared_tools: true,
            observed_tools: Some(true),
            declared_streaming: true,
            observed_streaming: Some(true),
            max_context_tokens: Some(128_000),
            version: 2,
        },
        verification: VerificationState::ToolsVerified,
        explicit_local_trust: false,
        extra_headers: std::collections::BTreeMap::new(),
    }
}

#[test]
fn normalizes_https_and_trusted_loopback_routes() {
    assert_eq!(
        normalize_and_validate_route("HTTPS://API.Example.COM:443/v1/", false).unwrap(),
        "https://api.example.com/v1"
    );
    assert_eq!(
        normalize_and_validate_route("https://api.example.com:8443/v1/", false).unwrap(),
        "https://api.example.com:8443/v1"
    );
    assert_eq!(
        normalize_and_validate_route("http://127.0.0.1:11434/v1/", true).unwrap(),
        "http://127.0.0.1:11434/v1"
    );
    assert_eq!(
        normalize_and_validate_route("http://localhost:80/v1", true).unwrap(),
        "http://localhost/v1"
    );
    assert_eq!(
        normalize_and_validate_route("http://[::1]:8080/", true).unwrap(),
        "http://[::1]:8080"
    );
    assert!(is_loopback_route("http://127.0.0.1:11434/v1"));
    assert!(is_loopback_route("http://localhost:11434"));
    assert!(is_loopback_route("http://[::1]:8080"));
    assert!(!is_loopback_route("https://api.openai.com/v1"));
}

#[test]
fn rejects_untrusted_http_and_remote_http() {
    for (url, trust) in [
        ("http://127.0.0.1:11434/v1", false),
        ("http://localhost:11434/v1", false),
        ("http://[::1]:11434/v1", false),
        ("http://api.example.com/v1", true),
        ("http://192.168.1.50:11434/v1", true),
    ] {
        assert_eq!(
            normalize_and_validate_route(url, trust),
            Err(ProviderValidationError::InsecureRemoteEndpoint)
        );
    }
}

#[test]
fn rejects_embedded_userinfo_credential_queries_and_malformed_urls() {
    assert_eq!(
        normalize_and_validate_route("https://user:super-secret@api.example.com/v1", false),
        Err(ProviderValidationError::EmbeddedUserinfo)
    );
    for (query, expected_key) in [
        ("api_key=sk-live-secret-999", "api_key"),
        ("key=sk-live-secret-999", "key"),
        ("token=sk-live-secret-999", "token"),
        ("secret=sk-live-secret-999", "secret"),
        ("access_token=sk-live-secret-999", "access_token"),
        ("API_KEY=sk-live-secret-999", "api_key"),
        ("api-key=sk-live-secret-999", "api_key"),
        ("access-token=sk-live-secret-999", "access_token"),
        ("api%5fkey=sk-live-secret-999", "api_key"),
        ("%61pi_key=sk-live-secret-999", "api_key"),
        ("foo=1;api_key=sk-live-secret-999", "api_key"),
        ("sig=sk-live-secret-999", "sig"),
        ("signature=sk-live-secret-999", "signature"),
    ] {
        let url = format!("https://api.example.com/v1?{query}");
        let err = normalize_and_validate_route(&url, false).unwrap_err();
        assert_eq!(
            err,
            ProviderValidationError::CredentialQueryParam(expected_key.to_owned())
        );
        assert!(!format!("{err} {err:?}").contains("sk-live-secret-999"));
    }
    for bad in [
        "",
        "not-a-url",
        "https://api.example.com/v1/../admin",
        "https://api.example.com/v1/./admin",
        "https://api.example.com/v1\\admin",
        "https://api.example.com/v1/%2e%2e/admin",
        "https://api.example.com/v1/%2E/admin",
        "https://api.example.com/v1/%2fadmin",
        "https://api.example.com/v1/%5Cadmin",
        "https://api.example.com/v1#frag",
    ] {
        assert_eq!(
            normalize_and_validate_route(bad, false),
            Err(ProviderValidationError::MalformedUrl),
            "expected MalformedUrl for {bad}"
        );
    }
    assert_eq!(
        normalize_and_validate_route("ftp://api.example.com/v1", false),
        Err(ProviderValidationError::DisallowedScheme("ftp".into()))
    );
}

#[test]
fn tools_verified_requires_both_tools_verified_state_and_observed_true() {
    let declared_only = CapabilitySnapshot {
        declared_tools: true,
        observed_tools: None,
        ..CapabilitySnapshot::default()
    };
    for state in [
        VerificationState::Configured,
        VerificationState::Reachable,
        VerificationState::TextVerified,
        VerificationState::ToolsVerified,
        VerificationState::Restricted,
    ] {
        assert!(!declared_only.tools_verified(state));
    }

    let observed_false = CapabilitySnapshot {
        declared_tools: true,
        observed_tools: Some(false),
        ..CapabilitySnapshot::default()
    };
    assert!(!observed_false.tools_verified(VerificationState::ToolsVerified));

    let observed_true = CapabilitySnapshot {
        declared_tools: false,
        observed_tools: Some(true),
        ..CapabilitySnapshot::default()
    };
    assert!(!observed_true.tools_verified(VerificationState::TextVerified));
    assert!(observed_true.tools_verified(VerificationState::ToolsVerified));
}

#[test]
fn admitted_plan_enforces_tools_and_rejects_redirects() {
    let profile = sample_https_profile();
    let plan = AdmittedProviderPlan::from_profile(&profile, "gpt-5.4", 2).unwrap();
    assert_eq!(plan.normalized_route, "https://api.openai.com/v1");
    assert!(plan.tools_permitted);
    assert!(plan.require_tools_supported(2).is_ok());

    assert!(validate_redirect_target(&plan, "https://api.openai.com/v1/").is_ok());
    for target in [
        "https://evil.example.com/v1",
        "http://api.openai.com/v1",
        "https://api.openai.com:8443/v1",
        "https://api.openai.com/v2",
        "/v2",
    ] {
        assert_eq!(
            validate_redirect_target(&plan, target),
            Err(ProviderValidationError::RedirectRejected)
        );
    }

    let mut unverified = profile;
    unverified.verification = VerificationState::TextVerified;
    assert_eq!(
        AdmittedProviderPlan::from_profile(&unverified, "gpt-5.4", 1).unwrap_err(),
        ProviderValidationError::ToolsNotVerified {
            profile_id: "openai-prod".into(),
        }
    );
    let text_only = AdmittedProviderPlan::from_profile(&unverified, "gpt-5.4", 0).unwrap();
    assert!(!text_only.tools_permitted);
    assert!(text_only.require_tools_supported(1).is_err());
}

#[test]
fn rejects_empty_model_and_invalid_auth_combinations() {
    let mut profile = sample_https_profile();
    assert_eq!(
        AdmittedProviderPlan::from_profile(&profile, "   ", 0),
        Err(ProviderValidationError::EmptyModelId)
    );
    profile.credential_ref = None;
    assert_eq!(
        AdmittedProviderPlan::from_profile(&profile, "gpt-5.4", 0),
        Err(ProviderValidationError::MissingCredentialRef)
    );
    profile.auth_mode = AuthMode::NoneLocalTrusted;
    profile.explicit_local_trust = true;
    assert_eq!(
        AdmittedProviderPlan::from_profile(&profile, "gpt-5.4", 0),
        Err(ProviderValidationError::UntrustedNoKeyAuth)
    );

    profile.base_url = "http://127.0.0.1:11434/v1".into();
    profile.credential_ref = Some("ollama/KEY".into());
    assert_eq!(
        AdmittedProviderPlan::from_profile(&profile, "gpt-5.4", 0),
        Err(ProviderValidationError::UnexpectedCredentialRef)
    );

    let mut padded = sample_https_profile();
    padded.credential_ref = Some("  openai-prod/OPENAI_API_KEY  ".into());
    let plan = AdmittedProviderPlan::from_profile(&padded, "gpt-5.4", 0).unwrap();
    assert_eq!(
        plan.credential_ref.as_deref(),
        Some("openai-prod/OPENAI_API_KEY")
    );
}
