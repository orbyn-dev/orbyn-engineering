//! Autopilot merge queue, forge intents, forecast, watch, and bisect contracts.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{AutopilotLogRow, AutopilotRisk};

wire! {
/// One task asked to merge.
pub struct AutopilotQueueEntry {
    pub task_id: String,
    pub crew_id: String,
    /// `queued`, `blocked`, `waiting`, `merging`, `merged` or `rejected`.
    pub state: String,
    pub risk: AutopilotRisk,
    pub reasons: Vec<String>,
    pub areas: Vec<String>,
    pub samples: Vec<String>,
    pub engine: String,
    pub files: u32,
    pub lines: u32,
    pub mode: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub note: Option<String>,
    /// A person let it go.
    pub released: bool,
    #[ts(type = "number")]
    pub queued_unix: i64,
    /// Entries ahead of it that are queued or blocked on the same branch. A forge entry waiting on a person is not counted: the
    /// lane skips it.
    pub ahead: u32,
    /// The forge merge intent of this entry, when it has one: where it stands and the revision a person's answer must name.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub forge: Option<AutopilotForgeIntent>,
}
}

wire! {
/// Where a forge merge intent stands. `phase` is `prepared`, `publishing`, `awaiting_ci`, `merge_requested`, `merged`,
/// `needs_person` or `rejected`. A `needs_person` intent is answered with its `revision`.
pub struct AutopilotForgeIntent {
    pub phase: String,
    #[ts(type = "number")]
    pub revision: i64,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub pull: Option<u64>,
    /// For a corrective PR: what Core keeps until the correction is complete. Core never deletes the pushed branch on the forge.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub correction: Option<AutopilotCorrectionLeftovers>,
}
}

wire! {
/// The local checkout, object reference and forge branch a corrective PR leaves behind until it is complete and nothing reads it.
pub struct AutopilotCorrectionLeftovers {
    pub checkout: String,
    pub reference: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub branch: Option<String>,
}
}

wire_enum! {
/// What a person does with a forge merge that needs one. `reject` drops it; `retry` sends it back to be checked again.
pub enum CrewForgeAction {
    Reject,
    Retry,
}
}

wire! {
/// A person's answer for a forge merge that needs one (`POST /api/crew/autopilot/merge-queue/{id}/resolve`). `seen_revision` is the
/// intent's revision the person saw; an intent that has moved on is refused with `stale`.
pub struct CrewForgeResolve {
    pub action: CrewForgeAction,
    #[ts(type = "number")]
    pub seen_revision: i64,
}
}

wire! {
/// What the answer did. `outcome` is `rejected`, `retry` (the intent is back in the pipeline) or `merged` (the forge already had the
/// merge, so the intent is recorded as merged and the answer asked for is not applied).
pub struct CrewForgeResolved {
    pub task_id: String,
    pub outcome: String,
    pub phase: String,
    #[ts(type = "number")]
    pub revision: i64,
}
}

wire! {
/// What the queue will do next, from what is stored, and what a dry run of the queued candidates' merges onto the branch
/// says: a candidate that conflicts now is reported before the queue reaches it. The dry run is a local `git merge-tree`;
/// it is not the dependency-graph forecast the plan draws, which needs the router's task graph.
pub struct AutopilotForecast {
    /// The queued entry that merges first when the queue is processed.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub next_task_id: Option<String>,
    pub queued: u32,
    pub blocked: u32,
    pub waiting_for_person: u32,
    /// The queued candidates the dry run covered, in queue order. A candidate whose repository or commit cannot be read
    /// locally is left out rather than guessed at, so this can be smaller than `queued + blocked`.
    pub checked: u32,
    /// The dry run says at least one covered candidate would conflict with the branch as it stands now.
    pub conflict_forecast: bool,
    /// The covered candidates that would conflict now, in queue order: which task, its candidate commit and the files the
    /// dry run reports. Empty when nothing conflicts, or when there was nothing to check locally.
    pub conflicts: Vec<AutopilotForecastConflict>,
}
}

wire! {
/// One queued candidate a dry-run merge says would conflict with the branch now.
pub struct AutopilotForecastConflict {
    pub task_id: String,
    /// The candidate commit the dry run merged onto the branch tip.
    pub merge_commit: String,
    /// The files the dry run reports as conflicting, at most 20.
    pub paths: Vec<String>,
}
}

wire! {
pub struct AutopilotMergeQueue {
    pub entries: Vec<AutopilotQueueEntry>,
    pub total: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub next_offset: Option<u32>,
    pub forecast: AutopilotForecast,
}
}

wire! {
/// What the watch on main found for one merge.
pub struct AutopilotWatchRow {
    pub task_id: String,
    pub merge_commit: String,
    pub risk: AutopilotRisk,
    /// `unknown` (not watched yet), `green` or `broken`.
    pub watch: String,
    /// `waiting`, `looks_good`, `commented` or `reverted`.
    pub review_state: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub needs_person: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reverted_commit: Option<String>,
    /// Why a person reverted it, when they said; none otherwise and until the merge reads `reverted`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reverted_reason: Option<String>,
    #[serde(default)]
    pub flaky: bool,
    #[ts(type = "number")]
    pub merged_unix: i64,
}
}

wire! {
/// A watch on main bisecting now, as it stood when the read was made. Progress is kept in memory only, so it lasts while the
/// watch runs: the outcome is stored as the merge rows and the ledger, and a restart keeps the outcome but not the progress.
pub struct AutopilotBisect {
    /// `checking_tip`, `checking_boundary`, `bisecting`, `confirming` or `checking_parent`.
    pub phase: String,
    /// The check runs that have finished, and the most this bisect can run. Each one is a real run of the repository's
    /// checks at that commit.
    pub tested: u32,
    pub steps: u32,
    /// While bisecting, the last commit known to pass and the first known to fail, which bound the cause.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub after: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub before: Option<String>,
    /// The commit whose checks are running now, while one is in flight.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub testing: Option<String>,
    /// Each finished run, oldest first: the commit and whether the checks passed there.
    pub checked: Vec<AutopilotBisectCheck>,
}
}

wire! {
/// One finished check run of a bisect in progress.
pub struct AutopilotBisectCheck {
    pub commit: String,
    /// Whether the repository's checks passed at that commit.
    pub passes: bool,
}
}

wire! {
/// The repository check that failed at the commit that broke main: its command line, its exit code when it ended with one,
/// and the last lines of its output, redacted, at most 600 characters.
pub struct AutopilotFailingCheck {
    pub command: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub exit_code: Option<i32>,
    pub output: String,
}
}

wire! {
/// The check run that made the crew certain which merge broke main, and why it was certain.
pub struct AutopilotCertainRun {
    /// The run of the repository's checks that made the cause certain: the first run of a watch is 1.
    #[ts(type = "number")]
    pub run: u64,
    /// Why the crew was certain, in one plain sentence.
    pub reason: String,
}
}

wire! {
pub struct AutopilotWatch {
    pub rows: Vec<AutopilotWatchRow>,
    pub total: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub next_offset: Option<u32>,
    pub broken: u32,
    pub unwatched: u32,
    /// The latest breaks, reverts and notices, newest first.
    pub recent: Vec<AutopilotLogRow>,
    /// The bisect a watch is running now, or none. It is kept in memory only.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub bisect: Option<AutopilotBisect>,
}
}
