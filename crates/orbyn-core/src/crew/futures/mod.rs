//! Synthetic experiments in a trusted project. No experiment runs target code, edits a checkout,
//! starts an engine, or turns a product decision into an authorization grant.

mod dna;
pub use orbyn_crew::futures::{paradox, scenarios};
mod runtime;
pub mod simulator;

#[cfg(test)]
pub(crate) use dna::resolve as dna_resolve_for_test;
pub(crate) use dna::{changed_obligations, obligations};

#[cfg(test)]
mod simulator_tests;
#[cfg(test)]
mod tests;
