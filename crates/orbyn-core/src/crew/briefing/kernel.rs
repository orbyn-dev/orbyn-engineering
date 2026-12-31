//! Return Briefing as a compiled Kernel query: the typed `crew.briefing.read.v1` query.
//!
//! The host runs the Crew Preview and project-trust gates before issuing a scope and a
//! [`BriefingReader`]; the reader exposes only the seven briefing store reads for its one project.
//! A plugin never receives `Core`, a store write handle, a network client or a process. The
//! returned value comes from the pure replay of the snapshot in [`super::read`].

use orbyn_contracts::{
    AlwaysOnObservation, AutonomousMaintenanceJob, CrewDecision, CrewFeatureHealth,
    CrewReturnBriefing, CrewRoutineChain, CrewRoutineReceipt, CrewWorkerCheckpoint,
    RoutineReceiptStatus,
};

use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, CallCancel, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery,
    RegistryBuilder, RequestScope, ScopeKind, ScopedReader,
};
use crate::store::Store;

use super::read::{BriefingSnapshot, aggregate};

/// Stable query key and host-selection name for the registered briefing read.
pub(crate) const QUERY_KEY: &str = "crew.briefing.read.v1";

/// The narrow reader the host issues for one project. It exposes the briefing record reads and
/// nothing else; it performs no authority checks of its own, so the host must gate before use.
pub(crate) struct BriefingReader<'a> {
    store: &'a Store,
    scope: RequestScope<'a>,
    #[cfg(test)]
    read_hook: Option<Box<dyn Fn(&'static str) + Send + Sync>>,
}

impl<'a> BriefingReader<'a> {
    pub(crate) fn for_project(store: &'a Store, project_id: &'a str) -> Result<Self> {
        let scope = RequestScope::project(project_id)?;
        Ok(Self {
            store,
            scope,
            #[cfg(test)]
            read_hook: None,
        })
    }

    /// Test seam: observes each record group as it is read, so a test can cancel the call
    /// between two of `load_snapshot`'s reads deterministically.
    #[cfg(test)]
    pub(super) fn set_read_hook_for_test(
        &mut self,
        hook: impl Fn(&'static str) + Send + Sync + 'static,
    ) {
        self.read_hook = Some(Box::new(hook));
    }

    fn after_read(&self, _group: &'static str) {
        #[cfg(test)]
        if let Some(hook) = &self.read_hook {
            hook(_group);
        }
    }

    pub(crate) fn project_id(&self) -> &'a str {
        self.scope.id()
    }

    #[cfg(test)]
    pub(super) fn untrust_for_test(&self) {
        self.store.untrust_project_for_test(self.project_id());
    }

    #[cfg(test)]
    pub(super) fn decisions_for_test(&self) -> Result<Vec<CrewDecision>> {
        self.decisions()
    }

    #[cfg(test)]
    pub(super) fn checkpoints_for_test(&self) -> Result<Vec<CrewWorkerCheckpoint>> {
        self.checkpoints()
    }

    fn decisions(&self) -> Result<Vec<CrewDecision>> {
        let decisions = self.store.list_decisions(self.project_id())?;
        self.after_read("decisions");
        Ok(decisions)
    }

    fn checkpoints(&self) -> Result<Vec<CrewWorkerCheckpoint>> {
        let checkpoints = self.store.list_crew_worker_checkpoints(self.project_id())?;
        self.after_read("checkpoints");
        Ok(checkpoints)
    }

    fn observations(&self) -> Result<Vec<AlwaysOnObservation>> {
        let observations = self.store.list_always_on_observations(self.project_id())?;
        self.after_read("observations");
        Ok(observations)
    }

    fn features(&self) -> Result<Vec<CrewFeatureHealth>> {
        let features = self.store.list_crew_feature_health(self.project_id())?;
        self.after_read("features");
        Ok(features)
    }

    fn routines(&self) -> Result<Vec<CrewRoutineChain>> {
        let routines = self.store.list_crew_routine_chains(self.project_id())?;
        self.after_read("routines");
        Ok(routines)
    }

    fn paused_receipts(&self) -> Result<Vec<CrewRoutineReceipt>> {
        let receipts = self.store.list_crew_routine_receipts_by_status(
            self.project_id(),
            RoutineReceiptStatus::PausedForApproval,
        )?;
        self.after_read("paused_receipts");
        Ok(receipts)
    }

    fn dispatched_receipts(&self) -> Result<Vec<CrewRoutineReceipt>> {
        let receipts = self.store.list_crew_routine_receipts_by_status(
            self.project_id(),
            RoutineReceiptStatus::Dispatched,
        )?;
        self.after_read("dispatched_receipts");
        Ok(receipts)
    }

    fn maintenance_jobs(&self) -> Result<Vec<AutonomousMaintenanceJob>> {
        let jobs = self.store.list_maintenance_jobs(self.project_id())?;
        self.after_read("maintenance_jobs");
        Ok(jobs)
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

pub(crate) const BRIEFING_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.crew.return-briefing",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Project,
    provides: QUERY_KEY,
    requires: &[],
};

#[cfg(test)]
pub(crate) type SnapshotLoader =
    fn(&BriefingReader<'_>, &str, CallCancel<'_>) -> Result<BriefingSnapshot>;

struct BriefingHandler {
    #[cfg(test)]
    load: SnapshotLoader,
}

impl QueryHandler<BriefingQuery> for BriefingHandler {
    fn read(&self, call: Call<'_, BriefingQuery>) -> Result<CrewReturnBriefing> {
        #[cfg(test)]
        let snapshot = (self.load)(&call.reader, &call.input.generated_at, call.cancel)?;
        #[cfg(not(test))]
        let snapshot = load_snapshot(&call.reader, &call.input.generated_at, call.cancel)?;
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
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let maintenance_jobs = reader.maintenance_jobs()?;
    Ok(BriefingSnapshot {
        project_id: reader.project_id().to_owned(),
        decisions,
        checkpoints,
        observations,
        features,
        routines,
        paused_receipts,
        dispatched_receipts,
        maintenance_jobs,
        generated_at: generated_at.to_owned(),
    })
}

/// Registers the Return Briefing query plugin.
pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<BriefingQuery>(BRIEFING_PLUGIN, |_deps| {
        Ok(Box::new(BriefingHandler {
            #[cfg(test)]
            load: load_snapshot,
        }) as Box<dyn QueryHandler<BriefingQuery>>)
    })
}

/// Test seam: registers the briefing query with a chosen snapshot loader so tests can exercise
/// fallback gates on read failures without a broken store.
#[cfg(test)]
pub(crate) fn register_kernel_with_loader(
    builder: &mut RegistryBuilder,
    load: SnapshotLoader,
) -> BuildResult<()> {
    builder.register_query::<BriefingQuery>(BRIEFING_PLUGIN, move |_deps| {
        Ok(Box::new(BriefingHandler { load }) as Box<dyn QueryHandler<BriefingQuery>>)
    })
}
