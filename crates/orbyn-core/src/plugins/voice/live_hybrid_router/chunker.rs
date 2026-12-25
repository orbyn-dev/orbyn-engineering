//! Pure streaming sentence boundary chunker for low-latency spoken TTS replies.

#[derive(Debug, Default, Clone)]
pub(in crate::plugins::voice) struct SentenceChunker(String);

impl SentenceChunker {
    pub(in crate::plugins::voice) fn push_delta(&mut self, delta: &str) -> Vec<String> {
        self.0.push_str(delta);
        let mut out = Vec::new();
        while let Some(at) = find_split(&self.0) {
            let head = self.0[..at]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if !head.is_empty() {
                out.push(head);
            }
            self.0.drain(..at);
            let ws = self.0.bytes().take_while(u8::is_ascii_whitespace).count();
            self.0.drain(..ws);
        }
        out
    }

    pub(in crate::plugins::voice) fn flush(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.0)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        (!rest.is_empty()).then_some(rest)
    }
}

fn find_split(buf: &str) -> Option<usize> {
    let mut it = buf.char_indices().peekable();
    while let Some((idx, ch)) = it.next() {
        let end = idx + ch.len_utf8();
        if (ch == '\n' && !buf[..idx].trim().is_empty())
            || (matches!(ch, '。' | '！' | '？') && !buf[..end].trim().is_empty())
        {
            return Some(end);
        }
        if !matches!(ch, '.' | '!' | '?') {
            continue;
        }
        let (mut p_end, mut non_dot) = (end, ch != '.');
        while let Some(&(_, n)) = it.peek() {
            if !matches!(n, '.' | '!' | '?' | '"' | '\'' | ')' | ']') {
                break;
            }
            non_dot |= matches!(n, '!' | '?');
            it.next();
            p_end += n.len_utf8();
        }
        if !it.peek().is_some_and(|&(_, n)| n.is_whitespace()) {
            continue;
        }
        let cand = buf[..p_end].trim();
        let defer = !non_dot
            && cand
                .trim_end_matches(['"', '\'', ')', ']'])
                .strip_suffix('.')
                .is_some_and(|b| {
                    let last = b
                        .split_whitespace()
                        .last()
                        .unwrap_or("")
                        .trim_start_matches(['(', '[', '"', '\'']);
                    last.is_empty()
                        || (last.chars().all(|c| c.is_ascii_digit()) && cand.chars().count() < 16)
                        || "mr mrs ms dr prof sr jr st vs etc fig no e.g i.e u.s u.k"
                            .split(' ')
                            .any(|a| a.eq_ignore_ascii_case(last))
                        || (last.len() == 1 && last.as_bytes()[0].is_ascii_alphabetic())
                        || cand.chars().count() < 8
                });
        if !cand.is_empty() && !defer {
            return Some(p_end);
        }
    }
    None
}
