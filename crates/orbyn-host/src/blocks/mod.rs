//! Command blocks over a terminal: the OSC 133/633 parser, the text cleaner and
//! the bounded in-memory store the terminal routes read (docs/command-blocks.md).

use std::ops::Range;
use std::sync::Arc;

use orbyn_util::error::Result;

mod parser;
mod store;
mod text;

/// Redaction interface used by terminal command blocks (implemented by `orbyn_core::redaction::Redactor`).
pub trait BlockRedactor: Send + Sync {
    /// Returns `text` with sensitive spans replaced by bullets.
    fn dotted(&self, text: &str) -> String;
    /// Returns byte ranges of sensitive spans in `text`.
    fn span_ranges(&self, text: &str) -> Vec<Range<usize>>;
}

/// Loader producing a live [`BlockRedactor`] for terminal command blocks.
pub type RedactorLoader = Arc<dyn Fn() -> Result<Arc<dyn BlockRedactor>> + Send + Sync>;

pub use store::{
    BlockStore, ClearOutcome, DEFAULT_OUTPUT_BYTES, DEFAULT_PAGE, MAX_BLOCK_BYTES, MAX_BLOCKS,
    MAX_OUTPUT_BYTES, MAX_PAGE, MAX_TOTAL_BYTES, TerminalBlocks, limits,
};

#[cfg(test)]
pub(super) struct NoopRedactor;

#[cfg(test)]
impl BlockRedactor for NoopRedactor {
    fn dotted(&self, text: &str) -> String {
        text.to_owned()
    }

    fn span_ranges(&self, _text: &str) -> Vec<Range<usize>> {
        Vec::new()
    }
}

/// Minimal token redactor for unit tests (`sk-` and `npm_` tokens) so `orbyn-host` stays
/// independent of `orbyn-core::redaction`.
#[cfg(test)]
pub(super) struct TokenRedactor;

#[cfg(test)]
impl BlockRedactor for TokenRedactor {
    fn dotted(&self, text: &str) -> String {
        let ranges = self.span_ranges(text);
        if ranges.is_empty() {
            return text.to_owned();
        }
        let mut out = String::with_capacity(text.len());
        let mut cursor = 0;
        for range in ranges {
            out.push_str(&text[cursor..range.start]);
            out.push_str("\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}");
            cursor = range.end;
        }
        out.push_str(&text[cursor..]);
        out
    }

    fn span_ranges(&self, text: &str) -> Vec<Range<usize>> {
        let bytes = text.as_bytes();
        let mut ranges = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            let prefix_len = if bytes[i..].starts_with(b"sk-") {
                3
            } else if bytes[i..].starts_with(b"npm_") {
                4
            } else {
                i += 1;
                continue;
            };
            let mut end = i + prefix_len;
            while end < bytes.len() && bytes[end].is_ascii_alphanumeric() {
                end += 1;
            }
            if end - (i + prefix_len) >= 20 {
                ranges.push(i..end);
                i = end;
            } else {
                i += prefix_len;
            }
        }
        ranges
    }
}
