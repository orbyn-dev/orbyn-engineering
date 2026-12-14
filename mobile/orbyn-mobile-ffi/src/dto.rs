use orbyn_contracts::{ActionKind, ApprovalState, BotSessionState, CrewBotRole};
use serde::{Deserialize, Serialize};

pub use crate::dto_project::{
    project_approval, project_bot_state, project_diff_summary, project_session_plan,
    project_team_strip, project_team_strip_with_handoff, project_thread_summary,
};

/// Mobile-friendly execution state for a Crew bot badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MobileBotState {
    Idle,
    Thinking,
    Coding,
    Reviewing,
    Waiting,
    Done,
    Failed,
}

impl From<BotSessionState> for MobileBotState {
    fn from(state: BotSessionState) -> Self {
        match state {
            BotSessionState::Dormant => Self::Idle,
            BotSessionState::Queued | BotSessionState::Paused => Self::Waiting,
            BotSessionState::Acquiring | BotSessionState::Compacting => Self::Thinking,
            BotSessionState::Executing => Self::Coding,
            BotSessionState::Retired => Self::Done,
        }
    }
}

/// Functional role of a Crew bot in mobile UI badges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MobileBotRole {
    Builder,
    Reviewer,
    Designer,
    Tester,
    Researcher,
    Architect,
    Custom,
}

impl From<CrewBotRole> for MobileBotRole {
    fn from(role: CrewBotRole) -> Self {
        match role {
            CrewBotRole::Builder => Self::Builder,
            CrewBotRole::Reviewer => Self::Reviewer,
            CrewBotRole::Designer => Self::Designer,
            CrewBotRole::Tester => Self::Tester,
            CrewBotRole::Researcher => Self::Researcher,
            CrewBotRole::Architect => Self::Architect,
            CrewBotRole::Custom => Self::Custom,
        }
    }
}

/// Action category for a pending or decided approval request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MobileActionKind {
    Command,
    FileChange,
    Tool,
    Computer,
    Browser,
    Network,
    Device,
}

impl From<ActionKind> for MobileActionKind {
    fn from(kind: ActionKind) -> Self {
        match kind {
            ActionKind::Command => Self::Command,
            ActionKind::FileChange => Self::FileChange,
            ActionKind::Tool => Self::Tool,
            ActionKind::Computer => Self::Computer,
            ActionKind::Browser => Self::Browser,
            ActionKind::Network => Self::Network,
            ActionKind::Device => Self::Device,
        }
    }
}

/// Decision state of an approval card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MobileApprovalState {
    Pending,
    Allowed,
    Denied,
    Expired,
}

impl From<ApprovalState> for MobileApprovalState {
    fn from(state: ApprovalState) -> Self {
        match state {
            ApprovalState::Pending => Self::Pending,
            ApprovalState::Allowed => Self::Allowed,
            ApprovalState::Denied => Self::Denied,
            ApprovalState::Expired => Self::Expired,
        }
    }
}

/// Target route selected for a mobile follow-up prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MobileFollowUpTarget {
    CrewChannel,
    Queue,
}

/// Projected bot status badge in a thread's team strip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobileBotBadge {
    pub bot_id: String,
    pub bot_name: String,
    pub role: MobileBotRole,
    pub face_color: String,
    pub state: MobileBotState,
    pub status_label: String,
    pub active_task_id: Option<String>,
    pub queue_depth: u32,
    pub context_percent: Option<u8>,
    pub last_error: Option<String>,
    pub last_summary: Option<String>,
}

/// Directed delegation or handoff edge between bots in the team strip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobileHandoffEdge {
    pub from_bot_id: String,
    pub to_bot_id: String,
    pub task_id: Option<String>,
    pub label: String,
}

/// Projected team status strip for a thread's Crew channel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobileTeamStrip {
    pub thread_id: String,
    pub channel_state: String,
    pub bots: Vec<MobileBotBadge>,
    pub handoffs: Vec<MobileHandoffEdge>,
    pub goal_objective: Option<String>,
    pub goal_status: Option<String>,
}

/// Projected approval card for mobile approval inboxes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobileApprovalCard {
    pub id: String,
    pub thread_id: String,
    pub run_id: String,
    pub kind: MobileActionKind,
    pub summary: String,
    pub detail_json: String,
    pub state: MobileApprovalState,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    pub created_at: String,
}

/// Projected step inside a session plan view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobilePlanStepView {
    pub id: String,
    pub title: String,
    pub completed: bool,
    pub status: String,
    pub owner_bot: Option<String>,
    pub depends_on: Vec<String>,
    pub acceptance: Option<String>,
}

/// Projected session plan progress and step list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobilePlanView {
    pub has_plan: bool,
    pub revision: u32,
    pub plan_id: Option<String>,
    pub title: Option<String>,
    pub constraints: Option<String>,
    pub completed_steps: u32,
    pub total_steps: u32,
    pub progress_percent: u8,
    pub steps: Vec<MobilePlanStepView>,
}

/// Per-file diff summary row without full patch text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobileFileDiffRow {
    pub path: String,
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
    pub repo_id: Option<String>,
}

/// Aggregated diff summary across changed files in a thread checkout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobileDiffSummary {
    pub file_count: u32,
    pub total_additions: u64,
    pub total_deletions: u64,
    pub files: Vec<MobileFileDiffRow>,
}

/// Compact thread summary for mobile thread lists and detail headers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobileThreadSummary {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub engine: String,
    pub model: Option<String>,
    pub is_running: bool,
    pub active_run_state: Option<String>,
    pub unread: bool,
    pub archived: bool,
    pub pinned: bool,
    pub goal_objective: Option<String>,
    pub goal_status: Option<String>,
    pub updated_at: String,
    pub created_at: String,
}
