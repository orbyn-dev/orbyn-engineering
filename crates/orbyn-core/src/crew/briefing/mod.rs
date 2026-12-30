//! Crew Return Briefing (Phase 6).
//! Pure SQLite aggregation with **0 LLM calls**: summarizes verified outcomes,
//! unresolved blockers, decisions needing attention, discovered regressions,
//! paused checkpoints, and recommended next actions from durable local state.
//!
//! `kernel` registers the typed `crew.briefing.read.v1` query; `read` holds the pure
//! snapshot/aggregation shared by the registered query and the legacy read. The host
//! method keeps its own gates and store reads as the fallback (the compiled default
//! selects the registered query; `ORBYN_KERNEL_READS=legacy` restores the original path).

use orbyn_contracts::{CrewReturnBriefing, RoutineReceiptStatus};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::now;

pub(crate) mod kernel;
pub mod outcome_digest;
mod outcome_digest_store;
pub(crate) mod read;

pub use outcome_digest::{
    CandidateOutcomeEvidence, CandidateOutcomeInput, CandidateOutcomeState, OutcomeDigestReport,
    aggregate_outcome_digest,
};

#[cfg(test)]
mod outcome_digest_store_tests;
#[cfg(test)]
mod outcome_digest_tests;
#[cfg(test)]
mod tests;

impl Core {
    /// Returns the deterministic, LLM-free Return Briefing for a trusted project.
    ///
    /// When the trusted local pilot selection names `crew.briefing.read.v1`, the read runs through
    /// the registered Kernel query; otherwise, and whenever that registered path is unavailable or
    /// fails internally, the untouched original end-to-end method serves it. Authorization and
    /// domain refusals from the registered path are returned unchanged and never retried through
    /// the original path.
    pub fn crew_return_briefing(&self, project_id: &str) -> Result<CrewReturnBriefing> {
        if !self.kernel_read_selected(kernel::QUERY_KEY) {
            return self.crew_return_briefing_original(project_id);
        }
        self.crew_preview_only()?;
        let owner = self.store.project(project_id)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let reader = kernel::BriefingReader::for_project(&self.store, project_id)?;
        let input = kernel::BriefingInput {
            generated_at: now(),
        };
        static FALLBACK_WARNED: std::sync::Once = std::sync::Once::new();
        self.invoke_or_original::<kernel::BriefingQuery>(reader, input, &FALLBACK_WARNED, || {
            self.crew_return_briefing_original(project_id)
        })
    }

    /// The end-to-end Return Briefing implementation, kept as the independent fallback
    /// during the Kernel migration. It keeps its own gates and store read order and reuses
    /// the pure snapshot aggregation.
    pub(crate) fn crew_return_briefing_original(
        &self,
        project_id: &str,
    ) -> Result<CrewReturnBriefing> {
        self.crew_preview_only()?;
        let owner = self.store.project(project_id)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let decisions = self.store.list_decisions(project_id)?;
        let checkpoints = self.store.list_crew_worker_checkpoints(project_id)?;
        let observations = self.store.list_always_on_observations(project_id)?;
        let features = self.store.list_crew_feature_health(project_id)?;
        let routines = self.store.list_crew_routine_chains(project_id)?;
        let paused_receipts = self.store.list_crew_routine_receipts_by_status(
            project_id,
            RoutineReceiptStatus::PausedForApproval,
        )?;
        let dispatched_receipts = self
            .store
            .list_crew_routine_receipts_by_status(project_id, RoutineReceiptStatus::Dispatched)?;
        let maintenance_jobs = self.store.list_maintenance_jobs(project_id)?;
        Ok(read::aggregate(read::BriefingSnapshot {
            project_id: project_id.to_owned(),
            decisions,
            checkpoints,
            observations,
            features,
            routines,
            paused_receipts,
            dispatched_receipts,
            maintenance_jobs,
            generated_at: now(),
        }))
    }
}
