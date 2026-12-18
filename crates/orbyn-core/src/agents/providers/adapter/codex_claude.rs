//! Built-in provider metadata adapters for Codex and Claude.

use std::sync::Arc;

use orbyn_contracts::{BillingMode, EngineStatus, RuntimeSource};

use super::{
    ProviderAdapter, ProviderAdapterBuilder, ProviderControlDeclaration, UsageOrigin,
    usage_origin_from_parsed,
};
use crate::agents::providers::capabilities;
use crate::agents::usage::provider_usage::{ParsedUsage, Provider};
use crate::error::Result;

macro_rules! native_adapter {
    ($name:ident, $id:literal, $family:literal, $vocab:expr) => {
        pub struct $name;
        impl ProviderAdapter for $name {
            fn id(&self) -> &'static str {
                $id
            }
            fn family(&self) -> &'static str {
                $family
            }
            fn capabilities(&self, status: &EngineStatus) -> ProviderControlDeclaration {
                let mut row = capabilities::declaration($family, Some(status.tier));
                if !status.id.is_empty() {
                    row.engine = status.id.clone();
                }
                row
            }
            fn readiness_runtime_source(&self, _status: &EngineStatus) -> RuntimeSource {
                RuntimeSource::External
            }
            fn usage_vocabulary(&self) -> Provider {
                $vocab
            }
            fn usage_origin_for(&self, parsed: &ParsedUsage) -> UsageOrigin {
                usage_origin_from_parsed(Some(parsed), BillingMode::Unknown)
            }
        }
    };
}

native_adapter!(
    CodexProviderAdapter,
    "orbyn.provider.codex",
    "codex",
    Provider::Codex
);
native_adapter!(
    ClaudeProviderAdapter,
    "orbyn.provider.claude",
    "claude",
    Provider::Anthropic
);

pub fn register(builder: &mut ProviderAdapterBuilder) -> Result<()> {
    builder.register(Arc::new(CodexProviderAdapter))?;
    builder.register(Arc::new(ClaudeProviderAdapter))?;
    Ok(())
}
