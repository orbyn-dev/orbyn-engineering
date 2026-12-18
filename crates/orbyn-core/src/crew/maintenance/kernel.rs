//! Crew Maintenance state as a compiled Kernel query: the typed `crew.maintenance.read.v1` query.
//!
//! The host runs the Crew Preview and project-trust gates before issuing a scope and a
//! [`MaintenanceReader`]; the reader exposes only the feature-health store read for its one
//! project. A plugin never receives `Core`, a store write handle, a network client or a process.

use orbyn_contracts::{CrewFeatureHealth, CrewMaintenanceState};

use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, CallCancel, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery,
    RegistryBuilder, RequestScope, ScopeKind, ScopedReader,
};
use crate::store::Store;

/// Stable query key and host-selection name for the registered maintenance read.
pub(crate) const QUERY_KEY: &str = "crew.maintenance.read.v1";

/// The narrow reader the host issues for one project. It exposes the maintenance feature-health
/// read and nothing else; the store read re-checks project trust on every call.
pub(crate) struct MaintenanceReader<'a> {
    store: &'a Store,
    scope: RequestScope<'a>,
}

impl<'a> MaintenanceReader<'a> {
    pub(crate) fn for_project(store: &'a Store, project_id: &'a str) -> Result<Self> {
        let scope = RequestScope::project(project_id)?;
        Ok(Self { store, scope })
    }

    pub(crate) fn project_id(&self) -> &'a str {
        self.scope.id()
    }

    pub(super) fn features(&self) -> Result<Vec<CrewFeatureHealth>> {
        self.store.list_crew_feature_health(self.project_id())
    }

    #[cfg(test)]
    pub(super) fn untrust_for_test(&self) {
        self.store.untrust_project_for_test(self.project_id());
    }
}

impl<'a> ScopedReader<'a> for MaintenanceReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}

/// The typed read query registered for Crew Maintenance state.
pub(crate) struct MaintenanceQuery;

impl ReadQuery for MaintenanceQuery {
    const KEY: &'static str = QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Project;
    type Input = ();
    type Output = CrewMaintenanceState;
    type Reader<'a> = MaintenanceReader<'a>;
}

pub(crate) const MAINTENANCE_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.crew.maintenance",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Project,
    provides: QUERY_KEY,
    requires: &[],
    client_view: None,
};

#[cfg(test)]
pub(super) type FeaturesLoader =
    fn(&MaintenanceReader<'_>, CallCancel<'_>) -> Result<Vec<CrewFeatureHealth>>;

struct MaintenanceHandler {
    #[cfg(test)]
    load: FeaturesLoader,
}

impl QueryHandler<MaintenanceQuery> for MaintenanceHandler {
    fn read(&self, call: Call<'_, MaintenanceQuery>) -> Result<CrewMaintenanceState> {
        #[cfg(test)]
        let features = (self.load)(&call.reader, call.cancel)?;
        #[cfg(not(test))]
        let features = load_features(&call.reader, call.cancel)?;
        Ok(CrewMaintenanceState {
            project_id: call.reader.project_id().to_owned(),
            features,
        })
    }
}

pub(super) fn load_features(
    reader: &MaintenanceReader<'_>,
    cancel: CallCancel<'_>,
) -> Result<Vec<CrewFeatureHealth>> {
    if cancel.is_cancelled() {
        return Err(CoreError::Internal(
            "the maintenance read was cancelled before completion".into(),
        ));
    }
    reader.features()
}

/// Registers the Crew Maintenance query plugin.
pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<MaintenanceQuery>(MAINTENANCE_PLUGIN, |_deps| {
        Ok(Box::new(MaintenanceHandler {
            #[cfg(test)]
            load: load_features,
        }) as Box<dyn QueryHandler<MaintenanceQuery>>)
    })
}

/// Test seam: registers the maintenance query with a chosen features loader so tests can exercise
/// fallback and mid-query trust gates without a broken store.
#[cfg(test)]
pub(super) fn register_kernel_with_loader(
    builder: &mut RegistryBuilder,
    load: FeaturesLoader,
) -> BuildResult<()> {
    builder.register_query::<MaintenanceQuery>(MAINTENANCE_PLUGIN, move |_deps| {
        Ok(Box::new(MaintenanceHandler { load }) as Box<dyn QueryHandler<MaintenanceQuery>>)
    })
}
