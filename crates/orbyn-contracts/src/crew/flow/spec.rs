//! Crew Flow over HTTP (Preview): what the Flow screens read. Every type is a view the core builds from what it already
//! stores; no field the core fills from the store can hold an answer key, a check's text, a repro, a thread id or a bus
//! message (H1). Free text is a looser thing and is treated as such: a claim, a finding's evidence and a gate's reason are
//! the reviewer's or the core's own words, so they are redacted and capped with the crew's keys withheld, but a path or a
//! command shorter than the eight characters `withhold` matches is not stripped from them. Times are RFC 3339.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// The ten stages of a task's line, in order.
pub enum FlowStage {
    Brief,
    Route,
    Build,
    Checks,
    Code,
    Security,
    Finding,
    Merge,
    Main,
    You,
}
}

wire_enum! {
/// Where one stage stands. `review_waiting` is a merged change waiting for the person's review.
pub enum FlowCellState {
    Done,
    Running,
    NeedsYou,
    Failed,
    Pending,
    Skipped,
    ReviewWaiting,
}
}

wire_enum! {
/// The list filters. A task can be in more than one of `needs_you`, `reviewing` and `failed`.
pub enum FlowFilter {
    All,
    NeedsYou,
    Reviewing,
    Failed,
    Passed,
}
}

wire! {
/// One stage of one task. `count` is checks passed out of checks run; `lanes` is the reviewer lanes that ran.
pub struct FlowCell {
    pub stage: FlowStage,
    pub state: FlowCellState,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub passed: Option<u32>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub of: Option<u32>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub lanes: Option<u32>,
}
}

wire! {
/// One crew that has work tasks. Crews have no stored name, so `label` is the id shortened.
pub struct FlowCrewRow {
    pub id: String,
    pub label: String,
    pub tasks: u32,
    pub finished: u32,
    pub updated_at: String,
}
}

wire! {
pub struct FlowCrewList {
    pub crews: Vec<FlowCrewRow>,
    pub total: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub next_offset: Option<u32>,
}
}

wire_enum! {
/// The typed detail of a stop whose `stop_reason` stays `engine_error`, so every old reader still sees the stop it
/// always saw (KC8). `worker_stopped_twice` is a worker that died again after its one resume after a restart.
pub enum StopDetail {
    WorkerStoppedTwice,
}
}

wire! {
/// One task of the Flow list: the line of ten stages and the round.
pub struct FlowTaskRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    /// The engine routed to build it, when it is routed.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub engine: Option<String>,
    /// The lead's member name.
    pub owner: String,
    pub state: String,
    /// The typed detail of an `engine_error` stop; absent for every other stop.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub stop_detail: Option<StopDetail>,
    /// The worker never ran because the task was refused at its start; the Build stage is `failed`, not `needs_you`.
    pub could_not_start: bool,
    pub round: u32,
    /// The task resumed once after a restart (KC8).
    pub resumed: bool,
    pub cells: Vec<FlowCell>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
pub struct FlowCounts {
    pub all: u32,
    pub needs_you: u32,
    pub reviewing: u32,
    pub failed: u32,
    pub passed: u32,
}
}

wire! {
pub struct FlowTaskList {
    pub crew: String,
    /// Counts over the crew's tasks before `filter`, `engine` and `q` apply.
    pub counts: FlowCounts,
    pub tasks: Vec<FlowTaskRow>,
    /// Tasks that match, before the page.
    pub total: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub next_offset: Option<u32>,
    /// The crew has more work tasks than one call reads; the newest are shown.
    pub truncated: bool,
}
}

wire! {
/// What the brief asked for. The files are the grants' patterns, never a path on this machine.
pub struct FlowBrief {
    pub purpose: String,
    pub files: Vec<String>,
    pub budget_turns: u32,
    pub budget_minutes: u32,
}
}

wire! {
/// One candidate engine rejected by the router.
pub struct FlowRouteRejection {
    pub engine: String,
    pub why: crate::RejectionWhy,
    pub reason: String,
}
}

wire! {
pub struct FlowRoute {
    pub engine: String,
    pub model: String,
    pub tier: String,
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<FlowRouteRejection>>")]
    pub rejected: Vec<FlowRouteRejection>,
}
}

wire! {
/// A reviewer lane in its latest round.
pub struct FlowLane {
    pub lane: String,
    /// `code` or `security`.
    pub group: String,
    pub task: String,
    pub round: u32,
    pub state: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub engine: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
    /// Findings this lane filed in that round.
    pub findings: u32,
    pub confirmed: u32,
    pub unconfirmed: u32,
    /// The tier the lane was routed at, such as `lead`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tier: Option<String>,
    /// The commit the lane read.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub commit: Option<String>,
    /// The lane ran on the engine that built the work.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub same_engine: Option<bool>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub same_engine_allowed_by: Option<crate::CrewSameEngineAllowedBy>,
    /// `"lead" | "worker" | "reviewer"`; omitted when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub level: Option<String>,
    /// True when a person explicitly added this lane.
    #[serde(default)]
    #[ts(optional, as = "Option<bool>")]
    pub added_by_person: bool,
    /// True when a person added this lane after its review stage had already passed (`lane-after-pass`).
    #[serde(default)]
    #[ts(optional, as = "Option<bool>")]
    pub added_after_pass: bool,
}
}

wire! {
/// Person ruling marking a finding as not a problem.
pub struct FlowFindingDismissal {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    #[ts(type = "number")]
    pub at: i64,
}
}

wire! {
/// A reviewer lane a person queued to run on the next review round.
pub struct FlowQueuedLane {
    pub id: String,
    pub lane: String,
    /// `code` or `security`.
    pub group: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub requested_engine: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub requested_tier: Option<String>,
    #[ts(type = "number")]
    pub created_at: i64,
}
}

wire! {
/// A reviewer's finding. Only `check: confirmed` and `blocks: true` stops a task.
pub struct FlowFinding {
    pub id: String,
    pub lane: String,
    pub round: u32,
    pub severity: String,
    pub path: String,
    pub line: u32,
    pub claim: String,
    /// What the reviewer quoted for it: a snippet, an output or the reasoning behind the claim. The reviewer's own words,
    /// scrubbed like a claim (see the module doc): redacted and capped, the crew's keys withheld, but no path stripped.
    #[serde(default)]
    pub evidence: String,
    /// `confirmed`, `unconfirmed`, `pending` or `unchecked`.
    pub check: String,
    /// `open`, `fixed`, `regressed`, `superseded` or `unreported`.
    pub status: String,
    pub blocks: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub fix_task: Option<String>,
    /// The commit the finding was reported against.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub commit: Option<String>,
    /// Person ruling when marked as not a problem.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub dismissed: Option<FlowFindingDismissal>,
}
}

wire! {
/// A decision at a stage. `reason` is shown once the task is final.
pub struct FlowGate {
    pub stage: String,
    pub decision: String,
    /// `code`, `confirmed_finding` or `person`.
    pub decided_by: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub lane: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    pub at: String,
}
}

wire! {
/// One round of the build loop: round 1 is the task, each later round the fix that answered a finding.
pub struct FlowRound {
    pub n: u32,
    pub task: String,
    pub state: String,
}
}

wire! {
pub struct FlowMerge {
    pub state: String,
    pub risk: String,
    pub reasons: Vec<String>,
    /// The Autopilot mode the merge was decided under.
    pub mode: String,
}
}

wire! {
/// The person's part after the merge.
pub struct FlowYou {
    /// `waiting`, `looks_good`, `commented` or `reverted`.
    pub review_state: String,
    #[serde(default)]
    #[ts(type = "number | null", optional)]
    pub due_unix: Option<i64>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub needs_person: Option<String>,
}
}

wire! {
/// One task zoomed. No check, command, output excerpt or answer key is in it.
pub struct FlowTaskDetail {
    // Stored crew identity, including for a task outside the bounded crew list.
    pub crew: String,
    pub row: FlowTaskRow,
    pub brief: FlowBrief,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub route: Option<FlowRoute>,
    pub lanes: Vec<FlowLane>,
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<FlowQueuedLane>>")]
    pub queued_lanes: Vec<FlowQueuedLane>,
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<crate::FlowReviewConsent>>")]
    pub review_consents: Vec<crate::FlowReviewConsent>,
    // Human policy: a launched same-engine Security review raises risk to High.
    #[serde(default)]
    #[ts(optional, as = "Option<bool>")]
    pub same_engine_security_high: bool,
    pub findings: Vec<FlowFinding>,
    pub gates: Vec<FlowGate>,
    pub rounds: Vec<FlowRound>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub merge: Option<FlowMerge>,
    // `unknown`, `green` or `broken` once merged.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub watch: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub you: Option<FlowYou>,
    // A list was cut at its cap.
    pub truncated: bool,
}
}

wire! {
/// What one reviewer lane was given: the work's purpose, the commit it read, the checks its brief named and the change it read.
pub struct FlowLaneGiven {
    pub purpose: String,
    /// The commit the lane read, when its latest round recorded one.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub commit: Option<String>,
    /// Checks that passed out of those that ran in the work's final verification; `None` when it has none.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub checks_passed: Option<u32>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub checks_of: Option<u32>,
    /// The change the lane read, from the commit the work started from to the commit it read: files and counts, never a
    /// patch, pinned at the commit the lane read rather than at the checkout's head. Absent when it cannot be read, and
    /// `diff_absent` says why.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub diff: Option<crate::FlowTaskDiff>,
    /// Why there is no diff: `no_commit`, `no_checkout`, `no_base` or `unreadable`. Absent when `diff` is there.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub diff_absent: Option<String>,
    /// A reviewer lane always runs on a read-only checkout.
    #[serde(default)]
    pub read_only_checkout: bool,
    /// The author's transcript is never shared with a reviewer lane.
    #[serde(default)]
    pub author_transcript_shared: bool,
}
}

wire! {
/// One repository rule entry that asked for a lane, read from `.orbyn/crew.json`.
pub struct FlowLaneRuleEntry {
    pub title: String,
    pub source_path: String,
    pub locked: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub when_paths: Option<Vec<String>>,
}
}

wire! {
/// The repository rule that asked for a lane, read at the commit the work started from (`.orbyn/crew.json`'s `lanes`),
/// the same file the review that started the lane read.
pub struct FlowLaneRule {
    /// A rule of the repository names this lane, so it runs without being named in a review call.
    pub by_rule: bool,
    /// A rule locks the lane: it cannot be removed, including by a person, and it keeps the lead tier.
    pub locked: bool,
    /// The paths a rule names for the lane, when it names any: the lane runs only when the change touches one. Absent when
    /// a rule always asks for the lane, and when no rule names it.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub when_paths: Option<Vec<String>>,
    /// Active repository rule entries that matched this lane, read-only.
    #[serde(default)]
    pub rules: Vec<FlowLaneRuleEntry>,
}
}

wire! {
/// One reviewer lane in full: the row the task zoom shows, what it was given, the repository rule that asked for it and the
/// findings it filed.
pub struct FlowLaneDetail {
    // Stored crew identity, including for a task outside the bounded crew list.
    pub crew: String,
    /// The work task the lane reviewed.
    pub task: String,
    pub lane: FlowLane,
    pub given: FlowLaneGiven,
    /// The rule that asked for this lane, read at the commit the work started from.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub rule: Option<FlowLaneRule>,
    /// Why there is no rule: `no_checkout`, `no_base` or `unreadable`. Absent when `rule` is there.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub rule_absent: Option<String>,
    /// Every finding this lane filed, in every round.
    pub findings: Vec<FlowFinding>,
    /// Published branch of the reviewed work task, when its worker published one.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub worker_branch: Option<String>,
    /// Thread id of the reviewed work task's run, for linking to `#/threads/{thread_id}`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub worker_thread_id: Option<String>,
    /// Human-readable title of the reviewed work task's run.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub worker_thread_title: Option<String>,
    /// Thread id of this reviewer lane's own run, for linking to `#/threads/{thread_id}`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub lane_thread_id: Option<String>,
    /// Human-readable title of this reviewer lane's own run.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub lane_thread_title: Option<String>,
    /// Routing decision for this reviewer lane's latest round, including rejected engines.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub route: Option<FlowRoute>,
    // A list was cut at its cap.
    pub truncated: bool,
}
}

wire! {
/// One gate provenance row (`GET /api/crew/flow/tasks/{id}/gates`).
/// `decider` is strictly `"code"`, `"finding"`, or `"person"`. `reason` is withheld until `finished == true` (H1).
pub struct FlowGateProvenanceRow {
    pub stage: String,
    pub rule: String,
    /// `"code"`, `"finding"`, or `"person"`.
    pub decider: String,
    pub outcome: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub commit: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub lane: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    pub at: String,
}
}

wire! {
/// One task's read-only gate provenance (`GET /api/crew/flow/tasks/{id}/gates`).
pub struct FlowTaskGates {
    pub crew: String,
    pub task: String,
    #[serde(default)]
    pub finished: bool,
    pub gates: Vec<FlowGateProvenanceRow>,
    pub truncated: bool,
}
}
