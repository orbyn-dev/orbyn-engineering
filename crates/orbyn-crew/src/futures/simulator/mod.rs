//! Pure, deterministic, IO-free future-state simulator.
mod engine;
mod generator;
mod model;
#[cfg(test)]
mod tests;

pub use engine::{minimize_divergence, simulate_and_compare};
pub use generator::SyntheticHistoryGenerator;
pub use model::{
    DivergenceClass, DivergencePoint, ProfileVersion, SimOperation, SimScenario, SimulationReport,
    StepOutcome, StepTrace, StorageFaultMode, VirtualClock,
};
