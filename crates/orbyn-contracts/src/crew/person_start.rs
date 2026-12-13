//! Starting one Crew task from a person's brief (Crew Preview): the body of `POST /api/crew/tasks` and its answer. The evidence is
//! a reference to a terminal block the service reads itself; the client never sends the block's output.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::flow_board::FlowCard;

wire! {
/// The body of `POST /api/crew/tasks`: one project, a one-line goal, the person's brief and optionally a terminal block as
/// evidence and a crew profile.
#[serde(deny_unknown_fields)]
pub struct CrewTaskFromBrief {
    /// The project the task works in. It must be trusted.
    pub project: String,
    /// What the task should achieve, on one line, 1 to 200 characters.
    pub goal: String,
    /// The person's brief, 1 to 8,000 characters.
    pub brief: String,
    /// Explicitly assign this task one step of the referenced session plan.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub plan_step: Option<CrewPlanStepRef>,
    /// A terminal block the service reads as evidence, never its output.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub evidence: Option<CrewTaskEvidence>,
    /// The id of a known execution profile to apply to the new crew.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub profile: Option<String>,
    /// The grant codes the person saw. Only a grant-raising profile needs them.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<crate::ProfileGrant>>")]
    pub ack_grants: Vec<crate::ProfileGrant>,
    /// When present and stale, `409 revision_conflict` and nothing is started.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub seen_revision: Option<u32>,
}
}

wire! {
/// One terminal block a start may name as evidence: a thread, a terminal and a block of the same project. The service reads the
/// block itself, so a client cannot send text the terminal never showed.
#[serde(deny_unknown_fields)]
pub struct CrewTaskEvidence {
    pub kind: CrewTaskEvidenceKind,
    pub thread: String,
    pub terminal: String,
    pub block: String,
}
}

wire_enum! {
/// What kind of evidence a start may name. Only a terminal block today.
pub enum CrewTaskEvidenceKind {
    TerminalBlock,
}
}

wire! {
/// The answer to a start: the new task's id, and its card as the Taskboard reads it.
pub struct CrewTaskFromBriefDone {
    pub task_id: String,
    /// The task's Taskboard card; absent when the card could not be built right after the start, in which case the task exists and
    /// the board shows it.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub card: Option<FlowCard>,
}
}

wire! {
/// The server resolves the step and constraints from this exact revision.
#[serde(deny_unknown_fields)]
pub struct CrewPlanStepRef {
    pub source_thread_id: String,
    pub plan_id: String,
    pub revision: u32,
    pub step_id: String,
}
}
