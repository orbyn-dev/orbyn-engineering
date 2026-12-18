//! Compiled provider metadata adapter registry and `ORBYN_KERNEL_PROVIDERS` rollback seam.

pub mod builtins;
pub mod codex_claude;
pub(crate) mod kernel_read;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use orbyn_contracts::{
    BillingMode, EngineControlMatrixEntry, EngineModels, EngineStatus, ProviderReadiness,
    RuntimeSource,
};

use crate::agents::engines::factory::{KernelDriverSelector, parse_kernel_drivers};
use crate::agents::providers::readiness;
use crate::agents::usage::provider_usage::{ParsedUsage, Provider, parse_usage};
use crate::error::{CoreError, Result};

pub type ProviderControlDeclaration = EngineControlMatrixEntry;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum KernelProviderSelector {
    #[default]
    Legacy,
    RegisteredAll,
    Only(Vec<String>),
}

impl KernelProviderSelector {
    pub fn from_env() -> Self {
        parse_kernel_providers(std::env::var("ORBYN_KERNEL_PROVIDERS").ok().as_deref())
    }
    pub fn selects(&self, family: &str) -> bool {
        match self {
            Self::Legacy => false,
            Self::RegisteredAll => true,
            Self::Only(families) => families.iter().any(|item| item == family),
        }
    }
}

/// Parses `ORBYN_KERNEL_PROVIDERS` with the same grammar as `ORBYN_KERNEL_DRIVERS`.
pub fn parse_kernel_providers(raw: Option<&str>) -> KernelProviderSelector {
    match parse_kernel_drivers(raw) {
        KernelDriverSelector::Legacy => KernelProviderSelector::Legacy,
        KernelDriverSelector::RegisteredAll => KernelProviderSelector::RegisteredAll,
        KernelDriverSelector::Only(families) => KernelProviderSelector::Only(families),
    }
}

/// Provenance of a parsed usage reading. Absent/unknown values remain `Unavailable`
/// (never coerced to `0`), and subscription plans never synthesize API prices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageOrigin {
    Reported,
    Derived,
    Estimated,
    Unavailable,
}

pub fn usage_origin_from_parsed(parsed: Option<&ParsedUsage>, billing: BillingMode) -> UsageOrigin {
    let Some(p) = parsed.filter(|p| p.operation != "context") else {
        return UsageOrigin::Unavailable;
    };
    if p.reported_cost.is_some_and(|c| c.is_finite() && c >= 0.0) {
        return UsageOrigin::Reported;
    }
    if p.tokens.is_empty() || billing == BillingMode::Subscription {
        return UsageOrigin::Unavailable;
    }
    if p.semantics == "cumulative" || p.tokens.total_only.is_some() {
        UsageOrigin::Derived
    } else {
        UsageOrigin::Estimated
    }
}

pub trait ProviderAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    fn family(&self) -> &'static str;
    fn capabilities(&self, status: &EngineStatus) -> ProviderControlDeclaration;
    fn supports_on_demand_variant_probe(&self) -> bool {
        false
    }
    fn defer_unprobed_effort_preflight(&self) -> bool {
        false
    }
    fn readiness_runtime_source(&self, status: &EngineStatus) -> RuntimeSource;
    fn usage_vocabulary(&self) -> Provider;
    fn usage_origin_for(&self, parsed: &ParsedUsage) -> UsageOrigin;
    fn uses_history_fallback_limits(&self) -> bool {
        false
    }
}

#[derive(Default)]
pub struct ProviderAdapterBuilder {
    ids: HashSet<&'static str>,
    by_family: HashMap<&'static str, Arc<dyn ProviderAdapter>>,
}

impl ProviderAdapterBuilder {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn register(&mut self, adapter: Arc<dyn ProviderAdapter>) -> Result<&mut Self> {
        let (id, family) = (adapter.id(), adapter.family());
        if id.trim().is_empty() || family.trim().is_empty() {
            return Err(CoreError::Invalid("Empty adapter id/family.".into()));
        }
        if !self.ids.insert(id) || self.by_family.contains_key(family) {
            return Err(CoreError::Invalid(format!("Duplicate adapter: {id}")));
        }
        self.by_family.insert(family, adapter);
        Ok(self)
    }
    pub fn build(self, selector: KernelProviderSelector) -> ProviderAdapterRegistry {
        ProviderAdapterRegistry {
            selector,
            legacy_forced: AtomicBool::new(false),
            by_family: self.by_family,
        }
    }
}

pub struct ProviderAdapterRegistry {
    selector: KernelProviderSelector,
    legacy_forced: AtomicBool,
    by_family: HashMap<&'static str, Arc<dyn ProviderAdapter>>,
}

impl ProviderAdapterRegistry {
    pub fn empty(selector: KernelProviderSelector) -> Self {
        ProviderAdapterBuilder::new().build(selector)
    }
    pub fn shipped(selector: KernelProviderSelector) -> Self {
        let mut builder = ProviderAdapterBuilder::new();
        let _ = codex_claude::register(&mut builder);
        let _ = builtins::register(&mut builder);
        builder.build(selector)
    }
    pub fn is_legacy_forced(&self) -> bool {
        self.legacy_forced.load(Ordering::Acquire)
    }
    pub fn force_legacy(&self) {
        self.legacy_forced.store(true, Ordering::Release);
    }
    pub fn is_active_for(&self, family: &str) -> bool {
        !self.is_legacy_forced()
            && self.selector.selects(family)
            && self.by_family.contains_key(family)
    }
    pub fn resolve(&self, family: &str) -> Option<Arc<dyn ProviderAdapter>> {
        self.is_active_for(family)
            .then(|| self.by_family.get(family).cloned())
            .flatten()
    }
}

pub fn runtime_source_with_registry(
    status: &EngineStatus,
    registry: &ProviderAdapterRegistry,
) -> RuntimeSource {
    let family = status.instance_of.as_deref().unwrap_or(&status.id);
    registry.resolve(family).map_or_else(
        || readiness::runtime_source(status),
        |a| a.readiness_runtime_source(status),
    )
}

pub fn provider_readiness_with_registry(
    status: &EngineStatus,
    models: Option<&EngineModels>,
    started: Option<bool>,
    generation: u64,
    host: &str,
    at: &str,
    registry: &ProviderAdapterRegistry,
) -> ProviderReadiness {
    let mut r = readiness::provider_readiness_with(status, models, started, generation, host, at);
    let src = runtime_source_with_registry(status, registry);
    if r.runtime.source != src {
        r.runtime.source = src;
        let (p, c) = (r.profile.as_deref(), r.connection.as_deref());
        r.key = readiness::record_key(&r.engine, &r.runtime, &r.host, p, c, r.generation);
        r.actions = readiness::actions_for(src, r.first_failing_step, status);
    }
    r
}

pub fn provider_for_harness(harness: &str, registry: &ProviderAdapterRegistry) -> Provider {
    registry
        .resolve(harness)
        .map_or_else(|| Provider::from_harness(harness), |a| a.usage_vocabulary())
}
pub fn normalize_usage(
    harness: &str,
    raw: &serde_json::Value,
    registry: &ProviderAdapterRegistry,
) -> Option<ParsedUsage> {
    parse_usage(provider_for_harness(harness, registry), raw)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_builtins;
