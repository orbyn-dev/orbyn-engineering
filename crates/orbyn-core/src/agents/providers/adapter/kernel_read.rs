//! Provider capability matrix read as a compiled Kernel query (`providers.capabilities.read.v1`).
//!
//! The host hands in already-collected [`EngineStatus`] snapshots and a read-only reference to the
//! [`ProviderAdapterRegistry`] via a narrow [`CapabilityReader`]. Projecting the matrix performs
//! zero subprocess spawns, sends zero prompts, and reads zero credentials.

use orbyn_contracts::{EngineControlMatrix, EngineStatus};

use super::ProviderAdapterRegistry;
use crate::agents::providers::capabilities;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, CallCancel, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery,
    RegistryBuilder, RequestScope, ScopeKind, ScopedReader,
};

/// Stable query key and host-selection name for the registered provider capabilities read.
pub(crate) const QUERY_KEY: &str = "providers.capabilities.read.v1";

/// Narrow read-only reader issued by the host for projecting the provider capability matrix.
pub(crate) struct CapabilityReader<'a> {
    statuses: &'a [EngineStatus],
    registry: &'a ProviderAdapterRegistry,
    scope: RequestScope<'a>,
}

impl<'a> CapabilityReader<'a> {
    pub(crate) fn for_device(
        statuses: &'a [EngineStatus],
        registry: &'a ProviderAdapterRegistry,
    ) -> Self {
        Self {
            statuses,
            registry,
            scope: RequestScope::device(),
        }
    }

    pub(crate) fn statuses(&self) -> &'a [EngineStatus] {
        self.statuses
    }
    pub(crate) fn registry(&self) -> &'a ProviderAdapterRegistry {
        self.registry
    }
}

impl<'a> ScopedReader<'a> for CapabilityReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}

/// Typed read query registered for the provider capability matrix.
pub(crate) struct CapabilityQuery;

impl ReadQuery for CapabilityQuery {
    const KEY: &'static str = QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Device;
    type Input = ();
    type Output = EngineControlMatrix;
    type Reader<'a> = CapabilityReader<'a>;
}

pub(crate) const CAPABILITIES_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.providers.capabilities",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Device,
    provides: QUERY_KEY,
    requires: &[],
    client_view: None,
};

pub(crate) fn read_capabilities(
    reader: &CapabilityReader<'_>,
    cancel: CallCancel<'_>,
) -> Result<EngineControlMatrix> {
    let cancelled = || CoreError::Internal("provider capabilities read cancelled".into());
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let matrix =
        capabilities::capability_matrix_with_registry(reader.statuses(), reader.registry());
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    Ok(matrix)
}

struct CapabilityHandler;

impl QueryHandler<CapabilityQuery> for CapabilityHandler {
    fn read(&self, call: Call<'_, CapabilityQuery>) -> Result<EngineControlMatrix> {
        read_capabilities(&call.reader, call.cancel)
    }
}

/// Registers the provider capabilities read query in the compiled Kernel registry.
pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<CapabilityQuery>(CAPABILITIES_PLUGIN, |_deps| {
        Ok(Box::new(CapabilityHandler) as Box<dyn QueryHandler<CapabilityQuery>>)
    })
}
