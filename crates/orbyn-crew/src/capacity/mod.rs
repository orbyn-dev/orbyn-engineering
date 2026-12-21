pub mod backpressure;
pub mod batch;
pub mod coverage;
pub mod sampling;
pub mod window;

pub use backpressure::{StartDecision, start_allowed, waiting_count};
pub use batch::{BATCH_SIZE, close_batch, sample_after_merge};
pub use coverage::{
    AREA_COVERAGE_FILES_MAX, AreaCoverage, AreaCoverageFiles, AreaFileCoverage, CoverageMap,
    EngineCoverage, MergeProvenance, area_coverage_files, coverage,
};
pub use sampling::{Seeded, choose, plan_size};
pub use window::{
    CapacityDecision, CapacityLedgerSnapshot, CapacityReservation, CapacityReservationRequest,
    CapacityResource, CapacitySettlement, CapacitySettlementError, CapacitySettlementReceipt,
    CommittedUsage, OperatingWindowBudget, OperatingWindowLedger, ReservedUsage, WindowOverride,
};

pub use orbyn_util::util::primitives::crew_types::{
    Author, AuthoredHunk, CapacitySettings, DEFAULT_LIMIT, Hunk, PausedKind, Priority, Sampling,
};

/// The trigger of a Crew-started start: its kind and a stable key (an id or hash, never text), so the same trigger
/// refused again is one held row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PausedTrigger {
    pub kind: PausedKind,
    pub key: String,
}
