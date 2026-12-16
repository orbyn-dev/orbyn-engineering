//! Closed-task Crew evidence artifact retention and manual pruning.

use orbyn_contracts::FlowArtifactPrunedReason;

#[allow(unused_imports)]
pub use orbyn_crew::workspace::artifact_retention::{
    DEFAULT_ARTIFACT_RETENTION_DAYS, delete_task_artifact_blobs,
};

use crate::app::Core;
use crate::error::Result;

impl Core {
    /// Prunes local artifact blobs for closed task `task_id` (and any closed linked fix tasks, so
    /// Flow's `building` view and disk state stay consistent). Fails closed if `task_id` is invalid,
    /// missing, open, or has a non-final linked fix task. Idempotent across repeated calls.
    pub fn prune_crew_task_artifacts(
        &self,
        task_id: &str,
        reason: FlowArtifactPrunedReason,
        actor: &str,
    ) -> Result<usize> {
        orbyn_crew::workspace::artifact_retention::prune_crew_task_artifacts_in(
            &self.store,
            |tid| self.crew_page_evidence_dir(tid),
            task_id,
            reason,
            actor,
        )
    }

    /// Sweeps closed Crew tasks whose `updated_at <= now - retention_days` and prunes any
    /// unpruned local artifact blobs with reason `Retention`.
    pub fn prune_closed_crew_artifacts(&self, retention_days: i64) -> Result<usize> {
        orbyn_crew::workspace::artifact_retention::prune_closed_crew_artifacts_in(
            &self.store,
            |tid| self.crew_page_evidence_dir(tid),
            retention_days,
        )
    }
}
