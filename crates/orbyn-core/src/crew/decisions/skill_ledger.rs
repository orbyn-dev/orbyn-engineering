//! Per-run skill read-proof ledger methods, kept apart from decision resolution so
//! both files stay under the structure cap.

use orbyn_contracts::{CrewRunSkillLedgerEntry, SkillReadState, SkillSatisfiedState};

use crate::app::Core;
use crate::error::Result;
use crate::util::{new_id, now};

impl Core {
    /// Reads all observed skill-load telemetry entries recorded for `run_id`.
    pub fn run_skill_reads(&self, run_id: &str) -> Result<Vec<CrewRunSkillLedgerEntry>> {
        self.store.run_skill_reads(run_id)
    }

    /// Records an authenticated MCP `skill_load` read in `crew_run_skill_ledger`.
    /// Only a complete root `SKILL.md` is `verified_mcp`, with the keyed verification
    /// obligations attached; a capped reply or a supporting-file read is `partial_mcp`,
    /// never a verified badge, and carries no obligations. `satisfied_state` stays
    /// `Unknown` until a verification gate decides it. The run's `skill.loaded` /
    /// `skill.partial` event still carries the delivered and original digests, byte
    /// counts and truncation flag for evidence.
    pub(crate) fn record_mcp_skill_read(
        &self,
        run_id: &str,
        project_id: &str,
        skill_name: &str,
        skill_revision: &str,
        partial: bool,
    ) -> Result<()> {
        let entry = CrewRunSkillLedgerEntry {
            id: new_id(),
            run_id: run_id.to_owned(),
            project_id: project_id.to_owned(),
            skill_name: skill_name.to_owned(),
            skill_revision: skill_revision.to_owned(),
            selection_reason: "mcp_skill_load".into(),
            delivery_route: "mcp".into(),
            observed_read_state: if partial {
                SkillReadState::PartialMcp
            } else {
                SkillReadState::VerifiedMcp
            },
            obligations: if partial {
                Vec::new()
            } else {
                super::verify_link::obligation_ids(skill_name)
            },
            satisfied_state: SkillSatisfiedState::Unknown,
            recorded_at: now(),
        };
        self.store.record_skill_read(&entry)
    }
}
