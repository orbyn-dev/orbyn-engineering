//! The in-memory store behind a terminal's command blocks: limits, cursors,
//! redacted text and the reader-thread entry points.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use orbyn_contracts::{BlockLimits, BlockList, BlockOutputPage};

use super::parser::BlockParser;
use super::text::TextCleaner;
use super::{BlockRedactor, RedactorLoader};
use orbyn_util::error::{CoreError, Result};

mod cursor;
mod inner;
#[cfg(test)]
mod tests;

use cursor::{
    bad_cursor, cursor_expired, line_count, list_cursor, output_cursor, parse_list_cursor,
    parse_output_cursor, redact,
};
use inner::Inner;

pub(super) type Redactor = dyn BlockRedactor;

/// Blocks one terminal keeps; the oldest is dropped whole.
pub const MAX_BLOCKS: usize = 500;
/// Text one block keeps; its top is dropped and counted.
pub const MAX_BLOCK_BYTES: usize = 1024 * 1024;
/// The longest working directory a block keeps; it is cut after redaction.
pub(super) const MAX_CWD_CHARS: usize = 4096;
/// Text one terminal keeps across its blocks; the oldest blocks are dropped whole.
pub const MAX_TOTAL_BYTES: usize = 8 * 1024 * 1024;
/// One list page.
pub const DEFAULT_PAGE: usize = 50;
/// The most blocks one list answer carries.
pub const MAX_PAGE: usize = 200;
/// One output page.
pub const DEFAULT_OUTPUT_BYTES: usize = 64 * 1024;
/// The most output bytes one answer carries.
pub const MAX_OUTPUT_BYTES: usize = 256 * 1024;

/// The finished blocks and kept output one clear dropped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClearOutcome {
    /// Finished blocks dropped.
    pub blocks: usize,
    /// Bytes of kept output dropped with them.
    pub bytes: usize,
}

/// The block limits as the wire type reports them.
pub fn limits() -> BlockLimits {
    BlockLimits {
        max_blocks: MAX_BLOCKS,
        max_block_bytes: MAX_BLOCK_BYTES,
        max_total_bytes: MAX_TOTAL_BYTES,
    }
}

/// The store a terminal manager hands to each new terminal. It reads the terminal
/// redaction set once when the terminal opens; no command text is kept when the
/// set cannot be read.
pub struct BlockStore {
    loader: RedactorLoader,
}

impl BlockStore {
    pub fn new(loader: RedactorLoader) -> Self {
        Self { loader }
    }

    /// One terminal's blocks. When the redaction rules cannot be read it keeps
    /// nothing, and the routes answer an empty list rather than trusting
    /// unredacted text.
    pub fn terminal(&self, thread_id: &str, terminal_id: &str) -> Arc<TerminalBlocks> {
        let redactor = match (self.loader)() {
            Ok(redactor) => Some(redactor),
            Err(error) => {
                tracing::warn!(
                    %error,
                    thread_id,
                    terminal = terminal_id,
                    "terminal command blocks are off: the redaction rules could not be read"
                );
                None
            }
        };
        let mut blocks = TerminalBlocks::new(redactor, thread_id, terminal_id);
        blocks.loader = Some(self.loader.clone());
        Arc::new(blocks)
    }
}

/// One terminal's blocks. The PTY reader pushes output here; the routes read it.
pub struct TerminalBlocks {
    inner: Mutex<Inner>,
    redactor: Option<Arc<Redactor>>,
    /// Where the rule set is read again when an answer is built; `None` in tests.
    loader: Option<RedactorLoader>,
}

impl TerminalBlocks {
    pub fn new(redactor: Option<Arc<Redactor>>, thread_id: &str, terminal_id: &str) -> Self {
        Self {
            inner: Mutex::new(Inner {
                thread_id: thread_id.to_owned(),
                terminal_id: terminal_id.to_owned(),
                parser: BlockParser::default(),
                cleaner: TextCleaner::default(),
                blocks: VecDeque::new(),
                total_bytes: 0,
                next_seq: 0,
                alternate_screen: false,
                closed: false,
            }),
            redactor,
            loader: None,
        }
    }

    /// The rule set as it is now, for an answer. Tests keep the captured one.
    fn answer_redactor(&self) -> Option<Arc<Redactor>> {
        match &self.loader {
            Some(loader) => loader().ok(),
            None => self.redactor.clone(),
        }
    }

    /// One PTY read, before the existing output mask sees it. The hook that hands
    /// a chunk here is in `host::terminal`'s reader thread.
    pub fn push(&self, chunk: &[u8]) {
        let Some(redactor) = self.redactor.clone() else {
            return;
        };
        let mut inner = lock(&self.inner);
        if inner.closed {
            return;
        }
        let mut parser = std::mem::take(&mut inner.parser);
        parser.push(chunk, &mut |event| inner.event(event, redactor.as_ref()));
        inner.parser = parser;
    }

    /// The terminal's output ended, or it closed: a running block ends with no
    /// exit code and the recorder keeps nothing more.
    pub fn finish(&self) {
        let Some(redactor) = self.redactor.clone() else {
            return;
        };
        let mut inner = lock(&self.inner);
        if inner.closed {
            return;
        }
        let mut parser = std::mem::take(&mut inner.parser);
        parser.finish(&mut |event| inner.event(event, redactor.as_ref()));
        inner.parser = parser;
        inner.closed = true;
        // The parser emits the end when it saw a C; this covers a running block
        // whose mark arrived in an incomplete sequence.
        inner.end_running(None, redactor.as_ref());
    }

    /// Drops the finished blocks and their kept output. A running block stays with its
    /// counters, and its output goes on growing.
    pub fn clear(&self) -> ClearOutcome {
        lock(&self.inner).drop_finished()
    }

    /// Clears after `audit` has accepted the counts, under the same lock as the drop:
    /// the counts in the row are the ones dropped, and a failed audit drops nothing.
    pub fn clear_with_audit<F>(&self, audit: F) -> Result<ClearOutcome>
    where
        F: FnOnce(ClearOutcome) -> Result<()>,
    {
        let mut inner = lock(&self.inner);
        let outcome = inner.clear_outcome();
        audit(outcome)?;
        let dropped = inner.drop_finished();
        debug_assert_eq!(dropped, outcome);
        Ok(dropped)
    }

    /// Whether a block is running now. A clear keeps it.
    pub fn running(&self) -> bool {
        lock(&self.inner).blocks.iter().any(|block| !block.ended())
    }

    /// The newest page, or the page before `before`, oldest first.
    pub fn list(&self, before: Option<&str>, limit: usize) -> Result<BlockList> {
        let Some(redactor) = self.answer_redactor() else {
            return Ok(BlockList {
                blocks: Vec::new(),
                next_before: None,
                limits: limits(),
            });
        };
        let inner = lock(&self.inner);
        let limit = limit.clamp(1, MAX_PAGE);
        let mut end = inner.blocks.len();
        if let Some(cursor) = before {
            let seq = parse_list_cursor(cursor)?;
            match inner.blocks.iter().position(|block| block.seq == seq) {
                Some(at) => end = at,
                None if inner.blocks.front().is_none_or(|block| seq < block.seq) => {
                    return Err(cursor_expired());
                }
                None => return Err(bad_cursor()),
            }
        }
        let start = end.saturating_sub(limit);
        let blocks = inner
            .blocks
            .iter()
            .skip(start)
            .take(end - start)
            .map(|block| block.view(redactor.as_ref()))
            .collect();
        let next_before = if start > 0 {
            inner.blocks.get(start).map(|block| list_cursor(block.seq))
        } else {
            None
        };
        Ok(BlockList {
            blocks,
            next_before,
            limits: limits(),
        })
    }

    /// One page of a block's kept output, oldest first.
    pub fn output(
        &self,
        block_id: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<BlockOutputPage> {
        let Some(redactor) = self.answer_redactor() else {
            return Err(CoreError::NotFound("block".into()));
        };
        let inner = lock(&self.inner);
        let block = inner
            .blocks
            .iter()
            .find(|block| block.id == block_id)
            .ok_or_else(|| CoreError::NotFound("block".into()))?;
        if block.fullscreen {
            return Ok(BlockOutputPage {
                text: String::new(),
                next: None,
                total_lines: if block.ended() { Some(0) } else { None },
                dropped_lines: 0,
            });
        }
        let limit = limit.clamp(1, MAX_OUTPUT_BYTES);
        let start = match after {
            Some(cursor) => parse_output_cursor(cursor, &block.id)?,
            None => block.dropped_bytes,
        };
        if start < block.dropped_bytes {
            return Err(cursor_expired());
        }
        let relative = start - block.dropped_bytes;
        if relative > block.text.len() || !block.text.is_char_boundary(relative) {
            return Err(bad_cursor());
        }
        let mut end = (relative + limit).min(block.text.len());
        while end > relative && !block.text.is_char_boundary(end) {
            end -= 1;
        }
        if end == relative && relative < block.text.len() {
            // A byte limit smaller than the next character still moves: one
            // character is the smallest page, and it is never cut.
            end = relative
                + block.text[relative..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8);
        }
        if end < block.text.len()
            && let Some(newline) = block.text[relative..end].rfind('\n')
        {
            end = relative + newline + 1;
        }
        let text = redact(redactor.as_ref(), &block.text[relative..end]);
        let next = if end < block.text.len() {
            Some(output_cursor(&block.id, block.dropped_bytes + end))
        } else {
            None
        };
        Ok(BlockOutputPage {
            text,
            next,
            total_lines: block.ended().then(|| line_count(&block.text)),
            dropped_lines: block.dropped_lines,
        })
    }

    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        lock(&self.inner).blocks.len()
    }
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
