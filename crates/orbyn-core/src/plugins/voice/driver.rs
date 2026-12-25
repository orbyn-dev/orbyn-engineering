//! Background session driver bridging blocking capture/ASR loops to async SSE broadcasts.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use orbyn_voice::audio::{AudioSource, open_default_live_input};
use orbyn_voice::tts::TtsEngine;
use orbyn_voice::{VadState, VoiceEvent};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

use super::{TranscriptRouteFn, VoiceServiceInner, VoiceStartRequest, VoiceStreamEvent};

/// Wrapper around [`TtsEngine`] that honors runtime `tts_muted` across `VoiceService`,
/// `LiveTalkerController`, and `LocalHybridBackend`, and bumps `tts_generation` on `stop()`.
pub(super) struct MuteAwareTts {
    inner: Arc<dyn TtsEngine>,
    muted: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
}

impl MuteAwareTts {
    pub(super) fn new(
        inner: Arc<dyn TtsEngine>,
        muted: Arc<AtomicBool>,
        generation: Arc<AtomicU64>,
    ) -> Self {
        Self {
            inner,
            muted,
            generation,
        }
    }
}

impl TtsEngine for MuteAwareTts {
    fn is_available(&self) -> bool {
        self.inner.is_available()
    }

    fn speak(&self, text: &str, locale: Option<&str>) -> orbyn_voice::VoiceResult<()> {
        if self.muted.load(Ordering::Acquire) {
            return Ok(());
        }
        self.inner.speak(text, locale)
    }

    fn speak_with_options(
        &self,
        text: &str,
        locale: Option<&str>,
        rate: Option<f32>,
        voice_name: Option<&str>,
    ) -> orbyn_voice::VoiceResult<()> {
        if self.muted.load(Ordering::Acquire) {
            return Ok(());
        }
        self.inner
            .speak_with_options(text, locale, rate, voice_name)
    }

    fn is_speaking(&self) -> bool {
        self.inner.is_speaking()
    }

    fn pause(&self) -> orbyn_voice::VoiceResult<bool> {
        self.inner.pause()
    }

    fn resume(&self) -> orbyn_voice::VoiceResult<bool> {
        if self.muted.load(Ordering::Acquire) {
            return Ok(false);
        }
        self.inner.resume()
    }

    fn is_paused(&self) -> bool {
        self.inner.is_paused()
    }

    fn supports_completion_callbacks(&self) -> bool {
        self.inner.supports_completion_callbacks()
    }

    fn subscribe_completion(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        self.inner.subscribe_completion()
    }

    fn stop(&self) -> orbyn_voice::VoiceResult<()> {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.inner.stop()
    }
}

fn is_active_session(inner: &VoiceServiceInner, session_id: &str) -> bool {
    let state = inner
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.session_id.as_deref() == Some(session_id)
}

pub(super) fn spawn_driver<F>(
    inner: Arc<VoiceServiceInner>,
    session_id: String,
    req: VoiceStartRequest,
    mut rx: broadcast::Receiver<VoiceEvent>,
    route_fn: Option<TranscriptRouteFn>,
    run_blocking: F,
) where
    F: FnOnce() -> std::result::Result<(), String> + Send + 'static,
{
    let blocking = tokio::task::spawn_blocking(run_blocking);
    tokio::spawn(async move {
        let mut vad_active = false;
        let mut audio_level: f32 = 0.0;
        let mut saw_error_event = false;
        let mut utterance_seq: u64 = 0;
        let active_window = req.active_window_context();

        loop {
            match rx.recv().await {
                Ok(VoiceEvent::Vad {
                    state, energy_rms, ..
                }) => {
                    if !is_active_session(&inner, &session_id) {
                        continue;
                    }
                    vad_active = state == VadState::Speech;
                    audio_level = energy_rms.clamp(0.0, 1.0);
                    let _ = inner.events_tx.send(VoiceStreamEvent {
                        session_id: session_id.clone(),
                        text: String::new(),
                        is_final: false,
                        vad_active,
                        active_app_id: req.active_app_id.clone(),
                        active_window_id: req.active_window_id.clone(),
                        audio_level,
                        routed_thread_id: None,
                        routed_turn_id: None,
                        utterance_seq: None,
                        error: None,
                    });
                }
                Ok(VoiceEvent::Partial(partial)) => {
                    if !is_active_session(&inner, &session_id) {
                        continue;
                    }
                    let _ = inner.events_tx.send(VoiceStreamEvent {
                        session_id: session_id.clone(),
                        text: partial.text,
                        is_final: false,
                        vad_active,
                        active_app_id: req.active_app_id.clone(),
                        active_window_id: req.active_window_id.clone(),
                        audio_level,
                        routed_thread_id: None,
                        routed_turn_id: None,
                        utterance_seq: None,
                        error: None,
                    });
                }
                Ok(VoiceEvent::Final(final_tx)) => {
                    utterance_seq += 1;
                    let is_active = {
                        let mut state = inner
                            .state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if state.session_id.as_deref() == Some(session_id.as_str()) {
                            state.last_transcript = Some(final_tx.text.clone());
                            true
                        } else {
                            false
                        }
                    };
                    if !is_active {
                        continue;
                    }
                    let mut routed_thread_id = None;
                    let mut routed_turn_id = None;
                    let mut route_error = None;
                    if let (Some(tid), Some(route)) = (
                        req.thread_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|v| !v.is_empty()),
                        route_fn.as_ref(),
                    ) {
                        if !is_active_session(&inner, &session_id) {
                            continue;
                        }
                        match route(tid.to_owned(), final_tx.clone(), active_window.clone()).await {
                            Ok(Some(turn_id)) => {
                                routed_thread_id = Some(tid.to_owned());
                                routed_turn_id = Some(turn_id);
                            }
                            Ok(None) => {}
                            Err(err) => {
                                route_error = Some(err.to_string());
                            }
                        }
                    }
                    if !is_active_session(&inner, &session_id) {
                        continue;
                    }
                    if let Some(turn_id) = routed_turn_id.as_ref() {
                        let mut state = inner
                            .state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if state.session_id.as_deref() == Some(session_id.as_str()) {
                            state.last_routed_turn_id = Some(turn_id.clone());
                        }
                    }
                    let _ = inner.events_tx.send(VoiceStreamEvent {
                        session_id: session_id.clone(),
                        text: final_tx.text,
                        is_final: true,
                        vad_active: false,
                        active_app_id: req.active_app_id.clone(),
                        active_window_id: req.active_window_id.clone(),
                        audio_level: 0.0,
                        routed_thread_id,
                        routed_turn_id,
                        utterance_seq: Some(utterance_seq),
                        error: route_error,
                    });
                }
                Ok(VoiceEvent::Error { message }) => {
                    saw_error_event = true;
                    let is_active = {
                        let mut state = inner
                            .state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if state.session_id.as_deref() == Some(session_id.as_str()) {
                            state.last_error = Some(message.clone());
                            true
                        } else {
                            false
                        }
                    };
                    if !is_active {
                        continue;
                    }
                    let _ = inner.events_tx.send(VoiceStreamEvent {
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
                        error: Some(message),
                    });
                }
                Ok(VoiceEvent::StateChanged { .. }) => {}
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }

        if let Ok(Err(message)) = blocking.await
            && !saw_error_event
        {
            let is_active = {
                let mut state = inner
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if state.session_id.as_deref() == Some(session_id.as_str()) {
                    state.last_error = Some(message.clone());
                    true
                } else {
                    false
                }
            };
            if is_active {
                let _ = inner.events_tx.send(VoiceStreamEvent {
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
                    error: Some(message),
                });
            }
        }

        let mut state = inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.session_id.as_deref() == Some(session_id.as_str()) {
            state.listening = false;
            state.session_id = None;
            state.finish_flag = None;
            state.cancel_flag = None;
            if let Some(notify) = state.done_notify.take() {
                notify.notify_waiters();
            }
        }
    });
}

pub(super) fn open_live_audio() -> std::result::Result<Box<dyn AudioSource>, String> {
    open_default_live_input().map_err(|err| err.to_string())
}

/// Wires [`crate::governance::approvals::ApprovalGate`] pending approvals to proactive
/// Live Talker announcements.
pub(crate) fn bind_approval_announcements(
    gate: &crate::governance::approvals::ApprovalGate,
    voice: &Arc<super::VoiceService>,
    store: &Arc<crate::store::Store>,
) {
    let voice_weak = Arc::downgrade(voice);
    let store = Arc::clone(store);
    gate.bind_pending_listener(Arc::new(move |approval_id, scope, ask| {
        let Some(voice) = voice_weak.upgrade() else {
            return;
        };
        if !voice.is_live_active() {
            return;
        }
        let Ok(cfg) = store.voice_config() else {
            return;
        };
        if !cfg.enabled {
            return;
        }
        voice.announce_live_event(
            Some(&cfg),
            super::LiveAnnouncement::ApprovalNeeded {
                approval_id: approval_id.to_owned(),
                thread_id: scope.thread_id.clone(),
                run_id: scope.run_id.clone(),
                actor: scope.engine.clone(),
                summary: ask.summary.clone(),
            },
        );
    }));
}

/// Announces completed or failed user-facing runs into an active Live Talker session, and
/// speaks completed assistant replies when Live Talker is inactive and `voice.enabled && voice.tts_replies`.
pub(crate) fn maybe_speak_completed_run(
    core_ref: &std::sync::OnceLock<std::sync::Weak<crate::app::Core>>,
    state: orbyn_contracts::RunState,
    run: &orbyn_contracts::Run,
) {
    struct ClearSpokenGuard<'a>(&'a super::VoiceService, &'a str);
    impl Drop for ClearSpokenGuard<'_> {
        fn drop(&mut self) {
            self.0.clear_spoken_for_run(self.1);
        }
    }

    let Some(core) = core_ref.get().and_then(std::sync::Weak::upgrade) else {
        return;
    };
    let _clear_spoken = ClearSpokenGuard(&core.voice, &run.id);
    let Ok(cfg) = core.voice_config() else {
        return;
    };
    if !cfg.enabled || is_background_thread(&core, &run.thread_id) {
        return;
    }
    if state == orbyn_contracts::RunState::Completed
        && core.store.run_is_silent_handoff(&run.id).unwrap_or(false)
    {
        return;
    }

    if core.voice.is_live_active() {
        if core.voice.is_live_routed_run(&run.thread_id, &run.id) {
            return;
        }
        match state {
            orbyn_contracts::RunState::Completed => {
                let reply = core
                    .store
                    .run_assistant_reply_with_id(&run.thread_id, &run.id)
                    .ok()
                    .flatten();
                if let Some((ref message_id, _)) = reply
                    && core.voice.was_chief_message_spoken(&run.id, message_id)
                {
                    return;
                }
                let summary = reply
                    .map(|(_, text)| text)
                    .unwrap_or_else(|| "Task completed.".to_owned());
                core.voice.announce_live_event(
                    Some(&cfg),
                    super::LiveAnnouncement::RunCompleted {
                        thread_id: run.thread_id.clone(),
                        run_id: run.id.clone(),
                        summary,
                    },
                );
            }
            orbyn_contracts::RunState::Failed => {
                let error = run
                    .error
                    .clone()
                    .unwrap_or_else(|| "Run failed.".to_owned());
                core.voice.announce_live_event(
                    Some(&cfg),
                    super::LiveAnnouncement::RunFailed {
                        thread_id: run.thread_id.clone(),
                        run_id: run.id.clone(),
                        error,
                    },
                );
            }
            _ => {}
        }
        return;
    }

    if state == orbyn_contracts::RunState::Completed
        && cfg.tts_replies
        && !core.voice.is_tts_muted()
        && let Ok(Some((message_id, reply_text))) = core
            .store
            .run_assistant_reply_with_id(&run.thread_id, &run.id)
        && !core.voice.was_chief_message_spoken(&run.id, &message_id)
    {
        core.voice.speak_reply(&cfg, &reply_text);
    }
}

impl super::VoiceService {
    /// Announces a mid-run Chief `update` or `question` into an active Live Talker session
    /// (matching the bound thread or an unbound session) and records `message_id` so run close
    /// never double-speaks the same message. Returns `true` when announced.
    pub(crate) fn announce_chief_mid_run(
        &self,
        config: Option<&orbyn_contracts::VoiceConfig>,
        thread_id: &str,
        run_id: &str,
        message_id: &str,
        kind: orbyn_contracts::ChiefMessageKind,
        text: &str,
    ) -> bool {
        if !matches!(
            kind,
            orbyn_contracts::ChiefMessageKind::Update | orbyn_contracts::ChiefMessageKind::Question
        ) {
            return false;
        }
        if !config.is_some_and(|cfg| cfg.enabled) {
            return false;
        }
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(snapshot) = self.inner.live.active_session_snapshot() else {
            return false;
        };
        if snapshot
            .thread_id
            .as_deref()
            .is_some_and(|bound| bound != thread_id)
        {
            return false;
        }
        if self.is_live_routed_run(thread_id, run_id) {
            return false;
        }
        let recorded = {
            let mut tracker = self
                .inner
                .spoken_chief_messages
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            tracker.record(run_id, message_id)
        };
        if !recorded {
            return false;
        }
        self.announce_live_event(
            config,
            super::LiveAnnouncement::ChiefMessage {
                thread_id: thread_id.to_owned(),
                run_id: run_id.to_owned(),
                message_id: message_id.to_owned(),
                kind,
                summary: trimmed.to_owned(),
            },
        );
        true
    }

    pub(crate) fn was_chief_message_spoken(&self, run_id: &str, message_id: &str) -> bool {
        self.inner
            .spoken_chief_messages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(run_id, message_id)
    }

    pub(crate) fn clear_spoken_for_run(&self, run_id: &str) {
        self.inner
            .spoken_chief_messages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear_run(run_id);
    }
}

fn is_background_thread(core: &crate::app::Core, thread_id: &str) -> bool {
    if core
        .store
        .crew_task_for_worker(thread_id)
        .ok()
        .flatten()
        .is_some()
    {
        return true;
    }
    if let Ok(thread) = core.store.thread(thread_id)
        && let Some(lifecycle) = thread.lifecycle.as_ref()
        && let Some(relation) = lifecycle.relation.as_deref()
        && !matches!(relation, "fork" | "side")
    {
        return true;
    }
    false
}

pub(super) fn pipeline_engine(
    engine: orbyn_contracts::VoiceEngineKind,
) -> orbyn_voice::VoiceEngineKind {
    match engine {
        orbyn_contracts::VoiceEngineKind::BuiltinSherpa => {
            orbyn_voice::VoiceEngineKind::BuiltinSherpa
        }
        orbyn_contracts::VoiceEngineKind::OsNative => orbyn_voice::VoiceEngineKind::OsNative,
    }
}

pub(super) fn contract_engine(
    engine: orbyn_voice::VoiceEngineKind,
) -> orbyn_contracts::VoiceEngineKind {
    match engine {
        orbyn_voice::VoiceEngineKind::BuiltinSherpa | orbyn_voice::VoiceEngineKind::Fake => {
            orbyn_contracts::VoiceEngineKind::BuiltinSherpa
        }
        orbyn_voice::VoiceEngineKind::OsNative => orbyn_contracts::VoiceEngineKind::OsNative,
    }
}

pub(super) fn to_pipeline_config(
    config: &orbyn_contracts::VoiceConfig,
    locale: Option<&str>,
    continuous_override: Option<bool>,
    manual_stop: bool,
    models_dir: &std::path::Path,
) -> orbyn_voice::VoiceConfig {
    let mut pipeline = orbyn_voice::VoiceConfig {
        enabled: config.enabled,
        engine: pipeline_engine(config.engine),
        hotkey: config.hotkey.clone(),
        floating_pill: config.floating_pill,
        tts_replies: config.tts_replies,
        continuous: continuous_override
            .unwrap_or(config.mode == orbyn_contracts::VoiceInputMode::Continuous),
        manual_stop,
        silence_hangover_ms: config.effective_turn_end_silence_ms(),
        model_dir: Some(models_dir.to_path_buf()),
        ..orbyn_voice::VoiceConfig::default()
    };
    let explicit_locale = locale
        .or(config.locale.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("auto"));
    if let Some(loc) = explicit_locale {
        pipeline.locale = loc.to_owned();
    }
    pipeline
}
