use std::sync::Arc;

use orbyn_contracts::{
    AuthState, EngineCapabilities, EngineStatus, ReasoningControlKind, RuntimeSource,
};
use serde_json::json;

use super::*;
use crate::agents::engines::{EngineConfig, EngineManager};
use crate::agents::providers::{capabilities, readiness};

pub(super) fn mk(id: &str, tier: &str, instance_of: Option<&str>) -> EngineStatus {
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
fn builder_uniqueness() {
    struct DuplicateAdapter;
    impl ProviderAdapter for DuplicateAdapter {
        fn id(&self) -> &'static str {
            "orbyn.provider.codex"
        }
        fn family(&self) -> &'static str {
            "codex"
        }
        fn capabilities(&self, _status: &EngineStatus) -> ProviderControlDeclaration {
            capabilities::declaration("codex")
        }
        fn readiness_runtime_source(&self, _status: &EngineStatus) -> RuntimeSource {
            RuntimeSource::External
        }
    }
    let mut b = ProviderAdapterBuilder::new();
    b.register(Arc::new(DuplicateAdapter)).unwrap();
    assert!(b.register(Arc::new(DuplicateAdapter)).is_err());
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

    let ad = reg.resolve("codex").unwrap();
    assert!(!ad.supports_on_demand_variant_probe() && !ad.defer_unprobed_effort_preflight());
    assert!(!ad.uses_history_fallback_limits());
    assert_eq!(ad.readiness_runtime_source(&xs[0]), RuntimeSource::External);
}

#[test]
fn force_legacy_rollback() {
    let dir = crate::testing::TempDir::new();
    let store = Arc::new(crate::store::Store::open(&dir.path().join("s.sqlite3"), "test").unwrap());
    let terms = Arc::new(crate::host::terminal::TerminalManager::default());
    let cfg = EngineConfig {
        kernel_providers: KernelProviderSelector::RegisteredAll,
        ..EngineConfig::default()
    };
    let mgr = EngineManager::new(store, terms, reqwest::Client::new(), cfg);
    for f in ["codex", "opencode", "deepseek", "terminal"] {
        assert!(mgr.provider_registry().is_active_for(f));
    }
    mgr.force_legacy_providers();
    let reg = mgr.provider_registry();
    assert!(reg.is_legacy_forced());
    for f in [
        "codex",
        "claude",
        "opencode",
        "deepseek",
        "antigravity",
        "kiro",
        "terminal",
    ] {
        assert!(!reg.is_active_for(f) && reg.resolve(f).is_none());
    }
}
