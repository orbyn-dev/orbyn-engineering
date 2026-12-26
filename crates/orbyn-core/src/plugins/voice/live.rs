//! Full-duplex Live Talker controller, lifecycle, and [`VoiceService`]/[`Core`] integration.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use orbyn_contracts::{LiveTalkerProvider as ContractLiveProvider, VoiceConfig};
use orbyn_voice::audio::AudioSource;
use orbyn_voice::live::{LiveTalkerBackend, LiveTalkerConfig, LiveTalkerEvent};
use orbyn_voice::playback::AudioOutputSink;
use orbyn_voice::tts::{TtsEngine, clamp_tts_rate, normalize_locale_hint};
use orbyn_voice::vad::{TURN_END_SILENCE_DEFAULT_MS, clamp_turn_end_silence_ms};
use tokio::sync::{Mutex as AsyncMutex, broadcast};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::new_id;

use super::VoiceService;
use super::live_capture::{BackendSlot, CaptureHandles, drive_live_events, spawn_mic_capture_loop};
use super::live_hybrid_router::{LocalHybridCancel, TtsSpeakOptions};
use super::live_tools::{build_talker_tools, from_voice_provider};
use super::types::{LiveAnnouncement, LiveTalkerStatus, LiveTalkerStopResponse, VoiceStreamEvent};

const LIVE_CONTROLLER_EVENTS_CAP: usize = 128;

struct LiveRuntimeState {
    transcripts: super::transcript_ingress::TranscriptIngress,
    chief_chat: bool,
    active: bool,
    session_id: Option<String>,
    provider: ContractLiveProvider,
    thread_id: Option<String>,
    locale: String,
    tools: Vec<String>,
    screen_frames_enabled: bool,
    last_announcement: Option<String>,
    last_error: Option<String>,
    backend: Option<BackendSlot>,
    tts: Option<Arc<dyn TtsEngine>>,
    output_sink: Option<Arc<dyn AudioOutputSink>>,
    capture: Option<CaptureHandles>,
    driver_task: Option<tokio::task::JoinHandle<()>>,
}

impl Default for LiveRuntimeState {
    fn default() -> Self {
        Self {
            transcripts: Default::default(),
            chief_chat: false,
            active: false,
            session_id: None,
            provider: ContractLiveProvider::LocalHybrid,
            thread_id: None,
            locale: "en-US".to_owned(),
            tools: build_talker_tools(false)
                .into_iter()
                .map(|tool| tool.name)
                .collect(),
            screen_frames_enabled: false,
            last_announcement: None,
            last_error: None,
            backend: None,
            tts: None,
            output_sink: None,
            capture: None,
            driver_task: None,
        }
    }
}

pub(super) struct ActiveSessionSnapshot {
    pub(super) chief_chat: bool,
    pub(super) session_id: String,
    pub(super) thread_id: Option<String>,
    pub(super) backend: Option<BackendSlot>,
    pub(super) output_sink: Option<Arc<dyn AudioOutputSink>>,
}

/// Owns the active full-duplex Live Talker session, 24 kHz PCM playback sink, live mic capture
/// loop, event loop, tool dispatch, and announcements.
pub struct LiveTalkerController {
    state: Mutex<LiveRuntimeState>,
    lifecycle: AsyncMutex<()>,
    pub(super) muted: Arc<AtomicBool>,
    pub(super) events_tx: broadcast::Sender<LiveTalkerEvent>,
    pub(super) hybrid_cancel: Arc<LocalHybridCancel>,
}

impl Drop for LiveTalkerController {
    fn drop(&mut self) {
        let _playback = self.hybrid_cancel.playback_guard();
        self.hybrid_cancel.cancel_active_turn();
        let (output_sink, capture, driver_task) = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(tts) = guard.tts.take() {
                let _ = tts.stop();
            }
            guard.active = false;
            guard.transcripts = Default::default();
            guard.session_id = None;
            (
                guard.output_sink.take(),
                guard.capture.take(),
                guard.driver_task.take(),
            )
        };
        if let Some(capture) = capture {
            capture.signal_stop_now();
        }
        if let Some(sink) = output_sink {
            sink.stop();
        }
        if let Some(task) = driver_task {
            task.abort();
        }
    }
}

impl Default for LiveTalkerController {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveTalkerController {
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(LIVE_CONTROLLER_EVENTS_CAP);
        Self {
            state: Mutex::new(LiveRuntimeState::default()),
            lifecycle: AsyncMutex::new(()),
            muted: Arc::new(AtomicBool::new(false)),
            events_tx,
            hybrid_cancel: Arc::new(LocalHybridCancel::new()),
        }
    }

    /// Returns `true` when a Live Talker session is currently active.
    pub fn is_active(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active
    }

    /// Returns `true` when an active Live Talker session has its microphone muted.
    pub fn is_muted(&self) -> bool {
        self.is_active() && self.muted.load(Ordering::Acquire)
    }

    pub(super) fn active_session_snapshot(&self) -> Option<ActiveSessionSnapshot> {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.active {
            return None;
        }
        Some(ActiveSessionSnapshot {
            chief_chat: guard.chief_chat,
            session_id: guard.session_id.clone().unwrap_or_default(),
            thread_id: guard.thread_id.clone(),
            backend: guard.backend.clone(),
            output_sink: guard.output_sink.clone(),
        })
    }

    pub(super) fn claim_transcript(
        &self,
        snapshot: &ActiveSessionSnapshot,
        req: &super::LiveTalkerTranscriptRequest,
    ) -> Result<bool> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.active || state.session_id.as_deref() != Some(snapshot.session_id.as_str()) {
            return Err(CoreError::Invalid("The voice session ended.".into()));
        }
        state
            .transcripts
            .claim(req, &snapshot.session_id, snapshot.chief_chat)
    }

    pub(super) fn set_muted_if_active(&self, muted: bool) -> bool {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.active {
            return false;
        }
        self.muted.store(muted, Ordering::Release);
        if let Some(ref capture) = guard.capture {
            capture.set_muted(muted);
        }
        true
    }

    /// Subscribes to [`LiveTalkerEvent`] updates forwarded by the active live session.
    pub fn subscribe(&self) -> broadcast::Receiver<LiveTalkerEvent> {
        self.events_tx.subscribe()
    }

    /// Returns a snapshot of live talker status (never contains API keys).
    pub fn status(
        &self,
        voice_cfg: &VoiceConfig,
        computer_use_enabled: bool,
        key_configured: bool,
    ) -> LiveTalkerStatus {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let provider = if guard.active {
            guard.provider
        } else {
            voice_cfg.live_provider
        };
        let tools = if guard.active {
            guard.tools.clone()
        } else {
            build_talker_tools(computer_use_enabled)
                .into_iter()
                .map(|tool| tool.name)
                .collect()
        };
        LiveTalkerStatus {
            active: guard.active,
            session_id: guard.session_id.clone(),
            provider,
            thread_id: guard.thread_id.clone(),
            locale: guard.locale.clone(),
            tools,
            screen_frames_enabled: guard.active && guard.screen_frames_enabled,
            key_configured,
            muted: guard.active && self.muted.load(Ordering::Acquire),
            last_announcement: guard.last_announcement.clone(),
            error: guard.last_error.clone(),
        }
    }

    /// Connects `backend` with explicit live microphone capture and 24 kHz PCM playback sink.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_with_io(
        self: &Arc<Self>,
        mut backend: Box<dyn LiveTalkerBackend>,
        mut config: LiveTalkerConfig,
        chief_chat: bool,
        thread_id: Option<String>,
        core: Option<Weak<Core>>,
        voice_events_tx: broadcast::Sender<VoiceStreamEvent>,
        tts: Arc<dyn TtsEngine>,
        key_configured: bool,
        mic_input: Option<Box<dyn AudioSource>>,
        output_sink: Arc<dyn AudioOutputSink>,
    ) -> Result<LiveTalkerStatus> {
        let _lifecycle_guard = self.lifecycle.lock().await;
        let _ = self.stop_unlocked(&tts, None).await;

        if let Some(ref source) = mic_input {
            config.hardware_aec = source.has_hardware_aec();
        }

        let provider = from_voice_provider(backend.provider());
        let rx = backend
            .connect(config.clone())
            .await
            .map_err(|err| CoreError::Invalid(err.to_string()))?;

        let session_id = new_id();
        let tool_names: Vec<String> = config.tools.iter().map(|t| t.name.clone()).collect();
        let screen_frames_enabled = config.enable_screen_frames;
        let locale = config.locale.clone();
        let turn_end_silence_ms = config
            .turn_end_silence_ms
            .map_or(TURN_END_SILENCE_DEFAULT_MS, clamp_turn_end_silence_ms);
        let backend_slot: BackendSlot = Arc::new(AsyncMutex::new(backend));
        self.muted.store(false, Ordering::Release);

        let capture = mic_input.map(|source| {
            spawn_mic_capture_loop(
                source,
                Arc::clone(&backend_slot),
                Arc::clone(&output_sink),
                Arc::clone(&tts),
                Arc::clone(&self.muted),
                turn_end_silence_ms,
            )
        });

        let tts_options = TtsSpeakOptions::from_live_config(&config);
        let handle = tokio::spawn(drive_live_events(
            Arc::downgrade(self),
            session_id.clone(),
            provider,
            thread_id.clone(),
            chief_chat,
            Arc::clone(&backend_slot),
            rx,
            core,
            self.events_tx.clone(),
            voice_events_tx,
            Arc::clone(&tts),
            Arc::clone(&output_sink),
            tts_options,
            Arc::clone(&self.hybrid_cancel),
        ));

        let last_announcement = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.backend = Some(backend_slot);
            guard.tts = Some(tts);
            guard.output_sink = Some(output_sink);
            guard.capture = capture;
            guard.driver_task = Some(handle);
            guard.active = true;
            guard.chief_chat = chief_chat;
            guard.session_id = Some(session_id.clone());
            guard.provider = provider;
            guard.thread_id = thread_id.clone();
            guard.locale = locale.clone();
            guard.tools = tool_names.clone();
            guard.screen_frames_enabled = screen_frames_enabled;
            guard.last_error = None;
            guard.last_announcement.clone()
        };

        Ok(LiveTalkerStatus {
            active: true,
            session_id: Some(session_id),
            provider,
            thread_id,
            locale,
            tools: tool_names,
            screen_frames_enabled,
            key_configured,
            muted: false,
            last_announcement,
            error: None,
        })
    }

    /// Cleanly stops the active Live Talker session, mic capture, 24 kHz playback, and TTS.
    pub async fn stop(&self, tts: &Arc<dyn TtsEngine>) -> LiveTalkerStopResponse {
        self.stop_matching(tts, None).await
    }

    pub(super) async fn stop_matching(
        &self,
        tts: &Arc<dyn TtsEngine>,
        expected: Option<&str>,
    ) -> LiveTalkerStopResponse {
        let _lifecycle_guard = self.lifecycle.lock().await;
        self.stop_unlocked(tts, expected).await
    }

    async fn stop_unlocked(
        &self,
        tts: &Arc<dyn TtsEngine>,
        expected: Option<&str>,
    ) -> LiveTalkerStopResponse {
        let (stopped, session_id, backend, output_sink, capture, driver_task) = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if expected.is_some() && guard.session_id.as_deref() != expected {
                return LiveTalkerStopResponse {
                    stopped: false,
                    session_id: None,
                };
            }
            let stopped = guard.active || guard.session_id.is_some();
            guard.active = false;
            guard.transcripts = Default::default();
            guard.tts = None;
            guard.screen_frames_enabled = false;
            self.muted.store(false, Ordering::Release);
            (
                stopped,
                guard.session_id.take(),
                guard.backend.take(),
                guard.output_sink.take(),
                guard.capture.take(),
                guard.driver_task.take(),
            )
        };
        {
            let _playback = self.hybrid_cancel.playback_guard();
            self.hybrid_cancel.cancel_active_turn();
            let _ = tts.stop();
        }
        if let Some(sink) = output_sink {
            sink.stop();
        }
        if let Some(cap) = capture {
            cap.shutdown().await;
        }
        if let Some(backend) = backend {
            let mut locked = backend.lock().await;
            let _ = locked.close_after_tts_stop().await;
        }
        if let Some(task) = driver_task {
            task.abort();
        }
        LiveTalkerStopResponse {
            stopped,
            session_id,
        }
    }

    /// Synchronously deactivates any active Live Talker session (used on non-async voice disable).
    pub fn deactivate_now(&self, tts: &Arc<dyn TtsEngine>) {
        let playback = self.hybrid_cancel.playback_guard();
        let (backend, output_sink, capture, driver_task) = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.active = false;
            guard.transcripts = Default::default();
            guard.session_id = None;
            guard.tts = None;
            guard.screen_frames_enabled = false;
            self.muted.store(false, Ordering::Release);
            (
                guard.backend.take(),
                guard.output_sink.take(),
                guard.capture.take(),
                guard.driver_task.take(),
            )
        };
        self.hybrid_cancel.cancel_active_turn();
        let _ = tts.stop();
        drop(playback);
        if let Some(cap) = capture {
            cap.signal_stop_now();
        }
        if let Some(sink) = output_sink {
            sink.stop();
        }
        if let Some(task) = driver_task {
            task.abort();
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current()
            && let Some(backend) = backend
        {
            handle.spawn(async move {
                let mut locked = backend.lock().await;
                let _ = locked.close_after_tts_stop().await;
            });
        }
    }

    /// Injects a proactive announcement into the active Live Talker session (and speaks it via
    /// TTS when enabled for non-`LocalHybrid` backends).
    pub fn announce(
        &self,
        event: LiveAnnouncement,
        voice_cfg: Option<&VoiceConfig>,
        tts: &Arc<dyn TtsEngine>,
        tts_muted: &Arc<AtomicBool>,
        tts_generation: &Arc<AtomicU64>,
    ) {
        let spoken = event.format_spoken();
        let (backend, provider) = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !guard.active {
                return;
            }
            guard.last_announcement = Some(spoken.clone());
            (guard.backend.clone(), guard.provider)
        };

        let speak_external_tts = provider != ContractLiveProvider::LocalHybrid
            && !tts_muted.load(Ordering::Acquire)
            && voice_cfg.is_some_and(|cfg| cfg.enabled && cfg.tts_replies);
        let locale_norm = voice_cfg
            .and_then(|cfg| cfg.locale.as_deref())
            .map(super::catalog::normalize_language_to_locale);
        let locale_hint = locale_norm
            .as_deref()
            .and_then(|v| normalize_locale_hint(Some(v)))
            .map(str::to_owned);
        let rate_hint = voice_cfg.and_then(|cfg| cfg.tts_rate).map(clamp_tts_rate);
        let voice_hint = voice_cfg
            .and_then(|cfg| cfg.voice_name.as_deref())
            .and_then(|v| {
                super::catalog::resolve_provider_voice(v, ContractLiveProvider::LocalHybrid)
            });
        let tts = Arc::clone(tts);
        let muted = Arc::clone(tts_muted);
        let gen_counter = Arc::clone(tts_generation);
        let expected_gen = gen_counter.load(Ordering::Acquire);

        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            if let Some(backend) = backend {
                let text = spoken.clone();
                handle.spawn(async move {
                    let locked = backend.lock().await;
                    let _ = locked.send_text(&text).await;
                });
            }
            if speak_external_tts {
                handle.spawn_blocking(move || {
                    if !muted.load(Ordering::Acquire)
                        && gen_counter.load(Ordering::Acquire) == expected_gen
                    {
                        let _ = tts.speak_with_options(
                            &spoken,
                            locale_hint.as_deref(),
                            rate_hint,
                            voice_hint.as_deref(),
                        );
                    }
                });
            }
        } else if speak_external_tts
            && !muted.load(Ordering::Acquire)
            && gen_counter.load(Ordering::Acquire) == expected_gen
        {
            let _ = tts.speak_with_options(
                &spoken,
                locale_hint.as_deref(),
                rate_hint,
                voice_hint.as_deref(),
            );
        }
    }

    pub(super) fn record_session_error(&self, session_id: &str, message: String) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.session_id.as_deref() == Some(session_id) {
            guard.last_error = Some(message);
        }
    }

    pub(super) fn finish_session(&self, session_id: &str) -> Option<CaptureHandles> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.session_id.as_deref() == Some(session_id) {
            guard.active = false;
            guard.transcripts = Default::default();
            guard.session_id = None;
            guard.tts = None;
            guard.screen_frames_enabled = false;
            guard.backend = None;
            guard.output_sink = None;
            guard.driver_task = None;
            self.muted.store(false, Ordering::Release);
            guard.capture.take()
        } else {
            None
        }
    }
}

impl VoiceService {
    /// Returns whether a full-duplex Live Talker session is active.
    pub fn is_live_active(&self) -> bool {
        self.inner.live.is_active()
    }

    pub(super) fn is_live_routed_run(&self, thread_id: &str, run_id: &str) -> bool {
        self.inner
            .live
            .hybrid_cancel
            .is_routed_run(thread_id, run_id)
    }

    /// Subscribes to Live Talker events emitted by the active session.
    pub fn subscribe_live(&self) -> broadcast::Receiver<LiveTalkerEvent> {
        self.inner.live.subscribe()
    }

    /// Synchronously deactivates any active Live Talker session (used on voice disable).
    pub fn deactivate_live_now(&self) {
        self.inner.live.deactivate_now(&self.inner.tts);
    }

    /// Injects a proactive completion, failure, or pending-approval update into the active Live Talker session.
    pub fn announce_live_event(&self, config: Option<&VoiceConfig>, event: LiveAnnouncement) {
        let i = &self.inner;
        i.live
            .announce(event, config, &i.tts, &i.tts_muted, &i.tts_generation);
    }
}
