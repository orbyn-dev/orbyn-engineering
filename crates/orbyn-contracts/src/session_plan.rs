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
pub struct SessionPlanStep {
    pub id: String,
    pub title: String,
    pub completed: bool,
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
