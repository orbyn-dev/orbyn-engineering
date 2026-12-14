//! Typed HTTP/JSON API extensions on [`crate::OrbyndClient`].

pub mod crew;
pub mod engines;
pub mod scm;
pub mod threads;
pub mod workspace;

use std::collections::BTreeMap;

use orbyn_contracts::{EngineStatus, ModelInfo, ModelOption, ModelSelection, ProviderEntry};
use serde::{Deserialize, Serialize};

/// Wire response for `GET /api/engines` and `POST /api/engines/refresh`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineStatusWire {
    #[serde(flatten)]
    pub status: EngineStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_command: Option<String>,
}

/// Wire entry for `GET /api/providers`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderEntryWire {
    #[serde(flatten)]
    pub entry: ProviderEntry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_command: Option<String>,
}

/// Wire response for `GET /api/providers`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderListWire {
    pub providers: Vec<ProviderEntryWire>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub install_commands: BTreeMap<String, String>,
}

/// Single model entry in the cross-provider model catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelCatalogEntry {
    pub engine_id: String,
    pub engine_name: String,
    pub model: ModelInfo,
}

/// Per-provider group in [`CrossProviderModelCatalog`], capturing per-engine fetch errors
/// without failing the whole catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderModelsGroup {
    pub engine: EngineStatusWire,
    pub source: String,
    pub models: Vec<ModelInfo>,
    #[serde(default)]
    pub options: Vec<ModelOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remembered: Option<ModelSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub fallback: bool,
}

/// Aggregated cross-provider model catalog across all installed engines.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CrossProviderModelCatalog {
    pub groups: Vec<ProviderModelsGroup>,
    pub entries: Vec<ModelCatalogEntry>,
}

/// Request body for `POST /api/stream/{id}/subscribe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscribeTopicRequest {
    pub topic: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<String>,
}

/// Request body for `POST /api/stream/{id}/unsubscribe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsubscribeTopicRequest {
    pub topic: String,
}

/// Request body for `POST /api/threads/{id}/diff/unstage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnstagePatchRequest {
    pub path: String,
    pub patch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
}

/// Request body for `POST /api/crew/threads/{id}/goal/start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalStartRequest {
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_goal_id: Option<String>,
}

/// Request body for `POST /api/crew/threads/{id}/goal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalControlRequest {
    pub goal_id: String,
    pub action: String,
}

/// Scope selector for `GET /api/threads/{id}/diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffScope {
    Worktree,
    Staged,
    Turn { run: String },
    Thread,
    Branch { base: String },
    Commit { sha: String },
}

impl DiffScope {
    /// Returns the query string value expected by `GET /api/threads/{id}/diff?scope=`.
    pub fn as_query_value(&self) -> &'static str {
        match self {
            Self::Worktree => "worktree",
            Self::Staged => "staged",
            Self::Turn { .. } => "turn",
            Self::Thread => "thread",
            Self::Branch { .. } => "branch",
            Self::Commit { .. } => "commit",
        }
    }
}
