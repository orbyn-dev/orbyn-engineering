use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use crate::audio::FakeAudioSource;
use crate::error::{VoiceError, VoiceResult};
use crate::live::{LiveTurnEagerness, is_stop_phrase};
use crate::models::{ModelDirResolver, validate_relative_path};
use crate::vad::TURN_END_SILENCE_MAX_MS;

use super::mel::{WHISPER_N_FFT, power_spectrum_400};
use super::smart_turn_onnx::{candidate_onnxruntime_paths, normalize_completion_score};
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
fn unfinished_request_waits_for_its_object_without_slowing_complete_commands() {
    use LiveTurnEagerness::{Auto, High, Low, Medium};
    for e in [Auto, High, Medium, Low] {
        for text in [
            "Can you find",
            "Could you please locate?",
            "Would you compare.",
            "Will you identify",
        ] {
            let decision = ev(text, 1_344, e, -0.5);
            assert!(
                matches!(decision, TurnDecision::Unfinished { .. }),
                "{text}"
            );
            assert_eq!(
                ev(text, u64::from(decision.wait_ms()), e, -0.5),
                TurnDecision::Finished
            );
        }
    }
    for text in [
        "Can you find performance issues",
        "What did you find?",
        "Can you stop?",
        "Stop",
        "Run tests",
    ] {
        assert_eq!(ev(text, 640, Auto, 0.0), TurnDecision::Finished, "{text}");
    }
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
    let sine = FakeAudioSource::sine_wave_ms;
    let frame: [f32; WHISPER_N_FFT] = std::array::from_fn(|n| {
        let t = n as f32 / 16_000.0;
        0.5 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
            + 0.25 * (2.0 * std::f32::consts::PI * 1760.0 * t).cos()
    });
    let mut pow = [0.0f32; WHISPER_N_FFT / 2 + 1];
    power_spectrum_400(&frame, &mut pow);
    for k in [0, 1, 11, 44, 100, 200] {
        let (re, im) = frame
            .iter()
            .enumerate()
            .fold((0.0f64, 0.0f64), |(r, i), (n, &x)| {
                let a = -2.0 * std::f64::consts::PI * ((k * n) as f64) / 400.0;
                (r + x as f64 * a.cos(), i + x as f64 * a.sin())
            });
        assert!(
            (pow[k] - (re * re + im * im) as f32).abs() < 1e-2,
            "bin {k}"
        );
    }
    let bad = vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.25, -0.25];
    for s in [
        vec![],
        bad,
        sine(440.0, 0.3, 1_500),
        sine(880.0, 0.2, 9_500),
    ] {
        let m = extract_whisper_mel_80x800(&s);
        assert!(m.len() == WHISPER_MEL_LEN && m.iter().all(|v| v.is_finite()));
    }
    let ms = extract_whisper_mel_80x800(&sine(440.0, 0.35, 1_000));
    let col_sum = |c: usize| (0..80).map(|m| ms[m * 800 + c]).sum::<f32>();
    assert!(col_sum(750) > col_sum(10));
    let (q, l) = (
        extract_whisper_mel_80x800(&sine(440.0, 0.05, 1_000)),
        extract_whisper_mel_80x800(&sine(440.0, 0.50, 1_000)),
    );
    assert!(q.iter().zip(&l).all(|(a, b)| (a - b).abs() < 1e-2));

    let full_8s = sine(440.0, 0.25, 8_000);
    let t0 = Instant::now();
    let mel_8s = extract_whisper_mel_80x800(&full_8s);
    let dt = t0.elapsed().as_millis();
    let budget: u128 = if cfg!(debug_assertions) { 500 } else { 50 };
    assert!(
        mel_8s.len() == WHISPER_MEL_LEN && mel_8s.iter().all(|v| v.is_finite()) && dt < budget,
        "dt={dt}ms"
    );

    let mut ring = AudioRingBuffer8s::new();
    let mut snap = Vec::new();
    ring.push_samples(&[1.0, f32::NAN, f32::INFINITY, -0.5]);
    ring.snapshot_into(&mut snap);
    assert_eq!(snap, vec![1.0, 0.0, 0.0, -0.5]);
    let cap = SMART_TURN_WINDOW_SAMPLES;
    let big: Vec<f32> = (0..(cap + 500)).map(|i| i as f32).collect();
    ring.push_samples(&big);
    ring.snapshot_into(&mut snap);
    assert_eq!(
        (ring.len(), snap[0], *snap.last().unwrap()),
        (cap, 500.0, (cap + 499) as f32)
    );
    ring.clear();
    assert!(ring.is_empty());

    let cands = candidate_onnxruntime_paths(Some(Path::new("/app/Contents/Resources")));
    assert!(
        cands
            .iter()
            .any(|p| p.starts_with("/app/Contents/Resources/lib"))
    );
    assert!(
        !cands
            .iter()
            .any(|p| p.to_string_lossy().contains(".orbyn/models"))
    );
    assert!(
        validate_relative_path("a\\b.onnx").is_err() && validate_relative_path("C:a.onnx").is_err()
    );

    struct Fixed(VoiceResult<f32>, Arc<AtomicUsize>);
    impl SmartTurnModel for Fixed {
        fn predict_complete_prob(&self, mel: &[f32]) -> VoiceResult<f32> {
            self.1.fetch_add(1, Ordering::AcqRel);
            assert_eq!(mel.len(), WHISPER_MEL_LEN);
            self.0
                .as_ref()
                .copied()
                .map_err(|_| VoiceError::Asr("mock".into()))
        }
    }
    let audio = sine(440.0, 0.25, 500);
    let mk = |t: &'static str, ms: u64, aud: bool| TurnContext {
        transcript: t,
        silence_ms: ms,
        eagerness: LiveTurnEagerness::Auto,
        base_silence_ms: 640,
        energy_slope: 0.0,
        audio_ring_16k: aud.then_some(audio.as_slice()),
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let z = || Arc::new(AtomicUsize::new(0));
    let (max_ms, fin) = (TURN_END_SILENCE_MAX_MS, TurnDecision::Finished);
    let det = |r, c| HybridTurnDetector::with_model(Some(Arc::new(Fixed(r, c))));
    let ev = |d: &HybridTurnDetector, t, ms, a| d.evaluate(&mk(t, ms, a));
    let high = det(Ok(0.92), Arc::clone(&calls));
    let (h, st, he) = (
        "Hello how are you doing",
        TURN_BACKEND_SMART_TURN_ONNX,
        TURN_BACKEND_HEURISTIC,
    );
    assert!(
        matches!(ev(&high, "Run tests", 120, true), TurnDecision::HoldOpen { wait_ms } if wait_ms <= 640)
    );
    assert_eq!(
        (
            calls.load(Ordering::Acquire),
            high.active_backend(),
            high.name()
        ),
        (0, st, st)
    );
    assert_eq!(
        (
            ev(&high, "Oh so I'm thinking about", 500, true),
            calls.load(Ordering::Acquire)
        ),
        (fin, 1)
    );

    assert!(matches!(
        ev(&high, "Can you find", 1_344, true),
        TurnDecision::Unfinished { .. }
    ));
    assert_eq!(ev(&high, "Can you find performance issues", 640, true), fin);

    let (low, mid, fail) = (
        det(Ok(0.12), z()),
        det(Ok(0.35), z()),
        det(Err(VoiceError::Asr("x".into())), z()),
    );
    assert!(
        matches!(ev(&low, h, 700, true), TurnDecision::Unfinished { wait_ms } if wait_ms == max_ms)
    );
    assert!(
        matches!(ev(&mid, h, 700, true), TurnDecision::HoldOpen { wait_ms } if (2_000..=max_ms).contains(&wait_ms))
    );
    assert_eq!(
        (
            ev(&low, h, u64::from(max_ms), true),
            ev(&fail, "Run tests", 640, true),
            ev(&low, "Run tests", 640, false)
        ),
        (fin, fin, fin)
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let res = ModelDirResolver::with_overrides(Some(dir.path().to_path_buf()), None, None, None);
    let miss = HybridTurnDetector::from_resolver(&res);
    assert_eq!(
        (miss.active_backend(), ev(&miss, "Run tests", 640, true)),
        (he, fin)
    );
    let p = dir.path().join("smart-turn-v3/smart-turn-v3.2-cpu.onnx");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"tampered").unwrap();
    assert_eq!(HybridTurnDetector::from_resolver(&res).active_backend(), he);
    assert!((normalize_completion_score(0.73).unwrap() - 0.73).abs() < 1e-6);
    assert!(
        normalize_completion_score(3.0).unwrap() > 0.95
            && normalize_completion_score(-3.0).unwrap() < 0.05
            && normalize_completion_score(f32::NAN).is_err()
    );
}
