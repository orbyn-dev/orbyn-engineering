//! Counterexamples: executable engineering scenarios, bounded exploration, evidence,
//! findings and playable decisions. A scenario is a small declarative record over an
//! allowlisted, code-owned fixture. No request supplies a program, path, URL, selector,
//! script or executable skill; scenario prose is display text only.

mod comparison;
mod finding;
mod retention;
mod run;
mod runner;
mod scenario;

pub use comparison::*;
pub use finding::*;
pub use retention::*;
pub use run::*;
pub use runner::*;
pub use scenario::*;
