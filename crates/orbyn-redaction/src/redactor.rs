//! The compiled detectors and what they do to text. Crew's set is fixed; the other surfaces
//! build theirs from the settings (see `settings`).

use std::collections::BTreeSet;
use std::sync::OnceLock;

use orbyn_contracts::PatternScope;
use regex::Regex;
use serde_json::Value;

use super::builtin::BUILTINS;
use super::custom;

/// The class a person's own pattern reports.
const CUSTOM_CLASS: &str = "custom pattern";

#[derive(Clone)]
struct Detector {
    label: String,
    class: &'static str,
    regex: Regex,
    /// Looks only at the value of `NAME=value` assignments.
    env_only: bool,
}

/// A stretch of text to hide, in bytes, and the detector that found it (its label is `label`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    detector: usize,
}

/// One person's pattern, ready to compile.
pub struct Custom<'a> {
    pub name: &'a str,
    pub regex: Regex,
    pub applies_to: PatternScope,
}

#[derive(Default)]
pub struct Redactor {
    detectors: Vec<Detector>,
    /// Says in one pass which detectors can match, so the ones that cannot skip their own pass.
    prefilter: super::prefilter::Prefilter,
}

/// The start of what `Redactor::labelled` writes in place of a hidden value.
const MARKER: &str = "[hidden: ";

/// `text` cut to at most `max` characters, without leaving a piece of a value behind. A cut that
/// lands inside a `[hidden: ...]` marker drops the marker; one that lands inside a run of
/// non-space characters drops that run's head, because a pattern that no longer matches the
/// shortened run would show the front of a secret. Hide values first, then cut.
pub fn cut_safely(text: &str, max: usize) -> String {
    let Some((at, _)) = text.char_indices().nth(max) else {
        return text.to_owned();
    };
    let mut head = &text[..at];
    if let Some(open) = head
        .rfind(MARKER)
        .filter(|open| !head[*open..].contains(']'))
    {
        head = &head[..open];
    }
    let inside_run = !head.ends_with(char::is_whitespace)
        && text[head.len()..].starts_with(|c: char| !c.is_whitespace());
    if inside_run {
        head = &head[..head.rfind(char::is_whitespace).map_or(0, |at| {
            at + head[at..].chars().next().map_or(0, char::len_utf8)
        })];
    }
    head.trim_end().to_owned()
}

fn assignments() -> &'static Regex {
    static VALUES: OnceLock<Regex> = OnceLock::new();
    VALUES.get_or_init(|| {
        Regex::new(r#"\b[A-Za-z_][A-Za-z0-9_]*=("[^"\n]*"|'[^'\n]*'|\S+)"#)
            .expect("a fixed pattern")
    })
}

impl Redactor {
    /// Crew's set: every recognised format, whatever the settings say. The ledger and every Crew
    /// object use this and nothing else, so no setting can let a secret into them.
    pub fn locked() -> &'static Redactor {
        static LOCKED: OnceLock<Redactor> = OnceLock::new();
        LOCKED.get_or_init(|| Redactor::with(&BTreeSet::new(), Vec::new()))
    }

    /// The recognised formats not in `off`, then the person's patterns.
    pub fn with(off: &BTreeSet<String>, patterns: Vec<Custom<'_>>) -> Redactor {
        let mut detectors = Vec::new();
        for builtin in BUILTINS.iter().filter(|b| !off.contains(b.id)) {
            for source in builtin.patterns {
                detectors.push(Detector {
                    label: builtin.label.to_owned(),
                    class: builtin.class,
                    regex: Regex::new(source).expect("a fixed pattern"),
                    env_only: false,
                });
            }
        }
        for pattern in patterns {
            detectors.push(Detector {
                label: pattern.name.to_owned(),
                class: CUSTOM_CLASS,
                regex: pattern.regex,
                env_only: pattern.applies_to == PatternScope::EnvironmentValues,
            });
        }
        // The same patterns, in one set, so a text costs one pass before the detectors that can
        // match it run. A pattern too big for the set keeps its own pass (see `prefilter`).
        let prefilter = super::prefilter::Prefilter::new(
            detectors
                .iter()
                .enumerate()
                .map(|(at, detector)| (at, detector.regex.as_str(), detector.env_only)),
        );
        Redactor {
            detectors,
            prefilter,
        }
    }

    /// Only the given patterns, no recognised format: to try one pattern on its own.
    pub fn only(patterns: Vec<Custom<'_>>) -> Redactor {
        let every: BTreeSet<String> = BUILTINS.iter().map(|b| b.id.to_owned()).collect();
        Redactor::with(&every, patterns)
    }

    /// Nothing is hidden by this set.
    pub fn is_empty(&self) -> bool {
        self.detectors.is_empty()
    }

    /// The same set with no one-pass filter: every detector runs its own pass. A test uses it to
    /// prove the filter changes no output.
    #[cfg(test)]
    pub(crate) fn unfiltered(&self) -> Redactor {
        Redactor {
            detectors: self.detectors.clone(),
            prefilter: self.prefilter.uncompiled(),
        }
    }

    /// The one-pass filter, for the tests that prove it changes no output.
    #[cfg(test)]
    pub(crate) fn prefilter(&self) -> &super::prefilter::Prefilter {
        &self.prefilter
    }

    /// The class of the first detector that matches `text`, if any. Never the match.
    pub fn class_of(&self, text: &str) -> Option<&'static str> {
        self.detectors
            .iter()
            .filter(|detector| !detector.env_only)
            .find(|detector| detector.regex.is_match(text))
            .map(|detector| detector.class)
    }

    /// The name of what matched.
    pub fn label(&self, span: &Span) -> &str {
        &self.detectors[span.detector].label
    }

    /// Looks for matches that start in `start..end` of `text`, reading `text[..end]` so what lies
    /// before the window is seen (a `\b` at its first byte is judged against the byte before it).
    /// `touch` takes the earliest start of a match that runs to `end`: it may go on in the next window.
    fn scan(
        &self,
        text: &str,
        start: usize,
        end: usize,
        more: bool,
        found: &mut Vec<Span>,
        touch: &mut Option<usize>,
    ) {
        let hay = &text[..end];
        let mark_touch = |touch: &mut Option<usize>, from: usize| {
            *touch = Some(touch.map_or(from, |at| at.min(from)));
        };
        let keep = |found: &mut Vec<Span>,
                    touch: &mut Option<usize>,
                    index: usize,
                    from: usize,
                    to: usize| {
            if to > from {
                found.push(Span {
                    start: from,
                    end: to,
                    detector: index,
                });
                if more && to == end {
                    mark_touch(touch, from);
                }
            }
        };
        // The values of the assignments once, for every pattern that reads only a value: the
        // assignment pattern used to run again for each of them.
        if self.prefilter.reads_values() {
            // An assignment sits on one line: read from the line that holds `start`.
            let line = hay[..start].rfind('\n').map_or(0, |at| at + 1);
            for values in assignments().captures_iter(&hay[line..]) {
                let Some(value) = values.get(1) else { continue };
                let base = line + value.start();
                if more && base + value.len() == end {
                    let assign_start = line + values.get(0).map_or(0, |m| m.start());
                    mark_touch(touch, assign_start);
                    continue;
                }
                for index in self.prefilter.values(value.as_str()) {
                    for hit in self.detectors[index].regex.find_iter(value.as_str()) {
                        keep(found, touch, index, base + hit.start(), base + hit.end());
                    }
                }
            }
        }
        // The text itself: the set names in one pass the detectors that can match it, and only
        // those run their own pass. The rest would find nothing.
        for index in self.prefilter.anywhere(hay) {
            let mut at = start;
            while at <= hay.len() {
                let Some(hit) = self.detectors[index].regex.find_at(hay, at) else {
                    break;
                };
                if more && hit.end() == end {
                    match self.detectors[index].regex.find_at(text, hit.start()) {
                        Some(real) if real.start() == hit.start() => {
                            keep(found, touch, index, hit.start(), hit.end());
                        }
                        Some(real) if real.start() <= hay.len() => {
                            at = real.start();
                            continue;
                        }
                        _ => break,
                    }
                } else {
                    keep(found, touch, index, hit.start(), hit.end());
                }
                at = if hit.end() > hit.start() {
                    hit.end()
                } else {
                    hay[hit.end()..]
                        .chars()
                        .next()
                        .map_or(hay.len() + 1, |c| hit.end() + c.len_utf8())
                };
            }
        }
    }

    /// The stretches to hide: empty matches dropped, overlaps merged under the lowest-numbered
    /// detector that found them. The detector index is the last key because the passes no longer
    /// run in detector order: the assignment pass runs first, so without it a value found by two
    /// detectors could take the later detector's label (`custom`'s name over a format's).
    ///
    /// Text over `MAX_APPLY_BYTES` is read in windows of that size, each seeing the text before it.
    /// The next window starts `WINDOW_OVERLAP` (64 KiB) before the end of the last, or at the start
    /// of a match that ran to the end, whichever is earlier. So a match is found whole when it is at
    /// most 64 KiB long, or when it is one run (`{20,}`, `\S*`) that carries on from where it began.
    /// A match that needs both ends of a block longer than 64 KiB is not found: the built-in private
    /// key pattern reads at most 8 KiB between its markers for that reason.
    pub fn spans(&self, text: &str) -> Vec<Span> {
        let mut found: Vec<Span> = Vec::new();
        let mut start = 0;
        loop {
            let mut end = (start + custom::MAX_APPLY_BYTES).min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            let more = end < text.len();
            let mut touch = None;
            self.scan(text, start, end, more, &mut found, &mut touch);
            if !more {
                break;
            }
            let mut next = touch.unwrap_or(end).min(end - custom::WINDOW_OVERLAP);
            while !text.is_char_boundary(next) {
                next += 1;
            }
            // A match as long as the window itself is cut here; its rest is found from this point on.
            start = if next > start { next } else { end };
        }
        // Detector order decides a tie, as it did when every pass ran in detector order: the
        // assignment pass now runs first, so the order the spans were pushed in would not.
        found.sort_by(|a, b| {
            a.start
                .cmp(&b.start)
                .then(b.end.cmp(&a.end))
                .then(a.detector.cmp(&b.detector))
        });
        let mut merged: Vec<Span> = Vec::new();
        for span in found {
            match merged.last_mut() {
                Some(last) if span.start < last.end => last.end = last.end.max(span.end),
                _ => merged.push(span),
            }
        }
        merged
    }

    fn replace_spans(
        &self,
        text: &str,
        mut mask: impl FnMut(&Self, &Span, &str) -> String,
    ) -> String {
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for span in self.spans(text) {
            out.push_str(&text[at..span.start]);
            out.push_str(&mask(self, &span, &text[span.start..span.end]));
            at = span.end;
        }
        out.push_str(&text[at..]);
        out
    }

    /// What an agent reads: each hidden value becomes `[hidden: <label>]`.
    pub fn labelled(&self, text: &str) -> String {
        self.replace_spans(text, |me, span, _| format!("[hidden: {}]", me.label(span)))
    }

    /// What a terminal block shows: one dot per hidden character.
    pub fn dotted(&self, text: &str) -> String {
        self.replace_spans(text, |_, _, hidden| "•".repeat(hidden.chars().count()))
    }

    /// A stored JSON value as a person reads it: every string value and every object key has the
    /// set's patterns hidden, so a secret carried in either is not shown. A key has no room for a
    /// marker of its own, so it becomes the same `[hidden: <label>]` text a value does. Other
    /// scalars (numbers, booleans, null) are shown as they are.
    pub fn mask_json(&self, value: &Value) -> Value {
        match value {
            Value::String(text) => Value::String(self.labelled(text)),
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| self.mask_json(item)).collect())
            }
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, item)| (self.labelled(key), self.mask_json(item)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// `text` with each format replaced by `mask`, one format after the other, as Crew has always
    /// done it. Only for the fixed set: it reads every detector as matching anywhere.
    pub fn replace_each(&self, text: &str, mask: &str) -> String {
        self.detectors
            .iter()
            .filter(|detector| !detector.env_only)
            .fold(text.to_owned(), |text, detector| {
                detector.regex.replace_all(&text, mask).into_owned()
            })
    }

    /// How many characters of `lines` this set hides, and how many there are. Lines and line
    /// lengths beyond the limits are cut, not skipped.
    pub fn chars_hidden(&self, lines: &[String]) -> (usize, usize) {
        let mut hidden = 0;
        let mut total = 0;
        for line in lines.iter().take(custom::MAX_CONTEXT_LINES) {
            let line: String = line.chars().take(custom::MAX_LINE_CHARS).collect();
            total += line.chars().count();
            hidden += self
                .spans(&line)
                .iter()
                .map(|span| line[span.start..span.end].chars().count())
                .sum::<usize>();
        }
        (hidden, total)
    }

    /// Byte ranges of sensitive spans in `text`.
    pub fn span_ranges(&self, text: &str) -> Vec<std::ops::Range<usize>> {
        self.spans(text)
            .into_iter()
            .map(|span| span.start..span.end)
            .collect()
    }
}

/// Counts secret values hidden in a stored JSON value: `[redacted]` markers placed on write, any
/// remaining recognised format or person pattern match, or a whole-row `withheld` placeholder.
pub fn count_hidden_in_value(value: &Value, person: &Redactor) -> u32 {
    fn count_inner(value: &Value, person: &Redactor) -> usize {
        match value {
            Value::String(text) => {
                let stored = text.matches("[redacted]").count();
                let without_marker = text.replace("[redacted]", " ");
                let locked = Redactor::locked();
                let locked_hits = locked.spans(&without_marker).len();
                let after_locked = locked.labelled(&without_marker);
                let person_hits = person.spans(&after_locked).len();
                stored + locked_hits + person_hits
            }
            Value::Array(items) => items.iter().map(|item| count_inner(item, person)).sum(),
            Value::Object(map) => map
                .iter()
                .map(|(key, item)| {
                    count_inner(&Value::String(key.clone()), person) + count_inner(item, person)
                })
                .sum(),
            _ => 0,
        }
    }
    let total = count_inner(value, person);
    let final_total = if total == 0 && value.get("withheld").is_some() {
        1
    } else {
        total
    };
    u32::try_from(final_total).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod anchor_chunk_tests {
    use super::*;
    use orbyn_contracts::PatternScope;

    #[test]
    fn end_of_text_anchors_do_not_falsely_match_at_chunk_boundary() {
        let mut text = "a".repeat(custom::MAX_APPLY_BYTES - "secret".len());
        text.push_str("secret");
        text.push_str("trailing");

        for pat in [r"secret$", r"secret\z", r"secret.{0,3}\z"] {
            let redactor = Redactor::only(vec![Custom {
                name: "anchored",
                regex: Regex::new(pat).unwrap(),
                applies_to: PatternScope::Anywhere,
            }]);
            assert!(
                redactor.spans(&text).is_empty(),
                "pattern {pat} must not match at intermediate chunk boundary"
            );
        }

        let mut ws_text = "a".repeat(custom::MAX_APPLY_BYTES - "secret ".len());
        ws_text.push_str("secret ");
        ws_text.push_str("\n   trailing");
        let ws_redactor = Redactor::only(vec![Custom {
            name: "ws-anchored",
            regex: Regex::new(r"secret\s*$").unwrap(),
            applies_to: PatternScope::Anywhere,
        }]);
        assert!(
            ws_redactor.spans(&ws_text).is_empty(),
            "pattern secret\\s*$ must not match across synthetic chunk EOF"
        );

        let mut quant_text = "a".repeat(custom::MAX_APPLY_BYTES - "secret".len());
        quant_text.push_str("secret");
        quant_text.push_str("xyz1234");
        let quant_redactor = Redactor::only(vec![Custom {
            name: "quant-anchored",
            regex: Regex::new(r"secret[a-z]*$").unwrap(),
            applies_to: PatternScope::Anywhere,
        }]);
        assert!(
            quant_redactor.spans(&quant_text).is_empty(),
            "pattern secret[a-z]*$ must not match at intermediate chunk boundary"
        );

        // Real end-of-text match after the chunk boundary still matches.
        let end_redactor = Redactor::only(vec![Custom {
            name: "end",
            regex: Regex::new(r"trailing$").unwrap(),
            applies_to: PatternScope::Anywhere,
        }]);
        assert_eq!(end_redactor.spans(&text).len(), 1);
    }
}
