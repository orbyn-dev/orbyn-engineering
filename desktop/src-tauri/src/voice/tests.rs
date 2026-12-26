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

    // Starting a session sets listening = true and creates finish + cancel flags.
    let (session_1, finish_1, cancel_1) = state
        .begin_session(VoiceEngineKind::BuiltinSherpa, None)
        .expect("begin session 1");
    assert!(!finish_1.load(Ordering::SeqCst));
    assert!(!cancel_1.load(Ordering::SeqCst));
    let status_1 = state.status(None).expect("status while listening");
    assert!(status_1.listening);

    // Starting a second session cancels the first session cleanly.
    let (session_2, finish_2, cancel_2) = state
        .begin_session(VoiceEngineKind::OsNative, None)
        .expect("begin session 2");
    assert_ne!(session_1, session_2);
    assert!(cancel_1.load(Ordering::SeqCst));
    assert!(!finish_2.load(Ordering::SeqCst));
    assert!(!cancel_2.load(Ordering::SeqCst));

    // Graceful stop sets finish_flag (not cancel_flag) and flips listening = false.
    let stop_1 = state.stop_session().expect("stop active session");
    assert!(stop_1.stopped);
    assert_eq!(stop_1.session_id.as_deref(), Some(session_2.as_str()));
    assert!(finish_2.load(Ordering::SeqCst));
    assert!(!cancel_2.load(Ordering::SeqCst));

    // Explicit cancel sets cancel_flag.
    let (session_3, finish_3, cancel_3) = state
        .begin_session(VoiceEngineKind::OsNative, None)
        .expect("begin session 3");
    let cancel_res = state.cancel_session(None).expect("cancel active session");
    assert!(cancel_res.stopped);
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
    let (s1, _, _) = state
        .begin_session(VoiceEngineKind::OsNative, Some(&arb))
        .unwrap();
    assert_eq!(
        arb.current(),
        AudioOwner::Dictation {
            session_id: s1.clone()
        }
    );
    let (s2, _, _) = state
        .begin_session(VoiceEngineKind::OsNative, Some(&arb))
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
        .begin_session(VoiceEngineKind::OsNative, Some(&arb))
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

    let (dict_id, _, _) = state
        .begin_session_preempting_live(VoiceEngineKind::OsNative, Some(&arb))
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
