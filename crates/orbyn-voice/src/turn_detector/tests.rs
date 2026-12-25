use crate::live::{LiveTurnEagerness, is_stop_phrase};
use crate::vad::TURN_END_SILENCE_MAX_MS;

use super::{
    AdaptiveBargeInConfig, AdaptiveBargeInGate, BargeInAction, HeuristicTurnDetector, TurnContext,
    TurnDecision, TurnDetector, is_passive_backchannel, should_interrupt_on_partial,
    substantive_word_count,
};

fn ev(text: &str, ms: u64, e: LiveTurnEagerness, slope: f32) -> TurnDecision {
    HeuristicTurnDetector::new().evaluate(&TurnContext {
        transcript: text,
        silence_ms: ms,
        eagerness: e,
        base_silence_ms: 640,
        energy_slope: slope,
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
    assert_eq!(ev("Run tests", 500, High, 0.0), TurnDecision::Finished);
    assert_eq!(
        ev("Run tests", 500, Auto, 0.0),
        TurnDecision::HoldOpen { wait_ms: 640 }
    );
    assert_eq!(
        ev("Run tests", 640, Low, 0.0),
        TurnDecision::HoldOpen { wait_ms: 950 }
    );
    assert_eq!(ev("Run tests", 950, Low, 0.0), TurnDecision::Finished);
    assert_eq!(ev("Run tests", 580, Auto, -0.40), TurnDecision::Finished);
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
