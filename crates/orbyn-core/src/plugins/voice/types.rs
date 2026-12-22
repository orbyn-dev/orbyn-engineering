//! Request, response, and SSE payload types for Streaming Voice.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use orbyn_contracts::VoiceEngineKind;
use orbyn_voice::{ActiveWindowContext, FinalTranscript};
use serde::{Deserialize, Serialize};

use crate::error::Result;

/// Optional request payload for `POST /api/voice/start`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceStartRequest {
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub active_app_id: Option<String>,
    #[serde(default)]
    pub active_window_id: Option<String>,
    #[serde(default)]
    pub app_name: Option<String>,
    #[serde(default)]
    pub window_title: Option<String>,
    #[serde(default)]
    pub continuous: Option<bool>,
    #[serde(default)]
    pub include_active_window: Option<bool>,
}

impl VoiceStartRequest {
    pub(super) fn active_window_context(&self) -> Option<ActiveWindowContext> {
        let app_id = self
            .active_app_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())?;
        Some(ActiveWindowContext {
            active_app_id: app_id.to_owned(),
            active_window_id: self.active_window_id.clone(),
            app_name: self.app_name.clone(),
            window_title: self.window_title.clone(),
        })
    }
}

/// JSON response returned by `POST /api/voice/start`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceStartResponse {
    pub session_id: String,
    pub listening: bool,
    pub engine: VoiceEngineKind,
    pub ready: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Optional request payload for `POST /api/voice/stop`.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceStopRequest {
    #[serde(default)]
    pub cancel: bool,
}

/// JSON response returned by `POST /api/voice/stop`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceStopResponse {
    pub stopped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_transcript: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routed_turn_id: Option<String>,
}

/// Serializable SSE payload wrapping [`orbyn_contracts::VoiceTranscriptEvent`] fields
/// with live audio meter level, routing result, and optional runtime error.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VoiceStreamEvent {
    pub session_id: String,
    pub text: String,
    pub is_final: bool,
    pub vad_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_window_id: Option<String>,
    pub audio_level: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routed_thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routed_turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utterance_seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Async hook invoked when a finalized transcript should be routed into a conversation thread.
pub type TranscriptRouteFn = Arc<
    dyn Fn(
            String,
            FinalTranscript,
            Option<ActiveWindowContext>,
        ) -> Pin<Box<dyn Future<Output = Result<Option<String>>> + Send>>
        + Send
        + Sync,
>;
