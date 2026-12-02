//! What the verifier checks. Only the core and the verifier ever see it (H1).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::check::{CheckParams, CrewCheck};
use super::common::{CrewError, Verdict, count, envelope};
use super::text::{CrewHash, CrewPathPattern};

crew_object! {
/// The checks for a brief, and the paths they run or read. Never sent to a worker.
/// Stored apart from the brief, so the type a worker reads cannot carry it.
pub struct AnswerKey {
    /// The brief this key belongs to.
    pub brief: CrewHash,
    pub checks: Vec<CrewCheck>,
    /// Every file the checks run or read. A brief's write leases never overlap them.
    pub protected_paths: Vec<CrewPathPattern>,
}
}

impl AnswerKey {
    pub fn validate(&self) -> Verdict {
        envelope(self.v, &self.author)?;
        count("checks", self.checks.len(), 1, usize::MAX)?;
        count("protected_paths", self.protected_paths.len(), 0, 256)?;
        self.checks.iter().try_for_each(CrewCheck::validate)?;
        // A baseline the worker could rewrite would let it pass its own comparison: it has to be a protected file.
        for check in &self.checks {
            if let Ok(CheckParams::Visual(p)) = check.typed_params() {
                let baseline =
                    CrewPathPattern::new(p.baseline.as_str()).map_err(CrewError::invalid)?;
                if !self
                    .protected_paths
                    .iter()
                    .any(|pattern| pattern.overlaps(&baseline))
                {
                    return Err(CrewError::invalid(format!(
                        "checks: the baseline {} of a visual_compare is listed in protected_paths",
                        p.baseline.as_str()
                    )));
                }
            }
        }
        Ok(())
    }
}
