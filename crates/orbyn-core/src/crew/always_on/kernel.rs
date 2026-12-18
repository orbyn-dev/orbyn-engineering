//! Always-On Crew state as a compiled Kernel query: the typed `crew.always_on.read.v1` query.
//!
//! The host runs the Crew Preview and project-trust gates before issuing a scope and an
//! [`AlwaysOnReader`]; the reader exposes only the observation and runner-lease store reads for
//! its one project. A plugin never receives `Core`, a store write handle, a network client or a
//! process.

use orbyn_contracts::{AlwaysOnObservation, AlwaysOnState, RunnerLeaseSummary};

use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, CallCancel, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery,
    RegistryBuilder, RequestScope, ScopeKind, ScopedReader,
};
use crate::store::Store;

/// Stable query key and host-selection name for the registered always-on read.
pub(crate) const QUERY_KEY: &str = "crew.always_on.read.v1";

/// The narrow reader the host issues for one project. It exposes only the always-on observations
/// and runner-lease reads; each store read re-checks project trust on every call.
pub(crate) struct AlwaysOnReader<'a> {
    store: &'a Store,
    scope: RequestScope<'a>,
}

impl<'a> AlwaysOnReader<'a> {
    pub(crate) fn for_project(store: &'a Store, project_id: &'a str) -> Result<Self> {
        let scope = RequestScope::project(project_id)?;
        Ok(Self { store, scope })
    }

    pub(crate) fn project_id(&self) -> &'a str {
        self.scope.id()
    }

    pub(super) fn observations(&self) -> Result<Vec<AlwaysOnObservation>> {
        self.store.list_always_on_observations(self.project_id())
    }

    pub(super) fn runner_leases(&self) -> Result<Vec<RunnerLeaseSummary>> {
        self.store.list_runner_leases(self.project_id())
    }

    #[cfg(test)]
    pub(super) fn untrust_for_test(&self) {
        self.store.untrust_project_for_test(self.project_id());
    }
}

impl<'a> ScopedReader<'a> for AlwaysOnReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}

/// The typed read query registered for Always-On Crew state.
pub(crate) struct AlwaysOnReadQuery;

impl ReadQuery for AlwaysOnReadQuery {
    const KEY: &'static str = QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Project;
    type Input = ();
    type Output = AlwaysOnState;
    type Reader<'a> = AlwaysOnReader<'a>;
}

pub(crate) const ALWAYS_ON_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.crew.always_on",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Project,
    provides: QUERY_KEY,
    requires: &[],
    client_view: None,
};

#[cfg(test)]
pub(super) type StateLoader = fn(&AlwaysOnReader<'_>, CallCancel<'_>) -> Result<AlwaysOnState>;

struct AlwaysOnHandler {
    #[cfg(test)]
    load: StateLoader,
}

impl QueryHandler<AlwaysOnReadQuery> for AlwaysOnHandler {
    fn read(&self, call: Call<'_, AlwaysOnReadQuery>) -> Result<AlwaysOnState> {
        #[cfg(test)]
        {
            (self.load)(&call.reader, call.cancel)
        }
        #[cfg(not(test))]
        {
            load_always_on_state(&call.reader, call.cancel)
        }
    }
}

pub(super) fn load_always_on_state(
    reader: &AlwaysOnReader<'_>,
    cancel: CallCancel<'_>,
) -> Result<AlwaysOnState> {
    if cancel.is_cancelled() {
        return Err(CoreError::Internal(
            "the always-on read was cancelled before completion".into(),
        ));
    }
    let observations = reader.observations()?;
    if cancel.is_cancelled() {
        return Err(CoreError::Internal(
            "the always-on read was cancelled before completion".into(),
        ));
    }
    let runner_leases = reader.runner_leases()?;
    Ok(AlwaysOnState {
        project_id: reader.project_id().to_owned(),
        observations,
        runner_leases,
    })
}

/// Registers the Always-On Crew query plugin.
pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<AlwaysOnReadQuery>(ALWAYS_ON_PLUGIN, |_deps| {
        Ok(Box::new(AlwaysOnHandler {
            #[cfg(test)]
            load: load_always_on_state,
        }) as Box<dyn QueryHandler<AlwaysOnReadQuery>>)
    })
}

/// Test seam: registers the always-on query with a chosen loader so tests can exercise fallback
/// and mid-query trust revocation without a broken store.
#[cfg(test)]
pub(super) fn register_kernel_with_loader(
    builder: &mut RegistryBuilder,
    load: StateLoader,
) -> BuildResult<()> {
    builder.register_query::<AlwaysOnReadQuery>(ALWAYS_ON_PLUGIN, move |_deps| {
        Ok(Box::new(AlwaysOnHandler { load }) as Box<dyn QueryHandler<AlwaysOnReadQuery>>)
    })
}
