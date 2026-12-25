//! In-flight private scratchpad capture for `ToolOnly` Chief of Staff runs (`#4668` / `#4672`).

use std::collections::HashSet;
use std::time::Duration;

use orbyn_contracts::{AgUiEvent, ChiefInternalTextEvent};
use tokio::time::Instant;

use crate::crew::TELL_USER_TOOL;

pub(crate) const SCRATCHPAD_FLUSH_INTERVAL: Duration = Duration::from_millis(250);
pub(crate) const SCRATCHPAD_FLUSH_BYTES: usize = 2 * 1024;
pub(crate) const SCRATCHPAD_RUN_MAX_BYTES: usize = 256 * 1024;
const FALLBACK_BUFFER_MAX_BYTES: usize = 128 * 1024;

pub(crate) fn is_tell_user_tool_name(tool_call_name: &str) -> bool {
    let name = tool_call_name.trim();
    if name == TELL_USER_TOOL {
        return true;
    }
    name.strip_suffix(TELL_USER_TOOL).is_some_and(|p| {
        p.ends_with("__") || p.ends_with('/') || p.ends_with('.') || p.ends_with(':')
    })
}

pub(crate) enum ScratchpadIntercept {
    NotIntercepted,
    Intercepted(Vec<AgUiEvent>),
}

#[derive(Default)]
struct OpenInternalMessage {
    internal_message_id: String,
    buffered: String,
    next_seq_chunk: u32,
    first_buffered_at: Option<Instant>,
    emitted_any: bool,
}

fn utf8_prefix(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Captures raw engine assistant prose during a `ToolOnly` Chief turn without writing `TextMessage*`.
#[derive(Default)]
pub(crate) struct ChiefScratchpad {
    run_id: String,
    user_messages: HashSet<String>,
    open: Option<OpenInternalMessage>,
    total_stored_bytes: usize,
    cap_reached: bool,
    truncated_emitted: bool,
    last_post_tool_internal_text: String,
    last_fallback_message_id: Option<String>,
    fallback_truncated: bool,
}

impl ChiefScratchpad {
    pub(crate) fn new(run_id: String) -> Self {
        Self {
            run_id,
            ..Self::default()
        }
    }

    /// Next deadline at which buffered scratchpad text should flush, if any is pending.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.open
            .as_ref()
            .filter(|open| !open.buffered.is_empty())
            .and_then(|open| open.first_buffered_at)
            .map(|first| first + SCRATCHPAD_FLUSH_INTERVAL)
    }

    pub(crate) fn flush_pending(&mut self) -> Vec<AgUiEvent> {
        let mut out = Vec::new();
        if self.open.as_ref().is_some_and(|o| !o.buffered.is_empty()) {
            self.emit_open(false, self.cap_reached.then_some(true), &mut out);
        }
        out
    }

    /// Flushes buffered scratchpad ahead of a tool call and clears post-tool fallback text
    /// whenever any non-`crew_tell_user` tool starts during this turn.
    pub(crate) fn on_tool_call_start(
        &mut self,
        tool_call_name: &str,
        own_turn: bool,
    ) -> Vec<AgUiEvent> {
        let out = self.flush_pending();
        if own_turn && !is_tell_user_tool_name(tool_call_name) {
            self.last_post_tool_internal_text.clear();
            self.last_fallback_message_id = None;
            self.fallback_truncated = false;
        }
        out
    }

    pub(crate) fn intercept(
        &mut self,
        event: &AgUiEvent,
        own_turn: bool,
        now: Instant,
    ) -> ScratchpadIntercept {
        let mut out = Vec::new();
        match event {
            AgUiEvent::TextMessageStart { message_id, role } => {
                if role == "user" {
                    self.user_messages.insert(message_id.clone());
                    return ScratchpadIntercept::NotIntercepted;
                }
                self.switch_open(message_id, &mut out);
            }
            AgUiEvent::TextMessageContent { message_id, delta } => {
                if self.user_messages.contains(message_id) {
                    return ScratchpadIntercept::NotIntercepted;
                }
                self.switch_open(message_id, &mut out);
                if own_turn {
                    self.record_post_tool_fallback(message_id, delta);
                }
                self.push_delta(delta, now, &mut out);
            }
            AgUiEvent::TextMessageEnd { message_id } => {
                if self.user_messages.remove(message_id) {
                    return ScratchpadIntercept::NotIntercepted;
                }
                if self
                    .open
                    .as_ref()
                    .is_some_and(|o| o.internal_message_id == *message_id)
                {
                    self.close_open(&mut out);
                }
            }
            _ => return ScratchpadIntercept::NotIntercepted,
        }
        ScratchpadIntercept::Intercepted(out)
    }

    /// Closes any open internal message at run end and returns `(final_events, post_tool_text)`.
    pub(crate) fn finish(mut self) -> (Vec<AgUiEvent>, String) {
        let mut out = Vec::new();
        self.close_open(&mut out);
        (out, self.last_post_tool_internal_text)
    }

    fn switch_open(&mut self, message_id: &str, out: &mut Vec<AgUiEvent>) {
        if !self
            .open
            .as_ref()
            .is_some_and(|o| o.internal_message_id == message_id)
        {
            self.close_open(out);
            self.open = Some(OpenInternalMessage {
                internal_message_id: message_id.to_owned(),
                ..Default::default()
            });
        }
    }

    fn close_open(&mut self, out: &mut Vec<AgUiEvent>) {
        if self
            .open
            .as_ref()
            .is_some_and(|o| !o.buffered.is_empty() || o.emitted_any)
        {
            self.emit_open(true, self.cap_reached.then_some(true), out);
        }
        self.open = None;
    }

    fn push_delta(&mut self, delta: &str, now: Instant, out: &mut Vec<AgUiEvent>) {
        if delta.is_empty() || self.cap_reached {
            return;
        }
        let Some(buffered_len) = self.open.as_ref().map(|o| o.buffered.len()) else {
            return;
        };
        let used = self.total_stored_bytes.saturating_add(buffered_len);
        let remaining = SCRATCHPAD_RUN_MAX_BYTES.saturating_sub(used);
        if delta.len() <= remaining {
            let open = self.open.as_mut().unwrap();
            open.first_buffered_at.get_or_insert(now);
            open.buffered.push_str(delta);
            if open.buffered.len() >= SCRATCHPAD_FLUSH_BYTES {
                self.emit_open(false, None, out);
            }
            return;
        }
        if remaining > 0 {
            let kept = utf8_prefix(delta, remaining);
            self.open.as_mut().unwrap().buffered.push_str(kept);
        }
        self.cap_reached = true;
        if !self.truncated_emitted {
            self.truncated_emitted = true;
            self.emit_open(false, Some(true), out);
        }
    }

    fn emit_open(&mut self, done: bool, truncated: Option<bool>, out: &mut Vec<AgUiEvent>) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        let text = std::mem::take(&mut open.buffered);
        open.first_buffered_at = None;
        self.total_stored_bytes = self.total_stored_bytes.saturating_add(text.len());
        let seq_chunk = open.next_seq_chunk;
        open.next_seq_chunk = open.next_seq_chunk.saturating_add(1);
        open.emitted_any = true;
        out.push(
            ChiefInternalTextEvent {
                run_id: self.run_id.clone(),
                internal_message_id: open.internal_message_id.clone(),
                seq_chunk,
                text,
                done,
                truncated,
            }
            .into_event(),
        );
    }

    fn record_post_tool_fallback(&mut self, message_id: &str, delta: &str) {
        if delta.is_empty() || self.fallback_truncated {
            return;
        }
        let rem = FALLBACK_BUFFER_MAX_BYTES.saturating_sub(self.last_post_tool_internal_text.len());
        if rem == 0 {
            self.fallback_truncated = true;
            return;
        }
        if self
            .last_fallback_message_id
            .as_deref()
            .is_some_and(|prev| prev != message_id)
            && !self.last_post_tool_internal_text.trim().is_empty()
        {
            if rem < 2 {
                self.fallback_truncated = true;
                return;
            }
            self.last_post_tool_internal_text.push_str("\n\n");
        }
        let rem = FALLBACK_BUFFER_MAX_BYTES.saturating_sub(self.last_post_tool_internal_text.len());
        if delta.len() <= rem {
            self.last_post_tool_internal_text.push_str(delta);
        } else {
            self.last_post_tool_internal_text
                .push_str(utf8_prefix(delta, rem));
            self.fallback_truncated = true;
        }
        self.last_fallback_message_id = Some(message_id.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{AgUiEvent, CHIEF_INTERNAL_TEXT_EVENT};

    use super::*;

    fn has_truncated(evs: &[AgUiEvent]) -> bool {
        evs.iter().any(|ev| {
            matches!(ev, AgUiEvent::Custom { name, value }
                if name == CHIEF_INTERNAL_TEXT_EVENT && value["truncated"] == true)
        })
    }

    fn feed(sp: &mut ChiefScratchpad, id: &str, chunks: &[String], now: Instant) -> Vec<AgUiEvent> {
        let mut evs = Vec::new();
        for c in chunks {
            let ev = AgUiEvent::TextMessageContent {
                message_id: id.into(),
                delta: c.clone(),
            };
            let ScratchpadIntercept::Intercepted(out) = sp.intercept(&ev, true, now) else {
                panic!("expected intercepted");
            };
            evs.extend(out);
        }
        evs
    }

    #[test]
    fn scratchpad_unit_batching_256k_cap_user_echo_and_post_tool_reset() {
        for ok in [
            "crew_tell_user",
            "mcp__orbyn_engineering__crew_tell_user",
            "tools.orbyn_engineering.crew_tell_user",
        ] {
            assert!(is_tell_user_tool_name(ok), "{ok}");
        }
        assert!(!is_tell_user_tool_name("my_crew_tell_user") && !is_tell_user_tool_name("Read"));

        let (mut sp, now) = (ChiefScratchpad::new("r1".into()), Instant::now());
        for ev in [
            AgUiEvent::TextMessageStart {
                message_id: "u1".into(),
                role: "user".into(),
            },
            AgUiEvent::TextMessageContent {
                message_id: "u1".into(),
                delta: "hi".into(),
            },
            AgUiEvent::TextMessageEnd {
                message_id: "u1".into(),
            },
        ] {
            assert!(matches!(
                sp.intercept(&ev, true, now),
                ScratchpadIntercept::NotIntercepted
            ));
        }

        let f1 = feed(
            &mut sp,
            "m1",
            &["a".repeat(SCRATCHPAD_FLUSH_BYTES + 10)],
            now,
        );
        assert_eq!(f1.len(), 1);
        let _ = sp.on_tool_call_start("Read", true);
        let mut capped = feed(&mut sp, "m2", &["b".repeat(SCRATCHPAD_RUN_MAX_BYTES)], now);
        let (tail, post_tool) = sp.finish();
        capped.extend(tail);
        assert!(has_truncated(&capped) && post_tool.starts_with('b') && !post_tool.contains('a'));

        // M2: straddling 4-byte UTF-8 char at fallback & scratchpad caps blocks post-cap ASCII.
        let mut sp2 = ChiefScratchpad::new("r2".into());
        let gap = SCRATCHPAD_RUN_MAX_BYTES - FALLBACK_BUFFER_MAX_BYTES - 5;
        let chunks = [
            "a".repeat(FALLBACK_BUFFER_MAX_BYTES - 2),
            "😀".into(),
            "x".into(),
            "b".repeat(gap),
            "😀".into(),
            "z".into(),
        ];
        let mut evs = feed(&mut sp2, "m", &chunks, now);
        let (tail2, fb2) = sp2.finish();
        evs.extend(tail2);
        assert!(has_truncated(&evs) && !fb2.contains('x') && !fb2.contains('z'));
        assert!(evs.iter().all(|ev| match ev {
            AgUiEvent::Custom { value, .. } => !value["text"].as_str().unwrap_or("").contains('z'),
            _ => true,
        }));
    }
}
