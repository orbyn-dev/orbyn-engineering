//! Compiled provider metadata adapter registry and `ORBYN_KERNEL_PROVIDERS` rollback seam.

pub mod builtins;
pub mod codex_claude;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use orbyn_contracts::{
    EngineControlMatrixEntry, EngineModels, EngineStatus, ProviderReadiness, RuntimeSource,
};

use crate::agents::providers::readiness;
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
    pub fn selects(&self, family: &str) -> bool {
        match self {
            Self::Legacy => false,
            Self::RegisteredAll => true,
            Self::Only(families) => families.iter().any(|item| item == family),
        }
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
            shut_down: AtomicBool::new(false),
            by_family: self.by_family,
        }
    }
}

pub struct ProviderAdapterRegistry {
    selector: KernelProviderSelector,
    legacy_forced: AtomicBool,
    shut_down: AtomicBool,
    by_family: HashMap<&'static str, Arc<dyn ProviderAdapter>>,
}

impl ProviderAdapterRegistry {
    pub fn empty(selector: KernelProviderSelector) -> Self {
        ProviderAdapterBuilder::new().build(selector)
    }
    pub fn shipped(selector: KernelProviderSelector) -> Self {
        let mut builder = ProviderAdapterBuilder::new();
        codex_claude::register(&mut builder)
            .expect("shipped codex/claude provider adapters must register");
        builtins::register(&mut builder).expect("shipped builtin provider adapters must register");
        builder.build(selector)
    }
    pub fn is_legacy_forced(&self) -> bool {
        self.legacy_forced.load(Ordering::Acquire)
    }
    pub fn force_legacy(&self) {
        self.legacy_forced.store(true, Ordering::Release);
    }
    pub fn shutdown(&self) {
        self.legacy_forced.store(true, Ordering::Release);
        self.shut_down.store(true, Ordering::Release);
    }
    pub fn is_shutdown(&self) -> bool {
        self.shut_down.load(Ordering::Acquire)
    }
    pub fn is_active_for(&self, family: &str) -> bool {
        !self.is_legacy_forced()
            && !self.is_shutdown()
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

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_builtins;
