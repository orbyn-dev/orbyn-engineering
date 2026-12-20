//! Transport abstraction between `orbyn-harness` and a model provider or scripted double.

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::event::TurnInput;
use crate::tools::ToolProposal;

/// One streamed chunk produced by a `ModelTransport`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelChunk {
    TextDelta(String),
    LeftoverText(String),
    ToolCall(ToolProposal),
    Complete,
    Error(String),
}

/// Model streaming boundary implemented by real transports or scripted test doubles.
#[async_trait]
pub trait ModelTransport: Send + Sync {
    async fn stream_turn(
        &self,
        input: &TurnInput,
        chunks: mpsc::Sender<ModelChunk>,
        cancel: CancellationToken,
    ) -> Result<(), String>;
}
