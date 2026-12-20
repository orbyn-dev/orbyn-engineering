//! Run handles, steering and control messages shared by engine drivers.

use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// A steer handed to a running engine. Its id travels with the text so a refusal
/// can be recorded against the message the steer logged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SteerMessage {
    pub message_id: String,
    pub prompt: String,
}

/// A started engine. Cancelling asks the driver to stop; the task owns the
/// process, so ending it or dropping it cleans up the process tree.
pub struct RunHandle {
    pub cancel: CancellationToken,
    pub task: JoinHandle<()>,
    /// Takes steering messages while the run works, for engines that accept them.
    pub input: Option<mpsc::UnboundedSender<SteerMessage>>,
    /// Takes run controls other than text, for engines that accept them.
    pub control: Option<mpsc::UnboundedSender<RunControl>>,
}

/// The item that keeps an engine workflow's handles next to the tool call that
/// launched it.
pub fn workflow_item_id(tool_call_id: &str) -> String {
    format!("{tool_call_id}:workflow")
}

/// A non-message control sent to a running engine: stop a workflow call or background task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunControl {
    StopWorkflow { tool_call_id: String },
    StopTask { task_id: String },
}
