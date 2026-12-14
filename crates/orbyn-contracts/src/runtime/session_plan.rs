//! A thread's explicitly attached plan. Revision zero means no plan has ever been attached.
use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
pub struct SessionPlanState {
    pub revision: u32,
    pub plan: Option<SessionPlan>,
}
}

wire! {
pub struct SessionPlan {
    /// Empty on attach. Send the returned id unchanged when revising this plan.
    pub id: String,
    pub title: String,
    pub markdown: String,
    pub constraints: String,
    pub steps: Vec<SessionPlanStep>,
}
}

wire! {
#[derive(Default)]
pub struct SessionPlanStep {
    pub id: String,
    pub title: String,
    pub completed: bool,
    /// IDs of steps in this plan that must be complete before this step can start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub depends_on: Option<Vec<String>>,
    /// Completion criteria shared with the assigned worker. Empty clears.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub acceptance: Option<String>,
    /// Private human note, never verification or engine context. Empty clears.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence: Option<String>,
    /// Assigned Crew bot identifier (e.g. "builder", "reviewer").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub owner_bot: Option<String>,
    /// Live step status: "pending" | "in_progress" | "completed" | "failed" | "cancelled".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub status: Option<String>,
}
}

wire! {
#[serde(deny_unknown_fields)]
pub struct UpdateSessionPlan {
    pub expected_revision: u32,
    /// Detach only on explicit null. An omitted field must never erase the binding.
    #[serde(deserialize_with = "Option::deserialize")]
    pub plan: Option<SessionPlan>,
}
}

wire! {
/// A project's active plan list excludes plan contents and step text.
pub struct SessionPlanSummary {
    pub thread_id: String,
    pub plan_id: String,
    pub revision: u32,
    pub title: String,
    pub completed_steps: u32,
    pub total_steps: u32,
    pub updated_at: String,
}
}

wire! {
/// An explicit Crew assignment in the source thread's current project.
/// Neither dispatch claim nor engine start confirms worker acceptance.
pub struct SessionPlanAssignment {
    pub task_id: String,
    pub plan_id: String,
    pub revision: u32,
    pub step_id: String,
    pub task_state: String,
    /// Non-final Crew tasks still own the step, even on an older revision.
    pub active: bool,
    /// The source has advanced, detached or attached another plan.
    pub stale: bool,
    pub claimed_at: Option<String>,
    pub started_at: Option<String>,
    // The bound worker explicitly acknowledged this revision. No progress or verification is implied.
    pub accepted_at: Option<String>,
}
}

wire! {
/// The source is the route's thread. Only an already saved revision may be continued.
#[serde(deny_unknown_fields)]
pub struct ContinueSessionPlan {
    pub plan_id: String,
    pub expected_revision: u32,
}
}

wire! {
/// A checkpoint points to the original revision and the destination's first revision.
/// No thread messages, worktree paths, review evidence or assignment state.
pub struct SessionPlanContinuation {
    pub source_thread_id: String,
    pub source_plan_id: String,
    pub source_revision: u32,
    pub target_thread_id: String,
    pub target_plan_id: String,
    pub created_at: String,
}
}

wire! {
/// The query is sent only in a local POST body. A selection asks for one exact recheck.
#[serde(deny_unknown_fields)]
pub struct SessionPlanStepSearch {
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub selection: Option<SessionPlanStepMatch>,
}
}

wire! {
/// Only the matching step and the identifiers needed to reopen its revision.
#[serde(deny_unknown_fields)]
pub struct SessionPlanStepMatch {
    pub thread_id: String,
    pub plan_id: String,
    pub revision: u32,
    pub step_id: String,
    pub title: String,
    pub completed: bool,
}
}

wire! {
pub struct SessionPlanStepResults {
    pub matches: Vec<SessionPlanStepMatch>,
    /// More sessions or matching titles existed beyond the bounded scan.
    pub partial: bool,
}
}
