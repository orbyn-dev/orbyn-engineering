//! Background worker thread driving a single [`VoiceSession`] (single-shot or continuous)
//! and emitting `"orbyn://voice-transcript"` Tauri events.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use orbyn_voice::asr::FakeAsrBackend;
use orbyn_voice::asr::os_native::OsNativeBackend;
use orbyn_voice::asr::sherpa::BuiltinSherpaBackend;
use orbyn_voice::{
    ActiveWindowContext, AudioSource, CpalAudioSource, ModelDirResolver, SileroVad, StepOutcome,
    TURN_END_SILENCE_DEFAULT_MS, VadState, VoiceConfig, VoiceEngine, VoiceEngineKind, VoiceEvent,
    VoiceSession, VoiceSessionState, VoiceTranscriptRouter, clamp_turn_end_silence_ms,
};
use tauri::{AppHandle, Manager};

use super::active_window::{capture_frontmost_window, sanitize_window_context};
use super::types::{emit_transcript, should_emit_vad};
use super::{
    DesktopVoiceStartOptions, DesktopVoiceState, DesktopVoiceTranscriptEvent, VoiceRuntimeState,
    build_resolver,
};
use crate::desktop_coord::AudioArbiter;

pub(super) struct WorkerParams {
    pub app: AppHandle,
    pub inner: Arc<Mutex<VoiceRuntimeState>>,
    pub session_id: String,
    pub finish_flag: Arc<AtomicBool>,
    pub cancel_flag: Arc<AtomicBool>,
    pub engine_kind: VoiceEngineKind,
    pub locale: String,
    pub explicit_model_dir: Option<PathBuf>,
    pub resource_dir: Option<PathBuf>,
    pub options: DesktopVoiceStartOptions,
}

pub(super) fn build_engine(
    kind: VoiceEngineKind,
    resolver: ModelDirResolver,
    resource_dir: Option<PathBuf>,
) -> Result<Box<dyn VoiceEngine>, String> {
    match kind {
        VoiceEngineKind::BuiltinSherpa => BuiltinSherpaBackend::new(resolver, resource_dir)
            .map(|backend| Box::new(backend) as Box<dyn VoiceEngine>)
            .map_err(|err| err.to_string()),
        VoiceEngineKind::OsNative => Ok(Box::new(OsNativeBackend::new())),
        VoiceEngineKind::Fake => Ok(Box::new(FakeAsrBackend::with_transcript(""))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CallerWindowPolicy {
    NotProvided,
    Allowed(ActiveWindowContext),
    BlockedProtected,
}

fn classify_caller_window(
    active_app_id: Option<&str>,
    active_window_id: Option<&str>,
    app_name: Option<&str>,
    window_title: Option<&str>,
) -> CallerWindowPolicy {
    let Some(app_id) = active_app_id.map(str::trim).filter(|v| !v.is_empty()) else {
        return CallerWindowPolicy::NotProvided;
    };
    match sanitize_window_context(ActiveWindowContext {
        active_app_id: app_id.to_owned(),
        active_window_id: active_window_id.map(str::to_owned),
        app_name: app_name.map(str::to_owned),
        window_title: window_title.map(str::to_owned),
    }) {
        Some(ctx) => CallerWindowPolicy::Allowed(ctx),
        None => CallerWindowPolicy::BlockedProtected,
    }
}

fn resolve_active_window_with<F>(
    include_active_window: bool,
    policy: &CallerWindowPolicy,
    capture_frontmost: F,
) -> Option<ActiveWindowContext>
where
    F: FnOnce() -> Option<ActiveWindowContext>,
{
    if !include_active_window {
        return None;
    }
    match policy {
        CallerWindowPolicy::Allowed(ctx) => Some(ctx.clone()),
        CallerWindowPolicy::BlockedProtected => None,
        CallerWindowPolicy::NotProvided => capture_frontmost(),
    }
}

fn resolve_active_window(
    include_active_window: bool,
    policy: &CallerWindowPolicy,
) -> Option<ActiveWindowContext> {
    resolve_active_window_with(include_active_window, policy, capture_frontmost_window)
}

pub(super) fn build_worker_voice_config(
    engine: VoiceEngineKind,
    locale: String,
    continuous: bool,
    manual_stop: bool,
    turn_end_silence_ms: Option<u32>,
    model_dir: Option<PathBuf>,
) -> VoiceConfig {
    VoiceConfig {
        enabled: true,
        engine,
        locale,
        continuous,
        manual_stop,
        silence_hangover_ms: turn_end_silence_ms
            .map(clamp_turn_end_silence_ms)
            .unwrap_or(TURN_END_SILENCE_DEFAULT_MS),
        model_dir,
        ..VoiceConfig::default()
    }
}

struct SessionFinishGuard<F: FnOnce()> {
    on_drop: Option<F>,
}

impl<F: FnOnce()> SessionFinishGuard<F> {
    fn new(on_drop: F) -> Self {
        Self {
            on_drop: Some(on_drop),
        }
    }
    fn disarm(&mut self) {
        self.on_drop = None;
    }
}

impl<F: FnOnce()> Drop for SessionFinishGuard<F> {
    fn drop(&mut self) {
        if let Some(f) = self.on_drop.take() {
            f();
        }
    }
}

pub(super) fn run_voice_worker(params: WorkerParams) {
    let WorkerParams {
        app,
        inner,
        session_id,
        finish_flag,
        cancel_flag,
        engine_kind,
        locale,
        explicit_model_dir,
        resource_dir,
        options,
    } = params;
    let (guard_app, guard_inner) = (app.clone(), Arc::clone(&inner));
    let guard_session_id = session_id.clone();
    let mut finish_guard = SessionFinishGuard::new(move || {
        let arb = guard_app.try_state::<AudioArbiter>();
        DesktopVoiceState::finish_session(
            &guard_inner,
            arb.as_deref(),
            &guard_session_id,
            None,
            Some("Voice capture worker exited unexpectedly.".to_owned()),
        );
    });
    let continuous = options.continuous.unwrap_or(false);
    let include_active_window = options.include_active_window.unwrap_or(false);

    let caller_window_policy = classify_caller_window(
        options.active_app_id.as_deref(),
        options.active_window_id.as_deref(),
        options.app_name.as_deref(),
        options.window_title.as_deref(),
    );

    let initial_window = resolve_active_window(include_active_window, &caller_window_policy);
    let initial_app_id = initial_window.as_ref().map(|ctx| ctx.active_app_id.clone());
    let initial_window_id = initial_window
        .as_ref()
        .and_then(|ctx| ctx.active_window_id.clone());

    let mut fail_and_finish = |message: String| {
        let arb = app.try_state::<AudioArbiter>();
        DesktopVoiceState::finish_session(&inner, arb.as_deref(), &session_id, None, Some(message));
        finish_guard.disarm();
    };

    let arb = app.try_state::<AudioArbiter>();
    let current =
        |ready| DesktopVoiceState::startup_current(&inner, &session_id, arb.as_deref(), ready);
    let resolver = build_resolver(explicit_model_dir.clone(), resource_dir.as_deref());
    let engine_kind =
        match super::startup::resolve(engine_kind, &locale, &resolver, resource_dir.as_deref()) {
            Ok(kind) => kind,
            Err(err) => return fail_and_finish(err),
        };
    let config = build_worker_voice_config(
        engine_kind,
        locale,
        continuous,
        options.manual_stop,
        options.turn_end_silence_ms,
        explicit_model_dir,
    );
    let engine = match build_engine(engine_kind, resolver.clone(), resource_dir) {
        Ok(engine) => engine,
        Err(err) => return fail_and_finish(err),
    };

    let mut session = VoiceSession::new(session_id.clone(), config.clone());
    let mut rx = session.subscribe();
    let mut vad = SileroVad::new(config.vad_threshold, config.silence_hangover_ms, &resolver);

    if !current(None) {
        return fail_and_finish(super::startup::CANCELLED.into());
    }
    if let Err(err) = session.start(engine.as_ref()) {
        return fail_and_finish(err.to_string());
    }

    if !current(None) {
        session.cancel();
        return fail_and_finish(super::startup::CANCELLED.into());
    }
    let mut audio = match CpalAudioSource::start_default() {
        Ok(audio) => audio,
        Err(err) => {
            session.cancel();
            return fail_and_finish(err.to_string());
        }
    };

    if !current(Some(engine_kind)) {
        audio.stop();
        session.cancel();
        return fail_and_finish(super::startup::CANCELLED.into());
    }
    let router = VoiceTranscriptRouter::new();
    let mut vad_active = false;
    let mut audio_level = 0.0_f32;
    let mut last_vad: Option<bool> = None;
    let mut utterance_seq: u64 = 0;
    let mut final_transcript: Option<String> = None;
    let mut final_error: Option<String> = None;

    let mut drain_events = |vad_active: &mut bool,
                            audio_level: &mut f32,
                            utterance_seq: &mut u64,
                            final_transcript: &mut Option<String>| {
        while let Ok(ev) = rx.try_recv() {
            match ev {
                VoiceEvent::Vad {
                    state, energy_rms, ..
                } => {
                    *vad_active = state == VadState::Speech;
                    *audio_level = energy_rms;
                    if !should_emit_vad(&mut last_vad, *vad_active) {
                        continue;
                    }
                    emit_transcript(
                        &app,
                        DesktopVoiceTranscriptEvent {
                            session_id: session_id.clone(),
                            text: String::new(),
                            is_final: false,
                            vad_active: *vad_active,
                            audio_level: if *vad_active { *audio_level } else { 0.0 },
                            active_app_id: initial_app_id.clone(),
                            active_window_id: initial_window_id.clone(),
                            routed_prompt: None,
                            utterance_seq: None,
                            error: None,
                        },
                    );
                }
                VoiceEvent::Partial(partial) => {
                    if cancel_flag.load(Ordering::SeqCst) {
                        continue;
                    }
                    emit_transcript(
                        &app,
                        DesktopVoiceTranscriptEvent {
                            session_id: partial.session_id,
                            text: partial.text,
                            is_final: false,
                            vad_active: *vad_active,
                            audio_level: *audio_level,
                            active_app_id: initial_app_id.clone(),
                            active_window_id: initial_window_id.clone(),
                            routed_prompt: None,
                            utterance_seq: None,
                            error: None,
                        },
                    );
                }
                VoiceEvent::Final(final_tx) => {
                    if cancel_flag.load(Ordering::SeqCst) {
                        continue;
                    }
                    let has_text = !final_tx.text.trim().is_empty();
                    let seq = if has_text {
                        *utterance_seq += 1;
                        Some(*utterance_seq)
                    } else {
                        None
                    };
                    let window_ctx =
                        resolve_active_window(include_active_window, &caller_window_policy);
                    let routed = router.route(&final_tx, window_ctx);
                    let routed_prompt = routed.as_ref().map(|p| p.prompt.clone());
                    let safe_app_id = routed
                        .as_ref()
                        .and_then(|p| p.active_window.as_ref())
                        .map(|ctx| ctx.active_app_id.clone());
                    let safe_window_id = routed
                        .as_ref()
                        .and_then(|p| p.active_window.as_ref())
                        .and_then(|ctx| ctx.active_window_id.clone());

                    if let Some(seq_num) = seq {
                        *final_transcript = Some(final_tx.text.clone());
                        DesktopVoiceState::record_utterance(
                            &inner,
                            &session_id,
                            seq_num,
                            final_tx.text.clone(),
                            routed_prompt.clone(),
                        );
                    }

                    last_vad = Some(false);
                    emit_transcript(
                        &app,
                        DesktopVoiceTranscriptEvent {
                            session_id: final_tx.session_id,
                            text: final_tx.text,
                            is_final: true,
                            vad_active: false,
                            audio_level: 0.0,
                            active_app_id: safe_app_id,
                            active_window_id: safe_window_id,
                            routed_prompt,
                            utterance_seq: seq,
                            error: None,
                        },
                    );
                }
                VoiceEvent::Error { message } => {
                    last_vad = Some(false);
                    emit_transcript(
                        &app,
                        DesktopVoiceTranscriptEvent {
                            session_id: session_id.clone(),
                            text: String::new(),
                            is_final: true,
                            vad_active: false,
                            audio_level: 0.0,
                            active_app_id: initial_app_id.clone(),
                            active_window_id: initial_window_id.clone(),
                            routed_prompt: None,
                            utterance_seq: None,
                            error: Some(message),
                        },
                    );
                }
                VoiceEvent::StateChanged { .. } => {}
            }
        }
    };

    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            session.cancel();
            audio.stop();
            break;
        }
        if finish_flag.load(Ordering::SeqCst) {
            session.request_finish();
        }
        match session.step_chunk(&mut audio, &mut vad) {
            Ok(StepOutcome::Continue) => {
                drain_events(
                    &mut vad_active,
                    &mut audio_level,
                    &mut utterance_seq,
                    &mut final_transcript,
                );
                if session.state() != VoiceSessionState::Listening {
                    audio.stop();
                    break;
                }
            }
            Ok(StepOutcome::SpeechEnded) if continuous => {
                drain_events(
                    &mut vad_active,
                    &mut audio_level,
                    &mut utterance_seq,
                    &mut final_transcript,
                );
                if cancel_flag.load(Ordering::SeqCst) {
                    session.cancel();
                    audio.stop();
                    break;
                }
                if finish_flag.load(Ordering::SeqCst) {
                    if let Err(err) = session.stop(&mut audio) {
                        final_error = Some(err.to_string());
                    }
                    drain_events(
                        &mut vad_active,
                        &mut audio_level,
                        &mut utterance_seq,
                        &mut final_transcript,
                    );
                    break;
                }
                if let Err(err) = session.finish_utterance_and_continue(engine.as_ref(), &mut vad) {
                    audio.stop();
                    final_error = Some(err.to_string());
                    drain_events(
                        &mut vad_active,
                        &mut audio_level,
                        &mut utterance_seq,
                        &mut final_transcript,
                    );
                    break;
                }
                drain_events(
                    &mut vad_active,
                    &mut audio_level,
                    &mut utterance_seq,
                    &mut final_transcript,
                );
                if session.state() != VoiceSessionState::Listening {
                    audio.stop();
                    break;
                }
            }
            Ok(StepOutcome::SpeechEnded | StepOutcome::StreamEnded) => {
                drain_events(
                    &mut vad_active,
                    &mut audio_level,
                    &mut utterance_seq,
                    &mut final_transcript,
                );
                if cancel_flag.load(Ordering::SeqCst) {
                    session.cancel();
                    audio.stop();
                    break;
                }
                if let Err(err) = session.stop(&mut audio) {
                    final_error = Some(err.to_string());
                }
                drain_events(
                    &mut vad_active,
                    &mut audio_level,
                    &mut utterance_seq,
                    &mut final_transcript,
                );
                break;
            }
            Ok(StepOutcome::Cancelled) => {
                drain_events(
                    &mut vad_active,
                    &mut audio_level,
                    &mut utterance_seq,
                    &mut final_transcript,
                );
                break;
            }
            Err(err) => {
                audio.stop();
                drain_events(
                    &mut vad_active,
                    &mut audio_level,
                    &mut utterance_seq,
                    &mut final_transcript,
                );
                final_error = Some(err.to_string());
                break;
            }
        }
    }

    let arb = app.try_state::<AudioArbiter>();
    DesktopVoiceState::finish_session(
        &inner,
        arb.as_deref(),
        &session_id,
        final_transcript,
        final_error,
    );
    finish_guard.disarm();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_protected_caller_window_never_falls_back_to_frontmost() {
        let policy = classify_caller_window(
            Some("com.1password.1password"),
            Some("win-secret"),
            Some("1Password"),
            Some("Vault"),
        );
        assert_eq!(policy, CallerWindowPolicy::BlockedProtected);

        let mut fallback_called = false;
        let resolved = resolve_active_window_with(true, &policy, || {
            fallback_called = true;
            Some(ActiveWindowContext {
                active_app_id: "com.apple.Terminal".to_owned(),
                active_window_id: Some("42".to_owned()),
                app_name: Some("Terminal".to_owned()),
                window_title: Some("shell".to_owned()),
            })
        });
        assert!(!fallback_called);
        assert!(resolved.is_none());
    }

    #[test]
    fn build_worker_voice_config_passes_manual_stop_locale_engine_and_clamped_silence() {
        let cfg = build_worker_voice_config(
            VoiceEngineKind::OsNative,
            "vi-VN".into(),
            false,
            true,
            Some(3_000),
            None,
        );
        assert!(
            cfg.enabled
                && cfg.manual_stop
                && !cfg.continuous
                && cfg.engine == VoiceEngineKind::OsNative
        );
        assert_eq!(
            (cfg.locale.as_str(), cfg.silence_hangover_ms),
            ("vi-VN", 2_500)
        );
        let def = build_worker_voice_config(
            VoiceEngineKind::BuiltinSherpa,
            "en-US".into(),
            true,
            false,
            None,
            None,
        );
        assert!(
            !def.manual_stop
                && def.continuous
                && def.silence_hangover_ms == TURN_END_SILENCE_DEFAULT_MS
        );
    }

    #[test]
    fn session_finish_guard_releases_arbiter_and_listening_on_panic() {
        use crate::desktop_coord::AudioOwner;
        let arbiter = Arc::new(AudioArbiter::new());
        let state = DesktopVoiceState::default();
        let (sid, _, _, ready) = state
            .begin_session(VoiceEngineKind::OsNative, None, Some(&arbiter))
            .unwrap();
        let inner = Arc::clone(&state.inner);
        let arb_clone = Arc::clone(&arbiter);
        let sid_clone = sid.clone();
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _guard = SessionFinishGuard::new(move || {
                DesktopVoiceState::finish_session(
                    &inner,
                    Some(&arb_clone),
                    &sid_clone,
                    None,
                    Some("panic".into()),
                );
            });
            panic!("simulated worker panic");
        }));
        assert!(res.is_err());
        assert_eq!(ready.try_recv().unwrap().unwrap_err(), "panic");
        assert_eq!(arbiter.current(), AudioOwner::Idle);
        assert!(!state.status(None).unwrap().listening);
    }
}
