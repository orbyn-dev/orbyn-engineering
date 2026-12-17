//! `delta` frames to timeline events. The host passes the engine's own event through
//! untouched, so each family brings its own mapping, kept apart from the transport.

use std::path::Path;

use serde_json::Value;

use crate::agents::driver::EngineEvent;
use crate::agents::driver::acp::UpdateMapper;
use crate::agents::driver::claude::SdkMapper;

pub(in crate::agents::driver::host) mod cursor_delta;
pub(in crate::agents::driver::host) mod muse_delta;
pub(in crate::agents::driver::host) mod opencode_delta;
pub(in crate::agents::driver::host) mod pi_delta;

use cursor_delta::CursorMapper;
use muse_delta::MuseMapper;
use opencode_delta::OpenCodeMapper;
use pi_delta::PiMapper;

pub enum DeltaMapper {
    /// The Claude Agent SDK's messages, mapped as the CLI driver maps stream-json.
    Claude(Box<SdkMapper>),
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
            "claude" => Some(Self::Claude(Box::default())),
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
            Self::Claude(mapper) => mapper.map(update),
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
            _ => {}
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
            Self::Claude(mapper) => mapper.finish(),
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
