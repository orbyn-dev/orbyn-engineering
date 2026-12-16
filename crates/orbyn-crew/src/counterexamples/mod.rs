//! Pure Counterexamples engine: bounded schedules, frame-rule judging, shrinking and
//! four-version classification. No IO, no clock, no subprocess, no store, no model.
//! A scenario is allowlisted declarative data; this module only reads it and never executes it.

mod compare;
mod judge;
mod schedule;
mod shrink;
#[cfg(test)]
mod tests;

pub use compare::{
    ChangeScope, FourVersionClass, candidate_pairs, classify_four, decision_needed,
    first_divergence, pairs_relevant,
};
pub use judge::{VerificationVerdict, confidence_for_repeat, judge, violation_in};
pub use schedule::{
    Budget, DEFAULT_MAX_SCHEDULES, DEFAULT_REPEATS, DEFAULT_REPLAY_MS, PlannedSchedule,
    generate_schedules,
};
pub use shrink::{MAX_REDUCTION_CANDIDATES, reduction_candidates};
