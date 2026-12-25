//! Built-in provider metadata adapters for all remaining first-class and known families.

use std::sync::Arc;

use orbyn_contracts::{EngineStatus, RuntimeSource};

use super::{ProviderAdapter, ProviderAdapterBuilder, ProviderControlDeclaration};
use crate::agents::providers::capabilities;
use crate::error::Result;

#[derive(Clone, Copy)]
struct StaticProviderAdapter {
    id: &'static str,
    family: &'static str,
    runtime_source: RuntimeSource,
    on_demand_variant_probe: bool,
    defer_effort_preflight: bool,
    history_fallback_limits: bool,
}

impl StaticProviderAdapter {
    const fn external(id: &'static str, family: &'static str) -> Self {
        Self {
            id,
            family,
            runtime_source: RuntimeSource::External,
            on_demand_variant_probe: false,
            defer_effort_preflight: false,
            history_fallback_limits: false,
        }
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
        let mut row = capabilities::declaration(self.family);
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
    fn uses_history_fallback_limits(&self) -> bool {
        self.history_fallback_limits
    }
}

const FIRST_CLASS: &[StaticProviderAdapter] = &[
    StaticProviderAdapter::external("orbyn.provider.codex", "codex"),
    StaticProviderAdapter::external("orbyn.provider.claude", "claude"),
    StaticProviderAdapter::external("orbyn.provider.opencode", "opencode").opencode_flags(),
    StaticProviderAdapter::external("orbyn.provider.deepseek", "deepseek"),
    StaticProviderAdapter::external("orbyn.provider.antigravity", "antigravity").history_fallback(),
    StaticProviderAdapter::external("orbyn.provider.cursor", "cursor"),
    StaticProviderAdapter::external("orbyn.provider.pi", "pi"),
    StaticProviderAdapter::external("orbyn.provider.muse", "muse"),
    StaticProviderAdapter::external("orbyn.provider.kiro", "kiro"),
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
        builder.register(Arc::new(StaticProviderAdapter::external(id, family)))?;
    }
    Ok(())
}
