//! Streaming Voice runtime service, model availability probing, and transcript routing.

mod driver;
#[cfg(test)]
mod settling_tests;
#[cfg(test)]
mod tests;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use orbyn_contracts::{ModelSelection, Run, VoiceConfig, VoiceEngineKind, VoiceStatus};
use orbyn_voice::asr::VoiceEngine;
use orbyn_voice::asr::os_native::OsNativeBackend;
use orbyn_voice::asr::sherpa::BuiltinSherpaBackend;
use orbyn_voice::audio::AudioSource;
use orbyn_voice::models::{ModelDirResolver, SHERPA_EN_PACK_ID, VoiceModelManifest};
use orbyn_voice::session::VoiceSession;
use orbyn_voice::vad::{SileroVad, VadDetector};
use orbyn_voice::{
    ActiveWindowContext, FinalTranscript, VoiceConfig as PipelineVoiceConfig,
    VoiceEngineKind as PipelineEngineKind, VoiceEvent, VoiceTranscriptRouter,
};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use driver::{open_live_audio, spawn_driver};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::new_id;

const SHERPA_MODEL_NAME: &str = "sherpa-onnx-streaming-zipformer-en";
const OS_NATIVE_MODEL_NAME: &str = "os-native-speech";
const STREAM_CHANNEL_CAPACITY: usize = 128;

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

/// JSON response returned by `POST /api/voice/stop`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceStopResponse {
    pub stopped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_transcript: Option<String>,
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

#[derive(Default)]
pub(super) struct VoiceRuntimeState {
    pub(super) listening: bool,
    pub(super) session_id: Option<String>,
    pub(super) cancel_flag: Option<Arc<AtomicBool>>,
    pub(super) last_transcript: Option<String>,
    pub(super) last_error: Option<String>,
}

pub(super) struct VoiceServiceInner {
    models_dir: PathBuf,
    legacy_models_dir: PathBuf,
    pub(super) events_tx: broadcast::Sender<VoiceStreamEvent>,
    pub(super) state: Mutex<VoiceRuntimeState>,
}

/// Owns the live Streaming Voice session lifecycle and SSE event broadcast.
///
/// Strictly independent of Computer Use configuration and gateway state.
pub struct VoiceService {
    inner: Arc<VoiceServiceInner>,
}

impl VoiceService {
    /// Creates a new [`VoiceService`] rooted at `data_dir/models/voice`
    /// (with Phase 0 fallback to `data_dir/voice-models`).
    pub fn new(data_dir: &Path) -> Self {
        let (events_tx, _) = broadcast::channel(STREAM_CHANNEL_CAPACITY);
        Self {
            inner: Arc::new(VoiceServiceInner {
                models_dir: data_dir.join("models").join("voice"),
                legacy_models_dir: data_dir.join("voice-models"),
                events_tx,
                state: Mutex::new(VoiceRuntimeState::default()),
            }),
        }
    }

    /// Subscribes to live [`VoiceStreamEvent`]s emitted by active voice sessions.
    pub fn subscribe(&self) -> broadcast::Receiver<VoiceStreamEvent> {
        self.inner.events_tx.subscribe()
    }

    /// Computes live readiness, model presence, and listening state.
    pub fn status(&self, config: &VoiceConfig) -> VoiceStatus {
        let unavailable = self.backend_availability_error(config.engine, "en-US");
        let (model_name, model_installed) = match config.engine {
            VoiceEngineKind::BuiltinSherpa => (
                Some(SHERPA_MODEL_NAME.to_owned()),
                self.is_sherpa_model_installed(),
            ),
            VoiceEngineKind::OsNative => {
                (Some(OS_NATIVE_MODEL_NAME.to_owned()), unavailable.is_none())
            }
        };
        let state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        VoiceStatus {
            ready: config.enabled && model_installed && unavailable.is_none(),
            engine: config.engine,
            model_installed,
            model_name,
            listening: state.listening,
            error: state.last_error.clone().or(unavailable),
        }
    }

    /// Starts a live streaming capture/ASR session using the configured backend.
    pub fn start(
        &self,
        config: &VoiceConfig,
        req: VoiceStartRequest,
        route_fn: Option<TranscriptRouteFn>,
    ) -> Result<VoiceStartResponse> {
        if config.enabled {
            let locale = req
                .locale
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or("en-US");
            if let Some(reason) = self.backend_availability_error(config.engine, locale) {
                return Err(CoreError::Invalid(reason));
            }
        }
        let (session_id, pipeline_cfg, session, rx, ready) = self.prepare_session(config, &req)?;
        let inner = Arc::clone(&self.inner);
        let engine_kind = config.engine;
        let models_dir = self.inner.models_dir.clone();

        let run_blocking = move || -> std::result::Result<(), String> {
            let resolver = ModelDirResolver::new(Some(models_dir));
            let engine: Box<dyn VoiceEngine> = match engine_kind {
                VoiceEngineKind::BuiltinSherpa => Box::new(
                    BuiltinSherpaBackend::new(resolver, None).map_err(|err| err.to_string())?,
                ),
                VoiceEngineKind::OsNative => Box::new(OsNativeBackend::new()),
            };
            let mut vad = SileroVad::from_config(&pipeline_cfg);
            let mut audio = open_live_audio()?;
            let mut session = session;
            session
                .run_to_completion(engine.as_ref(), audio.as_mut(), &mut vad)
                .map(|_| ())
                .map_err(|err| err.to_string())
        };

        spawn_driver(inner, session_id.clone(), req, rx, route_fn, run_blocking);

        Ok(VoiceStartResponse {
            session_id,
            listening: true,
            engine: config.engine,
            ready,
            error: None,
        })
    }

    /// Starts a streaming voice session with injectable audio, ASR, and VAD doubles
    /// for deterministic end-to-end testing without microphone hardware or ONNX weights.
    pub fn start_with_runtime(
        &self,
        config: &VoiceConfig,
        req: VoiceStartRequest,
        mut source: Box<dyn AudioSource>,
        engine: Box<dyn VoiceEngine>,
        mut vad: Box<dyn VadDetector>,
        route_fn: Option<TranscriptRouteFn>,
    ) -> Result<VoiceStartResponse> {
        let (session_id, _pipeline_cfg, mut session, rx, ready) =
            self.prepare_session(config, &req)?;
        let inner = Arc::clone(&self.inner);

        let run_blocking = move || -> std::result::Result<(), String> {
            session
                .run_to_completion(engine.as_ref(), source.as_mut(), vad.as_mut())
                .map(|_| ())
                .map_err(|err| err.to_string())
        };

        spawn_driver(inner, session_id.clone(), req, rx, route_fn, run_blocking);

        Ok(VoiceStartResponse {
            session_id,
            listening: true,
            engine: config.engine,
            ready,
            error: None,
        })
    }

    /// Signals cancellation on the active session (if any) and returns the stop summary.
    pub fn stop(&self) -> VoiceStopResponse {
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(flag) = state.cancel_flag.take() {
            flag.store(true, Ordering::SeqCst);
        }
        let stopped = state.listening || state.session_id.is_some();
        state.listening = false;
        let session_id = state.session_id.take();
        let last_transcript = state.last_transcript.clone();
        VoiceStopResponse {
            stopped,
            session_id,
            last_transcript,
        }
    }

    fn prepare_session(
        &self,
        config: &VoiceConfig,
        req: &VoiceStartRequest,
    ) -> Result<(
        String,
        PipelineVoiceConfig,
        VoiceSession,
        broadcast::Receiver<VoiceEvent>,
        bool,
    )> {
        if !config.enabled {
            return Err(CoreError::Invalid(
                "Streaming Voice is disabled in settings.".into(),
            ));
        }

        let ready = self.status(config).ready;
        let session_id = new_id();
        let pipeline_cfg =
            to_pipeline_config(config, req.locale.as_deref(), &self.inner.models_dir);
        let session = VoiceSession::new(session_id.clone(), pipeline_cfg.clone());
        let rx = session.subscribe();
        let cancel_handle = session.cancel_handle();

        {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(prev) = state.cancel_flag.take() {
                prev.store(true, Ordering::SeqCst);
            }
            state.listening = true;
            state.session_id = Some(session_id.clone());
            state.cancel_flag = Some(cancel_handle);
            state.last_error = None;
        }

        let _ = self.inner.events_tx.send(VoiceStreamEvent {
            session_id: session_id.clone(),
            text: String::new(),
            is_final: false,
            vad_active: false,
            active_app_id: req.active_app_id.clone(),
            active_window_id: req.active_window_id.clone(),
            audio_level: 0.0,
            routed_thread_id: None,
            routed_turn_id: None,
            error: None,
        });

        Ok((session_id, pipeline_cfg, session, rx, ready))
    }

    fn backend_availability_error(&self, engine: VoiceEngineKind, locale: &str) -> Option<String> {
        match engine {
            VoiceEngineKind::BuiltinSherpa => {
                let resolver = ModelDirResolver::new(Some(self.inner.models_dir.clone()));
                match BuiltinSherpaBackend::new(resolver, None) {
                    Ok(backend) => backend.availability_error(locale),
                    Err(err) => Some(err.to_string()),
                }
            }
            VoiceEngineKind::OsNative => OsNativeBackend::new().availability_error(),
        }
    }

    fn is_sherpa_model_installed(&self) -> bool {
        if self
            .inner
            .legacy_models_dir
            .join(SHERPA_MODEL_NAME)
            .is_dir()
        {
            return true;
        }
        let resolver = ModelDirResolver::new(Some(self.inner.models_dir.clone()));
        VoiceModelManifest::load_embedded()
            .and_then(|manifest| manifest.resolve_pack(SHERPA_EN_PACK_ID, &resolver))
            .is_ok()
    }
}

impl Core {
    /// Starts a live Streaming Voice capture session on [`Core::voice`].
    pub fn start_voice(self: &Arc<Self>, req: VoiceStartRequest) -> Result<VoiceStartResponse> {
        let config = self.voice_config()?;
        let core_weak = Arc::downgrade(self);
        let route_fn: TranscriptRouteFn = Arc::new(move |thread_id, transcript, active_window| {
            let core_weak = core_weak.clone();
            Box::pin(async move {
                let Some(core) = core_weak.upgrade() else {
                    return Ok(None);
                };
                let run = core
                    .route_voice_transcript(&thread_id, &transcript, active_window)
                    .await?;
                Ok(run.map(|r| r.id))
            })
        });
        let started = self.voice.start(&config, req, Some(route_fn))?;
        match self.voice_config() {
            Ok(latest) if latest.enabled => Ok(started),
            Ok(_) => {
                let _ = self.voice.stop();
                Err(CoreError::Invalid(
                    "Streaming Voice is disabled in settings.".into(),
                ))
            }
            Err(err) => {
                let _ = self.voice.stop();
                Err(err)
            }
        }
    }

    /// Stops the currently active Streaming Voice session, if any.
    pub fn stop_voice(&self) -> VoiceStopResponse {
        self.voice.stop()
    }

    /// Routes a finalized voice transcript into a conversation thread / Chief of Staff turn.
    ///
    /// Strictly decoupled from `self.computer` and Computer Use settings.
    pub async fn route_voice_transcript(
        &self,
        thread_id: &str,
        transcript: &FinalTranscript,
        active_window: Option<ActiveWindowContext>,
    ) -> Result<Option<Run>> {
        if !self.voice_config()?.enabled {
            return Err(CoreError::Invalid(
                "Streaming Voice is disabled in settings.".into(),
            ));
        }
        let router = VoiceTranscriptRouter::new();
        let Some(payload) = router.route(transcript, active_window) else {
            return Ok(None);
        };
        self.check_turn(thread_id, &ModelSelection::default())
            .await?;
        if !self.voice_config()?.enabled {
            return Err(CoreError::Invalid(
                "Streaming Voice is disabled in settings.".into(),
            ));
        }
        let run = self.runs.admit(thread_id, &payload.prompt, "user")?;
        Ok(Some(run))
    }
}

fn pipeline_engine(engine: VoiceEngineKind) -> PipelineEngineKind {
    match engine {
        VoiceEngineKind::BuiltinSherpa => PipelineEngineKind::BuiltinSherpa,
        VoiceEngineKind::OsNative => PipelineEngineKind::OsNative,
    }
}

pub(super) fn validate_voice_hotkey(hotkey: &str) -> std::result::Result<(), String> {
    let trimmed = hotkey.trim();
    if trimmed.is_empty() {
        return Err("Voice hotkey must not be empty.".into());
    }
    let mut has_modifier = false;
    let mut has_key = false;
    for raw in trimmed.split('+') {
        let part = raw.trim();
        if part.is_empty() {
            return Err("Voice shortcut must use modifiers and one key, like Option+Space.".into());
        }
        let lower = part.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "option"
                | "alt"
                | "cmd"
                | "command"
                | "meta"
                | "super"
                | "ctrl"
                | "control"
                | "shift"
                | "mod"
        ) {
            has_modifier = true;
            continue;
        }
        if is_voice_hotkey_key(&lower) {
            if has_key {
                return Err("Voice shortcut must have exactly one key, like Option+Space.".into());
            }
            has_key = true;
            continue;
        }
        return Err(format!(
            "Voice shortcut key '{part}' is not supported. Use a letter, number, Space, Enter, Escape, or F1-F24."
        ));
    }
    if !has_key {
        return Err("Voice shortcut must include a key, like Option+Space.".into());
    }
    if !has_modifier {
        return Err(
            "Voice shortcut must include a modifier such as Option, Command, or Control.".into(),
        );
    }
    Ok(())
}

fn is_voice_hotkey_key(part: &str) -> bool {
    if part.len() == 1 {
        return part.as_bytes()[0].is_ascii_alphanumeric();
    }
    if let Some(rest) = part.strip_prefix('f') {
        let Ok(number) = rest.parse::<u8>() else {
            return false;
        };
        return rest == number.to_string() && (1..=24).contains(&number);
    }
    matches!(
        part,
        "space"
            | "esc"
            | "escape"
            | "enter"
            | "tab"
            | "backspace"
            | "delete"
            | "insert"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "arrowup"
            | "arrowdown"
            | "arrowleft"
            | "arrowright"
    )
}

fn to_pipeline_config(
    config: &VoiceConfig,
    locale: Option<&str>,
    models_dir: &Path,
) -> PipelineVoiceConfig {
    let mut pipeline = PipelineVoiceConfig {
        enabled: config.enabled,
        engine: pipeline_engine(config.engine),
        hotkey: config.hotkey.clone(),
        floating_pill: config.floating_pill,
        tts_replies: config.tts_replies,
        model_dir: Some(models_dir.to_path_buf()),
        ..PipelineVoiceConfig::default()
    };
    if let Some(loc) = locale.map(str::trim).filter(|value| !value.is_empty()) {
        pipeline.locale = loc.to_owned();
    }
    pipeline
}
