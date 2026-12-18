use std::sync::Arc;

use orbyn_contracts::{
    AuthState, BillingMode, EngineCapabilities, EngineStatus, ReasoningControlKind, RuntimeSource,
};
use serde_json::json;

use super::codex_claude::{ClaudeProviderAdapter, CodexProviderAdapter};
use super::*;
use crate::agents::engines::{EngineConfig, EngineManager};
use crate::agents::providers::{capabilities, readiness};
use crate::agents::usage::provider_usage::{self, Provider};

fn mk(id: &str, tier: &str, instance_of: Option<&str>) -> EngineStatus {
    serde_json::from_value(json!({
        "id": id, "name": id, "tier": tier, "capabilities": EngineCapabilities::default(),
        "installed": true, "path": "/bin/x", "version": "1.0", "auth": AuthState::LoggedIn,
        "installer": "unknown", "latest": null, "support": "unknown", "compatibility": null,
        "update_command": null, "manual_hint": null, "sign_in_command": null,
        "updating": false, "problem": null, "instance_of": instance_of,
    }))
    .unwrap()
}

#[test]
fn selector_parsing_and_builder_uniqueness() {
    for s in [None, Some(""), Some("legacy"), Some("0"), Some("false")] {
        assert_eq!(parse_kernel_providers(s), KernelProviderSelector::Legacy);
    }
    for s in ["registered", "1", "true", "ON", "*", "codex,*"] {
        assert_eq!(
            parse_kernel_providers(Some(s)),
            KernelProviderSelector::RegisteredAll
        );
    }
    let only = parse_kernel_providers(Some(" Codex , claude, codex "));
    let want = KernelProviderSelector::Only(vec!["codex".into(), "claude".into()]);
    assert_eq!(only, want);

    let mut b = ProviderAdapterBuilder::new();
    b.register(Arc::new(CodexProviderAdapter)).unwrap();
    assert!(b.register(Arc::new(CodexProviderAdapter)).is_err());
}

#[test]
fn codex_and_claude_parity_and_unknown_unverified() {
    let leg = ProviderAdapterRegistry::shipped(KernelProviderSelector::Legacy);
    let reg = ProviderAdapterRegistry::shipped(KernelProviderSelector::RegisteredAll);
    let only = ProviderAdapterRegistry::shipped(KernelProviderSelector::Only(vec!["codex".into()]));
    assert!(!leg.is_active_for("codex") && reg.is_active_for("claude"));
    assert!(only.is_active_for("codex") && !only.is_active_for("claude"));

    let xs = vec![
        mk("codex", "native", None),
        mk("claude", "native", None),
        mk("codex-work", "native", Some("codex")),
        mk("mystery", "acp", None),
    ];
    let rm = capabilities::capability_matrix_with_registry(&xs, &reg);
    assert_eq!(capabilities::capability_matrix_with_registry(&xs, &leg), rm);
    let m = rm.entries.iter().find(|e| e.engine == "mystery").unwrap();
    assert!(m.unverified && m.reasoning.kind == ReasoningControlKind::None);

    for s in &xs[..3] {
        let a = readiness::provider_readiness_with_registry(s, None, None, 1, "local", "t", &leg);
        let b = readiness::provider_readiness_with_registry(s, None, None, 1, "local", "t", &reg);
        assert_eq!(a, b);
    }

    let c1 = json!({"last": {"inputTokens": 100, "cachedInputTokens": 20, "outputTokens": 40}});
    let c2 = json!({"input_tokens": 50, "output_tokens": 25, "cost": {"total": 0.01}});
    let norm = provider_usage::normalize;
    assert_eq!(norm("codex", &c1, &leg), norm("codex", &c1, &reg));
    assert_eq!(norm("claude", &c2, &leg), norm("claude", &c2, &reg));
    let ad = reg.resolve("codex").unwrap();
    assert!(!ad.supports_on_demand_variant_probe() && !ad.defer_unprobed_effort_preflight());
    assert!(!ad.uses_history_fallback_limits());
    assert_eq!(ad.readiness_runtime_source(&xs[0]), RuntimeSource::External);
}

#[test]
fn usage_origin_and_force_legacy_rollback() {
    use UsageOrigin::*;
    let (cl, cx) = (ClaudeProviderAdapter, CodexProviderAdapter);
    let parse = provider_usage::parse_usage;
    let origin = usage_origin_from_parsed;
    assert_eq!(origin(None, BillingMode::Unknown), Unavailable);
    let raw = json!({"input_tokens": 10, "output_tokens": 5, "cost": {"total": 0.002}});
    let rep = parse(Provider::Anthropic, &raw).unwrap();
    assert_eq!(cl.usage_origin_for(&rep), Reported);
    let j = json!({"inputTokens": 100, "outputTokens": 20});
    let inc = parse(Provider::Codex, &json!({"last": j})).unwrap();
    assert_eq!(cx.usage_origin_for(&inc), Estimated);
    assert_eq!(origin(Some(&inc), BillingMode::Subscription), Unavailable);
    let cum = parse(Provider::Codex, &json!({"total": j})).unwrap();
    assert_eq!(cx.usage_origin_for(&cum), Derived);
    let mut empty = parse(Provider::Codex, &json!({"used": 500})).unwrap();
    assert_eq!(cx.usage_origin_for(&empty), Unavailable);
    empty.operation = "billable";
    assert_eq!(cx.usage_origin_for(&empty), Unavailable);

    let dir = crate::testing::TempDir::new();
    let store = Arc::new(crate::store::Store::open(&dir.path().join("s.sqlite3"), "test").unwrap());
    let terms = Arc::new(crate::host::terminal::TerminalManager::default());
    let cfg = EngineConfig {
        kernel_providers: KernelProviderSelector::RegisteredAll,
        ..EngineConfig::default()
    };
    let mgr = EngineManager::new(store, terms, reqwest::Client::new(), cfg);
    assert!(mgr.provider_registry().is_active_for("codex"));
    mgr.force_legacy_providers();
    let reg = mgr.provider_registry();
    assert!(reg.is_legacy_forced() && !reg.is_active_for("codex"));
    assert!(reg.resolve("claude").is_none());
}
