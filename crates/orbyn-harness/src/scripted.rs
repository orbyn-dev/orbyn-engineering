//! Deterministic scripted `ModelTransport` for unit, RunManager, and real-service tests.

use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::event::TurnInput;
use crate::model::{ModelChunk, ModelTransport};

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
            ScriptMode::PromptDirectives => steps_for_prompt(&input.user_prompt),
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
