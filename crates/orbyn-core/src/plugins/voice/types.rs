//! Request, response, and SSE payload types for Streaming Voice.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use orbyn_contracts::{ChiefMessageKind, LiveTalkerProvider, VoiceEngineKind};
use orbyn_voice::{ActiveWindowContext, FinalTranscript};
use serde::{Deserialize, Serialize};

use crate::error::Result;

const MAX_SPOKEN_SUMMARY_CHARS: usize = 180;

/// Public selection only. Credentials, routes and request headers stay in core.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ChiefChatModel {
    pub thread_id: String,
    pub profile_id: String,
    pub model_id: String,
    /// Verified model capability, not approval to execute a task.
    pub tools_available: bool,
}

/// Optional request payload for `POST /api/voice/live/start`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LiveTalkerStartRequest {
    /// Optional, one-use Chief call ID for fenced cleanup even if the reply is lost.
    #[serde(default)]
    pub call_id: Option<String>,
    /// Reject the start if routing changed after the caller checked its settings.
    #[serde(default)]
    pub expected_routing_mode: Option<orbyn_contracts::VoiceRoutingMode>,
    #[serde(default)]
    pub provider: Option<LiveTalkerProvider>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub voice_name: Option<String>,
    #[serde(default)]
    pub tts_rate: Option<f32>,
    #[serde(default)]
    pub enable_screen_frames: Option<bool>,
    /// When `true`, skips daemon-side `open_default_live_input()` because an external host
    /// (such as the signed desktop app on macOS) feeds audio/transcripts via HTTP endpoints.
    #[serde(default)]
    pub external_audio: bool,
}

/// JSON response returned by `GET /api/voice/live/status` and `POST /api/voice/live/start`.
///
/// Never echoes or includes any API key or credential material.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveTalkerStatus {
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub provider: LiveTalkerProvider,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    pub locale: String,
    pub tools: Vec<String>,
    pub screen_frames_enabled: bool,
    pub key_configured: bool,
    #[serde(default)]
    pub muted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_announcement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// JSON response returned by `POST /api/voice/live/stop`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveTalkerStopResponse {
    pub stopped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// Request payload for `POST /api/voice/live/mute`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveTalkerMuteRequest {
    pub muted: bool,
}

/// JSON response returned by `POST /api/voice/live/mute`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveTalkerMuteResponse {
    pub ok: bool,
    pub muted: bool,
}

/// JSON response returned by `POST /api/voice/live/interrupt`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveTalkerInterruptResponse {
    pub ok: bool,
}

/// JSON response returned by `POST /api/voice/live/tts-pause`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveTalkerTtsPauseResponse {
    pub ok: bool,
    pub paused: bool,
}

/// JSON response returned by `POST /api/voice/live/tts-resume`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveTalkerTtsResumeResponse {
    pub ok: bool,
    pub resumed: bool,
}

/// Request payload for `POST /api/voice/live/transcript`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveTalkerTranscriptRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub text: String,
    #[serde(default)]
    pub is_final: bool,
}

/// Request payload for `POST /api/voice/live/audio`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveTalkerAudioRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub pcm16_base64: String,
    pub sample_rate_hz: u32,
}

/// JSON response returned by `POST /api/voice/live/transcript` and `POST /api/voice/live/audio`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveTalkerIngestResponse {
    pub ok: bool,
    pub accepted: bool,
    pub muted: bool,
}

/// Concise proactive status announcement injected into an active Live Talker session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveAnnouncement {
    RunCompleted {
        thread_id: String,
        run_id: String,
        summary: String,
    },
    RunFailed {
        thread_id: String,
        run_id: String,
        error: String,
    },
    ApprovalNeeded {
        approval_id: String,
        thread_id: String,
        run_id: String,
        actor: String,
        summary: String,
    },
    ChiefMessage {
        thread_id: String,
        run_id: String,
        message_id: String,
        kind: ChiefMessageKind,
        summary: String,
    },
}

impl LiveAnnouncement {
    /// Renders a short, single-line spoken update suitable for TTS / Live Talker injection.
    pub fn format_spoken(&self) -> String {
        let raw = match self {
            Self::RunCompleted { summary, .. } => {
                let clean = collapse_ws(summary);
                if clean.is_empty() {
                    "Task completed.".to_owned()
                } else {
                    clean
                }
            }
            Self::RunFailed { error, .. } => {
                let clean = collapse_ws(error);
                if clean.is_empty() {
                    "A background run failed.".to_owned()
                } else {
                    format!("Run failed: {clean}")
                }
            }
            Self::ApprovalNeeded { actor, summary, .. } => {
                let who = collapse_ws(actor);
                let what = collapse_ws(summary);
                let subject = if who.is_empty() {
                    "An agent".to_owned()
                } else {
                    who
                };
                if what.is_empty() {
                    format!("{subject} needs your approval.")
                } else {
                    format!("{subject} wants approval to {what}")
                }
            }
            Self::ChiefMessage { kind, summary, .. } => {
                let clean = collapse_ws(summary);
                if clean.is_empty() {
                    match kind {
                        ChiefMessageKind::Question => "Chief has a question for you.".to_owned(),
                        _ => "Chief sent an update.".to_owned(),
                    }
                } else {
                    clean
                }
            }
        };
        if raw.chars().count() <= MAX_SPOKEN_SUMMARY_CHARS {
            raw
        } else {
            let mut out: String = raw
                .chars()
                .take(MAX_SPOKEN_SUMMARY_CHARS.saturating_sub(1))
                .collect();
            out.push('…');
            out
        }
    }
}

fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) const MAX_SPOKEN_TRACKED_RUNS: usize = 256;
pub(super) const MAX_SPOKEN_IDS_PER_RUN: usize = 12;

/// Bounded tracker of `chief-msg-*` IDs announced mid-run so `maybe_speak_completed_run`
/// never double-speaks the same message on run close.
#[derive(Default)]
pub(super) struct SpokenChiefTracker {
    runs: HashMap<String, HashSet<String>>,
    order: VecDeque<String>,
}

impl SpokenChiefTracker {
    pub(super) fn record(&mut self, run_id: &str, message_id: &str) -> bool {
        if let Some(ids) = self.runs.get_mut(run_id) {
            if ids.contains(message_id) || ids.len() >= MAX_SPOKEN_IDS_PER_RUN {
                return false;
            }
            return ids.insert(message_id.to_owned());
        }
        while self.runs.len() >= MAX_SPOKEN_TRACKED_RUNS {
            if let Some(evict) = self.order.pop_front() {
                self.runs.remove(&evict);
            } else {
                break;
            }
        }
        let mut ids = HashSet::with_capacity(2);
        ids.insert(message_id.to_owned());
        self.runs.insert(run_id.to_owned(), ids);
        self.order.push_back(run_id.to_owned());
        true
    }

    pub(super) fn contains(&self, run_id: &str, message_id: &str) -> bool {
        self.runs
            .get(run_id)
            .is_some_and(|ids| ids.contains(message_id))
    }

    pub(super) fn clear_run(&mut self, run_id: &str) {
        if self.runs.remove(run_id).is_some() {
            self.order.retain(|id| id != run_id);
        }
    }
}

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
    #[serde(default)]
    pub manual_stop: bool,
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
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceStopRequest {
    #[serde(default)]
    pub cancel: bool,
    /// Capture acknowledged by Start. Omitting it preserves the legacy global stop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// JSON response returned by `POST /api/voice/stop`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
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
