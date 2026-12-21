//! The current Crew goal and its attempt history. A step is a stable unit of intent.
//! Only an attempt has execution times. None of these fields grants tool or merge authority.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
#[serde(deny_unknown_fields)]
pub struct CrewGoalPlan {
    pub objective: String,
    pub acceptance: String,
    /// Requested outcome: patch, pr or merge. Existing delivery policies still apply.
    pub delivery: String,
    pub steps: Vec<CrewGoalStep>,
}
}

wire! {
/// One goal plan step. The template fields are optional: an ordinary `action="plan", steps` plan
/// omits them, while a plan started from a saved workflow carries the workflow's role, review
/// gate, check definition and substituted prompt template alongside the plan fields.
#[serde(deny_unknown_fields)]
#[derive(Default)]
pub struct CrewGoalStep {
    pub id: String,
    pub title: String,
    /// work, check, review or delivery.
    pub kind: String,
    pub depends_on: Vec<String>,
    /// The workflow role this step expects (`lead` only for delivery).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub role: Option<crate::crew::CrewWorkflowRole>,
    /// True for an independent review gate; omitted when false so ordinary plans keep their JSON.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub review: bool,
    /// `independent` for a review step; omitted otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub review_kind: Option<String>,
    /// The workflow's check definition on a check step; omitted on ordinary plans.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub check: Option<crate::crew::CrewWorkflowCheck>,
    /// The workflow's prompt template with `{objective}` substituted; omitted without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub prompt_template: Option<String>,
}
}

wire! {
pub struct CrewGoal {
    pub id: String,
    pub plan: CrewGoalPlan,
    #[serde(default)]
    pub baseline_head: String,
    // Pinned at admission. Older goals without a pin cannot auto-integrate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub baseline_branch: Option<String>,
    #[serde(default)]
    pub checks: Vec<String>,
    /// Sanitized forge selector and default branch pinned before work. Absent for a local patch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub origin: Option<String>,
    /// planning, plan_failed, active, paused, exhausted, stopped or completed.
    pub state: String,
    /// Oldest claim first. A retry always receives a new task ID.
    pub attempts: Vec<CrewGoalAttempt>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub summary: Option<String>,
}
}

wire! {
pub struct CrewGoalAttempt {
    pub task_id: String,
    pub step_id: String,
    /// 1-based attempt number for this step when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub attempt_number: Option<u32>,
    pub bot_id: String,
    pub bot_name: String,
    pub reason: String,
    /// Live scheduler observation, omitted when there is no known wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub wait_reason: Option<String>,
    /// Configured at claim, updated with the selected engine at launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub effort: Option<String>,
    /// queued, running, succeeded, failed, cancelled or interrupted.
    pub state: String,
    pub queued_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub ended_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub evidence: Option<String>,
    /// Retain historical results, but never count a superseded pass toward completion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub superseded_at: Option<String>,
    // Commit observed by the service for a scoped writer. Never inferred from its report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub writer_head: Option<String>,
}
}
