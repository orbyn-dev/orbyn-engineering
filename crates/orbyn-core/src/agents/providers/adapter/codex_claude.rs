//! Built-in provider metadata adapters for Codex and Claude.

use std::sync::Arc;

use orbyn_contracts::{EngineStatus, RuntimeSource};

use super::{ProviderAdapter, ProviderAdapterBuilder, ProviderControlDeclaration};
use crate::agents::providers::capabilities;
use crate::error::Result;

macro_rules! native_adapter {
    ($name:ident, $id:literal, $family:literal) => {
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
        }
    };
}

native_adapter!(CodexProviderAdapter, "orbyn.provider.codex", "codex");
native_adapter!(ClaudeProviderAdapter, "orbyn.provider.claude", "claude");

pub fn register(builder: &mut ProviderAdapterBuilder) -> Result<()> {
    builder.register(Arc::new(CodexProviderAdapter))?;
    builder.register(Arc::new(ClaudeProviderAdapter))?;
    Ok(())
}
