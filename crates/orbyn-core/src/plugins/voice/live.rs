//! Full-duplex Live Talker controller, lifecycle, and [`VoiceService`]/[`Core`] integration.

mod idle;
pub(super) mod input;
mod progress;
mod start;
#[cfg(test)]
mod start_tests;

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

pub(super) mod session;

const LIVE_CONTROLLER_EVENTS_CAP: usize = 128;

struct LiveRuntimeState {
    starts: tokio_util::sync::CancellationToken,
    idle: Option<idle::Deadline>,
    progress: Option<progress::Tracked>,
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
            starts: Default::default(),
            idle: None,
            progress: None,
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
    lifecycle: AsyncMutex<session::CallIds>,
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
            guard.progress = None;
            guard.idle = None;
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
            lifecycle: AsyncMutex::default(),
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
        let accepted = state
            .transcripts
            .claim(req, &snapshot.session_id, snapshot.chief_chat)?;
        if accepted && req.is_final && !self.muted.load(Ordering::Acquire) {
            state.person_spoke();
        }
        Ok(accepted)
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

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn start_permitted(
        self: &Arc<Self>,
        permit: tokio_util::sync::CancellationToken,
        mut backend: Box<dyn LiveTalkerBackend>,
        mut config: LiveTalkerConfig,
        chief_chat: bool,
        call_id: Option<String>,
        thread_id: Option<String>,
        core: Option<Weak<Core>>,
        voice_events_tx: broadcast::Sender<VoiceStreamEvent>,
        tts: Arc<dyn TtsEngine>,
        key_configured: bool,
        mut mic_input: Option<Box<dyn AudioSource>>,
        output_sink: Arc<dyn AudioOutputSink>,
    ) -> Result<LiveTalkerStatus> {
        let _lifecycle = self
            .claim_start(&permit, call_id.as_deref())
            .await
            .inspect_err(|_| start::stop_unpublished_io(&mut mic_input, output_sink.as_ref()))?;
        let _ = self.stop_unlocked(&tts, None, false).await;

        if let Some(ref source) = mic_input {
            config.hardware_aec = source.has_hardware_aec();
        }

        let provider = from_voice_provider(backend.provider());
        let rx = tokio::select! {
            biased;
            () = permit.cancelled() => None,
            result = backend.connect(config.clone()) => Some(result.map_err(|err| CoreError::Invalid(err.to_string()))?),
        };
        // Publication and synchronous revocation share the state lock. No driver or
        // microphone worker can be created in the gap after validation.
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(rx) = rx.filter(|_| !permit.is_cancelled()) else {
            drop(guard);
            start::stop_unpublished_io(&mut mic_input, output_sink.as_ref());
            tokio::spawn(async move {
                let _ = backend.close_after_tts_stop().await;
            });
            return Err(start::revoked());
        };

        let session_id = call_id.unwrap_or_else(new_id);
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
                input::CaptureOwner::new(self, session_id.clone()),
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
            guard.backend = Some(backend_slot);
            guard.tts = Some(tts);
            guard.output_sink = Some(output_sink);
            guard.capture = capture;
            guard.driver_task = Some(handle);
            guard.active = true;
            guard.chief_chat = chief_chat;
            guard.session_id = Some(session_id.clone());
            guard.idle = Some(idle::Deadline::start(self, session_id.clone()));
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
        let mut ids = self.lifecycle.lock().await;
        if let Some(id) = expected {
            ids.cancel(id);
        }
        self.stop_unlocked(tts, expected, true).await
    }

    async fn stop_unlocked(
        &self,
        tts: &Arc<dyn TtsEngine>,
        expected: Option<&str>,
        notify: bool,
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
            guard.progress = None;
            guard.idle = None;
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
        // Only the owner that took this session may announce its end. Replacement is silent.
        if let Some(task) = driver_task {
            task.abort();
        }
        if stopped && notify {
            let _ = self.events_tx.send(LiveTalkerEvent::Closed);
        }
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
            std::mem::take(&mut guard.starts).cancel();
            guard.active = false;
            guard.progress = None;
            guard.idle = None;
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
        let expected_gen = tts_generation.load(Ordering::Acquire);
        let initially_muted = tts_muted.load(Ordering::Acquire);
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

        let local = provider == ContractLiveProvider::LocalHybrid;
        let speak_external_tts = !local
            && !initially_muted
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
        let current = move || {
            !initially_muted
                && !muted.load(Ordering::Acquire)
                && gen_counter.load(Ordering::Acquire) == expected_gen
        };

        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            // LocalHybrid send_text itself speaks. Remote backends still receive text while muted.
            if let Some(backend) = backend.filter(|_| !local || current()) {
                let current = current.clone();
                let text = spoken.clone();
                handle.spawn(async move {
                    let locked = backend.lock().await;
                    if !local || current() {
                        let _ = locked.send_text(&text).await;
                    }
                });
            }
            if speak_external_tts {
                handle.spawn_blocking(move || {
                    if current() {
                        let _ = tts.speak_with_options(
                            &spoken,
                            locale_hint.as_deref(),
                            rate_hint,
                            voice_hint.as_deref(),
                        );
                    }
                });
            }
        } else if speak_external_tts && current() {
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
