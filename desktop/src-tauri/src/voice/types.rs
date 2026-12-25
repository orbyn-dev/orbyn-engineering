//! IPC request, response, and event DTOs for desktop streaming voice.

use orbyn_voice::VoiceEngineKind;
use serde::{Deserialize, Serialize};

/// Snapshot returned by `voice_status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopVoiceStatus {
    pub ready: bool,
    pub listening: bool,
    pub model_installed: bool,
    pub model_dir_checked: Vec<String>,
    pub engine: VoiceEngineKind,
    pub error: Option<String>,
}

/// Optional parameters accepted by `voice_start`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DesktopVoiceStartOptions {
    pub engine: Option<VoiceEngineKind>,
    pub locale: Option<String>,
    pub model_dir: Option<String>,
    pub continuous: Option<bool>,
    pub include_active_window: Option<bool>,
    pub active_app_id: Option<String>,
    pub active_window_id: Option<String>,
    pub app_name: Option<String>,
    pub window_title: Option<String>,
    #[serde(default)]
    pub manual_stop: bool,
    #[serde(default)]
    pub turn_end_silence_ms: Option<u32>,
}

/// Result returned by `voice_start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopVoiceStartResult {
    pub session_id: String,
    pub listening: bool,
    pub engine: VoiceEngineKind,
}

/// Result returned by `voice_stop` and `voice_cancel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopVoiceStopResult {
    pub stopped: bool,
    pub session_id: Option<String>,
    pub last_transcript: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routed_prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utterance_seq: Option<u64>,
}

/// Model pack descriptor returned by `voice_list_models`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopVoiceModelPack {
    pub id: String,
    pub name: String,
    pub description: String,
    pub required: bool,
    pub installed: bool,
    pub approx_bytes: u64,
}

/// Payload emitted on [`super::EVENT_VOICE_TRANSCRIPT`].
#[derive(Debug, Clone, Serialize)]
pub struct DesktopVoiceTranscriptEvent {
    pub session_id: String,
    pub text: String,
    pub is_final: bool,
    pub vad_active: bool,
    pub audio_level: f32,
    pub active_app_id: Option<String>,
    pub active_window_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routed_prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utterance_seq: Option<u64>,
    pub error: Option<String>,
}

/// Parameters accepted by `voice_live_capture_start`.
#[derive(Debug, Clone, Deserialize)]
pub struct DesktopLiveCaptureOptions {
    #[serde(alias = "sessionId")]
    pub session_id: String,
    #[serde(default)]
    pub provider: orbyn_contracts::LiveTalkerProvider,
    #[serde(default)]
    pub engine: Option<VoiceEngineKind>,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default, alias = "turnEndSilenceMs")]
    pub turn_end_silence_ms: Option<u32>,
}

/// Result returned by `voice_live_capture_start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopLiveCaptureStartResult {
    pub active: bool,
    pub session_id: String,
    pub hardware_aec: bool,
}

pub(super) fn emit_transcript(app: &tauri::AppHandle, event: DesktopVoiceTranscriptEvent) {
    use tauri::{Emitter, Manager};
    let pill = crate::live_pill::LIVE_PILL_WINDOW;
    if app.get_webview_window(pill).is_some() {
        let _ = app.emit_to(pill, super::EVENT_VOICE_TRANSCRIPT, event.clone());
    }
    let _ = app.emit_to("main", super::EVENT_VOICE_TRANSCRIPT, event);
}

pub(super) fn should_emit_vad(last_active: &mut Option<bool>, vad_active: bool) -> bool {
    let emit = vad_active || *last_active != Some(false);
    *last_active = Some(vad_active);
    emit
}
