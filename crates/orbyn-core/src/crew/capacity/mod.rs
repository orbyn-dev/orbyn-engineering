//! Review capacity (Preview).

#![allow(dead_code, unused_imports)]

mod api;
use orbyn_crew::capacity::coverage as coverage_mod;
pub use orbyn_crew::capacity::{backpressure, batch, sampling};
mod hooks;
mod provenance;
mod window;

pub use backpressure::{StartDecision, start_allowed, waiting_count};
pub(crate) use batch::{BATCH_SIZE, close_batch, sample_after_merge};
pub use coverage_mod::{
    AREA_COVERAGE_FILES_MAX, AreaCoverage, AreaCoverageFiles, AreaFileCoverage, CoverageMap,
    EngineCoverage, MergeProvenance, area_coverage_files, coverage,
};
pub(crate) use hooks::{FIX_WAITING, paused_by_capacity, record_provenance, retry_provenance};
pub(crate) use provenance::attribute_by_blame;
pub use provenance::{
    Author, AuthoredHunk, Hunk, NOTE_REF, Recorded, hunks_of, parse_blame, parse_diff,
    record_at_merge, split_by_author, trace_note,
};
pub use sampling::{Seeded, choose, plan_size};

pub use orbyn_crew::capacity::{
    CapacityDecision, CapacityLedgerSnapshot, CapacityReservation, CapacityReservationRequest,
    CapacityResource, CapacitySettings, CapacitySettlement, CapacitySettlementError,
    CapacitySettlementReceipt, CommittedUsage, DEFAULT_LIMIT, OperatingWindowBudget,
    OperatingWindowLedger, PausedKind, PausedTrigger, Priority, ReservedUsage, Sampling,
    WindowOverride,
};
