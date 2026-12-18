use super::*;
use orbyn_contracts::{AuthState, EngineCapabilities, PermissionMode};
use serde_json::json;

fn status(id: &str, tier: &str, instance_of: Option<&str>) -> EngineStatus {
    let capabilities = EngineCapabilities {
        streaming: true,
        approvals: true,
        resume: true,
        mcp: true,
        sandbox: false,
        managed: true,
        skill_delivery: Vec::new(),
        permission_modes: PermissionMode::ALL.to_vec(),
        ..Default::default()
    };
    serde_json::from_value(json!({
        "id": id, "name": id, "tier": tier, "capabilities": capabilities,
        "installed": false, "path": null, "version": null, "auth": AuthState::Unknown,
        "installer": "unknown", "latest": null, "support": "unknown",
        "compatibility": null, "update_command": null, "manual_hint": null,
        "sign_in_command": null, "updating": false, "problem": null,
        "instance_of": instance_of,
    }))
    .unwrap()
}

fn entry<'a>(matrix: &'a EngineControlMatrix, engine: &str) -> &'a EngineControlMatrixEntry {
    matrix
        .entries
        .iter()
        .find(|entry| entry.engine == engine)
        .unwrap_or_else(|| panic!("missing matrix row for {engine}"))
}

#[test]
fn every_known_engine_has_a_row_and_only_evidence_backs_a_version_claim() {
    let matrix = capability_matrix(&[]);
    for known in KNOWN_ENGINES {
        let row = entry(&matrix, known.id);
        assert!(
            row.unverified == row.tested_version.is_none(),
            "{} truthfulness",
            known.id
        );
        assert!(
            !row.missing.is_empty() || row.service_tier.is_some() || !row.unverified,
            "{} must declare what it lacks or carry evidence",
            known.id
        );
    }
    let claude = entry(&matrix, "claude");
    assert_eq!(claude.tested_version.as_deref(), Some("2.1.351"));
    assert!(!claude.unverified);
    let codex = entry(&matrix, "codex");
    assert_eq!(codex.tested_version.as_deref(), Some("0.178.0"));
    assert!(!codex.unverified);
    let opencode = entry(&matrix, "opencode");
    assert_eq!(opencode.tested_version.as_deref(), Some("2.5.1"));
    assert!(!opencode.unverified);
    let antigravity = entry(&matrix, "antigravity");
    assert_eq!(antigravity.tested_version.as_deref(), Some("1.5.31"));
    assert!(!antigravity.unverified);
    let deepseek = entry(&matrix, "deepseek");
    assert_eq!(deepseek.tested_version.as_deref(), Some("0.3.0-rc.4"));
    assert_eq!(
        deepseek.tested_version.as_deref(),
        Some(crate::agents::deepseek::runtime::UPSTREAM_VERSION),
        "the DeepSeek baseline must track the bundled candidate pin; refresh it with the pin"
    );
    assert!(!deepseek.unverified);
    for engine in [
        "gemini", "copilot", "cursor", "kiro", "muse", "fx", "cline", "pi",
    ] {
        let row = entry(&matrix, engine);
        assert_eq!(
            row.tested_version, None,
            "{engine} has no recorded tested version"
        );
        assert!(row.unverified, "{engine} claims no version evidence");
    }
}

#[test]
fn unknown_adapters_get_a_truthful_limited_row_that_claims_nothing() {
    let matrix = capability_matrix(&[
        status("mystery-acp", "acp", None),
        status("mystery-native", "native", None),
    ]);
    // Both an unknown ACP adapter and an unknown native engine claim no controls: no
    // reasoning shape, no service tier, no readback and no billing mode.
    for id in ["mystery-acp", "mystery-native"] {
        let row = entry(&matrix, id);
        assert!(row.unverified, "{id}");
        assert_eq!(row.tested_version, None, "{id}");
        assert_eq!(row.billing, BillingMode::Unknown, "{id}");
        assert_eq!(
            row.reasoning.kind,
            ReasoningControlKind::None,
            "{id} must claim no reasoning control"
        );
        assert!(row.reasoning.values.is_empty(), "{id} hard-codes no values");
        assert_eq!(row.service_tier, None, "{id}");
        assert_eq!(row.readback, ReadbackSupport::None, "{id}");
        assert!(row.missing.contains(&"reasoning".to_owned()), "{id}");
        assert!(row.missing.contains(&"service_tier".to_owned()), "{id}");
        assert!(row.missing.contains(&"model_readback".to_owned()), "{id}");
    }
}

#[test]
fn tested_version_is_an_adapter_baseline_not_a_connection_or_generation_claim() {
    // The matrix receives statuses with no installed version and no backend generation; two
    // connections of the same family inherit the same adapter baseline, and a family without
    // probe evidence stays unverified no matter how many live connections exist.
    let matrix = capability_matrix(&[
        status("work-opencode-a", "acp", Some("opencode")),
        status("work-opencode-b", "acp", Some("opencode")),
        status("work-claude-a", "acp", Some("claude")),
        status("work-pi-a", "acp", Some("pi")),
    ]);
    for id in ["work-opencode-a", "work-opencode-b"] {
        let row = entry(&matrix, id);
        assert_eq!(row.tested_version.as_deref(), Some("2.5.1"), "{id}");
        assert!(!row.unverified, "{id}");
    }
    let claude = entry(&matrix, "work-claude-a");
    assert_eq!(claude.tested_version.as_deref(), Some("2.1.351"));
    assert!(!claude.unverified);
    let pi = entry(&matrix, "work-pi-a");
    assert_eq!(pi.tested_version, None);
    assert!(pi.unverified);
}

#[test]
fn reasoning_shapes_are_distinct_and_service_tier_is_separate() {
    let codex = declaration("codex", Some(EngineTier::Native));
    assert_eq!(codex.reasoning.kind, ReasoningControlKind::Enumeration);
    assert_eq!(codex.reasoning.option_id.as_deref(), Some("effort"));
    let tier = codex
        .service_tier
        .expect("Codex service tier is its own control");
    assert_eq!(tier.option_id.as_deref(), Some("service_tier"));
    assert_eq!(tier.default.as_deref(), Some("default"));
    assert_eq!(codex.readback, ReadbackSupport::Confirmed);

    let opencode = declaration("opencode", Some(EngineTier::Acp));
    assert_eq!(opencode.reasoning.kind, ReasoningControlKind::NamedVariant);
    assert!(
        opencode.reasoning.values.is_empty(),
        "user-defined variants are discovered, not hard-coded"
    );

    let pi = declaration("pi", Some(EngineTier::Acp));
    let ids: Vec<&str> = pi
        .reasoning
        .values
        .iter()
        .map(|value| value.id.as_str())
        .collect();
    assert_eq!(
        ids,
        ["off", "minimal", "low", "medium", "high", "xhigh", "max"]
    );

    let claude = declaration("claude", Some(EngineTier::Native));
    let effort: Vec<&str> = claude
        .reasoning
        .values
        .iter()
        .map(|value| value.id.as_str())
        .collect();
    assert!(
        effort.contains(&"ultracode"),
        "ultracode is a native effort value"
    );
    assert!(
        !effort.contains(&"ultrathink"),
        "ultrathink is prompt text, not an effort setting"
    );
    assert_eq!(claude.readback, ReadbackSupport::Unconfirmed);
}

#[test]
fn live_registry_instances_keep_their_own_row_and_inherit_family_controls() {
    let matrix = capability_matrix(&[
        status("work-claude", "acp", Some("claude")),
        status("unregistered-instance", "acp", Some("muse")),
    ]);
    let work = entry(&matrix, "work-claude");
    assert_eq!(work.tested_version.as_deref(), Some("2.1.351"));
    assert_eq!(work.reasoning.kind, ReasoningControlKind::Enumeration);
    assert!(work.reasoning.values.iter().any(|value| value.id == "max"));
    let muse = entry(&matrix, "unregistered-instance");
    assert_eq!(muse.tested_version, None);
    assert!(muse.unverified);
    assert_eq!(muse.reasoning.option_id.as_deref(), Some("effort"));
}

#[test]
fn generic_acp_grok_build_and_pi_declarations_match_adapter_truth() {
    for engine in ["gemini", "copilot", "grok", "kimi", "droid"] {
        let row = declaration(engine, Some(EngineTier::Acp));
        assert_eq!(
            row.readback,
            ReadbackSupport::Unconfirmed,
            "{engine} must not claim confirmed readback without adapter verification"
        );
        assert!(
            row.missing.contains(&"service_tier".to_owned()),
            "{engine} must declare service_tier as missing"
        );
        assert!(row.unverified, "{engine}");
    }

    let cursor = declaration("cursor", Some(EngineTier::Acp));
    let grok_build = declaration("grok-build", Some(EngineTier::Acp));
    assert_eq!(grok_build.engine, "grok-build");
    assert_eq!(grok_build.reasoning, cursor.reasoning);
    assert_eq!(grok_build.readback, cursor.readback);
    assert_eq!(grok_build.missing, cursor.missing);

    let pi = declaration("pi", Some(EngineTier::Acp));
    let tier = pi
        .service_tier
        .expect("Pi supports service_tier via setServiceTier / orbyn-service-tier");
    assert_eq!(tier.option_id.as_deref(), Some("service_tier"));
    assert_eq!(tier.default.as_deref(), Some("standard"));
    assert!(!pi.missing.contains(&"service_tier".to_owned()));
}
