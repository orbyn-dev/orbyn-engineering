use super::*;

#[test]
fn fake_recognizer_is_never_ready_for_desktop_capture() {
    assert!(desktop_stream_error(VoiceEngineKind::Fake).is_some());
}

#[test]
fn desktop_voice_state_separates_graceful_stop_and_cancel() {
    let state = DesktopVoiceState::default();

    // Stopping when idle is idempotent and reports stopped = false.
    let idle_stop = state.stop_session().expect("idle stop");
    assert!(!idle_stop.stopped);
    assert_eq!(idle_stop.session_id, None);

    // A reserved session stays silent until the worker reports capture readiness.
    let (session_1, finish_1, cancel_1, ready_1) = state
        .begin_session(VoiceEngineKind::BuiltinSherpa, None, None)
        .expect("begin session 1");
    assert!(!finish_1.load(Ordering::SeqCst));
    assert!(!cancel_1.load(Ordering::SeqCst));
    let engine = VoiceEngineKind::OsNative;
    let acknowledge =
        |id: &str| DesktopVoiceState::startup_current(&state.inner, id, None, Some(engine));
    assert!(!state.inner.lock().unwrap().listening);
    assert!(ready_1.try_recv().is_err());
    assert!(acknowledge(&session_1));
    assert_eq!(ready_1.try_recv().unwrap().unwrap(), engine);
    let status_1 = state.status(None).expect("status while listening");
    assert!(status_1.listening);

    // Starting a second session cancels the first session cleanly.
    let (session_2, finish_2, cancel_2, ready_2) = state
        .begin_session(VoiceEngineKind::OsNative, None, None)
        .expect("begin session 2");
    assert_ne!(session_1, session_2);
    assert!(cancel_1.load(Ordering::SeqCst));
    assert!(!finish_2.load(Ordering::SeqCst));
    assert!(!cancel_2.load(Ordering::SeqCst));

    assert!(acknowledge(&session_2));
    assert!(ready_2.try_recv().unwrap().is_ok());

    // Graceful stop sets finish_flag (not cancel_flag) and flips listening = false.
    let stop_1 = state.stop_session().expect("stop active session");
    assert!(stop_1.stopped);
    assert_eq!(stop_1.session_id.as_deref(), Some(session_2.as_str()));
    assert!(finish_2.load(Ordering::SeqCst));
    assert!(!cancel_2.load(Ordering::SeqCst));

    // Explicit cancel sets cancel_flag.
    let (session_3, finish_3, cancel_3, ready_3) = state
        .begin_session(VoiceEngineKind::OsNative, None, None)
        .expect("begin session 3");
    let cancel_res = state.cancel_session(None).expect("cancel active session");
    assert!(cancel_res.stopped);
    assert!(ready_3.try_recv().is_err());
    assert_eq!(cancel_res.session_id.as_deref(), Some(session_3.as_str()));
    assert!(!finish_3.load(Ordering::SeqCst));
    assert!(cancel_3.load(Ordering::SeqCst));

    // A second cancel is idempotent and reports stopped = false.
    let cancel_2nd = state.cancel_session(None).expect("second cancel");
    assert!(!cancel_2nd.stopped);
    assert_eq!(cancel_2nd.session_id.as_deref(), Some(session_3.as_str()));

    let status_after = state.status(None).expect("status after cancel");
    assert!(!status_after.listening);
}

#[test]
fn embedded_manifest_lists_expected_model_packs() {
    let packs = list_model_packs(None).expect("list embedded model packs");
    assert_eq!(packs.len(), 4);

    let vad = packs
        .iter()
        .find(|pack| pack.id == "silero-vad-v5")
        .expect("silero-vad-v5 pack");
    assert!(vad.required);
    assert!(vad.approx_bytes > 0);
    assert!(!vad.description.is_empty());

    let sherpa_en = packs
        .iter()
        .find(|pack| pack.id == "sherpa-zipformer-en-int8")
        .expect("sherpa-zipformer-en-int8 pack");
    assert!(sherpa_en.required);
    assert!(sherpa_en.approx_bytes > 0);

    let bilingual = packs
        .iter()
        .find(|pack| pack.id == "sherpa-zipformer-bilingual-zh-en-int8")
        .expect("sherpa-zipformer-bilingual-zh-en-int8 pack");
    assert!(!bilingual.required);
    assert!(bilingual.approx_bytes > 0);

    let smart_turn = packs
        .iter()
        .find(|pack| pack.id == "smart-turn-v3-int8")
        .expect("smart-turn-v3-int8 pack");
    assert!(!smart_turn.required);
    assert!(smart_turn.approx_bytes > 0);
}

#[test]
fn desktop_voice_state_acquires_and_releases_audio_arbiter_leases() {
    let (arb, state) = (AudioArbiter::new(), DesktopVoiceState::default());
    let (s1, _, _, _) = state
        .begin_session(VoiceEngineKind::OsNative, None, Some(&arb))
        .unwrap();
    assert_eq!(
        arb.current(),
        AudioOwner::Dictation {
            session_id: s1.clone()
        }
    );
    let (s2, _, _, _) = state
        .begin_session(VoiceEngineKind::OsNative, None, Some(&arb))
        .unwrap();
    DesktopVoiceState::finish_session(&state.inner, Some(&arb), &s1, None, None);
    assert_eq!(
        arb.current(),
        AudioOwner::Dictation {
            session_id: s2.clone()
        }
    );
    DesktopVoiceState::finish_session(&state.inner, Some(&arb), &s2, None, None);
    assert_eq!(arb.current(), AudioOwner::Idle);
    let _ = state
        .begin_session(VoiceEngineKind::OsNative, None, Some(&arb))
        .unwrap();
    state.cancel_session(Some(&arb)).unwrap();
    assert_eq!(arb.current(), AudioOwner::Idle);
}

#[test]
fn silent_vad_is_suppressed_while_speech_and_transitions_emit() {
    let mut last = None;
    let inputs = [false, false, false, true, true, true, false, false, false];
    let emitted: Vec<bool> = inputs
        .into_iter()
        .map(|active| types::should_emit_vad(&mut last, active))
        .collect();
    assert_eq!(
        emitted,
        vec![true, false, false, true, true, true, true, false, false]
    );
}

#[test]
fn begin_session_preempting_live_claims_dictation_lease_before_live_install_can_proceed() {
    let arb = AudioArbiter::new();
    let state = DesktopVoiceState::default();
    let live_lease = arb
        .acquire_lease(AudioOwner::LiveVoice {
            session_id: "live-1".into(),
        })
        .lease;
    assert!(arb.is_current(&live_lease));

    let ((dict_id, _, _, _), _) = state
        .begin_session_preempting_live(VoiceEngineKind::OsNative, None, Some(&arb))
        .unwrap();
    assert_eq!(
        arb.current(),
        AudioOwner::Dictation {
            session_id: dict_id
        }
    );
    assert!(
        !arb.is_current(&live_lease),
        "live capture lease must be invalidated so concurrent install_checked is fenced out"
    );
    // A concurrent install_checked holding the old live lease must be rejected.
    let err = state
        .live_capture
        .install_checked(Some(&arb), Some(&live_lease), || {
            Err("builder must not run when lease is stale".to_owned())
        })
        .unwrap_err();
    assert!(err.contains("preempted"), "{err}");
}

#[test]
fn pending_start_rejects_late_permission_after_stop_cancel_or_replacement() {
    for action in ["stop", "cancel", "replace"] {
        let state = DesktopVoiceState::default();
        let arb = AudioArbiter::new();
        let engine = VoiceEngineKind::OsNative;
        let start = || state.begin_session(engine, None, Some(&arb)).unwrap();
        let (id, _, cancelled, ready) = start();
        let current =
            |ready| DesktopVoiceState::startup_current(&state.inner, &id, Some(&arb), ready);
        assert!(current(None));
        let replacement = match action {
            "stop" => {
                let stop = state.stop_session_wait(Duration::ZERO, Some(&arb)).unwrap();
                assert!(stop.stopped);
                None
            }
            "cancel" => {
                assert!(state.cancel_session(Some(&arb)).unwrap().stopped);
                None
            }
            _ => Some(start()),
        };
        let result = state.await_startup(&id, Some(&arb), ready, Duration::ZERO);
        assert_eq!(result.unwrap_err(), startup::CANCELLED);
        assert!(cancelled.load(Ordering::SeqCst));
        assert!(!current(None));
        assert!(!current(Some(engine)));
        let late = Some("late failure".into());
        DesktopVoiceState::finish_session(&state.inner, Some(&arb), &id, None, late);
        assert!(state.inner.lock().unwrap().last_error.is_none());
        if let Some((next, _, _, rx)) = replacement {
            assert!(DesktopVoiceState::startup_current(
                &state.inner,
                &next,
                Some(&arb),
                Some(engine)
            ));
            assert_eq!(rx.try_recv().unwrap().unwrap(), engine);
        } else {
            assert_eq!(arb.current(), AudioOwner::Idle);
        }
    }
}

#[test]
fn startup_error_reaches_pending_command_and_releases_microphone() {
    let state = DesktopVoiceState::default();
    let arb = AudioArbiter::new();
    for message in ["Speech recognition denied", "Microphone unavailable"] {
        let (id, _, _, ready) = state
            .begin_session(VoiceEngineKind::OsNative, None, Some(&arb))
            .unwrap();
        let error = Some(message.into());
        DesktopVoiceState::finish_session(&state.inner, Some(&arb), &id, None, error);
        let result = state.await_startup(&id, Some(&arb), ready, Duration::ZERO);
        assert_eq!(result.unwrap_err(), message);
        assert_eq!(arb.current(), AudioOwner::Idle);
        let guard = state.inner.lock().unwrap();
        assert!(!guard.listening);
        assert_eq!(guard.last_error.as_deref(), Some(message));
    }
}

#[test]
fn startup_timeout_releases_lease_and_blocks_late_microphone() {
    let state = DesktopVoiceState::default();
    let arb = AudioArbiter::new();
    let (id, _, cancelled, ready) = state
        .begin_session(VoiceEngineKind::OsNative, None, Some(&arb))
        .unwrap();
    let error = state
        .await_startup(&id, Some(&arb), ready, Duration::ZERO)
        .unwrap_err();
    assert!(error.contains("timed out"));
    assert!(cancelled.load(Ordering::SeqCst));
    assert_eq!(arb.current(), AudioOwner::Idle);
    assert!(!DesktopVoiceState::startup_current(
        &state.inner,
        &id,
        Some(&arb),
        None
    ));
    assert!(state.inner.lock().unwrap().startup.is_none());
}

#[test]
fn cancel_before_registration_fences_only_its_start_and_stale_cancel_spares_replacement() {
    let state = DesktopVoiceState::default();
    let arb = AudioArbiter::new();
    let start = |id| state.begin_session(VoiceEngineKind::OsNative, Some(id), Some(&arb));
    let cancel = |id| state.cancel_request(Some(id), Some(&arb)).unwrap().stopped;
    assert!(!cancel(10));
    assert!(matches!(start(10), Err(err) if err == startup::CANCELLED));
    assert_eq!(arb.current(), AudioOwner::Idle);
    let (id, _, flag, _ready) = start(11).unwrap();
    assert!(!cancel(10));
    assert!(!cancel(12));
    assert!(start(12).is_err());
    assert!(!flag.load(Ordering::SeqCst));
    assert!(DesktopVoiceState::startup_current(
        &state.inner,
        &id,
        Some(&arb),
        Some(VoiceEngineKind::OsNative)
    ));
    assert!(!cancel(10));
    assert!(cancel(11));
    assert_eq!(arb.current(), AudioOwner::Idle);
}
