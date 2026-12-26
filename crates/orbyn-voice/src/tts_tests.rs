use super::*;

#[test]
fn os_native_and_fake_tts_pause_resume_stop_and_options() {
    for (tts, enabled) in [
        (OsNativeTts::default(), false),
        (OsNativeTts::new(true), true),
    ] {
        assert_eq!(tts.is_enabled(), enabled);
        assert_eq!(tts.is_available(), enabled && cfg!(target_os = "macos"));
        if !enabled {
            tts.speak("hello world", Some("en-US")).unwrap();
            tts.speak_with_options("hello world", Some("en-US"), Some(0.5), None)
                .unwrap();
        } else {
            tts.speak("   ", Some("en-US")).unwrap();
        }
        assert!(!tts.pause().unwrap() && !tts.resume().unwrap() && !tts.is_paused());
        tts.stop().unwrap();
    }

    let tts = FakeTtsEngine::new();
    assert!(tts.is_available() && !tts.pause().unwrap() && !tts.resume().unwrap());
    tts.speak("   ", None).unwrap();
    tts.speak("Build succeeded", Some("en-US")).unwrap();
    assert!(tts.is_speaking() && tts.pause().unwrap() && tts.is_paused() && tts.is_speaking());
    assert!(!tts.pause().unwrap() && tts.resume().unwrap() && !tts.is_paused());
    assert!(!tts.resume().unwrap() && (tts.pause_count(), tts.resume_count()) == (1, 1));
    assert!(tts.pause().unwrap());
    tts.stop().unwrap();
    assert!(!tts.is_speaking() && !tts.is_paused());
    tts.speak("Tests passed", None).unwrap();
    assert!(tts.pause().unwrap());
    tts.finish_speaking();
    assert!(!tts.is_speaking() && !tts.is_paused());
    tts.stop().unwrap();
    assert_eq!(tts.spoken_texts(), vec!["Build succeeded", "Tests passed"]);
    assert_eq!(tts.stop_count(), 2);
    assert!((clamp_tts_rate(0.2) - TTS_RATE_MIN).abs() < f32::EPSILON);
    assert!((clamp_tts_rate(3.5) - TTS_RATE_MAX).abs() < f32::EPSILON);
    assert!((clamp_tts_rate(f32::NAN) - TTS_RATE_DEFAULT).abs() < f32::EPSILON);
    assert_eq!(
        (
            normalize_locale_hint(Some("auto")),
            normalize_locale_hint(Some(" en-GB "))
        ),
        (None, Some("en-GB"))
    );
    let rx = tts.subscribe_completion().expect("completion watch");
    let before = *rx.borrow();
    tts.speak_with_options("Done", Some("auto"), Some(2.5), Some("Puck"))
        .unwrap();
    tts.finish_speaking();
    assert!(!tts.is_speaking() && *rx.borrow() == before + 1);
    assert_eq!(tts.detailed_utterances().last().unwrap().rate, Some(1.5));
}
