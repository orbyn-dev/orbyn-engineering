//! Streaming Voice runtime service, model availability probing, and transcript routing.

mod driver;
mod hotkey;
mod live;
mod live_computer;
#[cfg(test)]
mod live_security_tests;
#[cfg(test)]
mod live_tests;
mod live_tools;
#[cfg(test)]
mod settling_tests;
#[cfg(test)]
mod tests;
mod types;

pub(crate) use driver::{bind_approval_announcements, maybe_speak_completed_run};
pub(super) use hotkey::validate_voice_hotkey;
pub use live::LiveTalkerController;
pub use live_tools::{build_live_config, build_talker_tools};
pub use types::{
    LiveAnnouncement, LiveTalkerStartRequest, LiveTalkerStatus, LiveTalkerStopResponse,
    TranscriptRouteFn, VoiceStartRequest, VoiceStartResponse, VoiceStopRequest, VoiceStopResponse,
    VoiceStreamEvent,
};

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use orbyn_contracts::{ModelSelection, Run, VoiceConfig, VoiceEngineKind, VoiceStatus};
use orbyn_voice::asr::VoiceEngine;
use orbyn_voice::asr::os_native::OsNativeBackend;
use orbyn_voice::asr::sherpa::BuiltinSherpaBackend;
use orbyn_voice::audio::AudioSource;
use orbyn_voice::models::{ModelDirResolver, SHERPA_EN_PACK_ID, VoiceModelManifest};
use orbyn_voice::session::VoiceSession;
use orbyn_voice::tts::{OsNativeTts, TtsEngine};
use orbyn_voice::vad::{SileroVad, VadDetector};
use orbyn_voice::{
    ActiveWindowContext, FinalTranscript, VoiceConfig as PipelineVoiceConfig, VoiceEvent,
    VoiceTranscriptRouter, resolve_voice_engine,
};
use tokio::sync::broadcast;

use driver::{
    MuteAwareTts, contract_engine, open_live_audio, pipeline_engine, spawn_driver,
    to_pipeline_config,
};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::new_id;

const SHERPA_MODEL_NAME: &str = "sherpa-onnx-streaming-zipformer-en";
const OS_NATIVE_MODEL_NAME: &str = "os-native-speech";
const APP_RESOURCES_DIR_ENV: &str = "ORBYN_APP_RESOURCES_DIR";
const STREAM_CHANNEL_CAPACITY: usize = 128;

#[derive(Default)]
pub(super) struct VoiceRuntimeState {
    pub(super) listening: bool,
    pub(super) session_id: Option<String>,
    pub(super) finish_flag: Option<Arc<AtomicBool>>,
    pub(super) cancel_flag: Option<Arc<AtomicBool>>,
    pub(super) done_notify: Option<Arc<tokio::sync::Notify>>,
    pub(super) last_transcript: Option<String>,
    pub(super) last_routed_turn_id: Option<String>,
    pub(super) last_error: Option<String>,
}

pub(super) struct VoiceServiceInner {
    models_dir: PathBuf,
    legacy_models_dir: PathBuf,
    app_resources_dir: Option<PathBuf>,
    tts: Arc<dyn TtsEngine>,
    tts_muted: Arc<AtomicBool>,
    tts_generation: Arc<AtomicU64>,
    pub(super) live: Arc<LiveTalkerController>,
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
        Self::new_with_tts(data_dir, Arc::new(OsNativeTts::new(true)))
    }

    /// Creates a [`VoiceService`] with an explicit [`TtsEngine`] implementation (for tests).
    pub fn new_with_tts(data_dir: &Path, tts: Arc<dyn TtsEngine>) -> Self {
        let (events_tx, _) = broadcast::channel(STREAM_CHANNEL_CAPACITY);
        let app_resources_dir = std::env::var_os(APP_RESOURCES_DIR_ENV)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let tts_muted = Arc::new(AtomicBool::new(false));
        let tts_generation = Arc::new(AtomicU64::new(0));
        let guarded_tts: Arc<dyn TtsEngine> = Arc::new(MuteAwareTts::new(
            tts,
            Arc::clone(&tts_muted),
            Arc::clone(&tts_generation),
        ));
        Self {
            inner: Arc::new(VoiceServiceInner {
                models_dir: data_dir.join("models").join("voice"),
                legacy_models_dir: data_dir.join("voice-models"),
                app_resources_dir,
                tts: guarded_tts,
                tts_muted,
                tts_generation,
                live: Arc::new(LiveTalkerController::new()),
                events_tx,
                state: Mutex::new(VoiceRuntimeState::default()),
            }),
        }
    }

    /// Speaks an assistant reply when `config.enabled && config.tts_replies` and not muted.
    pub fn speak_reply(&self, config: &VoiceConfig, text: &str) {
        if !config.enabled || !config.tts_replies || self.is_tts_muted() {
            return;
        }
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let tts = Arc::clone(&self.inner.tts);
        let muted = Arc::clone(&self.inner.tts_muted);
        let gen_counter = Arc::clone(&self.inner.tts_generation);
        let expected_gen = gen_counter.load(Ordering::Acquire);
        let owned = trimmed.to_owned();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || {
                if muted.load(Ordering::Acquire)
                    || gen_counter.load(Ordering::Acquire) != expected_gen
                {
                    return;
                }
                if let Err(err) = tts.speak(&owned, None) {
                    tracing::debug!(%err, "voice TTS reply playback skipped");
                }
            });
        } else if !muted.load(Ordering::Acquire)
            && gen_counter.load(Ordering::Acquire) == expected_gen
            && let Err(err) = tts.speak(&owned, None)
        {
            tracing::debug!(%err, "voice TTS reply playback skipped");
        }
    }

    /// Immediately stops any in-progress TTS playback (offloaded off Tokio when async).
    pub fn stop_tts(&self) {
        self.inner.tts_generation.fetch_add(1, Ordering::AcqRel);
        let tts = Arc::clone(&self.inner.tts);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || {
                if let Err(err) = tts.stop() {
                    tracing::debug!(%err, "failed to stop active voice TTS playback");
                }
            });
        } else if let Err(err) = tts.stop() {
            tracing::debug!(%err, "failed to stop active voice TTS playback");
        }
    }

    /// Sets transient runtime TTS mute state; muting also stops any active utterance.
    pub fn set_tts_muted(&self, muted: bool) {
        self.inner.tts_muted.store(muted, Ordering::Release);
        if muted {
            self.stop_tts();
        }
    }

    /// Returns whether spoken assistant replies are currently muted at runtime.
    pub fn is_tts_muted(&self) -> bool {
        self.inner.tts_muted.load(Ordering::Acquire)
    }

    fn model_dir_resolver(&self) -> ModelDirResolver {
        let mut resolver = ModelDirResolver::new(Some(self.inner.models_dir.clone()));
        if let Some(dir) = self.inner.app_resources_dir.as_deref() {
            resolver = resolver.with_app_resources_dir(dir);
        }
        resolver
    }

    /// Subscribes to live [`VoiceStreamEvent`]s emitted by active voice sessions.
    pub fn subscribe(&self) -> broadcast::Receiver<VoiceStreamEvent> {
        self.inner.events_tx.subscribe()
    }

    /// Computes live readiness, model presence, and listening state.
    pub fn status(&self, config: &VoiceConfig) -> VoiceStatus {
        let resolver = self.model_dir_resolver();
        let resolution = resolve_voice_engine(
            pipeline_engine(config.engine),
            "en-US",
            &resolver,
            self.inner.app_resources_dir.as_deref(),
        );
        let effective_engine = contract_engine(resolution.engine);
        let (model_name, model_installed) = match effective_engine {
            VoiceEngineKind::BuiltinSherpa => (
                Some(SHERPA_MODEL_NAME.to_owned()),
                self.is_sherpa_model_installed(),
            ),
            VoiceEngineKind::OsNative => (Some(OS_NATIVE_MODEL_NAME.to_owned()), resolution.ready),
        };
        let state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        VoiceStatus {
            ready: config.enabled && model_installed && resolution.ready,
            engine: effective_engine,
            model_installed,
            model_name,
            listening: state.listening,
            error: state.last_error.clone().or(resolution.error),
        }
    }

    /// Starts a live streaming capture/ASR session using the configured backend
    /// (with automatic fallback chain `Configured -> DownloadedLocal -> AppleOnDevice -> NeedsSetup`).
    pub fn start(
        &self,
        config: &VoiceConfig,
        req: VoiceStartRequest,
        route_fn: Option<TranscriptRouteFn>,
    ) -> Result<VoiceStartResponse> {
        let locale = req
            .locale
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("en-US");
        let resolver = self.model_dir_resolver();
        let resolved_engine = if config.enabled {
            let resolution = resolve_voice_engine(
                pipeline_engine(config.engine),
                locale,
                &resolver,
                self.inner.app_resources_dir.as_deref(),
            );
            if !resolution.ready {
                return Err(CoreError::Invalid(resolution.error.unwrap_or_else(|| {
                    "No speech recognition engine is ready.".into()
                })));
            }
            contract_engine(resolution.engine)
        } else {
            config.engine
        };

        let (session_id, pipeline_cfg, session, rx, ready) = self.prepare_session(config, &req)?;
        let inner = Arc::clone(&self.inner);
        let app_resources_dir = self.inner.app_resources_dir.clone();

        let run_blocking = move || -> std::result::Result<(), String> {
            let engine: Box<dyn VoiceEngine> = match resolved_engine {
                VoiceEngineKind::BuiltinSherpa => Box::new(
                    BuiltinSherpaBackend::new(resolver, app_resources_dir)
                        .map_err(|err| err.to_string())?,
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
            engine: resolved_engine,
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

    /// Requests graceful finalization of the active session (flushes ASR and emits `Final`).
    pub fn stop(&self) -> VoiceStopResponse {
        self.stop_with_options(VoiceStopRequest { cancel: false })
    }

    /// Immediately cancels the active session without emitting a final transcript.
    pub fn cancel(&self) -> VoiceStopResponse {
        self.stop_with_options(VoiceStopRequest { cancel: true })
    }

    /// Stops or cancels the active session according to `req.cancel` without waiting.
    pub fn stop_with_options(&self, req: VoiceStopRequest) -> VoiceStopResponse {
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let stopped = state.listening || state.session_id.is_some();
        if req.cancel {
            state.finish_flag = None;
            if let Some(flag) = state.cancel_flag.take() {
                flag.store(true, Ordering::SeqCst);
            }
            if let Some(notify) = state.done_notify.take() {
                notify.notify_waiters();
            }
            state.listening = false;
            let session_id = state.session_id.take();
            let last_transcript = state.last_transcript.clone();
            let routed_turn_id = state.last_routed_turn_id.clone();
            VoiceStopResponse {
                stopped,
                session_id,
                last_transcript,
                routed_turn_id,
            }
        } else {
            if let Some(flag) = state.finish_flag.take() {
                flag.store(true, Ordering::SeqCst);
            }
            state.listening = false;
            let session_id = state.session_id.clone();
            let last_transcript = state.last_transcript.clone();
            let routed_turn_id = state.last_routed_turn_id.clone();
            VoiceStopResponse {
                stopped,
                session_id,
                last_transcript,
                routed_turn_id,
            }
        }
    }

    /// Stops or cancels the active session, waiting up to 3.5s for graceful `Final` flush when `!req.cancel`.
    pub async fn stop_with_options_async(&self, req: VoiceStopRequest) -> VoiceStopResponse {
        if req.cancel {
            return self.stop_with_options(req);
        }
        let (stopped, session_id, notify) = {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let stopped = state.listening || state.session_id.is_some();
            if let Some(flag) = state.finish_flag.take() {
                flag.store(true, Ordering::SeqCst);
            }
            state.listening = false;
            (stopped, state.session_id.clone(), state.done_notify.clone())
        };
        if let Some(notify) = notify {
            let _ = tokio::time::timeout(std::time::Duration::from_millis(3500), notify.notified())
                .await;
        }
        let state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        VoiceStopResponse {
            stopped,
            session_id,
            last_transcript: state.last_transcript.clone(),
            routed_turn_id: state.last_routed_turn_id.clone(),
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

        self.stop_tts();
        let ready = self.status(config).ready;
        let session_id = new_id();
        let pipeline_cfg = to_pipeline_config(
            config,
            req.locale.as_deref(),
            req.continuous,
            &self.inner.models_dir,
        );
        let session = VoiceSession::new(session_id.clone(), pipeline_cfg.clone());
        let rx = session.subscribe();
        let finish_handle = session.finish_handle();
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
            if let Some(prev_notify) = state.done_notify.take() {
                prev_notify.notify_waiters();
            }
            state.listening = true;
            state.session_id = Some(session_id.clone());
            state.finish_flag = Some(finish_handle);
            state.cancel_flag = Some(cancel_handle);
            state.done_notify = Some(Arc::new(tokio::sync::Notify::new()));
            state.last_transcript = None;
            state.last_routed_turn_id = None;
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
            utterance_seq: None,
            error: None,
        });

        Ok((session_id, pipeline_cfg, session, rx, ready))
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
        let resolver = self.model_dir_resolver();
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
                let _ = self.voice.cancel();
                Err(CoreError::Invalid(
                    "Streaming Voice is disabled in settings.".into(),
                ))
            }
            Err(err) => {
                let _ = self.voice.cancel();
                Err(err)
            }
        }
    }

    /// Gracefully stops the currently active Streaming Voice session, if any.
    pub fn stop_voice(&self) -> VoiceStopResponse {
        self.voice.stop()
    }

    /// Stops or cancels the currently active Streaming Voice session according to `req`.
    pub fn stop_voice_with_options(&self, req: VoiceStopRequest) -> VoiceStopResponse {
        self.voice.stop_with_options(req)
    }

    /// Async graceful stop / cancel waiting for `Final` flush when `!req.cancel`.
    pub async fn stop_voice_with_options_async(&self, req: VoiceStopRequest) -> VoiceStopResponse {
        self.voice.stop_with_options_async(req).await
    }

    /// Immediately stops any active voice TTS reply playback (used for barge-in).
    pub fn stop_voice_tts(&self) {
        self.voice.stop_tts();
    }

    /// Sets transient runtime mute state for spoken assistant replies.
    pub fn set_voice_tts_muted(&self, muted: bool) {
        self.voice.set_tts_muted(muted);
    }

    /// Returns whether spoken assistant replies are currently muted at runtime.
    pub fn is_voice_tts_muted(&self) -> bool {
        self.voice.is_tts_muted()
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
