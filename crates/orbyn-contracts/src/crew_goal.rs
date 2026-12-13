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
#[serde(deny_unknown_fields)]
pub struct CrewGoalStep {
    pub id: String,
    pub title: String,
    /// work, check, review or delivery.
    pub kind: String,
    pub depends_on: Vec<String>,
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
