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
    VadState, VoiceConfig, VoiceEngine, VoiceEngineKind, VoiceEvent, VoiceSession,
    VoiceTranscriptRouter,
};
use tauri::{AppHandle, Emitter};

use super::active_window::{capture_frontmost_window, sanitize_window_context};
use super::{
    DesktopVoiceState, DesktopVoiceTranscriptEvent, EVENT_VOICE_TRANSCRIPT, VoiceRuntimeState,
    build_resolver,
};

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
    pub continuous: bool,
    pub include_active_window: bool,
    pub active_app_id: Option<String>,
    pub active_window_id: Option<String>,
    pub app_name: Option<String>,
    pub window_title: Option<String>,
}

fn build_engine(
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

fn emit_transcript(app: &AppHandle, event: DesktopVoiceTranscriptEvent) {
    let _ = app.emit(EVENT_VOICE_TRANSCRIPT, event);
}

fn resolve_active_window(
    include_active_window: bool,
    explicit_window: &Option<ActiveWindowContext>,
) -> Option<ActiveWindowContext> {
    if !include_active_window {
        return None;
    }
    if let Some(ctx) = explicit_window.clone() {
        return sanitize_window_context(ctx);
    }
    capture_frontmost_window()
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
        continuous,
        include_active_window,
        active_app_id,
        active_window_id,
        app_name,
        window_title,
    } = params;

    let explicit_window = active_app_id
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .and_then(|app_id| {
            sanitize_window_context(ActiveWindowContext {
                active_app_id: app_id.to_owned(),
                active_window_id: active_window_id.clone(),
                app_name: app_name.clone(),
                window_title: window_title.clone(),
            })
        });

    let initial_window = resolve_active_window(include_active_window, &explicit_window);
    let initial_app_id = initial_window.as_ref().map(|ctx| ctx.active_app_id.clone());
    let initial_window_id = initial_window
        .as_ref()
        .and_then(|ctx| ctx.active_window_id.clone());

    let config = VoiceConfig {
        engine: engine_kind,
        locale,
        continuous,
        model_dir: explicit_model_dir,
        ..VoiceConfig::default()
    };
    let resolver = build_resolver(config.model_dir.clone(), resource_dir.as_deref());

    let fail_and_finish = |message: String| {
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
                error: Some(message.clone()),
            },
        );
        DesktopVoiceState::finish_session(&inner, &session_id, None, Some(message));
    };

    let engine = match build_engine(engine_kind, resolver.clone(), resource_dir) {
        Ok(engine) => engine,
        Err(err) => {
            fail_and_finish(err);
            return;
        }
    };

    let mut session = VoiceSession::new(session_id.clone(), config.clone());
    let mut rx = session.subscribe();
    let mut vad = SileroVad::new(config.vad_threshold, config.silence_hangover_ms, &resolver);

    if let Err(err) = session.start(engine.as_ref()) {
        fail_and_finish(err.to_string());
        return;
    }

    let mut audio = match CpalAudioSource::start_default() {
        Ok(audio) => audio,
        Err(err) => {
            session.cancel();
            fail_and_finish(err.to_string());
            return;
        }
    };

    let router = VoiceTranscriptRouter::new();
    let mut vad_active = false;
    let mut audio_level = 0.0_f32;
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
                    emit_transcript(
                        &app,
                        DesktopVoiceTranscriptEvent {
                            session_id: session_id.clone(),
                            text: String::new(),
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
                    *utterance_seq += 1;
                    let seq = *utterance_seq;
                    let window_ctx = resolve_active_window(include_active_window, &explicit_window);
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

                    *final_transcript = Some(final_tx.text.clone());
                    DesktopVoiceState::record_utterance(
                        &inner,
                        &session_id,
                        seq,
                        final_tx.text.clone(),
                        routed_prompt.clone(),
                    );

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
                            utterance_seq: Some(seq),
                            error: None,
                        },
                    );
                }
                VoiceEvent::Error { message } => {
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

    DesktopVoiceState::finish_session(&inner, &session_id, final_transcript, final_error);
}
