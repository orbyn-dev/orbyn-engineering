//! Live Talker 32 ms microphone capture loop, local barge-in cutoff, and event loop driver.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use orbyn_contracts::{ComputerMode, LiveTalkerProvider as ContractLiveProvider};
use orbyn_voice::audio::{AudioSource, open_default_live_input};
use orbyn_voice::live::{
    GeminiLiveBackend, LiveTalkerBackend, LiveTalkerEvent, LocalHybridBackend,
    OpenAiRealtimeBackend, SecretApiKey, is_stop_phrase,
};
use orbyn_voice::playback::{
    AudioOutputSink, NoopAudioOutputSink, PLAYBACK_SAMPLE_RATE_HZ, f32_to_pcm16_le,
    open_default_output_sink,
};
use orbyn_voice::tts::TtsEngine;
use orbyn_voice::turn_detector::should_interrupt_on_partial;
use orbyn_voice::vad::{AdaptiveSpeechVad, AecMode};
use serde_json::json;
use tokio::sync::{Mutex as AsyncMutex, broadcast, mpsc};

use crate::app::Core;
use crate::error::{CoreError, Result};

use super::live::LiveTalkerController;
use super::live_hybrid_router::{LocalHybridCancel, LocalHybridRouter, TtsSpeakOptions};
use super::live_tools::{
    build_live_config, cancel_active_runs, execute_talker_tool, from_voice_provider,
};
use super::types::{
    LiveTalkerStartRequest, LiveTalkerStatus, LiveTalkerStopResponse, VoiceStreamEvent,
};

/// Live microphone capture frame size: 512 samples at 16 kHz = 32 ms (within 20–40 ms target).
const LIVE_MIC_FRAME_SAMPLES: usize = 512;
const LIVE_MIC_CHANNEL_CAP: usize = 16;

pub(super) type BackendSlot = Arc<AsyncMutex<Box<dyn LiveTalkerBackend>>>;

pub(super) struct CaptureHandles {
    stop_flag: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
    reader_task: tokio::task::JoinHandle<()>,
    forward_task: tokio::task::JoinHandle<()>,
}

impl CaptureHandles {
    pub(super) fn signal_stop_now(&self) {
        self.stop_flag.store(true, Ordering::Release);
        self.forward_task.abort();
    }

    pub(super) fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Release);
    }

    pub(super) async fn shutdown(self) {
        self.signal_stop_now();
        let _ = tokio::time::timeout(Duration::from_millis(500), self.reader_task).await;
    }
}

pub(super) type LiveIoPair = (Option<Box<dyn AudioSource>>, Arc<dyn AudioOutputSink>);

/// Opens the system default live microphone (unless `external_audio` is true) and 24 kHz output
/// sink. When `external_audio` is `false`, a missing/inaccessible microphone fails loudly.
pub(super) fn open_live_io(external_audio: bool) -> Result<LiveIoPair> {
    open_live_io_with(
        external_audio,
        open_default_live_input,
        open_default_output_sink,
    )
}

pub(super) fn open_live_io_with<FMic, FSink>(
    external_audio: bool,
    open_mic: FMic,
    open_sink: FSink,
) -> Result<LiveIoPair>
where
    FMic: FnOnce() -> orbyn_voice::VoiceResult<Box<dyn AudioSource>>,
    FSink: FnOnce() -> orbyn_voice::VoiceResult<Arc<dyn AudioOutputSink>>,
{
    let mic_input = if external_audio {
        None
    } else {
        Some(
            open_mic()
                .map_err(|err| CoreError::Invalid(format!("Live microphone unavailable: {err}")))?,
        )
    };
    let output_sink = match open_sink() {
        Ok(sink) => sink,
        Err(err) => {
            tracing::warn!(
                %err,
                "live talker 24kHz audio output device unavailable; falling back to silent sink"
            );
            Arc::new(NoopAudioOutputSink)
        }
    };
    Ok((mic_input, output_sink))
}

pub(super) fn spawn_mic_capture_loop(
    mut source: Box<dyn AudioSource>,
    backend: BackendSlot,
    output_sink: Arc<dyn AudioOutputSink>,
    tts: Arc<dyn TtsEngine>,
    muted: Arc<AtomicBool>,
    turn_end_silence_ms: u32,
    mut owner: super::live::input::CaptureOwner,
) -> CaptureHandles {
    let stop_flag = Arc::new(AtomicBool::new(false));
    let reader_stop = Arc::clone(&stop_flag);
    let forward_stop = Arc::clone(&stop_flag);
    let reader_muted = Arc::clone(&muted);
    let forward_muted = Arc::clone(&muted);
    let (tx, mut rx) = mpsc::channel::<(Vec<u8>, u32, bool)>(LIVE_MIC_CHANNEL_CAP);

    let reader_task = tokio::task::spawn_blocking(move || {
        let aec_mode = if source.has_hardware_aec() {
            AecMode::HardwareVoiceProcessing
        } else {
            AecMode::SoftwareAdaptive
        };
        let mut vad = AdaptiveSpeechVad::with_turn_end_silence(0.025, turn_end_silence_ms);

        while !reader_stop.load(Ordering::Acquire) {
            let frame = match source.read_chunk(LIVE_MIC_FRAME_SAMPLES) {
                Ok(Some(frame)) if !owner.stalled(&frame.samples, std::time::Instant::now()) => {
                    frame
                }
                // A stopped stream is expected only during intentional teardown.
                _ => {
                    if !reader_stop.swap(true, Ordering::AcqRel) {
                        tokio::spawn(owner.lost());
                    }
                    break;
                }
            };
            if reader_stop.load(Ordering::Acquire) {
                break;
            }
            if reader_muted.load(Ordering::Acquire) || frame.samples.is_empty() {
                continue;
            }

            let playback_active = output_sink.is_playing() || tts.is_speaking();
            let speech_detected =
                vad.barge_in_detected_with_aec(&frame.samples, playback_active, aec_mode);
            let local_barge_in = playback_active && speech_detected;
            if local_barge_in {
                // Instant local barge-in cutoff before the network round-trip completes.
                output_sink.clear();
                let _ = tts.stop();
            }

            let pcm16_le = f32_to_pcm16_le(&frame.samples);
            match tx.try_send((pcm16_le, frame.sample_rate_hz, local_barge_in)) {
                Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => {}
                Err(mpsc::error::TrySendError::Closed(_)) => break,
            }
        }
        source.stop();
    });

    let forward_task = tokio::spawn(async move {
        while let Some((pcm16_le, sample_rate_hz, local_barge_in)) = rx.recv().await {
            if forward_stop.load(Ordering::Acquire) {
                break;
            }
            if forward_muted.load(Ordering::Acquire) {
                continue;
            }
            if local_barge_in {
                let locked = backend.lock().await;
                let _ = locked.interrupt_playback().await;
            }
            let locked = backend.lock().await;
            if let Err(err) = locked.send_audio_pcm16(&pcm16_le, sample_rate_hz).await {
                tracing::debug!(%err, "failed to stream mic PCM16 frame to live backend");
            }
        }
    });

    CaptureHandles {
        stop_flag,
        muted,
        reader_task,
        forward_task,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn drive_live_events(
    controller_weak: Weak<LiveTalkerController>,
    session_id: String,
    provider: ContractLiveProvider,
    default_thread_id: Option<String>,
    chief_chat: bool,
    backend: BackendSlot,
    mut rx: broadcast::Receiver<LiveTalkerEvent>,
    core: Option<Weak<Core>>,
    events_tx: broadcast::Sender<LiveTalkerEvent>,
    voice_events_tx: broadcast::Sender<VoiceStreamEvent>,
    tts: Arc<dyn TtsEngine>,
    output_sink: Arc<dyn AudioOutputSink>,
    tts_options: TtsSpeakOptions,
    hybrid_cancel: Arc<LocalHybridCancel>,
) {
    let hybrid_router = (provider == ContractLiveProvider::LocalHybrid).then(|| {
        LocalHybridRouter::new(
            controller_weak.clone(),
            Arc::clone(&hybrid_cancel),
            events_tx.clone(),
            Arc::clone(&tts),
            tts_options,
            chief_chat,
        )
    });
    loop {
        match rx.recv().await {
            // Only core can issue a receipt. Ignore backend-supplied lookalikes.
            Ok(LiveTalkerEvent::ChiefHandoff(_)) => continue,
            Ok(event) => {
                // Keep PCM off SSE. Only the controller retiring this session publishes Closed.
                if !matches!(
                    event,
                    LiveTalkerEvent::AssistantAudioPcm24k(_) | LiveTalkerEvent::Closed
                ) {
                    let _ = events_tx.send(event.clone());
                }
                match event {
                    LiveTalkerEvent::UserTranscript { text, is_final } => {
                        if provider != ContractLiveProvider::LocalHybrid
                            && is_final
                            && !text.trim().is_empty()
                            && let Some(controller) = controller_weak.upgrade()
                        {
                            controller.cloud_person_spoke(&session_id);
                        }
                        let _ = voice_events_tx.send(VoiceStreamEvent {
                            session_id: session_id.clone(),
                            text: text.clone(),
                            is_final,
                            vad_active: !is_final,
                            active_app_id: None,
                            active_window_id: None,
                            audio_level: 0.0,
                            routed_thread_id: default_thread_id.clone(),
                            routed_turn_id: None,
                            utterance_seq: None,
                            error: None,
                        });
                        if is_final && is_stop_phrase(&text) {
                            if let Some(ref router) = hybrid_router {
                                router.cancel_active_turn();
                            }
                            output_sink.clear();
                            let _ = tts.stop();
                            {
                                let locked = backend.lock().await;
                                let _ = locked.interrupt_playback().await;
                            }
                            if !chief_chat
                                && let (Some(tid), Some(core_arc)) = (
                                    default_thread_id.as_deref(),
                                    core.as_ref().and_then(Weak::upgrade),
                                )
                            {
                                cancel_active_runs(&core_arc, tid);
                            }
                        } else if !is_final && should_interrupt_on_partial(&text, 2) {
                            if tts.is_speaking() {
                                if let Some(ref router) = hybrid_router {
                                    router.cancel_active_turn();
                                }
                                let _ = tts.stop();
                            }
                        } else if is_final
                            && !text.trim().is_empty()
                            && let Some(ref router) = hybrid_router
                        {
                            router.route_user_turn(
                                core.as_ref().and_then(Weak::upgrade),
                                default_thread_id.clone(),
                                session_id.clone(),
                                text,
                            );
                        }
                    }
                    LiveTalkerEvent::AssistantText { .. } => {
                        // Already forwarded on `events_tx` for `/api/voice/live/stream` consumers.
                    }
                    LiveTalkerEvent::AssistantAudioPcm24k(pcm_bytes) => {
                        if !pcm_bytes.is_empty()
                            && let Err(err) =
                                output_sink.enqueue_pcm16(&pcm_bytes, PLAYBACK_SAMPLE_RATE_HZ)
                        {
                            tracing::debug!(%err, "failed to enqueue 24kHz assistant audio");
                        }
                    }
                    LiveTalkerEvent::BargedIn => {
                        if let Some(ref router) = hybrid_router {
                            router.cancel_active_turn();
                        }
                        output_sink.clear();
                        let _ = tts.stop();
                    }
                    LiveTalkerEvent::StoppedByVoice => {
                        if let Some(ref router) = hybrid_router {
                            router.cancel_active_turn();
                        }
                        output_sink.clear();
                        let _ = tts.stop();
                        if !chief_chat
                            && let (Some(tid), Some(core_arc)) = (
                                default_thread_id.as_deref(),
                                core.as_ref().and_then(Weak::upgrade),
                            )
                        {
                            cancel_active_runs(&core_arc, tid);
                        }
                    }
                    LiveTalkerEvent::ToolCall {
                        call_id,
                        name,
                        arguments,
                    } => {
                        let result = if chief_chat {
                            json!({"ok": false, "error": "Tools unavailable."})
                        } else if let Some(core_arc) = core.as_ref().and_then(Weak::upgrade) {
                            execute_talker_tool(
                                &core_arc,
                                default_thread_id.as_deref(),
                                &name,
                                &arguments,
                            )
                            .await
                        } else {
                            json!({ "ok": false, "error": "Core runtime unavailable." })
                        };
                        let locked = backend.lock().await;
                        if let Err(err) = locked.send_tool_result(&call_id, &name, result).await {
                            tracing::debug!(%err, tool = %name, "failed to return live tool result");
                        }
                    }
                    LiveTalkerEvent::Error { message } => {
                        if let Some(controller) = controller_weak.upgrade() {
                            controller.record_session_error(&session_id, message);
                        }
                    }
                    LiveTalkerEvent::Closed => break,
                    LiveTalkerEvent::ChiefHandoff(_)
                    | LiveTalkerEvent::Listening
                    | LiveTalkerEvent::Speaking
                    | LiveTalkerEvent::Muted { .. }
                    | LiveTalkerEvent::TurnNotice { .. } => {}
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }

    if let Some(controller) = controller_weak.upgrade()
        && let Some(capture) = controller.finish_session(&session_id)
    {
        capture.shutdown().await;
    }
}

impl Core {
    /// Returns live status for the full-duplex Live Talker (never echoes any API key).
    pub fn live_talker_status(&self) -> Result<LiveTalkerStatus> {
        let voice_cfg = self.voice_config()?;
        let computer_enabled = self
            .computer_use_config()
            .is_ok_and(|cfg| cfg.enabled && cfg.mode != ComputerMode::Off);
        let key_configured = self.live_provider_key_configured(voice_cfg.live_provider);
        Ok(self
            .voice
            .inner
            .live
            .status(&voice_cfg, computer_enabled, key_configured))
    }

    fn check_live_route(
        &self,
        voice_cfg: &orbyn_contracts::VoiceConfig,
        req: &LiveTalkerStartRequest,
        provider: ContractLiveProvider,
    ) -> Result<bool> {
        let route = voice_cfg.effective_routing_mode();
        if req
            .expected_routing_mode
            .is_some_and(|expected| expected != route)
        {
            return Err(CoreError::Invalid(
                "Voice routing changed. Check Streaming Voice settings before calling.".into(),
            ));
        }
        let chief_chat = route == orbyn_contracts::VoiceRoutingMode::ChiefChat;
        if chief_chat
            && (req.expected_routing_mode != Some(route)
                || !req
                    .call_id
                    .as_deref()
                    .is_some_and(super::live::session::valid))
            || !chief_chat && req.call_id.is_some()
        {
            return Err(CoreError::Invalid("Invalid Chief call ID or route.".into()));
        }
        if chief_chat
            && (provider != ContractLiveProvider::LocalHybrid
                || req.provider.unwrap_or(voice_cfg.live_provider)
                    != ContractLiveProvider::LocalHybrid
                || req
                    .thread_id
                    .as_deref()
                    .and_then(|tid| super::fast_talker::resolve_chief_chat_client(self, tid))
                    .is_none())
        {
            return Err(CoreError::Invalid(
                "Choose a supported Chief chat model and Local Hybrid audio to start Voice Agent."
                    .into(),
            ));
        }
        Ok(chief_chat)
    }

    /// Starts a full-duplex Live Talker session using the configured provider (`LocalHybrid`
    /// default with zero billing, or Keychain-authenticated `GeminiLive` / `OpenAiRealtime`).
    pub async fn start_live_talker(
        self: &Arc<Self>,
        req: LiveTalkerStartRequest,
    ) -> Result<LiveTalkerStatus> {
        let (permit, voice_cfg) = self.live_start_settings()?;
        if !voice_cfg.enabled {
            return Err(CoreError::Invalid(
                "Streaming Voice is disabled in settings.".into(),
            ));
        }
        let provider = req.provider.unwrap_or(voice_cfg.live_provider);
        self.check_live_route(&voice_cfg, &req, provider)?;
        let backend: Box<dyn LiveTalkerBackend> = match provider {
            ContractLiveProvider::LocalHybrid => {
                Box::new(LocalHybridBackend::new(Arc::clone(&self.voice.inner.tts)))
            }
            ContractLiveProvider::GeminiLive => {
                let secret = self
                    .credentials
                    .voice_live_key_secret("gemini_live")
                    .map_err(|err| CoreError::Invalid(err.to_string()))?
                    .ok_or_else(|| {
                        CoreError::Invalid(
                            "Gemini Live requires an API key saved in the OS Keychain.".into(),
                        )
                    })?;
                let key = SecretApiKey::new(secret.as_str())
                    .map_err(|err| CoreError::Invalid(err.to_string()))?;
                Box::new(GeminiLiveBackend::new(key))
            }
            ContractLiveProvider::OpenAiRealtime => {
                let secret = self
                    .credentials
                    .voice_live_key_secret("openai_realtime")
                    .map_err(|err| CoreError::Invalid(err.to_string()))?
                    .ok_or_else(|| {
                        CoreError::Invalid(
                            "OpenAI Realtime requires an API key saved in the OS Keychain.".into(),
                        )
                    })?;
                let key = SecretApiKey::new(secret.as_str())
                    .map_err(|err| CoreError::Invalid(err.to_string()))?;
                Box::new(OpenAiRealtimeBackend::new(key))
            }
        };
        let (mic_input, output_sink) = open_live_io(req.external_audio)?;
        self.start_checked_live_talker(req, backend, mic_input, output_sink, voice_cfg, permit)
            .await
    }

    /// Starts a Live Talker session with an explicit [`LiveTalkerBackend`] (for tests).
    pub async fn start_live_talker_with_backend(
        self: &Arc<Self>,
        req: LiveTalkerStartRequest,
        backend: Box<dyn LiveTalkerBackend>,
    ) -> Result<LiveTalkerStatus> {
        self.start_live_talker_with_io(req, backend, None, Arc::new(NoopAudioOutputSink))
            .await
    }

    /// Starts a Live Talker session with explicit backend, microphone source, and 24 kHz output sink.
    pub async fn start_live_talker_with_io(
        self: &Arc<Self>,
        req: LiveTalkerStartRequest,
        backend: Box<dyn LiveTalkerBackend>,
        mic_input: Option<Box<dyn AudioSource>>,
        output_sink: Arc<dyn AudioOutputSink>,
    ) -> Result<LiveTalkerStatus> {
        let (permit, voice_cfg) = self.live_start_settings()?;
        self.start_checked_live_talker(req, backend, mic_input, output_sink, voice_cfg, permit)
            .await
    }

    async fn start_checked_live_talker(
        self: &Arc<Self>,
        req: LiveTalkerStartRequest,
        backend: Box<dyn LiveTalkerBackend>,
        mic_input: Option<Box<dyn AudioSource>>,
        output_sink: Arc<dyn AudioOutputSink>,
        voice_cfg: orbyn_contracts::VoiceConfig,
        permit: tokio_util::sync::CancellationToken,
    ) -> Result<LiveTalkerStatus> {
        if self.voice_config()? != voice_cfg {
            return Err(CoreError::Invalid(
                "Voice routing changed. Start the call again.".into(),
            ));
        }
        if !voice_cfg.enabled {
            return Err(CoreError::Invalid(
                "Streaming Voice is disabled in settings.".into(),
            ));
        }
        let computer_enabled = self
            .computer_use_config()
            .is_ok_and(|cfg| cfg.enabled && cfg.mode != ComputerMode::Off);
        let provider = from_voice_provider(backend.provider());
        let chief_chat = self.check_live_route(&voice_cfg, &req, provider)?;
        let mut config = build_live_config(&voice_cfg, &req, computer_enabled && !chief_chat);
        if chief_chat {
            config.tools.clear();
        }
        let key_configured = self.live_provider_key_configured(provider);
        self.voice
            .inner
            .live
            .start_permitted(
                permit,
                backend,
                config,
                chief_chat,
                req.call_id,
                req.thread_id,
                Some(Arc::downgrade(self)),
                self.voice.inner.events_tx.clone(),
                Arc::clone(&self.voice.inner.tts),
                key_configured,
                mic_input,
                output_sink,
            )
            .await
    }

    /// Stops any active full-duplex Live Talker session and halts TTS playback.
    pub async fn stop_live_talker(&self) -> LiveTalkerStopResponse {
        self.voice.inner.live.stop(&self.voice.inner.tts).await
    }

    /// Compare and stop under the same lifecycle lock used for session replacement.
    pub async fn stop_live_talker_session(&self, expected: &str) -> LiveTalkerStopResponse {
        self.voice
            .inner
            .live
            .stop_matching(&self.voice.inner.tts, Some(expected))
            .await
    }

    /// Subscribes to structured [`LiveTalkerEvent`] updates for the active Live Talker session.
    pub fn subscribe_live_talker(&self) -> broadcast::Receiver<LiveTalkerEvent> {
        self.voice.subscribe_live()
    }

    fn live_provider_key_configured(&self, provider: ContractLiveProvider) -> bool {
        let key = match provider {
            ContractLiveProvider::LocalHybrid => return true,
            ContractLiveProvider::GeminiLive => "gemini_live",
            ContractLiveProvider::OpenAiRealtime => "openai_realtime",
        };
        self.credentials.voice_live_key_saved(key).unwrap_or(false)
    }
}
