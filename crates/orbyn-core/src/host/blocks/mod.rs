//! Command blocks over a terminal: the OSC 133/633 parser, the text cleaner and
//! the bounded in-memory store the terminal routes read (docs/command-blocks.md).

use std::ops::Range;
use std::sync::Arc;

use crate::error::Result;

mod parser;
mod store;
mod text;

/// Redaction interface used by terminal command blocks (implemented by `crate::redaction::Redactor`).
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
