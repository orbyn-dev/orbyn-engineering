//! Adaptive barge-in gating, passive backchannel classification, and false-interruption
//! pause/resume logic (strictly timestamp-driven, zero sleeps).

use crate::live::is_stop_phrase;

const MAX_PLOSIVE_GAP_MS: u64 = 64;
const MIN_RESUME_QUIET_MS: u64 = 120;
const BACKCHANNELS: &str = "uh huh|mm hmm|mhm|mmhm|yeah|yep|yup|ya|yea|okay|ok|k|right|sure|got it|cool|nice|aha|ah|hmm|hm|uh|um|umm|uhh|mm";

fn is_bc(s: &str) -> bool {
    BACKCHANNELS.split('|').any(|p| p == s)
}

fn norm(text: &str) -> String {
    let f = |c: char| {
        if c.is_alphanumeric() {
            c.to_ascii_lowercase()
        } else {
            ' '
        }
    };
    text.trim()
        .chars()
        .map(f)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Returns `true` for passive nodding acknowledgments (`"uh-huh"`, `"mm-hmm"`, `"yeah"`,
/// `"okay"`, `"got it"`, `"hmm"`, etc.), case and punctuation insensitive.
pub fn is_passive_backchannel(text: &str) -> bool {
    let n = norm(text);
    !n.is_empty() && (is_bc(&n) || n.split_once(' ').is_some_and(|(a, b)| a == b && is_bc(a)))
}

/// Counts non-backchannel words in `text` (`0` when empty or itself a passive backchannel).
pub fn substantive_word_count(text: &str) -> usize {
    let t = text.trim();
    if t.is_empty() || is_passive_backchannel(t) {
        return 0;
    }
    t.split_whitespace()
        .map(norm)
        .filter(|c| !c.is_empty() && !is_bc(c))
        .count()
}

/// Returns `true` when an interim partial transcript should immediately interrupt playback.
pub fn should_interrupt_on_partial(text: &str, min_words: usize) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    is_stop_phrase(t)
        || (!is_passive_backchannel(t) && substantive_word_count(t) >= min_words.max(1))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdaptiveBargeInConfig {
    pub min_speech_ms: u64,
    pub min_words: usize,
    pub false_interrupt_window_ms: u64,
}

impl Default for AdaptiveBargeInConfig {
    fn default() -> Self {
        Self {
            min_speech_ms: 320,
            min_words: 2,
            false_interrupt_window_ms: 450,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BargeInAction {
    None,
    PauseTtsTentative,
    ResumeTtsFalseInterrupt,
    ConfirmInterrupt,
    StopNow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GateState {
    Idle,
    Tentative(u64, u64, Option<u64>),
    Confirmed,
}

#[derive(Debug, Clone)]
pub struct AdaptiveBargeInGate {
    config: AdaptiveBargeInConfig,
    state: GateState,
}

impl Default for AdaptiveBargeInGate {
    fn default() -> Self {
        Self::new(AdaptiveBargeInConfig::default())
    }
}

impl AdaptiveBargeInGate {
    pub const fn new(config: AdaptiveBargeInConfig) -> Self {
        Self {
            config,
            state: GateState::Idle,
        }
    }
    pub const fn is_tentatively_paused(&self) -> bool {
        matches!(self.state, GateState::Tentative(..))
    }
    pub const fn is_confirmed(&self) -> bool {
        matches!(self.state, GateState::Confirmed)
    }
    pub fn reset(&mut self) {
        self.state = GateState::Idle;
    }

    pub fn on_partial_transcript(&mut self, partial_text: &str) -> BargeInAction {
        let t = partial_text.trim();
        if self.state == GateState::Confirmed || t.is_empty() {
            return BargeInAction::None;
        }
        let act = if is_stop_phrase(t) {
            BargeInAction::StopNow
        } else if substantive_word_count(t) >= self.config.min_words.max(1) {
            BargeInAction::ConfirmInterrupt
        } else {
            return BargeInAction::None;
        };
        self.state = GateState::Confirmed;
        act
    }

    pub fn on_audio_frame(
        &mut self,
        speech: bool,
        ts: u64,
        frame_ms: u64,
        text: &str,
    ) -> BargeInAction {
        if self.state == GateState::Confirmed {
            return BargeInAction::None;
        }
        let lex = self.on_partial_transcript(text);
        if lex != BargeInAction::None {
            return lex;
        }
        let dur = frame_ms.max(1);
        match self.state {
            GateState::Confirmed => BargeInAction::None,
            GateState::Idle if !speech => BargeInAction::None,
            GateState::Idle => self.advance_speech(ts, dur, BargeInAction::PauseTtsTentative),
            GateState::Tentative(onset, mut run, ended) if speech => {
                if ended.is_some_and(|e| ts.saturating_sub(e) > MAX_PLOSIVE_GAP_MS) {
                    run = 0;
                }
                self.advance_speech(onset, run.saturating_add(dur), BargeInAction::None)
            }
            GateState::Tentative(onset, run, ended) => {
                let (end, e) = (ts.saturating_add(dur), ended.unwrap_or(ts));
                let min_q = MIN_RESUME_QUIET_MS.min(self.config.false_interrupt_window_ms);
                if end.saturating_sub(onset) >= self.config.false_interrupt_window_ms
                    && end.saturating_sub(e) >= min_q
                {
                    let res = text.trim().is_empty() || is_passive_backchannel(text);
                    self.state = if res {
                        GateState::Idle
                    } else {
                        GateState::Confirmed
                    };
                    return if res {
                        BargeInAction::ResumeTtsFalseInterrupt
                    } else {
                        BargeInAction::ConfirmInterrupt
                    };
                }
                self.state = GateState::Tentative(onset, run, Some(e));
                BargeInAction::None
            }
        }
    }

    fn advance_speech(&mut self, onset: u64, run: u64, pending: BargeInAction) -> BargeInAction {
        if run >= self.config.min_speech_ms {
            self.state = GateState::Confirmed;
            BargeInAction::ConfirmInterrupt
        } else {
            self.state = GateState::Tentative(onset, run, None);
            pending
        }
    }
}
