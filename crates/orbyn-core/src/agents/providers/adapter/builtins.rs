//! Built-in provider metadata adapters for all remaining first-class and known families.

use std::sync::Arc;

use orbyn_contracts::{BillingMode, EngineStatus, RuntimeSource};

use super::{
    ProviderAdapter, ProviderAdapterBuilder, ProviderControlDeclaration, UsageOrigin,
    usage_origin_from_parsed,
};
use crate::agents::providers::capabilities;
use crate::agents::usage::provider_usage::{ParsedUsage, Provider};
use crate::error::Result;

#[derive(Clone, Copy)]
struct StaticProviderAdapter {
    id: &'static str,
    family: &'static str,
    runtime_source: RuntimeSource,
    vocabulary: Provider,
    billing: BillingMode,
    on_demand_variant_probe: bool,
    defer_effort_preflight: bool,
    history_fallback_limits: bool,
}

impl StaticProviderAdapter {
    const fn external(id: &'static str, family: &'static str, vocabulary: Provider) -> Self {
        Self {
            id,
            family,
            runtime_source: RuntimeSource::External,
            vocabulary,
            billing: BillingMode::Unknown,
            on_demand_variant_probe: false,
            defer_effort_preflight: false,
            history_fallback_limits: false,
        }
    }
    const fn runtime(mut self, source: RuntimeSource) -> Self {
        self.runtime_source = source;
        self
    }
    const fn billing(mut self, billing: BillingMode) -> Self {
        self.billing = billing;
        self
    }
    const fn opencode_flags(mut self) -> Self {
        self.on_demand_variant_probe = true;
        self.defer_effort_preflight = true;
        self
    }
    const fn history_fallback(mut self) -> Self {
        self.history_fallback_limits = true;
        self
    }
}

impl ProviderAdapter for StaticProviderAdapter {
    fn id(&self) -> &'static str {
        self.id
    }
    fn family(&self) -> &'static str {
        self.family
    }
    fn capabilities(&self, status: &EngineStatus) -> ProviderControlDeclaration {
        let mut row = capabilities::declaration(self.family, Some(status.tier));
        if !status.id.is_empty() {
            row.engine = status.id.clone();
        }
        row
    }
    fn supports_on_demand_variant_probe(&self) -> bool {
        self.on_demand_variant_probe
    }
    fn defer_unprobed_effort_preflight(&self) -> bool {
        self.defer_effort_preflight
    }
    fn readiness_runtime_source(&self, _status: &EngineStatus) -> RuntimeSource {
        self.runtime_source
    }
    fn usage_vocabulary(&self) -> Provider {
        self.vocabulary
    }
    fn usage_origin_for(&self, parsed: &ParsedUsage) -> UsageOrigin {
        usage_origin_from_parsed(Some(parsed), self.billing)
    }
    fn uses_history_fallback_limits(&self) -> bool {
        self.history_fallback_limits
    }
}

const FIRST_CLASS: &[StaticProviderAdapter] = &[
    StaticProviderAdapter::external("orbyn.provider.opencode", "opencode", Provider::Acp)
        .opencode_flags(),
    StaticProviderAdapter::external("orbyn.provider.deepseek", "deepseek", Provider::DeepSeek)
        .runtime(RuntimeSource::Bundled),
    StaticProviderAdapter::external("orbyn.provider.antigravity", "antigravity", Provider::Acp)
        .billing(BillingMode::Subscription)
        .history_fallback(),
    StaticProviderAdapter::external("orbyn.provider.cursor", "cursor", Provider::Cursor),
    StaticProviderAdapter::external("orbyn.provider.pi", "pi", Provider::Pi),
    StaticProviderAdapter::external("orbyn.provider.muse", "muse", Provider::Muse)
        .billing(BillingMode::Subscription),
    StaticProviderAdapter::external("orbyn.provider.kiro", "kiro", Provider::Acp),
];

const GENERIC_FAMILIES: &[(&str, &str)] = &[
    ("orbyn.provider.cline", "cline"),
    ("orbyn.provider.commandcode", "commandcode"),
    ("orbyn.provider.copilot", "copilot"),
    ("orbyn.provider.devin", "devin"),
    ("orbyn.provider.droid", "droid"),
    ("orbyn.provider.fx", "fx"),
    ("orbyn.provider.gemini", "gemini"),
    ("orbyn.provider.glm", "glm"),
    ("orbyn.provider.grok", "grok"),
    ("orbyn.provider.hermes", "hermes"),
    ("orbyn.provider.kilo", "kilo"),
    ("orbyn.provider.kimi", "kimi"),
    ("orbyn.provider.mistral-vibe", "mistral-vibe"),
    ("orbyn.provider.omp", "omp"),
    ("orbyn.provider.agui", "agui"),
    ("orbyn.provider.terminal", "terminal"),
];

pub fn register(builder: &mut ProviderAdapterBuilder) -> Result<()> {
    for adapter in FIRST_CLASS {
        builder.register(Arc::new(*adapter))?;
    }
    for (id, family) in GENERIC_FAMILIES {
        builder.register(Arc::new(StaticProviderAdapter::external(
            id,
            family,
            Provider::Generic,
        )))?;
    }
    Ok(())
}
