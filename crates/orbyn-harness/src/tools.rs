//! Pure tool proposal, result, and host-port contracts for `orbyn-harness`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

/// A single tool call proposed by a model step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolProposal {
    pub call_id: String,
    pub name: String,
    pub arguments: serde_json::Value,
}

/// Outcome returned by a `HostPort` for one proposed tool call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolOutcome {
    Completed { content: String, truncated: bool },
    Denied { reason: String },
    Failed { reason: String },
    Cancelled,
}

/// Paired result fed back into subsequent model steps after host execution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolResult {
    pub call_id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: Option<serde_json::Value>,
    pub outcome: ToolOutcome,
}

/// Host execution boundary implemented outside `orbyn-harness` (for example in `orbyn-core`).
#[async_trait]
pub trait HostPort: Send + Sync {
    async fn execute_tool(&self, proposal: ToolProposal, cancel: CancellationToken) -> ToolOutcome;
}

/// Default fail-closed host port that denies every tool proposal.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoToolsHost;

#[async_trait]
impl HostPort for NoToolsHost {
    async fn execute_tool(
        &self,
        _proposal: ToolProposal,
        _cancel: CancellationToken,
    ) -> ToolOutcome {
        ToolOutcome::Denied {
            reason: "tools are not enabled for this turn".into(),
        }
    }
}
