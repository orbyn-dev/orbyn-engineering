//! The reviewer backtest (Preview, slice 4n) as the routes show it. Budgets are tokens per engine and are never added
//! up: there is no total anywhere, and no money field. A rate with no escape log behind it is not a zero: the lane says
//! `not_measured` and carries no score.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// What a replayed lane is. A builder lane does not exist: a backtest replays reviews and checks only.
pub enum BacktestLaneKind { Review, Check }
}
wire_enum! {
pub enum BacktestState { Estimated, Running, Stopped, Finished, Failed }
}
wire_enum! {
pub enum BacktestLaneState { Pending, Running, Stopped, Failed, Done }
}
wire_enum! {
/// Whether a lane has a score. `not_measured`: the escape log cannot say, so only the finding count shows.
/// `unscored`: the lane failed or has not finished.
pub enum BacktestLaneOutcome { Scored, NotMeasured, Unscored }
}

wire! {
/// A share with its sample size, so a screen can say "3 of 5". `permille` is rounded down.
pub struct BacktestRate { pub numerator: u32, pub denominator: u32, pub permille: u32 }
}
wire! {
/// One lane's counts, and its rates once there are enough of them: recall from 5 escapes, precision from 10 findings.
/// Below those only the counts show. A finding that matches no escape is unmatched, never wrong.
pub struct LaneScore {
    pub recall: Option<BacktestRate>,
    pub precision: Option<BacktestRate>,
    pub escapes_n: u32,
    pub findings_n: u32,
    pub unmatched_n: u32,
}
}

wire! {
/// A lane to replay, on one engine and model.
#[serde(deny_unknown_fields)]
pub struct BacktestLaneInput {
    pub lane: String,
    pub engine: String,
    pub model: String,
    pub kind: BacktestLaneKind,
}
}
wire! {
/// The token budget of one engine. Each engine has its own; they are never summed or pooled.
#[serde(deny_unknown_fields)]
pub struct BacktestEngineBudget {
    pub engine: String,
    #[ts(type = "number")]
    pub tokens: u64,
}
}
wire! {
/// A person's request to start a backtest. Any other field is refused.
#[serde(deny_unknown_fields)]
pub struct BacktestStartInput {
    pub project: String,
    pub lanes: Vec<BacktestLaneInput>,
    pub budgets: Vec<BacktestEngineBudget>,
}
}

wire! {
/// How many replays one lane would make, and its deterministic token estimate. Information only: it never changes
/// which engine the router picks.
pub struct BacktestEstimateLane {
    pub lane: String,
    pub engine: String,
    pub model: String,
    pub replays: u32,
    #[serde(default)]
    #[ts(type = "number")]
    pub estimated_tokens: u64,
}
}
wire! {
/// One engine whose estimated replay tokens exceed its saved per-engine run budget.
pub struct BacktestBudgetOverrun {
    pub engine: String,
    #[ts(type = "number")]
    pub estimated_tokens: u64,
    #[ts(type = "number")]
    pub budget_tokens: u64,
    #[ts(type = "number")]
    pub over_by_tokens: u64,
}
}
wire! {
/// The size of a backtest before a person starts it. Nothing runs and nothing is stored to make it.
pub struct BacktestEstimate {
    pub project: String,
    pub history_days: u32,
    pub outcome_days: u32,
    /// Merges the project recorded within the history window (`30..=history_days` days ago): the ones a replay may use.
    pub eligible_prs: u32,
    pub lanes: Vec<BacktestEstimateLane>,
    /// False when the escape log cannot say: it holds no escape, cannot be read whole (damaged or over its cap) or is
    /// absent. The report then shows "Not measured" for outcomes.
    pub outcomes_measured: bool,
    /// The run in progress, when there is one: only one runs at a time.
    pub running: Option<String>,
    /// Engines whose deterministic estimate exceeds their saved per-engine token budget.
    #[serde(default)]
    pub over_budget: Vec<BacktestBudgetOverrun>,
}
}

wire! {
/// Saved per-project opt-in reviewer backtest configuration stored in `project_preferences`. Budgets are tokens per
/// engine and are never summed; `configured` is false until a person saves settings for the project.
pub struct BacktestSettings {
    pub project: String,
    pub configured: bool,
    pub history_days: u32,
    pub lanes: Vec<BacktestLaneInput>,
    pub budgets: Vec<BacktestEngineBudget>,
}
}

impl Default for BacktestSettings {
    fn default() -> Self {
        Self {
            project: String::new(),
            configured: false,
            history_days: 180,
            lanes: Vec::new(),
            budgets: Vec::new(),
        }
    }
}

wire! {
/// A person's request to save per-project opt-in reviewer backtest settings. Any other field is refused.
#[serde(deny_unknown_fields)]
pub struct UpdateBacktestSettingsBody {
    pub project: String,
    #[serde(default)]
    pub history_days: Option<u32>,
    pub lanes: Vec<BacktestLaneInput>,
    pub budgets: Vec<BacktestEngineBudget>,
}
}

wire! {
pub struct BacktestLaneRun {
    pub lane: String,
    pub engine: String,
    pub model: String,
    /// The kind the lane was started as. Null only for a run recorded before a lane kept its kind: unknown, never
    /// guessed as a review.
    pub kind: Option<BacktestLaneKind>,
    pub state: BacktestLaneState,
    #[ts(type = "number")]
    pub tokens_used: u64,
    pub outcome: BacktestLaneOutcome,
    pub findings_n: u32,
    /// Confirmed escapes in the window that could not be matched because the files of their fix or revert could not be
    /// read. Counted here beside the score and never inside it; null unless `outcome` is `scored`.
    pub unresolved_n: Option<u32>,
    /// Present only when `outcome` is `scored`.
    pub score: Option<LaneScore>,
}
}
wire! {
/// A run and each of its lanes, as stored. `budgets` is one entry per engine and has no total.
pub struct BacktestRun {
    pub id: String,
    pub project: String,
    pub state: BacktestState,
    pub budgets: Vec<BacktestEngineBudget>,
    pub stop_reason: Option<String>,
    #[ts(type = "number")]
    pub created_unix: i64,
    #[ts(type = "number | null")]
    pub finished_unix: Option<i64>,
    pub lanes: Vec<BacktestLaneRun>,
}
}

wire! {
/// One lane of a start input: what it is, what it runs on, and the kind the run started it as. A field a run did not
/// record is null, never filled in with a guess.
pub struct BacktestStartLane {
    pub lane: String,
    pub engine: String,
    pub model: String,
    pub kind: Option<BacktestLaneKind>,
}
}
wire! {
/// The lanes and the per-engine token budgets one run was started with.
pub struct BacktestStartRun {
    pub id: String,
    pub state: BacktestState,
    pub lanes: Vec<BacktestStartLane>,
    /// One entry per engine, never summed and with no total.
    pub budgets: Vec<BacktestEngineBudget>,
}
}
wire! {
/// The input a start request needs, as far as the service can serve it: the saved opt-in settings (`settings`), plus
/// the lanes and per-engine token budgets of a run the project already had (`run`). Reads only, and nothing is invented:
/// `run` is null when the project never ran a backtest, and `settings.configured` is false when no opt-in settings were
/// saved yet.
pub struct BacktestStartView {
    pub project: String,
    /// The project's most recent backtest, when there is one.
    pub run: Option<BacktestStartRun>,
    /// The project's saved opt-in backtest settings (`configured: false` when unset).
    #[serde(default)]
    pub settings: BacktestSettings,
}
}
