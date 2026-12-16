//! Reviewer backtest (Preview, slice 4n).

mod api;
pub use orbyn_crew::backtest::{escape_log, history, outcomes, replay, score, settings};
#[cfg(test)]
mod replay_tests;

#[cfg(any(test, feature = "test-support"))]
pub use api::ScriptedRunner;
pub(crate) use api::Slot;
pub use escape_log::{CommitFiles, EscapeLog, GitCommitFiles};
pub use history::{
    DEFAULT_HISTORY_DAYS, HISTORY_DAYS, MAX_HISTORY_DAYS, MIN_HISTORY_DAYS, OUTCOME_DAYS, PastPr,
    eligible_prs, eligible_prs_for_days,
};
pub use outcomes::{
    Escape, EscapeRead, EscapeSource, FixtureEscapes, NoEscapeLog, NotMeasured, Unresolved, Window,
};
#[cfg(test)]
pub(crate) use replay::run;
pub use replay::{
    BacktestReport, BacktestRequest, LaneKind, LaneReplay, LaneReport, LaneResult, LaneRunner,
    LaneSpec, ReplayFailed, ReplayedFinding, STOPPED_BY_PERSON, report,
};
pub use score::{
    LaneScore, Outcome, PRECISION_MIN_FINDINGS, PastFinding, RECALL_MIN_ESCAPES, Rate, from_counts,
    match_escape, rates, score_lanes,
};
pub(crate) use settings::{settings_audit_record, validate_settings_value};
