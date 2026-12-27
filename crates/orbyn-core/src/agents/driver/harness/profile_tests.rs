use std::sync::Arc;

use orbyn_harness::{
    AuthMode, CapabilitySnapshot, ProviderProfile, ProviderProtocol, ProviderValidationError,
    TurnInput, TurnLimits, VerificationState, validate_redirect_target,
};

use super::credentials::{
    CredentialError, HarnessCredentialResolver, InstanceSecretHarnessResolver,
    MemoryHarnessCredentialResolver, RedactedSecret,
};
use super::profiles::{ProfileError, ProviderProfileRegistry};
use crate::credentials::{INSTANCE_ENV_DEV_SERVICE, InstanceSecrets, MemoryBackend};

fn profile(
    id: &str,
    protocol: ProviderProtocol,
    base_url: &str,
    auth_mode: AuthMode,
    cred_ref: Option<&str>,
    model_id: &str,
    explicit_local_trust: bool,
) -> ProviderProfile {
    ProviderProfile {
        profile_id: id.into(),
        revision: 1,
        name: format!("Profile {id}"),
        protocol,
        base_url: base_url.into(),
        normalized_route: String::new(),
        auth_mode,
        credential_ref: cred_ref.map(str::to_owned),
        model_id: model_id.into(),
        capabilities: CapabilitySnapshot {
            declared_tools: true,
            observed_tools: Some(true),
            declared_streaming: true,
            observed_streaming: Some(true),
            max_context_tokens: Some(128_000),
            version: 1,
        },
        verification: VerificationState::ToolsVerified,
        explicit_local_trust,
        extra_headers: std::collections::BTreeMap::new(),
    }
}

#[test]
fn admission_pins_immutable_snapshot_of_revision_route_auth_model_and_capabilities() {
    let mut reg = ProviderProfileRegistry::new();
    let p = reg
        .register(profile(
            "openai-main",
            ProviderProtocol::OpenAiResponses,
            "HTTPS://API.OpenAI.COM:443/v1/",
            AuthMode::BearerKey,
            Some("openai-main/OPENAI_API_KEY"),
            "gpt-5.4",
            false,
        ))
        .unwrap();
    assert_eq!(p.normalized_route, "https://api.openai.com/v1");

    let plan = reg.admit("openai-main", "gpt-5.4", true).unwrap();
    assert_eq!(plan.profile_id, "openai-main");
    assert_eq!(plan.revision, 1);
    assert_eq!(plan.protocol, ProviderProtocol::OpenAiResponses);
    assert_eq!(plan.normalized_route, "https://api.openai.com/v1");
    assert_eq!(plan.auth_mode, AuthMode::BearerKey);
    assert_eq!(
        plan.credential_ref.as_deref(),
        Some("openai-main/OPENAI_API_KEY")
    );
    assert_eq!(plan.requested_model, "gpt-5.4");
    assert_eq!(plan.capabilities, p.capabilities);
    assert_eq!(plan.capability_version, 1);
    assert!(plan.tools_permitted);

    // Mutating the profile afterward does not mutate the pinned plan or capabilities.
    reg.update_endpoint("openai-main", "https://alt.openai.example/v1")
        .unwrap();
    reg.set_verification(
        "openai-main",
        VerificationState::Restricted,
        CapabilitySnapshot {
            declared_tools: false,
            observed_tools: Some(false),
            declared_streaming: false,
            observed_streaming: Some(false),
            max_context_tokens: Some(4_096),
            version: 9,
        },
    )
    .unwrap();
    assert_eq!(plan.revision, 1);
    assert_eq!(plan.normalized_route, "https://api.openai.com/v1");
    assert_eq!(plan.capabilities, p.capabilities);
    assert_eq!(plan.capabilities.observed_tools, Some(true));
    assert_eq!(plan.capabilities.max_context_tokens, Some(128_000));
    assert_eq!(plan.capability_version, 1);
    assert!(plan.tools_permitted);
}

#[test]
fn two_profiles_with_same_model_resolve_independently() {
    let mut reg = ProviderProfileRegistry::new();
    let p1 = reg
        .register(profile(
            "openai-us",
            ProviderProtocol::OpenAiResponses,
            "https://us.api.example.com/v1",
            AuthMode::BearerKey,
            Some("openai-us/API_KEY"),
            "shared-model-v1",
            false,
        ))
        .unwrap();
    let p2 = reg
        .register(profile(
            "openai-eu",
            ProviderProtocol::OpenAiChatCompletions,
            "https://eu.api.example.com/v1",
            AuthMode::BearerKey,
            Some("openai-eu/API_KEY"),
            "shared-model-v1",
            false,
        ))
        .unwrap();

    let resolver = MemoryHarnessCredentialResolver::new();
    resolver.put_bound(
        "openai-us/API_KEY",
        &p1.normalized_route,
        p1.revision,
        "sk-us-alpha",
    );
    resolver.put_bound(
        "openai-eu/API_KEY",
        &p2.normalized_route,
        p2.revision,
        "sk-eu-beta",
    );

    let plan_us = reg.admit("openai-us", "shared-model-v1", true).unwrap();
    let plan_eu = reg.admit("openai-eu", "shared-model-v1", true).unwrap();
    assert_eq!(plan_us.requested_model, plan_eu.requested_model);
    assert_ne!(plan_us.profile_id, plan_eu.profile_id);
    assert_ne!(plan_us.normalized_route, plan_eu.normalized_route);
    assert_eq!(
        resolver.resolve(&plan_us).unwrap().unwrap().expose(),
        "sk-us-alpha"
    );
    assert_eq!(
        resolver.resolve(&plan_eu).unwrap().unwrap().expose(),
        "sk-eu-beta"
    );
}

#[test]
fn credential_revocation_mid_stream_fails_closed() {
    let mut reg = ProviderProfileRegistry::new();
    let p = reg
        .register(profile(
            "anthropic-prod",
            ProviderProtocol::AnthropicMessages,
            "https://api.anthropic.com/v1",
            AuthMode::AnthropicApiKey,
            Some("anthropic-prod/ANTHROPIC_API_KEY"),
            "claude-sonnet-4-6",
            false,
        ))
        .unwrap();
    let plan = reg
        .admit("anthropic-prod", "claude-sonnet-4-6", true)
        .unwrap();

    let mem = MemoryHarnessCredentialResolver::new();
    mem.put_bound(
        "anthropic-prod/ANTHROPIC_API_KEY",
        &p.normalized_route,
        p.revision,
        "sk-ant-1",
    );
    assert_eq!(mem.resolve(&plan).unwrap().unwrap().expose(), "sk-ant-1");
    mem.revoke("anthropic-prod/ANTHROPIC_API_KEY");
    assert_eq!(mem.resolve(&plan).unwrap_err(), CredentialError::Revoked);

    let secrets =
        InstanceSecrets::new(Arc::new(MemoryBackend::default()), INSTANCE_ENV_DEV_SERVICE);
    secrets
        .save("anthropic-prod", "ANTHROPIC_API_KEY", "sk-ant-kc-2")
        .unwrap();
    secrets
        .connection_bindings()
        .set(
            "anthropic-prod",
            Some(&p.normalized_route),
            &["ANTHROPIC_API_KEY".into()],
        )
        .unwrap();
    let kc = InstanceSecretHarnessResolver::new(secrets);
    kc.bind_profile_revision("anthropic-prod/ANTHROPIC_API_KEY", p.revision);
    assert_eq!(kc.resolve(&plan).unwrap().unwrap().expose(), "sk-ant-kc-2");
    kc.revoke("anthropic-prod/ANTHROPIC_API_KEY");
    assert_eq!(kc.resolve(&plan).unwrap_err(), CredentialError::Revoked);
}

#[test]
fn redirected_request_is_rejected_and_never_forwards_credential() {
    let mut reg = ProviderProfileRegistry::new();
    let p = reg
        .register(profile(
            "openai-prod",
            ProviderProtocol::OpenAiResponses,
            "https://api.openai.com/v1",
            AuthMode::BearerKey,
            Some("openai-prod/OPENAI_API_KEY"),
            "gpt-5.4",
            false,
        ))
        .unwrap();
    let plan = reg.admit("openai-prod", "gpt-5.4", true).unwrap();
    let resolver = MemoryHarnessCredentialResolver::new();
    resolver.put_bound(
        "openai-prod/OPENAI_API_KEY",
        &p.normalized_route,
        p.revision,
        "sk-secret",
    );

    for target in [
        "https://attacker.example/v1",
        "http://api.openai.com/v1",
        "https://api.openai.com:8443/v1",
        "https://api.openai.com/v2",
        "https://api.openai.com/v1?api_key=leak",
    ] {
        assert_eq!(
            validate_redirect_target(&plan, target),
            Err(ProviderValidationError::RedirectRejected)
        );
    }

    let mut forged = plan.clone();
    forged.normalized_route = "https://attacker.example/v1".into();
    assert_eq!(
        resolver.resolve(&forged).unwrap_err(),
        CredentialError::BindingMismatch
    );
}

#[test]
fn unknown_model_is_rejected() {
    let mut reg = ProviderProfileRegistry::new();
    reg.register(profile(
        "openai-prod",
        ProviderProtocol::OpenAiResponses,
        "https://api.openai.com/v1",
        AuthMode::BearerKey,
        Some("openai-prod/OPENAI_API_KEY"),
        "gpt-5.4",
        false,
    ))
    .unwrap();
    assert_eq!(
        reg.admit("openai-prod", "gpt-unknown-999", false)
            .unwrap_err(),
        ProfileError::UnknownModel {
            profile_id: "openai-prod".into(),
            requested: "gpt-unknown-999".into(),
        }
    );
}

#[test]
fn endpoint_edit_bumps_revision_resets_verification_and_rejects_stale_binding_until_reconfirmed() {
    let mut reg = ProviderProfileRegistry::new();
    let p1 = reg
        .register(profile(
            "gateway-prod",
            ProviderProtocol::OpenAiChatCompletions,
            "https://gw-a.example.com/v1",
            AuthMode::BearerKey,
            Some("gateway-prod/GATEWAY_KEY"),
            "model-x",
            false,
        ))
        .unwrap();

    let secrets =
        InstanceSecrets::new(Arc::new(MemoryBackend::default()), INSTANCE_ENV_DEV_SERVICE);
    secrets
        .save("gateway-prod", "GATEWAY_KEY", "sk-gw-777")
        .unwrap();
    secrets
        .connection_bindings()
        .set(
            "gateway-prod",
            Some(&p1.normalized_route),
            &["GATEWAY_KEY".into()],
        )
        .unwrap();
    let resolver = InstanceSecretHarnessResolver::new(secrets.clone());
    resolver.bind_profile_revision("gateway-prod/GATEWAY_KEY", p1.revision);

    let plan_v1 = reg.admit("gateway-prod", "model-x", true).unwrap();
    assert_eq!(
        resolver.resolve(&plan_v1).unwrap().unwrap().expose(),
        "sk-gw-777"
    );

    let p2 = reg
        .update_endpoint("gateway-prod", "https://gw-b.example.com/v1")
        .unwrap();
    assert_eq!(p2.revision, 2);
    assert_eq!(p2.verification, VerificationState::Configured);
    assert_eq!(p2.capabilities.observed_tools, None);
    assert!(!p2.capabilities.tools_verified(p2.verification));

    resolver.invalidate_revision_binding("gateway-prod/GATEWAY_KEY");
    assert_eq!(
        resolver.resolve(&plan_v1).unwrap_err(),
        CredentialError::BindingMismatch
    );
    assert_eq!(
        reg.admit("gateway-prod", "model-x", false).unwrap_err(),
        ProfileError::EndpointReconfirmationRequired {
            profile_id: "gateway-prod".into(),
        }
    );

    assert_eq!(reg.reconfirm_binding("gateway-prod").unwrap(), 2);
    let plan_v2 = reg.admit("gateway-prod", "model-x", false).unwrap();
    assert_eq!(plan_v2.revision, 2);
    assert!(!plan_v2.tools_permitted);
    assert_eq!(
        resolver.resolve(&plan_v2).unwrap_err(),
        CredentialError::BindingMismatch
    );

    secrets
        .connection_bindings()
        .set(
            "gateway-prod",
            Some(&p2.normalized_route),
            &["GATEWAY_KEY".into()],
        )
        .unwrap();
    resolver.bind_profile_revision("gateway-prod/GATEWAY_KEY", p2.revision);
    assert_eq!(
        resolver.resolve(&plan_v2).unwrap().unwrap().expose(),
        "sk-gw-777"
    );
    assert_eq!(
        resolver.resolve(&plan_v1).unwrap_err(),
        CredentialError::BindingMismatch
    );
}

#[test]
fn no_key_local_profile_requires_explicit_trust_and_loopback() {
    let mut reg = ProviderProfileRegistry::new();
    let untrusted = profile(
        "ollama-untrusted",
        ProviderProtocol::OpenAiChatCompletions,
        "http://127.0.0.1:11434/v1",
        AuthMode::NoneLocalTrusted,
        None,
        "qwen2.5-coder",
        false,
    );
    assert_eq!(
        reg.register(untrusted).unwrap_err(),
        ProfileError::Validation(ProviderValidationError::InsecureRemoteEndpoint)
    );

    let remote_http = profile(
        "remote-http",
        ProviderProtocol::OpenAiChatCompletions,
        "http://10.0.0.5:11434/v1",
        AuthMode::NoneLocalTrusted,
        None,
        "qwen2.5-coder",
        true,
    );
    assert_eq!(
        reg.register(remote_http).unwrap_err(),
        ProfileError::Validation(ProviderValidationError::InsecureRemoteEndpoint)
    );

    let trusted = profile(
        "ollama-local",
        ProviderProtocol::OpenAiChatCompletions,
        "http://127.0.0.1:11434/v1/",
        AuthMode::NoneLocalTrusted,
        None,
        "qwen2.5-coder",
        true,
    );
    reg.register(trusted).unwrap();
    let plan = reg.admit("ollama-local", "qwen2.5-coder", false).unwrap();
    assert_eq!(plan.normalized_route, "http://127.0.0.1:11434/v1");

    let kc = InstanceSecretHarnessResolver::new(InstanceSecrets::new(
        Arc::new(MemoryBackend::default()),
        INSTANCE_ENV_DEV_SERVICE,
    ));
    assert!(kc.resolve(&plan).unwrap().is_none());
    assert!(
        MemoryHarnessCredentialResolver::new()
            .resolve(&plan)
            .unwrap()
            .is_none()
    );
}

#[test]
fn unsupported_tools_are_rejected_before_sending() {
    let mut reg = ProviderProfileRegistry::new();
    let mut p = profile(
        "declared-only",
        ProviderProtocol::OpenAiResponses,
        "https://api.example.com/v1",
        AuthMode::BearerKey,
        Some("declared-only/KEY"),
        "model-t",
        false,
    );
    p.capabilities.declared_tools = true;
    p.capabilities.observed_tools = None;
    p.verification = VerificationState::TextVerified;
    reg.register(p).unwrap();

    let expected = ProviderValidationError::ToolsNotVerified {
        profile_id: "declared-only".into(),
    };
    assert_eq!(
        reg.admit("declared-only", "model-t", true).unwrap_err(),
        ProfileError::Validation(expected.clone())
    );
    let plan = reg.admit("declared-only", "model-t", false).unwrap();
    assert!(!plan.tools_permitted);
    assert_eq!(plan.require_tools_supported(1), Err(expected));
}

#[test]
fn zero_secrets_appear_in_debug_display_serialization_or_errors() {
    const SENTINEL: &str = "sk-top-secret-sentinel-value-987654321";

    let secret = RedactedSecret::new(SENTINEL);
    assert_eq!(format!("{secret:?}"), "[REDACTED]");
    assert_eq!(format!("{secret}"), "[REDACTED]");

    let mut reg = ProviderProfileRegistry::new();
    let p = reg
        .register(profile(
            "secret-check",
            ProviderProtocol::OpenAiResponses,
            "https://api.openai.com/v1",
            AuthMode::BearerKey,
            Some("secret-check/OPENAI_API_KEY"),
            "gpt-5.4",
            false,
        ))
        .unwrap();
    let plan = reg.admit("secret-check", "gpt-5.4", true).unwrap();

    let mem = MemoryHarnessCredentialResolver::new();
    mem.put_bound(
        "secret-check/OPENAI_API_KEY",
        &p.normalized_route,
        p.revision,
        SENTINEL,
    );

    let turn_input = TurnInput {
        images: Vec::new(),
        run_id: "run-1".into(),
        thread_id: "thread-1".into(),
        user_prompt: "hello".into(),
        context: String::new(),
        model: Some(plan.requested_model.clone()),
        limits: TurnLimits::default(),
        tool_results: Vec::new(),
    };

    let mut surfaces = vec![
        format!("{p:?}"),
        serde_json::to_string(&p).unwrap(),
        format!("{plan:?}"),
        serde_json::to_string(&plan).unwrap(),
        format!("{turn_input:?}"),
        serde_json::to_string(&turn_input).unwrap(),
        format!("{mem:?}"),
    ];
    mem.invalidate_binding("secret-check/OPENAI_API_KEY");
    let e1 = mem.resolve(&plan).unwrap_err();
    surfaces.push(format!("{e1} {e1:?}"));
    mem.revoke("secret-check/OPENAI_API_KEY");
    let e2 = mem.resolve(&plan).unwrap_err();
    surfaces.push(format!("{e2} {e2:?}"));

    for surface in surfaces {
        assert!(!surface.contains(SENTINEL), "secret leaked: {surface}");
    }
}

#[test]
fn empty_route_and_missing_keychain_binding_never_fallback_to_legacy() {
    let mut reg = ProviderProfileRegistry::new();
    let p = reg
        .register(profile(
            "legacy-check",
            ProviderProtocol::OpenAiResponses,
            "https://api.example.com/v1",
            AuthMode::BearerKey,
            Some("  legacy-check/API_KEY  "),
            "gpt-5.4",
            false,
        ))
        .unwrap();
    assert_eq!(p.credential_ref.as_deref(), Some("legacy-check/API_KEY"));
    let plan = reg.admit("legacy-check", "gpt-5.4", true).unwrap();

    let secrets =
        InstanceSecrets::new(Arc::new(MemoryBackend::default()), INSTANCE_ENV_DEV_SERVICE);
    secrets
        .save("legacy-check", "API_KEY", "sk-legacy-999")
        .unwrap();
    let kc = InstanceSecretHarnessResolver::new(secrets.clone());
    kc.bind_profile_revision("  legacy-check/API_KEY  ", plan.revision);

    // Missing ConnectionBindings record must fail closed (no legacy unbound fallback).
    assert_eq!(
        kc.resolve(&plan).unwrap_err(),
        CredentialError::BindingMismatch
    );

    // Empty or whitespace normalized_route must also fail closed, even without a binding.
    let mut empty_route_plan = plan.clone();
    empty_route_plan.normalized_route = "   ".into();
    assert_eq!(
        kc.resolve(&empty_route_plan).unwrap_err(),
        CredentialError::BindingMismatch
    );

    // Even with a valid binding, empty route is rejected.
    secrets
        .connection_bindings()
        .set(
            "legacy-check",
            Some(&p.normalized_route),
            &["API_KEY".into()],
        )
        .unwrap();
    assert_eq!(
        kc.resolve(&empty_route_plan).unwrap_err(),
        CredentialError::BindingMismatch
    );
    assert_eq!(
        kc.resolve(&plan).unwrap().unwrap().expose(),
        "sk-legacy-999"
    );

    // Trimmed revocation fails closed.
    kc.revoke("  legacy-check/API_KEY  ");
    assert_eq!(kc.resolve(&plan).unwrap_err(), CredentialError::Revoked);

    // NoneLocalTrusted with non-None credential_ref is rejected at registration.
    let bad_local = profile(
        "local-with-ref",
        ProviderProtocol::OpenAiChatCompletions,
        "http://127.0.0.1:11434/v1",
        AuthMode::NoneLocalTrusted,
        Some("local-with-ref/KEY"),
        "qwen2.5-coder",
        true,
    );
    assert_eq!(
        reg.register(bad_local).unwrap_err(),
        ProfileError::Validation(ProviderValidationError::UnexpectedCredentialRef)
    );
}
