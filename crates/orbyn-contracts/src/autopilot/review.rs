//! Autopilot review queue, background reviews, revert estimates, and answer contracts.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use super::{AutopilotAreaMode, AutopilotAreaRecord, AutopilotCertainRun, AutopilotRisk};
use crate::crew::NeedsYouKind;
use crate::providers::background::{
    BackgroundBudget, BackgroundRunState, BackgroundStopReason, BackgroundTemplate,
};

wire! {
/// One merge in the after-merge Review queue.
pub struct AutopilotReviewItem {
    pub task_id: String,
    pub risk: AutopilotRisk,
    pub reasons: Vec<String>,
    pub merge_commit: String,
    pub before_commit: String,
    pub candidate: String,
    pub files: u32,
    pub lines: u32,
    #[ts(type = "number")]
    pub merged_unix: i64,
    #[serde(default)]
    #[ts(type = "number | null", optional)]
    pub due_unix: Option<i64>,
    pub overdue: bool,
    /// The checks, the reviewers by engine, the findings and what was fixed.
    pub proof: Value,
    pub not_verified: Vec<String>,
    /// The task's own usage as its result recorded it.
    pub cost: Value,
    /// `unknown`, `green` or `broken`.
    pub watch: String,
    /// A break the crew was not certain enough to revert; the person decides.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub needs_person: Option<String>,
    /// The areas of this merge that are lowered by the circuit breaker now, each with its record. Empty when none is.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<AutopilotAreaMode>>")]
    pub area_modes: Vec<AutopilotAreaMode>,
    /// The areas of this merge that recently earned `Full` and still hold it. Empty when none does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub promoted_areas: Vec<String>,
    /// The engine routed to build the task, when the task has a route decision.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub engine: Option<String>,
    /// The routed model, set with `engine`; redacted, at most 80 characters.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
    /// The check run that made the crew certain this merge broke main; absent when the break was not certain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub certain_run: Option<AutopilotCertainRun>,
    /// Where the merge stands: `pending` (waiting for the person) or `reverted`. A reverted merge stays in the read, below
    /// what waits. A merge the person answered with `looks_good` or `commented` leaves the read, so those two are not sent.
    #[serde(default = "pending_review_state")]
    pub review_state: String,
    /// Who reverted the merge, for a reverted merge only: `crew` (the watch on main, by itself) or `person`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reverted_by: Option<String>,
    /// Why it was reverted, as stored with the revert. Absent when the store holds no reason (it holds none today).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reverted_reason: Option<String>,
    /// The commit that reverted the merge on its branch, for a reverted merge.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub revert_commit: Option<String>,
    /// The corrective task that made the revert, when one did (a revert of a forge merge goes through a corrective task).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub revert_task_id: Option<String>,
}
}

fn pending_review_state() -> String {
    "pending".to_owned()
}

wire! {
/// The body of a comment preview: the merge commit the person saw and the comment text they are writing.
pub struct AutopilotCommentPreviewBody {
    pub merge_commit: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub text: Option<String>,
}
}

wire! {
/// The brief a comment would give the crew's fix task, built by the same function the comment answer uses. Nothing is stored.
pub struct AutopilotCommentPreview {
    /// The brief as a draft: the original task's brief with the outcome and stop condition the comment sets.
    pub brief: Value,
}
}

wire! {
pub struct AutopilotReviewQueue {
    pub items: Vec<AutopilotReviewItem>,
    pub total: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub next_offset: Option<u32>,
    /// The background runs that stopped without a merge and wait for the person, oldest first, one page. A merge's risk ranks
    /// the `items`; a background run has no risk, commit or diff, so it is listed beside them and carries its own state.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<AutopilotBackgroundReviewItem>>")]
    pub background_runs: Vec<AutopilotBackgroundReviewItem>,
    /// How many background runs wait in all. `background_runs` is the same `limit` and `offset` window of them as `items` is of
    /// the merges, and `next_offset` is set while either list has more.
    #[serde(default)]
    #[ts(optional, as = "Option<u32>")]
    pub background_total: u32,
    /// The waits the one needs-you field (KC3) names that this queue does not answer: the Inbox's items this queue does not
    /// answer, by kind, most first then by kind. The page says "N more wait for you in the Inbox" from these, and it is the
    /// same field the Inbox and the Taskboard read (not necessarily the same count: the board cards only work tasks). A review
    /// wait this queue owns is not here, and neither is a dismissed one.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<AutopilotWaitingElsewhere>>")]
    pub waiting_elsewhere: Vec<AutopilotWaitingElsewhere>,
    #[ts(type = "number")]
    pub now_unix: i64,
    /// Areas that recently earned `Full` and still hold it under a `Full` ceiling, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<AutopilotPromotedArea>>")]
    pub promoted_areas: Vec<AutopilotPromotedArea>,
}
}

wire! {
/// An area that recently earned `Full` and still holds it under a `Full` ceiling.
pub struct AutopilotPromotedArea {
    pub project_id: String,
    /// The area, scrubbed for display.
    pub area: String,
    /// The area as stored (`area_key` of the areas read).
    pub area_key: String,
    #[ts(type = "number")]
    pub promoted_at: i64,
    pub record: AutopilotAreaRecord,
}
}

wire! {
/// One kind of wait the Review queue does not answer, and how many: the Inbox's items this queue does not answer, from the
/// one needs-you field.
pub struct AutopilotWaitingElsewhere {
    pub kind: NeedsYouKind,
    pub count: u32,
}
}

wire! {
/// One background run in the Review queue: it stopped without a merge and waits for the person. It has no commit, diff or
/// risk; the run's state, why it stopped and what it spent are what a person reads. It is not here while running, and not
/// when the person's own switch stopped it.
pub struct AutopilotBackgroundReviewItem {
    pub run_id: String,
    pub crew_id: String,
    pub project_id: String,
    pub crew_name: String,
    pub template: BackgroundTemplate,
    pub state: BackgroundRunState,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub stop_reason: Option<BackgroundStopReason>,
    /// Why the run waits, in the core's plain words. Absent when the reason is the stored stop reason itself.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub review_reason: Option<String>,
    pub turns_spent: u32,
    pub minutes_spent: u32,
    pub budget: BackgroundBudget,
    pub started_at: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub ended_at: Option<String>,
}
}

wire! {
/// A later merge on the same branch that a revert has to leave alone or ask about.
pub struct AutopilotLaterMerge {
    pub task_id: String,
    pub merge_commit: String,
    pub risk: AutopilotRisk,
    /// The core's verdict: this merge changed a file the reverted merge also changed, or the core could not read either
    /// merge's files (it then assumes the worst). A revert alone is refused while any later merge depends.
    pub depends: bool,
}
}

wire_enum! {
/// What a revert takes with it: `alone` (the default) or `with_later`, which also reverts every later merge that depends on it.
pub enum AutopilotRevertScope {
    Alone,
    WithLater,
}
}

wire! {
/// What a revert would meet, read before the person asks for it. The check that decides is the core's: it makes the revert in a
/// scratch checkout and runs the repository's checks on the result, and it refuses when a later merge needs the one reverted.
pub struct AutopilotRevertCheck {
    pub task_id: String,
    pub merge_commit: String,
    pub already_reverted: bool,
    /// Merges after this one on the same branch, oldest first. Any of them may depend on it.
    pub later_merges: Vec<AutopilotLaterMerge>,
    pub truncated: bool,
    /// What the revert would cost, or none while the core knows nothing real about it. It is never the original task's cost.
    pub revert_estimate: Option<AutopilotRevertEstimate>,
}
}

wire! {
/// What a revert is expected to cost. Each part is present only when the core knows it.
pub struct AutopilotRevertEstimate {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub usd: Option<f64>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tokens: Option<u32>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub minutes: Option<u32>,
}
}

wire! {
/// The body of an answer to a merge in the Review queue. `merge_commit` must be the one the person saw, so an answer
/// to a merge that has changed since is refused.
pub struct AutopilotAnswerBody {
    pub merge_commit: String,
    /// The comment, for the comment answer only: 1 to 2000 characters.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub text: Option<String>,
    /// Why the person reverts, for the revert answer only: 1 to 2000 characters once trimmed. Any other answer refuses it.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    /// For the revert answer only: `alone` (when absent) or `with_later`. Any other answer refuses it.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub scope: Option<AutopilotRevertScope>,
}
}

wire! {
pub struct AutopilotAnswered {
    pub task_id: String,
    /// `looks_good`, `commented` or `reverted`.
    pub review_state: String,
    /// The commit that reverted the merge, for a revert.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub revert_commit: Option<String>,
    /// For a revert: the reason the person gave, as it was stored (redacted), or none.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    /// The revert commits made, in the order made (oldest first). One for a revert alone, several for `with_later`; empty for
    /// every other answer and for a forge merge, whose corrective PR is only queued.
    #[serde(default)]
    pub revert_commits: Vec<String>,
    /// For a revert of a forge merge: the exact commit the corrective PR will push.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub candidate: Option<String>,
    /// For a revert of a forge merge: the forge main commit that candidate was built on and is pinned to.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub base: Option<String>,
}
}
