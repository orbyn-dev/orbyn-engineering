//! Review capacity (Preview): how many merges wait for a person, when a new low-priority start from Crew
//! pauses, and which low-risk merges are sampled for a closer look. Everything here is pure: no store, no
//! process, no file and no model. The facts come in, a decision goes out. `provenance` is the exception: it runs git
//! for a merged range and writes a local note.

// The start check and the merge hook (`hooks`) call the settings, `Priority`, the backpressure decision,
// `provenance::record_at_merge` and the sampling run (`batch`).
#![allow(dead_code, unused_imports)]

mod api;
mod backpressure;
mod batch;
mod coverage;
mod hooks;
mod provenance;
mod sampling;

pub use backpressure::{StartDecision, start_allowed, waiting_count};
pub(crate) use batch::{BATCH_SIZE, close_batch, sample_after_merge};
pub use coverage::{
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

pub use crate::util::primitives::crew_types::{
    CapacitySettings, DEFAULT_LIMIT, PausedKind, Priority, Sampling,
};

/// The trigger of a Crew-started start: its kind and a stable key (an id or hash, never text), so the same trigger
/// refused again is one held row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PausedTrigger {
    pub kind: PausedKind,
    pub key: String,
}
