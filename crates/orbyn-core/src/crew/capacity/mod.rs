//! Review capacity (Preview).

mod api;
use orbyn_crew::capacity::coverage as coverage_mod;
pub use orbyn_crew::capacity::{backpressure, batch, sampling};
mod hooks;
mod provenance;
mod window;

pub use backpressure::{StartDecision, start_allowed, waiting_count};
pub(crate) use batch::sample_after_merge;
#[cfg(test)]
pub(crate) use batch::{BATCH_SIZE, close_batch};
pub use coverage_mod::{MergeProvenance, area_coverage_files, coverage};
pub(crate) use hooks::{FIX_WAITING, paused_by_capacity};
#[cfg(test)]
pub(crate) use hooks::{record_provenance, retry_provenance};
#[cfg(test)]
pub(crate) use provenance::attribute_by_blame;
pub use provenance::{Author, record_at_merge};
#[cfg(test)]
pub use provenance::{AuthoredHunk, Hunk, NOTE_REF, hunks_of};
pub use sampling::plan_size;

pub use orbyn_crew::capacity::{
    CapacityDecision, CapacityLedgerSnapshot, CapacityReservation, CapacityReservationRequest,
    CapacityResource, CapacitySettings, CapacitySettlement, CapacitySettlementError,
    CapacitySettlementReceipt, CommittedUsage, OperatingWindowBudget, OperatingWindowLedger,
    PausedKind, PausedTrigger, Priority, ReservedUsage, Sampling, WindowOverride,
};
