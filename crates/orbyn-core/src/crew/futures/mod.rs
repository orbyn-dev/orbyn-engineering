//! Synthetic experiments in a trusted project. No experiment runs target code, edits a checkout,
//! starts an engine, or turns a product decision into an authorization grant.

mod dna;
pub mod paradox;
mod runtime;
pub mod scenarios;

pub(crate) use dna::{changed_obligations, obligations};

#[cfg(test)]
mod tests;
