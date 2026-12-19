use std::sync::Arc;

use orbyn_contracts::{
    AuthState, EngineCapabilities, EngineStatus, ReasoningControlKind, RuntimeSource,
};
use serde_json::json;

use super::*;
use crate::agents::engines::{EngineConfig, EngineManager};
use crate::agents::providers::{capabilities, readiness};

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
fn builtins_exact_parity_and_flags() {
    let leg = ProviderAdapterRegistry::shipped(KernelProviderSelector::Legacy);
    let reg = ProviderAdapterRegistry::shipped(KernelProviderSelector::RegisteredAll);

    let families: Vec<&str> = "\
        opencode deepseek antigravity cursor pi muse kiro \
        cline commandcode copilot devin droid fx gemini glm \
        grok hermes kilo kimi mistral-vibe omp agui terminal"
        .split_whitespace()
        .collect();

    let mut statuses: Vec<EngineStatus> = families.iter().map(|f| mk(f, "acp", None)).collect();
    statuses.push(mk("work-opencode", "acp", Some("opencode")));

    let m_leg = capabilities::capability_matrix_with_registry(&statuses, &leg);
    let m_reg = capabilities::capability_matrix_with_registry(&statuses, &reg);
    assert_eq!(m_leg, m_reg);

    for id in ["agui", "terminal"] {
        let row = m_reg.entries.iter().find(|e| e.engine == id).unwrap();
        assert!(row.unverified);
        assert_eq!(row.reasoning.kind, ReasoningControlKind::None);
    }

    for (family, status) in families.iter().zip(statuses.iter()) {
        assert!(!leg.is_active_for(family));
        let adapter = reg
            .resolve(family)
            .unwrap_or_else(|| panic!("missing {family}"));
        assert_eq!(
            readiness::provider_readiness_with_registry(status, None, None, 1, "local", "t", &leg),
            readiness::provider_readiness_with_registry(status, None, None, 1, "local", "t", &reg),
            "readiness parity for {family}"
        );
        let want_src = RuntimeSource::External;
        assert_eq!(adapter.readiness_runtime_source(status), want_src);
        assert_eq!(
            adapter.supports_on_demand_variant_probe(),
            *family == "opencode"
        );
        assert_eq!(
            adapter.defer_unprobed_effort_preflight(),
            *family == "opencode"
        );
        assert_eq!(
            adapter.uses_history_fallback_limits(),
            *family == "antigravity"
        );
    }
}

#[test]
fn force_legacy_providers_disables_all_shipped_adapters() {
    let dir = crate::testing::TempDir::new();
    let store = Arc::new(crate::store::Store::open(&dir.path().join("r.sqlite3"), "test").unwrap());
    let terms = Arc::new(crate::host::terminal::TerminalManager::default());
    let ecfg = EngineConfig {
        kernel_providers: KernelProviderSelector::RegisteredAll,
        ..Default::default()
    };
    let mgr = EngineManager::new(store, terms, reqwest::Client::new(), ecfg);
    for f in ["opencode", "deepseek", "terminal"] {
        assert!(mgr.provider_registry().is_active_for(f));
    }
    mgr.force_legacy_providers();
    let preg = mgr.provider_registry();
    assert!(preg.is_legacy_forced());
    for f in ["opencode", "deepseek", "antigravity", "kiro", "terminal"] {
        assert!(!preg.is_active_for(f) && preg.resolve(f).is_none());
    }
}
