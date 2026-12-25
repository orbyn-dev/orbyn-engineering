//! Public DTOs and error types for conversational workflow change proposals (#4444).

use serde::{Deserialize, Serialize};

use crate::crew::capacity::{OperatingWindowBudget, WindowOverride};

pub const DEFAULT_POLICY_HARD_MAX_WORKERS: u32 = 8;
pub const DEFAULT_POLICY_HARD_MAX_COMPUTERS: u32 = 4;
pub const DEFAULT_POLICY_HARD_MAX_COST_MICROS: u64 = 50_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalSourceOrigin {
    HumanChat,
    IssueContent,
    UntrustedExternal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowChangePolicy {
    pub policy_hard_max_workers: u32,
    pub policy_hard_max_computers: u32,
    pub policy_hard_max_cost_micros: u64,
}

impl Default for WorkflowChangePolicy {
    fn default() -> Self {
        Self {
            policy_hard_max_workers: DEFAULT_POLICY_HARD_MAX_WORKERS,
            policy_hard_max_computers: DEFAULT_POLICY_HARD_MAX_COMPUTERS,
            policy_hard_max_cost_micros: DEFAULT_POLICY_HARD_MAX_COST_MICROS,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowChangePatch {
    pub max_concurrent_workers: Option<u32>,
    pub max_active_computers: Option<u32>,
    pub max_cost_micros: Option<u64>,
    pub permitted_models: Option<Vec<String>>,
    pub scope_summary: Option<String>,
}

impl WorkflowChangePatch {
    pub(super) fn modifies_capacity(&self) -> bool {
        self.max_concurrent_workers.is_some()
            || self.max_active_computers.is_some()
            || self.max_cost_micros.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowChangeFieldDiff {
    pub field: String,
    pub current_value: String,
    pub proposed_value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ChangeProposalState {
    Pending,
    Applied {
        applied_revision: u64,
        undo_token: String,
    },
    Rejected,
    Undone {
        undo_revision: u64,
    },
    Expired,
}

impl ChangeProposalState {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Applied { .. } => "applied",
            Self::Rejected => "rejected",
            Self::Undone { .. } => "undone",
            Self::Expired => "expired",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowChangeProposalRequest {
    pub source_origin: ProposalSourceOrigin,
    pub raw_request_text: Option<String>,
    pub patch: WorkflowChangePatch,
    pub timezone: String,
    pub expires_at_utc_ms: i64,
    pub reason: String,
    pub affected_runs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowChangeProposal {
    pub proposal_id: String,
    pub project_id: String,
    pub source_origin: ProposalSourceOrigin,
    pub base_revision: u64,
    pub timezone: String,
    pub expires_at_utc_ms: i64,
    pub reason: String,
    pub patch: WorkflowChangePatch,
    pub diff: Vec<WorkflowChangeFieldDiff>,
    pub affected_runs: Vec<String>,
    pub state: ChangeProposalState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedChangeReceipt {
    pub proposal_id: String,
    pub applied_revision: u64,
    pub undo_token: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoneChangeReceipt {
    pub proposal_id: String,
    pub undo_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowChangeConfigSnapshot {
    pub revision: u64,
    pub permitted_models: Vec<String>,
    pub scope_summary: String,
    pub effective_budget: OperatingWindowBudget,
    pub active_override: Option<WindowOverride>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkflowChangeError {
    PreviewDisabled,
    UntrustedSourceForbidden {
        source_origin: ProposalSourceOrigin,
    },
    UnauthorizedExpansionForbidden {
        reason: String,
    },
    SecretDetected,
    PersonActorRequired,
    StaleProposalRevision {
        expected_revision: u64,
        current_revision: u64,
    },
    InvalidUndoToken {
        proposal_id: String,
    },
    ProposalExpired {
        proposal_id: String,
        expires_at_utc_ms: i64,
        now_ms: i64,
    },
    ProposalNotFound {
        proposal_id: String,
    },
    InvalidStateTransition {
        proposal_id: String,
        current_state: &'static str,
    },
    InvalidProposal {
        reason: String,
    },
}
