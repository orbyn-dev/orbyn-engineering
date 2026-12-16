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
    /// A capped response is recorded as `partial_mcp`, never as `verified_mcp`: full
    /// delivery is not established, so it never gets a full-delivery badge. The run's
    /// `skill.loaded` event still carries the delivered and original digests, byte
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
            obligations: Vec::new(),
            satisfied_state: SkillSatisfiedState::Verified,
            recorded_at: now(),
        };
        self.store.record_skill_read(&entry)
    }
}
