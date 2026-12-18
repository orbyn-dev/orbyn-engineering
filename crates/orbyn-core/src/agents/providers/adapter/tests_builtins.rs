use std::sync::Arc;

use orbyn_contracts::{
    AuthState, EngineCapabilities, EngineStatus, ReasoningControlKind, RuntimeSource,
};
use serde_json::json;

use super::kernel_read::{CapabilityQuery, CapabilityReader, QUERY_KEY, read_capabilities};
use super::*;
use crate::agents::engines::{EngineConfig, EngineManager};
use crate::agents::providers::{capabilities, readiness};
use crate::agents::usage::provider_usage::{self, Provider};
use crate::app::{Core, CoreConfig};
use crate::plugins::kernel::{
    CallCancel, CallOptions, CancelToken, KernelError, Outcome, RegistryBuilder,
};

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

    let raw_generic = json!({"inputTokens": 40, "outputTokens": 15});
    let raw_ds =
        json!({"prompt_tokens": 50, "completion_tokens": 10, "prompt_cache_hit_tokens": 20});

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
        assert_eq!(
            provider_usage::provider_for_harness(family, &leg),
            provider_usage::provider_for_harness(family, &reg),
            "usage vocabulary parity for {family}"
        );
        let payload = if *family == "deepseek" {
            &raw_ds
        } else {
            &raw_generic
        };
        assert_eq!(
            provider_usage::normalize(family, payload, &leg),
            provider_usage::normalize(family, payload, &reg),
            "usage normalize parity for {family}"
        );
        let want_src = if *family == "deepseek" {
            RuntimeSource::Bundled
        } else {
            RuntimeSource::External
        };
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

    let ag = reg.resolve("antigravity").unwrap();
    let parsed = provider_usage::parse_usage(Provider::Acp, &raw_generic).unwrap();
    assert_eq!(ag.usage_origin_for(&parsed), UsageOrigin::Unavailable);
    let priced = json!({"inputTokens": 40, "outputTokens": 15, "cost": {"total": 0.01}});
    let parsed_priced = provider_usage::parse_usage(Provider::Acp, &priced).unwrap();
    assert_eq!(ag.usage_origin_for(&parsed_priced), UsageOrigin::Reported);
}

#[tokio::test]
async fn kernel_capabilities_read_parity_cancel_and_rollback() {
    let reg = ProviderAdapterRegistry::shipped(KernelProviderSelector::RegisteredAll);
    let statuses = vec![
        mk("opencode", "acp", None),
        mk("deepseek", "acp", None),
        mk("terminal", "acp", None),
    ];

    let mut builder = RegistryBuilder::new();
    kernel_read::register_kernel(&mut builder).unwrap();
    let kernel = builder.build().unwrap();

    let expected = capabilities::capability_matrix_with_registry(&statuses, &reg);
    let reader = CapabilityReader::for_device(&statuses, &reg);
    let via_kernel = kernel.invoke::<CapabilityQuery>(reader, ()).unwrap();
    assert_eq!(via_kernel, expected);
    let obs = kernel.observations();
    assert_eq!(obs.len(), 1);
    assert!(obs[0].query_key == QUERY_KEY && obs[0].outcome == Outcome::Ok);

    // CallCancel: direct helper and registry invoke_with both honor cancellation.
    let cancel = CancelToken::new();
    cancel.cancel();
    let reader = CapabilityReader::for_device(&statuses, &reg);
    let direct = read_capabilities(&reader, CallCancel::from_token(&cancel));
    assert!(matches!(direct, Err(CoreError::Internal(_))));
    let opts = CallOptions {
        cancel: Some(&cancel),
        deadline: None,
    };
    let invoked = kernel.invoke_with::<CapabilityQuery>(reader, (), opts);
    assert!(matches!(invoked, Err(KernelError::Cancelled { .. })));

    // Opt-in Core::engine_capabilities parity and legacy rollback.
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_confine_workers = false;
    cfg.kernel_reads = vec![QUERY_KEY.to_owned()];
    let mut core = Core::open(cfg).unwrap();
    let from_kernel = core.engine_capabilities().await.unwrap();
    let obs = core.kernel.observations();
    assert!(
        obs.iter()
            .any(|o| o.query_key == QUERY_KEY && o.outcome == Outcome::Ok)
    );
    core.config.kernel_reads.clear();
    assert_eq!(from_kernel, core.engine_capabilities().await.unwrap());

    // EngineManager::force_legacy_providers disables all shipped adapters immediately.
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
