//! Synthetic experiments in a trusted project. No experiment runs target code, edits a checkout,
//! starts an engine, or turns a product decision into an authorization grant.

mod dna;
pub use orbyn_crew::futures::{paradox, scenarios};
mod rehearsal_runtime;
mod runtime;
pub mod simulator;

pub use rehearsal_runtime::{is_rehearsal_evidence_current, plan_migration_rehearsal_trigger};

#[cfg(test)]
pub(crate) use dna::resolve as dna_resolve_for_test;
pub(crate) use dna::{changed_obligations, obligations};

#[cfg(test)]
mod rehearsal_runtime_tests;
#[cfg(test)]
mod simulator_tests;
#[cfg(test)]
mod tests;
