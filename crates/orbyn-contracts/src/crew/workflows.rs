//! Reusable Crew workflows: project-scoped plan templates saved from a goal plan and started again
//! as a new goal's plan. Steps keep the plan's order, dependency graph and kinds plus the template
//! guidance (role, review gate, check definition and prompt) that a plan step may carry.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// The plan kind of one workflow step.
#[derive(Default)]
pub enum CrewWorkflowStepKind {
    #[default]
    Work,
    Check,
    Review,
    Delivery,
}
}

wire_enum! {
/// The role a saved step expects, including the lead that owns delivery.
#[derive(Default)]
pub enum CrewWorkflowRole {
    Lead,
    #[default]
    Builder,
    Reviewer,
    Designer,
    Tester,
    Researcher,
    Architect,
    Custom,
}
}

wire! {
/// A bounded check definition on a check step: the project's configured checks, or explicit
/// commands. Commands are bounded and secret-scanned like every other template field.
pub struct CrewWorkflowCheck {
    /// `project` (use the project's configured checks) or `command`.
    pub kind: String,
    #[serde(default)]
    pub commands: Vec<String>,
}
}

wire! {
/// One ordered step of a reusable workflow template.
pub struct CrewWorkflowStep {
    pub id: String,
    /// The plan step title; the display label in the workflows list.
    pub label: String,
    pub kind: CrewWorkflowStepKind,
    pub role: CrewWorkflowRole,
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// True exactly for the independent review gate (`kind == "review"`).
    #[serde(default)]
    pub review: bool,
    /// `independent` for a review step; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub review_kind: Option<String>,
    /// Present only on check steps; absent means the project's configured checks apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub check: Option<CrewWorkflowCheck>,
    /// Plain text, optionally containing the literal `{objective}` placeholder. Never a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub prompt_template: Option<String>,
}
}

fn default_workflow_version() -> u32 {
    1
}

wire! {
/// One saved reusable workflow of a project.
pub struct CrewWorkflow {
    pub id: String,
    pub project_id: String,
    pub name: String,
    #[serde(default = "default_workflow_version")]
    pub version: u32,
    #[serde(default)]
    pub revision: String,
    pub steps: Vec<CrewWorkflowStep>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
/// The kinds a workflow template holds, for compact list rows.
pub struct CrewWorkflowCounts {
    pub work: u32,
    pub check: u32,
    pub review: u32,
    pub delivery: u32,
}
}

wire! {
/// One workflow as `GET /api/crew/projects/{id}/workflows` lists it: the ordered steps inline and
/// their counts. Prompt templates are already secret-scanned at save; no secret value is stored.
pub struct CrewWorkflowSummary {
    pub id: String,
    pub project_id: String,
    pub name: String,
    #[serde(default = "default_workflow_version")]
    pub version: u32,
    #[serde(default)]
    pub revision: String,
    pub step_count: u32,
    pub counts: CrewWorkflowCounts,
    pub steps: Vec<CrewWorkflowStep>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
/// Pins an automation trigger to a specific version and content revision of a Crew workflow.
pub struct CrewWorkflowBinding {
    pub workflow_id: String,
    pub workflow_version: u32,
    pub workflow_revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub objective_template: Option<String>,
}
}

wire! {
/// Zero-side-effect dry-run preview of a versioned Crew workflow binding for a project.
pub struct CrewWorkflowDryRunPreview {
    pub workflow_id: String,
    pub workflow_version: u32,
    pub workflow_revision: String,
    pub project_id: String,
    pub valid: bool,
    pub errors: Vec<String>,
    pub step_count: usize,
    pub dependencies: Vec<String>,
    pub roles: Vec<String>,
    pub checks: Vec<String>,
    pub scope_summary: String,
}
}

wire! {
/// `GET /api/crew/projects/{id}/workflows`: a project's saved workflows, sorted by name.
pub struct CrewWorkflowsResponse {
    pub project_id: String,
    pub workflows: Vec<CrewWorkflowSummary>,
}
}
