//! Tier 1 zero-dependency semantic end-of-turn detector combining linguistic cues,
//! eagerness presets, and recent vocal energy trail-off.

use crate::live::LiveTurnEagerness;
use crate::vad::{
    TURN_END_SILENCE_DEFAULT_MS, TURN_END_SILENCE_MAX_MS, TURN_END_SILENCE_MIN_MS,
    clamp_turn_end_silence_ms,
};

use super::{TurnContext, TurnDecision, TurnDetector};

const FILLERS: &str = "um|uh|umm|uhh|er|erm|hmm|hmmm|well|actually|basically|wait";
const CONJUNCTIONS: &str = "and|or|but|so|because|since|while|although|though|if|whether|that|which|then|nor|unless|until|whereas|however|also|plus|otherwise";
const PREPOSITIONS_AND_DETS: &str = "about|in|on|for|with|to|of|from|at|into|onto|over|under|between|through|during|before|after|without|within|against|toward|towards|across|behind|near|regarding|concerning|like|as|wanna|gonna|gotta|a|an|the|my|your|our|their|his|her|its|some|every|each";
const TWO_WORD_TAILS: &str = "thinking about|talking about|looking at|looking for|trying to|want to|going to|need to|have to|got to|working on|waiting for|planning to|supposed to|used to|about to|how to|what to|where to|kind of|sort of|instead of|because of|out of|in the|on the|at the|to the|for the|with the|from the|of the";
const STARTER_FRAGMENTS: &str = "oh|oh so|so|hey|hey orbyn|ok so|okay so|alright so|right so|i|i'm|i am|i think|i want|i need|i was|i would|i'd|i'll|i have|i've|i just|we|we're|we should|we need|we can|we have|let me|let's|let us|can you|could you|would you|will you|do you|did you|are you|should we|could we|can we|what about|how about|what if|what is|where is|why is|when is|who is|please|just|maybe|probably|there is|there's|it is|it's|this is|that is|that's";
const COMPLETE_BEFORE_THAT: &str = "do|did|does|fix|fixed|run|check|ship|merge|cancel|stop|delete|revert|close|open|send|try|test|build|deploy|explain|summarize|repeat|skip|ignore|like|about|for|with|of|on|at|into|is|was|got|want|need";
const COMPLETE_BEFORE_SO: &str = "think|guess|hope|suppose|believe|not";

fn in_list(list: &str, needle: &str) -> bool {
    list.split('|').any(|entry| entry == needle)
}

// A recognizer may punctuate a pause even when a request still lacks its object.
// Match the whole request prefix so "What did you find?" stays a complete question.
pub(super) fn missing_request_object(text: &str) -> bool {
    let mut words = text
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty());
    let Some(modal) = words.next() else {
        return false;
    };
    if !["can", "could", "would", "will"]
        .iter()
        .any(|m| modal.eq_ignore_ascii_case(m))
        || !words.next().is_some_and(|w| w.eq_ignore_ascii_case("you"))
    {
        return false;
    }
    let verb = match words.next() {
        Some(w) if w.eq_ignore_ascii_case("please") => words.next(),
        other => other,
    };
    words.next().is_none()
        && verb.is_some_and(|w| {
            [
                "find",
                "locate",
                "identify",
                "compare",
                "show",
                "explain",
                "summarize",
            ]
            .iter()
            .any(|v| w.eq_ignore_ascii_case(v))
        })
}

#[derive(Debug, Default, Clone, Copy)]
pub struct HeuristicTurnDetector;

impl HeuristicTurnDetector {
    pub const fn new() -> Self {
        Self
    }
    pub fn base_target_ms(base_silence_ms: u32, eagerness: LiveTurnEagerness) -> u32 {
        let base = if base_silence_ms == 0 {
            TURN_END_SILENCE_DEFAULT_MS
        } else {
            clamp_turn_end_silence_ms(base_silence_ms)
        };
        let scaled = match eagerness {
            LiveTurnEagerness::High => base.saturating_mul(500) / TURN_END_SILENCE_DEFAULT_MS,
            LiveTurnEagerness::Auto | LiveTurnEagerness::Medium => base,
            LiveTurnEagerness::Low => base.saturating_mul(950) / TURN_END_SILENCE_DEFAULT_MS,
        };
        scaled.clamp(TURN_END_SILENCE_MIN_MS, TURN_END_SILENCE_MAX_MS)
    }
    fn semantic_wait_ms(target_ms: u32, eagerness: LiveTurnEagerness, unfinished: bool) -> u32 {
        let base = match eagerness {
            LiveTurnEagerness::High => 1_850 + u32::from(unfinished) * 100,
            LiveTurnEagerness::Auto | LiveTurnEagerness::Medium => {
                2_050 + u32::from(unfinished) * 150
            }
            LiveTurnEagerness::Low => 2_350 + u32::from(unfinished) * 100,
        };
        base.max(target_ms).min(TURN_END_SILENCE_MAX_MS)
    }
}

impl TurnDetector for HeuristicTurnDetector {
    fn evaluate(&self, ctx: &TurnContext<'_>) -> TurnDecision {
        let target = Self::base_target_ms(ctx.base_silence_ms, ctx.eagerness);
        let trimmed = ctx.transcript.trim();
        let sem = |unf| {
            commit_or(
                ctx.silence_ms,
                Self::semantic_wait_ms(target, ctx.eagerness, unf),
                unf,
            )
        };
        if trimmed.is_empty() {
            return commit_or(ctx.silence_ms, target, false);
        }
        if trimmed.ends_with("...")
            || trimmed.ends_with("..")
            || trimmed.ends_with('…')
            || trimmed.ends_with([',', ':', ';', '-', '–', '—', '/', '\\', '(', '[', '{'])
        {
            return sem(true);
        }
        if missing_request_object(trimmed) {
            return sem(true);
        }
        if trimmed.ends_with(['.', '?', '!']) {
            return commit_or(
                ctx.silence_ms,
                adjust_slope(target, ctx.energy_slope, false),
                false,
            );
        }
        let words: Vec<String> = trimmed
            .split_whitespace()
            .filter_map(|raw| {
                let c = raw
                    .trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '\'')
                    .to_ascii_lowercase();
                (!c.is_empty()).then_some(c)
            })
            .collect();
        let Some(last) = words.last().map(String::as_str) else {
            return commit_or(ctx.silence_ms, target, false);
        };
        let prev = words.len().checked_sub(2).map(|i| words[i].as_str());
        if prev.is_some_and(|p| {
            TWO_WORD_TAILS
                .split('|')
                .any(|t| t.split_once(' ') == Some((p, last)))
        }) {
            return sem(false);
        }
        let conj = in_list(CONJUNCTIONS, last)
            && !(last == "that" && prev.is_some_and(|p| in_list(COMPLETE_BEFORE_THAT, p)))
            && !(last == "so" && prev.is_some_and(|p| in_list(COMPLETE_BEFORE_SO, p)));
        if in_list(FILLERS, last)
            || (words.len() <= 3 && in_list(STARTER_FRAGMENTS, &words.join(" ")))
            || conj
        {
            return sem(true);
        }
        if in_list(PREPOSITIONS_AND_DETS, last) {
            return sem(false);
        }
        commit_or(
            ctx.silence_ms,
            adjust_slope(target, ctx.energy_slope, true),
            false,
        )
    }

    fn name(&self) -> &'static str {
        "heuristic_tier1"
    }
}

fn commit_or(silence_ms: u64, wait_ms: u32, unfinished: bool) -> TurnDecision {
    if silence_ms >= u64::from(wait_ms) {
        TurnDecision::Finished
    } else if unfinished {
        TurnDecision::Unfinished { wait_ms }
    } else {
        TurnDecision::HoldOpen { wait_ms }
    }
}

fn adjust_slope(target_ms: u32, slope: f32, allow_rising_hold: bool) -> u32 {
    if !slope.is_finite() {
        return target_ms;
    }
    if slope < -0.15 {
        (target_ms.saturating_mul(90) / 100).clamp(TURN_END_SILENCE_MIN_MS, TURN_END_SILENCE_MAX_MS)
    } else if allow_rising_hold && slope > 0.15 {
        target_ms.saturating_add(180).min(TURN_END_SILENCE_MAX_MS)
    } else {
        target_ms
    }
}
