//! IPC request, response, event DTOs, and live capture runtime handles for desktop streaming voice.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use orbyn_voice::VoiceEngineKind;
use serde::{Deserialize, Serialize};

use super::live_capture::StopSignal;
use crate::desktop_coord::{AudioArbiter, AudioLease};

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
    pub startup_id: Option<u64>,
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
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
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
    #[serde(default, alias = "turnEagerness")]
    pub turn_eagerness: Option<orbyn_voice::LiveTurnEagerness>,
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

/// CPAL and VoiceProcessingIO both return empty chunks on a short read timeout.
/// Silence still contains samples. Only a continuous lack of samples is a stall.
#[derive(Default)]
pub(super) struct LiveInputWatchdog(Option<Instant>);

impl LiveInputWatchdog {
    pub(super) fn stalled(&mut self, empty: bool, now: Instant) -> bool {
        if !empty {
            self.0 = None;
            return false;
        }
        now.duration_since(*self.0.get_or_insert(now)) >= Duration::from_secs(5)
    }
}

pub(super) struct ActiveLiveCapture {
    pub(super) stop: Arc<StopSignal>,
    pub(super) muted: Arc<AtomicBool>,
    pub(super) assistant_speaking: Arc<AtomicBool>,
    pub(super) worker: Option<std::thread::JoinHandle<()>>,
}

fn finish_capture(mut a: ActiveLiveCapture, join: bool) {
    a.assistant_speaking.store(false, Ordering::Release);
    a.stop.signal();
    if join && let Some(h) = a.worker.take() {
        let _ = h.join();
    }
}

#[derive(Default)]
pub(super) struct LiveCaptureRuntime(Mutex<Option<ActiveLiveCapture>>);
impl LiveCaptureRuntime {
    pub(super) fn set_muted(&self, muted: bool) -> bool {
        let g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.as_ref().is_some_and(|a| {
            a.muted.store(muted, Ordering::Release);
            if muted {
                a.assistant_speaking.store(false, Ordering::Release);
            }
            muted
        })
    }
    pub(super) fn set_speaking(&self, speaking: bool) -> bool {
        let g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.as_ref().is_some_and(|a| {
            let eff = speaking && !a.muted.load(Ordering::Acquire);
            a.assistant_speaking.store(eff, Ordering::Release);
            eff
        })
    }
    // Signal now, but join on the dictation worker so the startup deadline
    // and cancellation also cover a slow live-capture shutdown.
    pub(super) fn stop_for_dictation(&self) -> Option<std::thread::JoinHandle<()>> {
        let mut active = self.0.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        let worker = active.worker.take();
        finish_capture(active, false);
        worker
    }
    pub(super) fn stop(&self, join: bool) -> bool {
        let Some(a) = self.0.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return false;
        };
        finish_capture(a, join);
        true
    }
    pub(super) fn install_checked(
        &self,
        arbiter: Option<&AudioArbiter>,
        lease: Option<&AudioLease>,
        spawn: impl FnOnce() -> Result<ActiveLiveCapture, String>,
    ) -> Result<(), String> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let (Some(arb), Some(expected)) = (arbiter, lease)
            && !arb.is_current(expected)
        {
            return Err("Live voice capture was preempted by another audio session.".into());
        }
        let next = spawn()?;
        if let Some(old) = guard.replace(next) {
            drop(guard);
            finish_capture(old, true);
        }
        Ok(())
    }
}

/// Independent of audio traffic, including while muted. A monitor only owns
/// its worker's signal, so a late status reply cannot stop a replacement.
pub(super) struct SessionMonitor(Arc<StopSignal>);

impl SessionMonitor {
    pub(super) fn start(
        endpoint: super::live_transport::DaemonEndpoint,
        session_id: String,
        stop: Arc<StopSignal>,
    ) -> Result<Self, String> {
        let guard = Self(stop.clone());
        std::thread::Builder::new()
            .name("orbyn-live-status".into())
            .spawn(move || {
                let client = super::live_transport::HttpDaemonTransport::new(endpoint);
                let mut misses = 0;
                while !stop.wait_backoff(Duration::from_secs(10), false) {
                    let status = client.session_active(&session_id);
                    if Self::expired(&mut misses, status) {
                        Self::stop_capture(&stop, status, &client, &session_id);
                        break;
                    }
                }
            })
            .map_err(|err| format!("Cannot monitor voice session: {err}"))?;
        Ok(guard)
    }

    pub(super) fn stop_capture(
        stop: &StopSignal,
        status: Option<bool>,
        client: &dyn super::live_transport::LiveDaemonTransport,
        session_id: &str,
    ) {
        if stop.signal_once() && status.is_none() {
            client.stop_session(session_id);
        }
    }

    pub(super) fn expired(misses: &mut u8, status: Option<bool>) -> bool {
        match status {
            Some(active) => {
                *misses = 0;
                !active
            }
            None => {
                *misses += 1;
                *misses >= 2
            }
        }
    }
}

impl Drop for SessionMonitor {
    fn drop(&mut self) {
        self.0.signal();
    }
}
