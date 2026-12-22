//! Full-duplex Live Talker controller, event loop, and [`VoiceService`]/[`Core`] integration.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use orbyn_contracts::{ComputerMode, LiveTalkerProvider as ContractLiveProvider, VoiceConfig};
use orbyn_voice::live::{
    GeminiLiveBackend, LiveTalkerBackend, LiveTalkerConfig, LiveTalkerEvent, LocalHybridBackend,
    OpenAiRealtimeBackend, SecretApiKey, is_stop_phrase,
};
use orbyn_voice::tts::TtsEngine;
use serde_json::json;
use tokio::sync::{Mutex as AsyncMutex, broadcast};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::new_id;

use super::VoiceService;
use super::live_tools::{
    build_live_config, build_talker_tools, cancel_active_runs, execute_talker_tool,
    from_voice_provider,
};
use super::types::{
    LiveAnnouncement, LiveTalkerStartRequest, LiveTalkerStatus, LiveTalkerStopResponse,
    VoiceStreamEvent,
};

const LIVE_CONTROLLER_EVENTS_CAP: usize = 128;

type BackendSlot = Arc<AsyncMutex<Box<dyn LiveTalkerBackend>>>;

struct LiveRuntimeState {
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
    driver_task: Option<tokio::task::JoinHandle<()>>,
}

impl Default for LiveRuntimeState {
    fn default() -> Self {
        Self {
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
            driver_task: None,
        }
    }
}

/// Owns the active full-duplex Live Talker session, event loop, tool dispatch, and announcements.
pub struct LiveTalkerController {
    state: Mutex<LiveRuntimeState>,
    lifecycle: AsyncMutex<()>,
    events_tx: broadcast::Sender<LiveTalkerEvent>,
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
            events_tx,
        }
    }

    /// Returns `true` when a Live Talker session is currently active.
    pub fn is_active(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active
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
            last_announcement: guard.last_announcement.clone(),
            error: guard.last_error.clone(),
        }
    }

    /// Connects `backend`, stores active session state, and spawns the async event/tool driver.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_with_backend(
        self: &Arc<Self>,
        mut backend: Box<dyn LiveTalkerBackend>,
        config: LiveTalkerConfig,
        thread_id: Option<String>,
        core: Option<Weak<Core>>,
        voice_events_tx: broadcast::Sender<VoiceStreamEvent>,
        tts: Arc<dyn TtsEngine>,
        key_configured: bool,
    ) -> Result<LiveTalkerStatus> {
        let _lifecycle_guard = self.lifecycle.lock().await;
        let _ = self.stop_unlocked(&tts).await;

        let provider = from_voice_provider(backend.provider());
        let rx = backend
            .connect(config.clone())
            .await
            .map_err(|err| CoreError::Invalid(err.to_string()))?;

        let session_id = new_id();
        let tool_names: Vec<String> = config.tools.iter().map(|t| t.name.clone()).collect();
        let screen_frames_enabled = config.enable_screen_frames;
        let locale = config.locale.clone();
        let backend_slot: BackendSlot = Arc::new(AsyncMutex::new(backend));

        let handle = tokio::spawn(drive_live_events(
            Arc::downgrade(self),
            session_id.clone(),
            thread_id.clone(),
            Arc::clone(&backend_slot),
            rx,
            core,
            self.events_tx.clone(),
            voice_events_tx,
            Arc::clone(&tts),
        ));

        let (displaced_backend, displaced_task, last_announcement) = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let displaced_backend = guard.backend.replace(backend_slot);
            let displaced_task = guard.driver_task.replace(handle);
            guard.active = true;
            guard.session_id = Some(session_id.clone());
            guard.provider = provider;
            guard.thread_id = thread_id.clone();
            guard.locale = locale.clone();
            guard.tools = tool_names.clone();
            guard.screen_frames_enabled = screen_frames_enabled;
            guard.last_error = None;
            (
                displaced_backend,
                displaced_task,
                guard.last_announcement.clone(),
            )
        };
        if let Some(prev) = displaced_backend {
            let mut locked = prev.lock().await;
            let _ = locked.close().await;
        }
        if let Some(task) = displaced_task {
            task.abort();
        }

        Ok(LiveTalkerStatus {
            active: true,
            session_id: Some(session_id),
            provider,
            thread_id,
            locale,
            tools: tool_names,
            screen_frames_enabled,
            key_configured,
            last_announcement,
            error: None,
        })
    }

    /// Cleanly stops the active Live Talker session and halts TTS playback.
    pub async fn stop(&self, tts: &Arc<dyn TtsEngine>) -> LiveTalkerStopResponse {
        let _lifecycle_guard = self.lifecycle.lock().await;
        self.stop_unlocked(tts).await
    }

    async fn stop_unlocked(&self, tts: &Arc<dyn TtsEngine>) -> LiveTalkerStopResponse {
        let (stopped, session_id, backend, driver_task) = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let stopped = guard.active || guard.session_id.is_some();
            guard.active = false;
            guard.screen_frames_enabled = false;
            (
                stopped,
                guard.session_id.take(),
                guard.backend.take(),
                guard.driver_task.take(),
            )
        };
        let _ = tts.stop();
        if let Some(backend) = backend {
            let mut locked = backend.lock().await;
            let _ = locked.close().await;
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
        let (backend, driver_task) = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.active = false;
            guard.session_id = None;
            guard.screen_frames_enabled = false;
            (guard.backend.take(), guard.driver_task.take())
        };
        if let Some(task) = driver_task {
            task.abort();
        }
        let tts = Arc::clone(tts);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || {
                let _ = tts.stop();
            });
            if let Some(backend) = backend {
                handle.spawn(async move {
                    let mut locked = backend.lock().await;
                    let _ = locked.close().await;
                });
            }
        } else {
            let _ = tts.stop();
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
                        let _ = tts.speak(&spoken, None);
                    }
                });
            }
        } else if speak_external_tts
            && !muted.load(Ordering::Acquire)
            && gen_counter.load(Ordering::Acquire) == expected_gen
        {
            let _ = tts.speak(&spoken, None);
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn drive_live_events(
    controller_weak: Weak<LiveTalkerController>,
    session_id: String,
    default_thread_id: Option<String>,
    backend: BackendSlot,
    mut rx: broadcast::Receiver<LiveTalkerEvent>,
    core: Option<Weak<Core>>,
    events_tx: broadcast::Sender<LiveTalkerEvent>,
    voice_events_tx: broadcast::Sender<VoiceStreamEvent>,
    tts: Arc<dyn TtsEngine>,
) {
    loop {
        match rx.recv().await {
            Ok(event) => {
                let _ = events_tx.send(event.clone());
                match event {
                    LiveTalkerEvent::UserTranscript { text, is_final } => {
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
                            let _ = tts.stop();
                            {
                                let locked = backend.lock().await;
                                let _ = locked.interrupt_playback().await;
                            }
                            if let (Some(tid), Some(core_arc)) = (
                                default_thread_id.as_deref(),
                                core.as_ref().and_then(Weak::upgrade),
                            ) {
                                cancel_active_runs(&core_arc, tid);
                            }
                        }
                    }
                    LiveTalkerEvent::BargedIn => {
                        let _ = tts.stop();
                    }
                    LiveTalkerEvent::StoppedByVoice => {
                        let _ = tts.stop();
                        if let (Some(tid), Some(core_arc)) = (
                            default_thread_id.as_deref(),
                            core.as_ref().and_then(Weak::upgrade),
                        ) {
                            cancel_active_runs(&core_arc, tid);
                        }
                    }
                    LiveTalkerEvent::ToolCall {
                        call_id,
                        name,
                        arguments,
                    } => {
                        let result = if let Some(core_arc) = core.as_ref().and_then(Weak::upgrade) {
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
                            let mut guard = controller
                                .state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if guard.session_id.as_deref() == Some(session_id.as_str()) {
                                guard.last_error = Some(message);
                            }
                        }
                    }
                    LiveTalkerEvent::Closed => break,
                    LiveTalkerEvent::Listening
                    | LiveTalkerEvent::AssistantText { .. }
                    | LiveTalkerEvent::AssistantAudioPcm24k(_) => {}
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }

    if let Some(controller) = controller_weak.upgrade() {
        let mut guard = controller
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.session_id.as_deref() == Some(session_id.as_str()) {
            guard.active = false;
            guard.session_id = None;
            guard.screen_frames_enabled = false;
            guard.backend = None;
            guard.driver_task = None;
        }
    }
}

impl VoiceService {
    /// Returns whether a full-duplex Live Talker session is active.
    pub fn is_live_active(&self) -> bool {
        self.inner.live.is_active()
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

    /// Starts a full-duplex Live Talker session using the configured provider (`LocalHybrid`
    /// default with zero billing, or Keychain-authenticated `GeminiLive` / `OpenAiRealtime`).
    pub async fn start_live_talker(
        self: &Arc<Self>,
        req: LiveTalkerStartRequest,
    ) -> Result<LiveTalkerStatus> {
        let voice_cfg = self.voice_config()?;
        if !voice_cfg.enabled {
            return Err(CoreError::Invalid(
                "Streaming Voice is disabled in settings.".into(),
            ));
        }
        let provider = req.provider.unwrap_or(voice_cfg.live_provider);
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
        self.start_live_talker_with_backend(req, backend).await
    }

    /// Starts a Live Talker session with an explicit [`LiveTalkerBackend`] (for tests).
    pub async fn start_live_talker_with_backend(
        self: &Arc<Self>,
        req: LiveTalkerStartRequest,
        backend: Box<dyn LiveTalkerBackend>,
    ) -> Result<LiveTalkerStatus> {
        let voice_cfg = self.voice_config()?;
        if !voice_cfg.enabled {
            return Err(CoreError::Invalid(
                "Streaming Voice is disabled in settings.".into(),
            ));
        }
        let computer_enabled = self
            .computer_use_config()
            .is_ok_and(|cfg| cfg.enabled && cfg.mode != ComputerMode::Off);
        let config = build_live_config(&voice_cfg, &req, computer_enabled);
        let provider = from_voice_provider(backend.provider());
        let key_configured = self.live_provider_key_configured(provider);
        self.voice
            .inner
            .live
            .start_with_backend(
                backend,
                config,
                req.thread_id,
                Some(Arc::downgrade(self)),
                self.voice.inner.events_tx.clone(),
                Arc::clone(&self.voice.inner.tts),
                key_configured,
            )
            .await
    }

    /// Stops any active full-duplex Live Talker session and halts TTS playback.
    pub async fn stop_live_talker(&self) -> LiveTalkerStopResponse {
        self.voice.inner.live.stop(&self.voice.inner.tts).await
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
