//! Return Briefing as compiled Kernel plugins: a project-scoped snapshot-provider service and the
//! typed `crew.briefing.read.v1` query.
//!
//! The host runs the Crew Preview and project-trust gates before issuing a scope and a
//! [`BriefingReader`]; the reader exposes only the seven briefing store reads for its one project.
//! A plugin never receives `Core`, a store write handle, a network client or a process. The
//! returned value comes from the pure replay of the snapshot in [`super::read`].

use std::sync::Arc;

use orbyn_contracts::{
    AlwaysOnObservation, CrewDecision, CrewFeatureHealth, CrewReturnBriefing, CrewRoutineChain,
    CrewRoutineReceipt, CrewWorkerCheckpoint, RoutineReceiptStatus,
};

use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, CallCancel, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery,
    RegistryBuilder, RequestScope, ScopeKind, ScopedReader, ServiceAccess, ServiceKey,
};
use crate::store::Store;

use super::read::{BriefingSnapshot, aggregate};

/// Stable query key and host-selection name for the registered briefing read.
pub(crate) const QUERY_KEY: &str = "crew.briefing.read.v1";
/// Capability the snapshot-provider service supplies to the briefing query.
pub(crate) const SNAPSHOT_CAPABILITY: &str = "crew.briefing.snapshot.v1";
/// Stable client view id for the existing Return Briefing card.
pub(crate) const CLIENT_VIEW_ID: &str = "crew.return-briefing.v1";

/// The narrow reader the host issues for one project. It exposes the briefing record reads and
/// nothing else; it performs no authority checks of its own, so the host must gate before use.
pub(crate) struct BriefingReader<'a> {
    store: &'a Store,
    scope: RequestScope<'a>,
}

impl<'a> BriefingReader<'a> {
    pub(crate) fn for_project(store: &'a Store, project_id: &'a str) -> Result<Self> {
        let scope = RequestScope::project(project_id)?;
        Ok(Self { store, scope })
    }

    pub(crate) fn project_id(&self) -> &'a str {
        self.scope.id()
    }

    fn decisions(&self) -> Result<Vec<CrewDecision>> {
        self.store.list_decisions(self.project_id())
    }

    fn checkpoints(&self) -> Result<Vec<CrewWorkerCheckpoint>> {
        self.store.list_crew_worker_checkpoints(self.project_id())
    }

    fn observations(&self) -> Result<Vec<AlwaysOnObservation>> {
        self.store.list_always_on_observations(self.project_id())
    }

    fn features(&self) -> Result<Vec<CrewFeatureHealth>> {
        self.store.list_crew_feature_health(self.project_id())
    }

    fn routines(&self) -> Result<Vec<CrewRoutineChain>> {
        self.store.list_crew_routine_chains(self.project_id())
    }

    fn paused_receipts(&self) -> Result<Vec<CrewRoutineReceipt>> {
        self.store.list_crew_routine_receipts_by_status(
            self.project_id(),
            RoutineReceiptStatus::PausedForApproval,
        )
    }

    fn dispatched_receipts(&self) -> Result<Vec<CrewRoutineReceipt>> {
        self.store.list_crew_routine_receipts_by_status(
            self.project_id(),
            RoutineReceiptStatus::Dispatched,
        )
    }
}

impl<'a> ScopedReader<'a> for BriefingReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}

/// The smallest input the host hands the query: the one host timestamp for `generatedAt`.
pub(crate) struct BriefingInput {
    pub(crate) generated_at: String,
}

/// The typed read query registered for the Return Briefing.
pub(crate) struct BriefingQuery;

impl ReadQuery for BriefingQuery {
    const KEY: &'static str = QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Project;
    type Input = BriefingInput;
    type Output = CrewReturnBriefing;
    type Reader<'a> = BriefingReader<'a>;
}

/// The snapshot-provider service another plugin can require. Its loader performs the same seven
/// reads in the same order as the original method, checking cancellation between reads.
pub(crate) struct BriefingSnapshots {
    load: fn(&BriefingReader<'_>, &str, CallCancel<'_>) -> Result<BriefingSnapshot>,
}

impl BriefingSnapshots {
    pub(crate) fn new() -> Self {
        Self {
            load: load_snapshot,
        }
    }

    /// Test seam: a registry test can register a loader that fails at a chosen read so the
    /// fallback gates can be exercised without a broken store.
    #[cfg(test)]
    pub(crate) fn with_loader(
        load: fn(&BriefingReader<'_>, &str, CallCancel<'_>) -> Result<BriefingSnapshot>,
    ) -> Self {
        Self { load }
    }

    fn snapshot(
        &self,
        reader: &BriefingReader<'_>,
        generated_at: &str,
        cancel: CallCancel<'_>,
    ) -> Result<BriefingSnapshot> {
        (self.load)(reader, generated_at, cancel)
    }
}

/// The service key the briefing query requires from the snapshot-provider plugin.
pub(crate) const SNAPSHOT_SERVICE: ServiceKey<BriefingSnapshots> =
    ServiceKey::new(SNAPSHOT_CAPABILITY);

pub(crate) const SNAPSHOT_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.crew.briefing-snapshot",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Project,
    provides: SNAPSHOT_CAPABILITY,
    requires: &[],
    client_view: None,
};

pub(crate) const BRIEFING_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.crew.return-briefing",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Project,
    provides: QUERY_KEY,
    requires: &[SNAPSHOT_CAPABILITY],
    client_view: Some(CLIENT_VIEW_ID),
};

struct BriefingHandler {
    snapshots: Arc<BriefingSnapshots>,
}

impl QueryHandler<BriefingQuery> for BriefingHandler {
    fn read(&self, call: Call<'_, BriefingQuery>) -> Result<CrewReturnBriefing> {
        let snapshot =
            self.snapshots
                .snapshot(&call.reader, &call.input.generated_at, call.cancel)?;
        Ok(aggregate(snapshot))
    }
}

fn cancelled() -> CoreError {
    CoreError::Internal("the briefing read was cancelled before completion".into())
}

/// Reads the six record groups in the original order with one host timestamp, checking the
/// cancellation token between reads. Group order and per-group row order are preserved.
pub(crate) fn load_snapshot(
    reader: &BriefingReader<'_>,
    generated_at: &str,
    cancel: CallCancel<'_>,
) -> Result<BriefingSnapshot> {
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let decisions = reader.decisions()?;
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let checkpoints = reader.checkpoints()?;
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let observations = reader.observations()?;
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let features = reader.features()?;
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let routines = reader.routines()?;
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let paused_receipts = reader.paused_receipts()?;
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let dispatched_receipts = reader.dispatched_receipts()?;
    Ok(BriefingSnapshot {
        project_id: reader.project_id().to_owned(),
        decisions,
        checkpoints,
        observations,
        features,
        routines,
        paused_receipts,
        dispatched_receipts,
        generated_at: generated_at.to_owned(),
    })
}

/// Registers both pilot plugins: the snapshot provider and the briefing query that requires it.
pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    register_snapshot_provider(builder, |_deps| Ok(BriefingSnapshots::new()))?;
    register_briefing_query(builder)
}

/// Registers the snapshot provider with a chosen factory, so tests can inject a failing loader.
pub(crate) fn register_snapshot_provider(
    builder: &mut RegistryBuilder,
    factory: impl Fn(&ServiceAccess<'_>) -> BuildResult<BriefingSnapshots> + Send + Sync + 'static,
) -> BuildResult<()> {
    builder.register_service::<BriefingSnapshots>(SNAPSHOT_PLUGIN, &SNAPSHOT_SERVICE, factory)
}

/// Registers the briefing query with its typed dependency on the snapshot provider.
pub(crate) fn register_briefing_query(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<BriefingQuery>(BRIEFING_PLUGIN, |deps| {
        let snapshots = deps.required(&SNAPSHOT_SERVICE)?;
        Ok(Box::new(BriefingHandler { snapshots }) as Box<dyn QueryHandler<BriefingQuery>>)
    })
}
