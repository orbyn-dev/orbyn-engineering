//! Deterministic scripted `ModelTransport` for unit, RunManager, and real-service tests.

use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::event::TurnInput;
use crate::model::{ModelChunk, ModelTransport};
use crate::tools::{ToolOutcome, ToolProposal, ToolResult};

/// One step in a programmatic `ScriptedModel`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptStep {
    Chunk(ModelChunk),
    Delay(Duration),
    /// Waits until the turn cancellation token fires (or the timeout elapses).
    WaitCancelled(Duration),
}

enum ScriptMode {
    Fixed(Vec<ScriptStep>),
    PromptDirectives,
}

/// Deterministic scripted model transport.
pub struct ScriptedModel {
    mode: ScriptMode,
}

impl ScriptedModel {
    /// Plays a fixed sequence of steps on every turn.
    pub fn new(steps: Vec<ScriptStep>) -> Self {
        Self {
            mode: ScriptMode::Fixed(steps),
        }
    }

    /// Selects a deterministic script from `[harness:...]` directives inside `input.user_prompt`.
    pub fn from_prompt_directives() -> Self {
        Self {
            mode: ScriptMode::PromptDirectives,
        }
    }
}

#[async_trait]
impl ModelTransport for ScriptedModel {
    async fn stream_turn(
        &self,
        input: &TurnInput,
        chunks: mpsc::Sender<ModelChunk>,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        let steps = match &self.mode {
            ScriptMode::Fixed(steps) => steps.clone(),
            ScriptMode::PromptDirectives => steps_for_turn(input),
        };

        for step in steps {
            match step {
                ScriptStep::Chunk(chunk) => {
                    if chunks.send(chunk).await.is_err() {
                        break;
                    }
                }
                ScriptStep::Delay(duration) => {
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => {}
                        _ = tokio::time::sleep(duration) => {}
                    }
                }
                ScriptStep::WaitCancelled(timeout) => {
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => {}
                        _ = tokio::time::sleep(timeout) => {}
                    }
                }
            }
        }
        Ok(())
    }
}

fn steps_for_turn(input: &TurnInput) -> Vec<ScriptStep> {
    if let Some(relpath) = extract_directive_arg(&input.user_prompt, "read-and-denied-edit") {
        return read_and_denied_edit_steps(relpath, &input.tool_results);
    }
    steps_for_prompt(&input.user_prompt)
}

fn extract_directive_arg<'a>(prompt: &'a str, directive: &str) -> Option<&'a str> {
    let prefix = format!("[harness:{directive}:");
    let start = prompt.find(&prefix)? + prefix.len();
    let rest = &prompt[start..];
    let end = rest.find(']')?;
    let arg = rest[..end].trim();
    (!arg.is_empty()).then_some(arg)
}

fn read_and_denied_edit_steps(relpath: &str, tool_results: &[ToolResult]) -> Vec<ScriptStep> {
    if tool_results.is_empty() {
        return vec![
            ScriptStep::Chunk(ModelChunk::ToolCall(ToolProposal {
                call_id: "call-read-1".into(),
                name: "read_file".into(),
                arguments: serde_json::json!({ "path": relpath }),
            })),
            ScriptStep::Chunk(ModelChunk::ToolCall(ToolProposal {
                call_id: "call-edit-2".into(),
                name: "edit_file".into(),
                arguments: serde_json::json!({
                    "path": relpath,
                    "content": "unauthorized edit"
                }),
            })),
            ScriptStep::Chunk(ModelChunk::Complete),
        ];
    }

    let read_summary = tool_results
        .iter()
        .find(|result| result.call_id == "call-read-1")
        .map(|result| match &result.outcome {
            ToolOutcome::Completed { content, .. } => {
                format!("Read {relpath}: {}", content.trim())
            }
            ToolOutcome::Denied { reason } => format!("Read {relpath} denied: {reason}"),
            ToolOutcome::Failed { reason } => format!("Read {relpath} failed: {reason}"),
            ToolOutcome::Cancelled => format!("Read {relpath} cancelled"),
        })
        .unwrap_or_else(|| format!("Read {relpath}: missing result"));

    let edit_summary = tool_results
        .iter()
        .find(|result| result.call_id == "call-edit-2")
        .map(|result| match &result.outcome {
            ToolOutcome::Denied { reason } => format!("Edit denied: {reason}"),
            ToolOutcome::Completed { .. } => "Edit unexpectedly succeeded".into(),
            ToolOutcome::Failed { reason } => format!("Edit failed: {reason}"),
            ToolOutcome::Cancelled => "Edit cancelled".into(),
        })
        .unwrap_or_else(|| "Edit: missing result".into());

    vec![
        ScriptStep::Chunk(ModelChunk::TextDelta(format!(
            "{read_summary}\n{edit_summary}"
        ))),
        ScriptStep::Chunk(ModelChunk::Complete),
    ]
}

fn steps_for_prompt(prompt: &str) -> Vec<ScriptStep> {
    if prompt.contains("[harness:slow]") {
        return vec![
            ScriptStep::Chunk(ModelChunk::TextDelta("working...".into())),
            ScriptStep::WaitCancelled(Duration::from_secs(30)),
            // Attempt late chunks after cancellation to verify the loop drops them.
            ScriptStep::Chunk(ModelChunk::TextDelta("LATE_AFTER_CANCEL".into())),
            ScriptStep::Chunk(ModelChunk::Complete),
        ];
    }
    if prompt.contains("[harness:empty]") {
        return vec![ScriptStep::Chunk(ModelChunk::Complete)];
    }
    if prompt.contains("[harness:whitespace]") {
        return vec![
            ScriptStep::Chunk(ModelChunk::TextDelta("   \n\t  ".into())),
            ScriptStep::Chunk(ModelChunk::Complete),
        ];
    }
    if prompt.contains("[harness:leftover-only]") {
        return vec![
            ScriptStep::Chunk(ModelChunk::LeftoverText("Earlier background note.".into())),
            ScriptStep::Chunk(ModelChunk::Complete),
        ];
    }
    if prompt.contains("[harness:leftover-and-reply]") {
        return vec![
            ScriptStep::Chunk(ModelChunk::LeftoverText("Earlier background note.".into())),
            ScriptStep::Chunk(ModelChunk::TextDelta("Current turn answer.".into())),
            ScriptStep::Chunk(ModelChunk::Complete),
        ];
    }
    if prompt.contains("[harness:duplicate-complete]") {
        return vec![
            ScriptStep::Chunk(ModelChunk::TextDelta("Single answer.".into())),
            ScriptStep::Chunk(ModelChunk::Complete),
            ScriptStep::Chunk(ModelChunk::Complete),
            ScriptStep::Chunk(ModelChunk::TextDelta("LATE_AFTER_COMPLETE".into())),
            ScriptStep::Chunk(ModelChunk::Complete),
        ];
    }
    if prompt.contains("[harness:reconnect]") {
        // Force a flush before the suffix without relying on timer scheduling.
        return vec![
            ScriptStep::Chunk(ModelChunk::TextDelta("a".repeat(8 * 1024))),
            ScriptStep::Chunk(ModelChunk::TextDelta(" final delta".into())),
            ScriptStep::Chunk(ModelChunk::Complete),
        ];
    }
    if prompt.contains("[harness:backpressure]") {
        let mut steps = Vec::with_capacity(65);
        for index in 0..64 {
            steps.push(ScriptStep::Chunk(ModelChunk::TextDelta(format!(
                "chunk-{index:02} "
            ))));
        }
        steps.push(ScriptStep::Chunk(ModelChunk::Complete));
        return steps;
    }
    if prompt.contains("[harness:error]") {
        return vec![ScriptStep::Chunk(ModelChunk::Error(
            "scripted harness transport error".into(),
        ))];
    }

    vec![
        ScriptStep::Chunk(ModelChunk::TextDelta("Hello ".into())),
        ScriptStep::Delay(Duration::from_millis(50)),
        ScriptStep::Chunk(ModelChunk::TextDelta("from ".into())),
        ScriptStep::Chunk(ModelChunk::TextDelta("orbyn-harness.".into())),
        ScriptStep::Chunk(ModelChunk::Complete),
    ]
}
