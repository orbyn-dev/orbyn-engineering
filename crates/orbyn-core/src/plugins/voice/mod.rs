//! Streaming Voice runtime service, model availability probing, and transcript routing.

mod catalog;
mod driver;
mod fast_talker;
mod hotkey;
mod live;
mod live_capture;
mod live_computer;
mod live_controls;
mod live_hybrid_router;
#[cfg(test)]
mod live_io_tests;
#[cfg(test)]
mod live_security_tests;
#[cfg(test)]
mod live_tests;
mod live_tools;
mod model_packs;
mod refine;
#[cfg(test)]
mod settling_tests;
#[cfg(test)]
mod tests;
mod transcript_ingress;
mod turn_arbitration;
mod types;

pub(super) use catalog::sanitize_voice_config;
pub use catalog::{curated_voice_catalog, resolve_provider_voice};
pub(crate) use driver::{bind_approval_announcements, maybe_speak_completed_run};
pub(super) use hotkey::validate_voice_hotkey;
pub use live::LiveTalkerController;
pub use live_tools::{build_live_config, build_talker_tools};
pub use model_packs::{
    VoiceModelDownloadRequest, VoiceModelDownloadResponse, VoiceModelPackStatus,
    VoiceModelPacksResponse,
};
pub use orbyn_voice::live::{LiveTalkerEvent, VoiceTurnNoticeKind};
pub use turn_arbitration::{PriorVoiceTurn, VoiceTurnOutcome};
pub use types::{
    ChiefChatModel, LiveAnnouncement, LiveTalkerAudioRequest, LiveTalkerIngestResponse,
    LiveTalkerInterruptResponse, LiveTalkerMuteRequest, LiveTalkerMuteResponse,
    LiveTalkerStartRequest, LiveTalkerStatus, LiveTalkerStopResponse, LiveTalkerTranscriptRequest,
    LiveTalkerTtsPauseResponse, LiveTalkerTtsResumeResponse, TranscriptRouteFn, VoiceStartRequest,
    VoiceStartResponse, VoiceStopRequest, VoiceStopResponse, VoiceStreamEvent,
};

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use orbyn_contracts::{ModelSelection, Run, VoiceConfig, VoiceEngineKind, VoiceStatus};
use orbyn_voice::asr::VoiceEngine;
use orbyn_voice::asr::os_native::OsNativeBackend;
use orbyn_voice::asr::sherpa::BuiltinSherpaBackend;
use orbyn_voice::audio::{AudioSource, open_default_live_input};
use orbyn_voice::models::{ModelDirResolver, SHERPA_EN_PACK_ID, VoiceModelManifest};
use orbyn_voice::session::VoiceSession;
use orbyn_voice::tts::{OsNativeTts, TtsEngine};
use orbyn_voice::vad::{SileroVad, VadDetector};
use orbyn_voice::{
    ActiveWindowContext, FallbackTtsEngine, FinalTranscript, VoiceConfig as PipelineVoiceConfig,
    VoiceEvent, VoiceTranscriptRouter, resolve_voice_engine,
};
use tokio::sync::broadcast;

use driver::{MuteAwareTts, contract_engine, pipeline_engine, spawn_driver, to_pipeline_config};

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
    app_resources_dir: Option<PathBuf>,
    tts: Arc<dyn TtsEngine>,
    playback: Arc<MuteAwareTts>,
    tts_muted: Arc<AtomicBool>,
    tts_generation: Arc<AtomicU64>,
    pub(super) live: Arc<LiveTalkerController>,
    pub(super) events_tx: broadcast::Sender<VoiceStreamEvent>,
    pub(super) state: Mutex<VoiceRuntimeState>,
    settings: Mutex<()>,
    spoken_chief_messages: Mutex<types::SpokenChiefTracker>,
}

/// Owns the live Streaming Voice session lifecycle and SSE event broadcast.
///
/// Strictly independent of Computer Use configuration and gateway state.
pub struct VoiceService {
    inner: Arc<VoiceServiceInner>,
}

impl VoiceService {
    fn settings_guard(&self) -> std::sync::MutexGuard<'_, ()> {
        self.inner
            .settings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Creates a new [`VoiceService`] rooted at `data_dir/models/voice`, automatically upgrading
    /// local TTS when an optional `kokoro-tts-int8` pack is installed and falling back to [`OsNativeTts`].
    pub fn new(data_dir: &Path) -> Self {
        let app_resources_dir = std::env::var_os(APP_RESOURCES_DIR_ENV)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let mut resolver = ModelDirResolver::new(Some(data_dir.join("models").join("voice")));
        if let Some(dir) = app_resources_dir.as_deref() {
            resolver = resolver.with_app_resources_dir(dir);
        }
        let fallback: Arc<dyn TtsEngine> = Arc::new(OsNativeTts::new(true));
        let tts: Arc<dyn TtsEngine> = Arc::new(FallbackTtsEngine::discover_local(
            &resolver,
            app_resources_dir.as_deref(),
            fallback,
        ));
        Self::new_with_tts(data_dir, tts)
    }

    /// Creates a [`VoiceService`] with an explicit [`TtsEngine`] implementation (for tests).
    pub fn new_with_tts(data_dir: &Path, tts: Arc<dyn TtsEngine>) -> Self {
        let (events_tx, _) = broadcast::channel(STREAM_CHANNEL_CAPACITY);
        let app_resources_dir = std::env::var_os(APP_RESOURCES_DIR_ENV)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let live = Arc::new(LiveTalkerController::new());
        let tts_muted = Arc::clone(&live.hybrid_cancel.tts_muted);
        let tts_generation = Arc::new(AtomicU64::new(0));
        let guarded_tts = Arc::new(MuteAwareTts::new(
            tts,
            Arc::clone(&tts_muted),
            Arc::clone(&tts_generation),
        ));
        Self {
            inner: Arc::new(VoiceServiceInner {
                models_dir: data_dir.join("models").join("voice"),
                app_resources_dir,
                tts: guarded_tts.clone(),
                playback: guarded_tts,
                tts_muted,
                tts_generation,
                settings: Mutex::new(()),
                live,
                events_tx,
                state: Mutex::new(VoiceRuntimeState::default()),
                spoken_chief_messages: Mutex::new(types::SpokenChiefTracker::default()),
            }),
        }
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
        let mut capabilities = Vec::new();
        if config.enabled {
            capabilities.push("smart_dictation".into());
        }
        // Playback can be configured before capture is enabled or ASR is ready.
        if self.inner.tts.is_available() {
            capabilities.push("tts_replies".into());
        }
        let state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        VoiceStatus {
            capabilities: Some(capabilities),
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
        if !config.enabled {
            return Err(CoreError::Invalid(
                "Streaming Voice is disabled in settings.".into(),
            ));
        }
        let locale = req
            .locale
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("en-US");
        let resolver = self.model_dir_resolver();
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
        let resolved_engine = contract_engine(resolution.engine);

        let (session_id, pipeline_cfg, session, rx, ready) = self.prepare_session(config, &req)?;
        let inner = Arc::clone(&self.inner);
        let app_resources_dir = self.inner.app_resources_dir.clone();

        let run_blocking = move || -> std::result::Result<(), String> {
            // The worker can be queued while disable or a replacement cancels this session.
            let cancelled = session.cancel_handle();
            if cancelled.load(Ordering::SeqCst) {
                return Ok(());
            }
            let engine: Box<dyn VoiceEngine> = match resolved_engine {
                VoiceEngineKind::BuiltinSherpa => Box::new(
                    BuiltinSherpaBackend::new(resolver, app_resources_dir)
                        .map_err(|err| err.to_string())?,
                ),
                VoiceEngineKind::OsNative => Box::new(OsNativeBackend::new()),
            };
            let mut vad = SileroVad::from_config(&pipeline_cfg);
            if cancelled.load(Ordering::SeqCst) {
                return Ok(());
            }
            let mut audio = open_default_live_input().map_err(|err| err.to_string())?;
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
            req.manual_stop,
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

    #[cfg(test)]
    pub(super) fn set_fast_talker_for_test(
        &self,
        client: Option<Arc<dyn fast_talker::FastTalkerModelClient>>,
    ) {
        self.voice
            .inner
            .live
            .hybrid_cancel
            .set_fast_talker_override(client);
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
