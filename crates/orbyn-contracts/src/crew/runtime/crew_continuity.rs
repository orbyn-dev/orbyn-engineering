//! Crew Continuity & Explicit Authorized Fallback Policy wire types.
//! Preserves `NoSilentModelSwap` as the strict default: fallback only occurs
//! when explicitly authorized by the person and replay safety is proven (`BeforeAccept`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
pub enum ReplaySafetyClass {
    BeforeAccept,
    AfterAccept,
    Unknown,
}
}

impl ReplaySafetyClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BeforeAccept => "before_accept",
            Self::AfterAccept => "after_accept",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "before_accept" => Some(Self::BeforeAccept),
            "after_accept" => Some(Self::AfterAccept),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

wire_enum! {
pub enum CheckpointStatus {
    Active,
    PausedForOwner,
    Resumed,
    Completed,
    Abandoned,
}
}

impl CheckpointStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::PausedForOwner => "paused_for_owner",
            Self::Resumed => "resumed",
            Self::Completed => "completed",
            Self::Abandoned => "abandoned",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "paused_for_owner" => Some(Self::PausedForOwner),
            "resumed" => Some(Self::Resumed),
            "completed" => Some(Self::Completed),
            "abandoned" => Some(Self::Abandoned),
            _ => None,
        }
    }
}

wire_enum! {
pub enum ProviderHoldReason {
    RateLimit,
    QuotaExhausted,
    SignedOut,
    TransientOutage,
}
}

impl ProviderHoldReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RateLimit => "rate_limit",
            Self::QuotaExhausted => "quota_exhausted",
            Self::SignedOut => "signed_out",
            Self::TransientOutage => "transient_outage",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "rate_limit" => Some(Self::RateLimit),
            "quota_exhausted" => Some(Self::QuotaExhausted),
            "signed_out" => Some(Self::SignedOut),
            "transient_outage" => Some(Self::TransientOutage),
            _ => None,
        }
    }
}

wire_enum! {
pub enum FallbackPolicyMode {
    Strict,
    AuthorizedFallback,
}
}

impl FallbackPolicyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::AuthorizedFallback => "authorized_fallback",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "strict" => Some(Self::Strict),
            "authorized_fallback" => Some(Self::AuthorizedFallback),
            _ => None,
        }
    }
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FallbackTarget {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewWorkerCheckpoint {
    pub id: String,
    pub project_id: String,
    pub run_id: String,
    pub bot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    pub objective: String,
    pub completed_steps: Vec<String>,
    pub changed_files: Vec<String>,
    pub assumptions: Vec<String>,
    pub remaining_tasks: Vec<String>,
    pub verified_evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub checkpoint_ref: Option<String>,
    pub replay_safety: ReplaySafetyClass,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub interruption_reason: Option<String>,
    pub status: CheckpointStatus,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveCheckpointRequest {
    pub run_id: String,
    pub bot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    pub objective: String,
    #[serde(default)]
    pub completed_steps: Vec<String>,
    #[serde(default)]
    pub changed_files: Vec<String>,
    #[serde(default)]
    pub assumptions: Vec<String>,
    #[serde(default)]
    pub remaining_tasks: Vec<String>,
    #[serde(default)]
    pub verified_evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub checkpoint_ref: Option<String>,
    pub replay_safety: ReplaySafetyClass,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub interruption_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub status: Option<CheckpointStatus>,
}
}

wire! {
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResumeDecision {
    AutoRetry {
        reason: String,
    },
    UseAuthorizedFallback {
        target: FallbackTarget,
        reason: String,
    },
    PauseForOwner {
        reason: String,
    },
    WaitForHoldReset {
        #[serde(rename = "heldUntil")]
        held_until: String,
        reason: String,
    },
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewProviderHold {
    pub id: String,
    pub project_id: String,
    pub provider: String,
    pub model: String,
    pub reason: ProviderHoldReason,
    pub held_until: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cleared_at: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewFallbackPolicy {
    pub project_id: String,
    pub bot_id: String,
    pub mode: FallbackPolicyMode,
    pub ordered_targets: Vec<FallbackTarget>,
    pub require_capability_parity: bool,
    pub updated_by: String,
    pub updated_at: String,
}
}

fn default_require_capability_parity() -> bool {
    true
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetFallbackPolicyRequest {
    pub bot_id: String,
    pub mode: FallbackPolicyMode,
    #[serde(default)]
    pub ordered_targets: Vec<FallbackTarget>,
    #[serde(default = "default_require_capability_parity")]
    pub require_capability_parity: bool,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewContinuityState {
    pub project_id: String,
    pub checkpoints: Vec<CrewWorkerCheckpoint>,
    pub active_holds: Vec<CrewProviderHold>,
    pub policies: Vec<CrewFallbackPolicy>,
}
}
