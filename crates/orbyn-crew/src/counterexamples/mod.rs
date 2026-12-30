//! Pure Counterexamples scenario engine.
//!
//! The engine is deterministic and IO-free: it validates declarative scenarios,
//! generates a bounded set of replay schedules, judges observed frames against
//! the scenario's rule, reduces a failing schedule while the failure persists
//! and classifies four-version comparisons and product differences. A runner
//! supplied by the caller owns every observation; nothing here starts a process,
//! reads a file, calls a model or depends on a clock. Futures stays separate.

mod compare;
mod explore;
pub mod immunity;
mod judge;
mod scenario;
mod shrink;
mod trace;

#[cfg(test)]
mod tests;

pub use compare::{
    CandidateChange, Classification, ComparisonReport, DecisionOutcome, DecisionQuestion,
    DecisionReport, FixRun, FourVersion, MAX_PAIR_SELECTIONS, PairSelection, SelectedPair, Version,
    VersionResult, VersionStatus, VersionStatuses, compare_versions, decision_needed, select_pairs,
};
pub use explore::{
    HOLD_QUICK_MS, HOLD_SLOW_MS, ReplyPlan, Schedule, Variation, generate_schedules,
    unseen_variation,
};
pub use judge::{Observation, Sample, ScheduleResult, Terminal, Verdict, ViolationKind, judge};
pub use scenario::{
    Budget, CacheMode, DEFAULT_BUDGET_MS, FixtureKind, ITEM_KEY_MAX_CHARS, ITEM_TEXT_MAX_CHARS,
    MAX_BUDGET_MS, MAX_ITEMS, MAX_REPEATS, MAX_SCHEDULES, MAX_STEPS, MIN_BUDGET_MS, MIN_ITEMS,
    MIN_REPEATS, Rule, ScenarioError, ScenarioItem, ScenarioSpec, ScenarioStep, TITLE_MAX_CHARS,
};
pub use shrink::{
    Confidence, MAX_SHRINK_ATTEMPTS, Reduction, STABILITY_REPEATS, Stability, reduce,
    reduce_with_limit, reduction_candidates, stability,
};
pub use trace::{MAX_DECISION_FRAMES, ObservableDifference, Trace, VisibleFrame, visible_trace};
