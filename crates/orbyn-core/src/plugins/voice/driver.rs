//! Background session driver bridging blocking capture/ASR loops to async SSE broadcasts.

use std::sync::Arc;

use orbyn_voice::audio::{AudioSource, CpalAudioSource};
use orbyn_voice::{VadState, VoiceEvent};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

use super::{TranscriptRouteFn, VoiceServiceInner, VoiceStartRequest, VoiceStreamEvent};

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
    CpalAudioSource::start_default()
        .map(|src| Box::new(src) as Box<dyn AudioSource>)
        .map_err(|err| err.to_string())
}

/// Speaks the latest assistant reply for a completed user-facing run when `voice.enabled && voice.tts_replies`.
pub(crate) fn maybe_speak_completed_run(
    core_ref: &std::sync::OnceLock<std::sync::Weak<crate::app::Core>>,
    state: orbyn_contracts::RunState,
    run: &orbyn_contracts::Run,
) {
    if state == orbyn_contracts::RunState::Completed
        && let Some(core) = core_ref.get().and_then(std::sync::Weak::upgrade)
        && let Ok(cfg) = core.voice_config()
        && cfg.enabled
        && cfg.tts_replies
        && !is_background_thread(&core, &run.thread_id)
        && let Ok(Some(reply_text)) = core.store.run_assistant_reply(&run.thread_id, &run.id)
    {
        core.voice.speak_reply(&cfg, &reply_text);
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
