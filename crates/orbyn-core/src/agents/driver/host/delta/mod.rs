//! `delta` frames to timeline events. The host passes the engine's own event through
//! untouched, so each family brings its own mapping, kept apart from the transport.

use std::collections::BTreeSet;
use std::path::Path;

use orbyn_contracts::AgUiEvent;
use serde_json::Value;

use crate::agents::driver::EngineEvent;
use crate::agents::driver::acp::UpdateMapper;

pub(in crate::agents::driver::host) mod cursor_delta;
pub(in crate::agents::driver::host) mod muse_delta;
#[cfg(test)]
mod muse_delta_tests;
pub(in crate::agents::driver::host) mod opencode_delta;
pub(in crate::agents::driver::host) mod pi_delta;

use cursor_delta::CursorMapper;
use muse_delta::MuseMapper;
use opencode_delta::OpenCodeMapper;
use pi_delta::PiMapper;

/// Shared open text, reasoning, and tool-call tracking for Muse and OpenCode delta mappers.
#[derive(Default)]
pub(super) struct TurnState {
    pub(super) text: Option<String>,
    pub(super) reasoning: Option<String>,
    /// Open tool calls in start order, for a run that ends mid-tool.
    pub(super) tools: Vec<String>,
    pub(super) completed: BTreeSet<String>,
}

impl TurnState {
    pub(super) fn open_text(&mut self, message_id: String, events: &mut Vec<EngineEvent>) {
        if self.text.as_deref() == Some(message_id.as_str()) {
            return;
        }
        self.close_text(events);
        self.text = Some(message_id.clone());
        events.push(
            AgUiEvent::TextMessageStart {
                message_id,
                role: "assistant".into(),
            }
            .into(),
        );
    }

    pub(super) fn close_text(&mut self, events: &mut Vec<EngineEvent>) {
        if let Some(message_id) = self.text.take() {
            events.push(AgUiEvent::TextMessageEnd { message_id }.into());
        }
    }

    pub(super) fn open_reasoning(&mut self, message_id: String, events: &mut Vec<EngineEvent>) {
        if self.reasoning.as_deref() == Some(message_id.as_str()) {
            return;
        }
        self.close_reasoning(events);
        self.reasoning = Some(message_id.clone());
        events.push(
            AgUiEvent::ReasoningMessageStart {
                message_id,
                role: "reasoning".into(),
            }
            .into(),
        );
    }

    pub(super) fn close_reasoning(&mut self, events: &mut Vec<EngineEvent>) {
        if let Some(message_id) = self.reasoning.take() {
            events.push(AgUiEvent::ReasoningMessageEnd { message_id }.into());
        }
    }

    pub(super) fn close_turn(&mut self, events: &mut Vec<EngineEvent>) {
        self.close_text(events);
        self.close_reasoning(events);
    }

    pub(super) fn finish_open(&mut self, usage: Option<EngineEvent>) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        self.close_turn(&mut events);
        for call_id in std::mem::take(&mut self.tools) {
            self.completed.insert(call_id.clone());
            events.push(
                AgUiEvent::ToolCallEnd {
                    tool_call_id: call_id,
                }
                .into(),
            );
        }
        if let Some(event) = usage {
            events.push(event);
        }
        events
    }
}

pub enum DeltaMapper {
    /// ACP's `session/update` object, mapped by the Rust ACP driver's own mapper.
    Acp(UpdateMapper),
    /// The Cursor SDK's `InteractionUpdate` object.
    Cursor(CursorMapper),
    /// Muse Code's `muse serve` notification object.
    Muse(MuseMapper),
    /// Pi's `--mode rpc` event object.
    Pi(PiMapper),
    /// OpenCode's own `session.*` event object.
    OpenCode(OpenCodeMapper),
    /// The fake family's `{type:"text", text}`, for the transport tests.
    #[cfg(test)]
    Fake { open: bool },
}

impl DeltaMapper {
    /// The mapping for a family, or `None` for one this app cannot map yet (the run is refused).
    pub fn for_family(family: &str) -> Option<Self> {
        match family {
            "acp" => Some(Self::Acp(UpdateMapper::default())),
            "cursor" => Some(Self::Cursor(CursorMapper::default())),
            "muse" => Some(Self::Muse(MuseMapper::default())),
            "pi" => Some(Self::Pi(PiMapper::default())),
            "opencode" => Some(Self::OpenCode(OpenCodeMapper::default())),
            #[cfg(test)]
            "fake" => Some(Self::Fake { open: false }),
            _ => None,
        }
    }

    pub fn map(&mut self, update: &Value) -> Vec<EngineEvent> {
        match self {
            Self::Acp(mapper) => mapper.on_update(update),
            Self::Cursor(mapper) => mapper.map(update),
            Self::Muse(mapper) => mapper.map(update),
            Self::Pi(mapper) => mapper.map(update),
            Self::OpenCode(mapper) => mapper.map(update),
            #[cfg(test)]
            Self::Fake { open } => {
                use orbyn_contracts::AgUiEvent;
                let mut events = Vec::new();
                if !*open {
                    *open = true;
                    events.push(
                        AgUiEvent::TextMessageStart {
                            message_id: "fake".into(),
                            role: "assistant".into(),
                        }
                        .into(),
                    );
                }
                if let Some(text) = update.get("text").and_then(Value::as_str) {
                    events.push(
                        AgUiEvent::TextMessageContent {
                            message_id: "fake".into(),
                            delta: text.to_owned(),
                        }
                        .into(),
                    );
                }
                events
            }
        }
    }

    /// Gives the mapper the run's working folder, for families whose tool results name paths.
    #[must_use]
    pub fn with_cwd(self, cwd: &Path) -> Self {
        match self {
            Self::Cursor(mapper) => Self::Cursor(mapper.with_cwd(cwd)),
            other => other,
        }
    }

    /// The host's `runDone.result.usage`, when it carried one.
    pub fn note_result_usage(&mut self, usage: Option<&Value>) {
        match self {
            Self::Acp(mapper) => mapper.note_result_usage(usage),
            Self::Cursor(mapper) => mapper.note_result_usage(usage),
            Self::Muse(mapper) => mapper.note_result_usage(usage),
            Self::Pi(mapper) => mapper.note_result_usage(usage),
            Self::OpenCode(mapper) => mapper.note_result_usage(usage),
            #[cfg(test)]
            Self::Fake { .. } => {}
        }
    }

    /// The context window read from the host after the run, for a family whose `runDone`
    /// usage has none (OpenCode). Other families already carry it in their result usage.
    pub fn note_context_window(&mut self, window: Option<u64>) {
        if let Self::OpenCode(mapper) = self {
            mapper.note_context_window(window);
        }
    }

    /// What closes when the run ends.
    pub fn finish(&mut self) -> Vec<EngineEvent> {
        match self {
            Self::Acp(mapper) => mapper.close(),
            Self::Cursor(mapper) => mapper.finish(),
            Self::Muse(mapper) => mapper.finish(),
            Self::Pi(mapper) => mapper.finish(),
            Self::OpenCode(mapper) => mapper.finish(),
            #[cfg(test)]
            Self::Fake { open } => {
                if std::mem::take(open) {
                    vec![
                        orbyn_contracts::AgUiEvent::TextMessageEnd {
                            message_id: "fake".into(),
                        }
                        .into(),
                    ]
                } else {
                    Vec::new()
                }
            }
        }
    }
}
