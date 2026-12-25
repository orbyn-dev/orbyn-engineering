use std::sync::Arc;
use std::time::Instant;

use crate::audio::FakeAudioSource;
use crate::error::{VoiceError, VoiceResult};
use crate::live::{LiveTurnEagerness, is_stop_phrase};
use crate::models::ModelDirResolver;
use crate::vad::TURN_END_SILENCE_MAX_MS;

use super::mel::{WHISPER_N_FFT, power_spectrum_400};
use super::smart_turn_onnx::normalize_completion_score;
use super::{
    AdaptiveBargeInConfig, AdaptiveBargeInGate, AudioRingBuffer8s, BargeInAction,
    HeuristicTurnDetector, HybridTurnDetector, SMART_TURN_WINDOW_SAMPLES, SmartTurnModel,
    TURN_BACKEND_HEURISTIC, TURN_BACKEND_SMART_TURN_ONNX, TurnContext, TurnDecision, TurnDetector,
    WHISPER_MEL_LEN, extract_whisper_mel_80x800, is_passive_backchannel,
    should_interrupt_on_partial, substantive_word_count,
};

fn ev(text: &str, ms: u64, e: LiveTurnEagerness, slope: f32) -> TurnDecision {
    HeuristicTurnDetector::new().evaluate(&TurnContext {
        transcript: text,
        silence_ms: ms,
        eagerness: e,
        base_silence_ms: 640,
        energy_slope: slope,
        audio_ring_16k: None,
    })
}

fn feed(g: &mut AdaptiveBargeInGate, n: u64, s: u64, sp: bool, t: &str) -> Vec<BargeInAction> {
    (0..n)
        .map(|i| g.on_audio_frame(sp, (s + i) * 32, 32, t))
        .collect()
}

#[test]
fn heuristic_semantic_eot_25_plus_utterance_matrix() {
    use LiveTurnEagerness::{Auto, High, Low};
    assert_eq!(HeuristicTurnDetector::new().name(), "heuristic_tier1");
    let ok_w = |w| (1_800..=TURN_END_SILENCE_MAX_MS).contains(&w);
    assert!(
        matches!(ev("Oh so I'm thinking about", 650, Auto, 0.0), TurnDecision::HoldOpen { wait_ms } if ok_w(wait_ms))
    );
    assert_eq!(
        (
            ev("Hello how are you doing", 640, Auto, 0.0),
            ev("Hello how are you doing", 700, Auto, 0.0)
        ),
        (TurnDecision::Finished, TurnDecision::Finished)
    );

    for t in "Hello how are you doing|Run tests|Yes|Thanks|Deploy staging now|Check CI status|Ship it.|What failed on main?|Great work!|Fix that|I think so|Open the logs please".split('|') {
        assert_eq!(ev(t, 640, Auto, 0.0), TurnDecision::Finished, "{t}");
    }
    for t in "Oh so I'm thinking about|I was looking at|We are trying to|I'm working on|Can we move this into|Send the summary for|Compare this branch with|Start a new thread in the".split('|') {
        let d = ev(t, 700, Auto, 0.0);
        assert!(matches!(d, TurnDecision::HoldOpen { wait_ms } if ok_w(wait_ms)), "{t}: {d:?}");
        assert_eq!(ev(t, u64::from(d.wait_ms()), Auto, 0.0), TurnDecision::Finished);
    }
    for t in "Run cargo test and|We could ship it or|It passed locally but|I need to check because|Check if|Let me check um|So we should uh|I guess hmm|Oh so|I think|Let me|Can you|Here is the plan:|Check crates/orbyn-voice/|Maybe we could...|First, run tests,".split('|') {
        let d = ev(t, 700, Auto, 0.0);
        assert!(matches!(d, TurnDecision::Unfinished { wait_ms } if ok_w(wait_ms)), "{t}: {d:?}");
        assert_eq!(ev(t, u64::from(d.wait_ms()), Auto, 0.0), TurnDecision::Finished);
    }
    for (ms, e, sl, want) in [
        (500, High, 0.0, TurnDecision::Finished),
        (500, Auto, 0.0, TurnDecision::HoldOpen { wait_ms: 640 }),
        (640, Low, 0.0, TurnDecision::HoldOpen { wait_ms: 950 }),
        (950, Low, 0.0, TurnDecision::Finished),
        (580, Auto, -0.40, TurnDecision::Finished),
    ] {
        assert_eq!(ev("Run tests", ms, e, sl), want);
    }
    assert!(
        matches!(ev("Run tests", 640, Auto, 0.40), TurnDecision::HoldOpen { wait_ms } if wait_ms > 640)
    );
    assert_eq!(
        (ev("", 400, Auto, 0.0), ev("", 640, Auto, 0.0)),
        (
            TurnDecision::HoldOpen { wait_ms: 640 },
            TurnDecision::Finished
        )
    );
}

#[test]
fn adaptive_barge_in_and_backchannel_matrix() {
    use BargeInAction::*;
    for n in "uh-huh|Uh huh.|mm-hmm|MM HMM!|mhm|yeah|Yep!|yup|okay|OK.|right|sure|got it|Got it!|cool|nice|aha|hmm|uh|yeah yeah".split('|') {
        assert!(is_passive_backchannel(n) && substantive_word_count(n) == 0 && !should_interrupt_on_partial(n, 2), "{n}");
    }
    for s in "stop|Wait!|hold on|Cancel|never mind|nevermind".split('|') {
        assert!(
            is_stop_phrase(s) && !is_passive_backchannel(s) && should_interrupt_on_partial(s, 2),
            "{s}"
        );
    }
    assert!(
        !should_interrupt_on_partial("actually", 2) && !should_interrupt_on_partial("hello", 2)
    );
    assert!(
        should_interrupt_on_partial("actually check", 2)
            && should_interrupt_on_partial("yeah check CI", 2)
    );

    let mut g = AdaptiveBargeInGate::default();
    assert_eq!(feed(&mut g, 4, 0, true, "")[0], PauseTtsTentative);
    assert!(
        g.is_tentatively_paused()
            && feed(&mut g, 16, 4, false, "").contains(&ResumeTtsFalseInterrupt)
    );
    assert!(!g.is_tentatively_paused() && !g.is_confirmed());
    for nod in "uh-huh|yeah|got it|mm-hmm".split('|') {
        g.reset();
        assert_eq!(feed(&mut g, 6, 0, true, nod)[0], PauseTtsTentative);
        assert!(
            feed(&mut g, 14, 6, false, nod).contains(&ResumeTtsFalseInterrupt),
            "{nod}"
        );
    }
    for cmd in "Stop|wait!|hold on|cancel|never mind".split('|') {
        g.reset();
        assert_eq!(
            (
                g.on_audio_frame(true, 0, 32, cmd),
                g.on_audio_frame(true, 32, 32, cmd)
            ),
            (StopNow, None)
        );
        assert!(g.is_confirmed());
    }
    g.reset();
    let s = feed(&mut g, 10, 0, true, "");
    assert_eq!((s[0], s[9]), (PauseTtsTentative, ConfirmInterrupt));
    g.reset();
    assert_eq!(
        (
            g.on_audio_frame(true, 0, 32, ""),
            g.on_partial_transcript("actually check")
        ),
        (PauseTtsTentative, ConfirmInterrupt)
    );
    let mut fast = AdaptiveBargeInGate::new(AdaptiveBargeInConfig {
        min_speech_ms: 160,
        min_words: 2,
        false_interrupt_window_ms: 200,
    });
    let f = feed(&mut fast, 5, 0, true, "");
    assert_eq!((f[0], f[4]), (PauseTtsTentative, ConfirmInterrupt));
}

#[test]
fn whisper_mel_ring_buffer_and_hybrid_detector_suite() {
    // 1. 400-pt mixed-radix FFT matches naive DFT; empty/NaN/short/long inputs stay finite; < 50 ms budget.
    let mut frame = [0.0f32; WHISPER_N_FFT];
    for (n, s) in frame.iter_mut().enumerate() {
        let t = n as f32 / 16_000.0;
        *s = 0.5 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
            + 0.25 * (2.0 * std::f32::consts::PI * 1760.0 * t).cos();
    }
    let mut pow = [0.0f32; WHISPER_N_FFT / 2 + 1];
    power_spectrum_400(&frame, &mut pow);
    for k in [0, 1, 11, 44, 100, 200] {
        let (re, im) = frame
            .iter()
            .enumerate()
            .fold((0.0f64, 0.0f64), |(r, i), (n, &x)| {
                let a = -2.0 * std::f64::consts::PI * ((k * n) as f64) / (WHISPER_N_FFT as f64);
                (r + x as f64 * a.cos(), i + x as f64 * a.sin())
            });
        assert!(
            (pow[k] - (re * re + im * im) as f32).abs() < 1e-2,
            "bin {k}"
        );
    }
    for s in [
        vec![],
        vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.25, -0.25],
        FakeAudioSource::sine_wave_ms(440.0, 0.3, 1_500),
        FakeAudioSource::sine_wave_ms(880.0, 0.2, 9_500),
    ] {
        let mel = extract_whisper_mel_80x800(&s);
        assert!(mel.len() == WHISPER_MEL_LEN && mel.iter().all(|v| v.is_finite()));
    }
    let ms = extract_whisper_mel_80x800(&FakeAudioSource::sine_wave_ms(440.0, 0.35, 1_000));
    assert!(
        (0..80).map(|m| ms[m * 800 + 750]).sum::<f32>()
            > (0..80).map(|m| ms[m * 800 + 10]).sum::<f32>()
    );

    let full_8s = FakeAudioSource::sine_wave_ms(440.0, 0.25, 8_000);
    let t0 = Instant::now();
    let mel_8s = extract_whisper_mel_80x800(&full_8s);
    let dt = t0.elapsed();
    assert!(mel_8s.len() == WHISPER_MEL_LEN && mel_8s.iter().all(|v| v.is_finite()));
    assert!(
        dt.as_millis() < 50,
        "mel took {} ms (budget < 50 ms)",
        dt.as_millis()
    );

    // 2. Bounded 8-second ring buffer sanitizes non-finite values and drops oldest overflow.
    let mut ring = AudioRingBuffer8s::new();
    ring.push_samples(&[1.0, f32::NAN, f32::INFINITY, -0.5]);
    assert_eq!(ring.snapshot(), vec![1.0, 0.0, 0.0, -0.5]);
    let big: Vec<f32> = (0..(SMART_TURN_WINDOW_SAMPLES + 500))
        .map(|i| i as f32)
        .collect();
    ring.push_samples(&big);
    let snap = ring.snapshot();
    assert_eq!(
        (ring.len(), snap[0], *snap.last().unwrap()),
        (
            SMART_TURN_WINDOW_SAMPLES,
            500.0,
            (SMART_TURN_WINDOW_SAMPLES + 499) as f32
        )
    );
    ring.clear();
    assert!(ring.is_empty());

    // 3. HybridTurnDetector blends high/low Smart Turn probabilities, enforces 2500ms ceiling, and falls back on error/missing/corrupt model.
    struct Fixed(VoiceResult<f32>);
    impl SmartTurnModel for Fixed {
        fn predict_complete_prob(&self, mel: &[f32]) -> VoiceResult<f32> {
            assert_eq!(mel.len(), WHISPER_MEL_LEN);
            self.0
                .as_ref()
                .copied()
                .map_err(|_| VoiceError::Asr("mock".into()))
        }
    }
    let audio = FakeAudioSource::sine_wave_ms(440.0, 0.25, 500);
    let mk = |t: &'static str, ms: u64, aud: bool| TurnContext {
        transcript: t,
        silence_ms: ms,
        eagerness: LiveTurnEagerness::Auto,
        base_silence_ms: 640,
        energy_slope: 0.0,
        audio_ring_16k: aud.then_some(audio.as_slice()),
    };
    let high = HybridTurnDetector::with_model(Some(Arc::new(Fixed(Ok(0.92)))));
    assert_eq!(
        (
            high.active_backend(),
            high.name(),
            high.evaluate(&mk("Oh so I'm thinking about", 500, true))
        ),
        (
            TURN_BACKEND_SMART_TURN_ONNX,
            TURN_BACKEND_SMART_TURN_ONNX,
            TurnDecision::Finished
        )
    );
    assert!(
        matches!(high.evaluate(&mk("Run tests", 120, true)), TurnDecision::HoldOpen { wait_ms } if wait_ms <= 640)
    );
    let low = HybridTurnDetector::with_model(Some(Arc::new(Fixed(Ok(0.12)))));
    assert!(
        matches!(low.evaluate(&mk("Hello how are you doing", 700, true)), TurnDecision::Unfinished { wait_ms } if wait_ms == TURN_END_SILENCE_MAX_MS)
    );
    let mid = HybridTurnDetector::with_model(Some(Arc::new(Fixed(Ok(0.35)))));
    assert!(
        matches!(mid.evaluate(&mk("Hello how are you doing", 700, true)), TurnDecision::HoldOpen { wait_ms } if (2_000..=TURN_END_SILENCE_MAX_MS).contains(&wait_ms))
    );
    assert_eq!(
        low.evaluate(&mk(
            "Hello how are you doing",
            u64::from(TURN_END_SILENCE_MAX_MS),
            true
        )),
        TurnDecision::Finished
    );
    let fail =
        HybridTurnDetector::with_model(Some(Arc::new(Fixed(Err(VoiceError::Asr("x".into()))))));
    assert_eq!(
        (
            fail.evaluate(&mk("Run tests", 640, true)),
            low.evaluate(&mk("Run tests", 640, false))
        ),
        (TurnDecision::Finished, TurnDecision::Finished)
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let resolver =
        ModelDirResolver::with_overrides(Some(dir.path().to_path_buf()), None, None, None);
    let missing = HybridTurnDetector::from_resolver(&resolver);
    assert_eq!(
        (
            missing.active_backend(),
            missing.evaluate(&mk("Run tests", 640, true))
        ),
        (TURN_BACKEND_HEURISTIC, TurnDecision::Finished)
    );
    std::fs::create_dir_all(dir.path().join("smart-turn-v3")).unwrap();
    std::fs::write(
        dir.path().join("smart-turn-v3/smart-turn-v3.2-cpu.onnx"),
        b"tampered",
    )
    .unwrap();
    assert_eq!(
        HybridTurnDetector::from_resolver(&resolver).active_backend(),
        TURN_BACKEND_HEURISTIC
    );
    assert!(
        (normalize_completion_score(0.73).unwrap() - 0.73).abs() < 1e-6
            && normalize_completion_score(3.0).unwrap() > 0.95
            && normalize_completion_score(-3.0).unwrap() < 0.05
            && normalize_completion_score(f32::NAN).is_err()
    );
}
