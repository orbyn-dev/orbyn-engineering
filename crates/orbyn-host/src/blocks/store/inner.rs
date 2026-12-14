use std::collections::VecDeque;

use orbyn_contracts::CommandBlock;

use super::cursor::{redact, redacted_head};
use super::{ClearOutcome, MAX_BLOCK_BYTES, MAX_BLOCKS, MAX_CWD_CHARS, MAX_TOTAL_BYTES, Redactor};
use crate::blocks::parser::{BlockEvent, BlockParser};
use crate::blocks::text::{MAX_COMMAND_CHARS, TextCleaner, clean_command};
use orbyn_util::util;

pub(super) struct Inner {
    pub(super) thread_id: String,
    pub(super) terminal_id: String,
    pub(super) parser: BlockParser,
    pub(super) cleaner: TextCleaner,
    pub(super) blocks: VecDeque<Block>,
    pub(super) total_bytes: usize,
    pub(super) next_seq: u64,
    pub(super) alternate_screen: bool,
    pub(super) closed: bool,
}

pub(super) struct Block {
    pub(super) seq: u64,
    pub(super) id: String,
    pub(super) command: Option<String>,
    pub(super) started_at: String,
    pub(super) ended_at: Option<String>,
    pub(super) exit_code: Option<i32>,
    pub(super) cwd: Option<String>,
    pub(super) text: String,
    pub(super) pending: String,
    pub(super) dropped_bytes: usize,
    pub(super) dropped_lines: usize,
    pub(super) truncated: bool,
    pub(super) fullscreen: bool,
    /// Values the redactor hid in the command and the working directory.
    pub(super) hidden_head: usize,
    /// Values it hid in the output kept so far. Not lowered when the top is dropped.
    pub(super) hidden_text: usize,
}

impl Block {
    pub(super) fn ended(&self) -> bool {
        self.ended_at.is_some()
    }

    pub(super) fn view(&self, redactor: &Redactor) -> CommandBlock {
        CommandBlock {
            id: self.id.clone(),
            command: self.command.as_deref().map(|text| redact(redactor, text)),
            started_at: self.started_at.clone(),
            ended_at: self.ended_at.clone(),
            exit_code: self.exit_code,
            cwd: self.cwd.as_deref().map(|text| redact(redactor, text)),
            output_bytes: self.text.len(),
            truncated: self.truncated,
            dropped_lines: self.dropped_lines,
            fullscreen: self.fullscreen,
            hidden_count: Some(self.hidden_head + self.hidden_text).filter(|count| *count > 0),
        }
    }
}

impl Inner {
    pub(super) fn event(&mut self, event: BlockEvent<'_>, redactor: &Redactor) {
        match event {
            BlockEvent::Text(bytes) => self.text(bytes, redactor),
            BlockEvent::Start { command, cwd } => self.start(command, cwd, redactor),
            BlockEvent::End(code) => self.end_running(code, redactor),
            BlockEvent::Fullscreen(on) => self.fullscreen(on),
        }
    }

    fn text(&mut self, bytes: &[u8], redactor: &Redactor) {
        if !self
            .blocks
            .back()
            .is_some_and(|block| !block.ended() && !block.fullscreen)
        {
            return;
        }
        let clean = self.cleaner.push(bytes);
        let dropped = self.cleaner.take_dropped_lines();
        if clean.is_empty() && dropped == 0 {
            return;
        }
        let Some(block) = self.blocks.back_mut() else {
            return;
        };
        if dropped > 0 {
            block.dropped_lines += dropped;
            block.truncated = true;
        }
        block.pending.push_str(&clean);
        let added = flush_pending(block, redactor, false);
        self.total_bytes = self.total_bytes.saturating_add(added);
        let removed = trim_block(block);
        self.total_bytes = self.total_bytes.saturating_sub(removed);
        enforce_total(&mut self.blocks, &mut self.total_bytes);
    }

    fn start(&mut self, command: Option<String>, cwd: Option<String>, redactor: &Redactor) {
        self.end_running(None, redactor);
        self.cleaner = TextCleaner::default();
        let mut hidden_head = 0;
        let command = command.and_then(|raw| clean_command(&raw)).map(|line| {
            let (stored, hidden) = redacted_head(redactor, &line, MAX_COMMAND_CHARS);
            hidden_head += hidden;
            stored
        });
        // The working directory is program-controlled text too (OSC 7, OSC 633;P): redacted like the command.
        let cwd = cwd.map(|dir| {
            let (stored, hidden) = redacted_head(redactor, &dir, MAX_CWD_CHARS);
            hidden_head += hidden;
            stored
        });
        let block = Block {
            seq: self.next_seq,
            id: util::new_id(),
            command,
            started_at: util::now(),
            ended_at: None,
            exit_code: None,
            cwd,
            text: String::new(),
            pending: String::new(),
            dropped_bytes: 0,
            dropped_lines: 0,
            truncated: false,
            fullscreen: self.alternate_screen,
            hidden_head,
            hidden_text: 0,
        };
        self.next_seq += 1;
        self.blocks.push_back(block);
        while self.blocks.len() > MAX_BLOCKS {
            let Some(at) = self.blocks.iter().position(Block::ended) else {
                break;
            };
            if let Some(removed) = self.blocks.remove(at) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.text.len());
            }
        }
    }

    pub(super) fn end_running(&mut self, code: Option<i32>, redactor: &Redactor) {
        let tail = self.cleaner.finish();
        let dropped = self.cleaner.take_dropped_lines();
        let Some(block) = self.blocks.back_mut() else {
            return;
        };
        if block.ended() {
            return;
        }
        if dropped > 0 {
            block.dropped_lines += dropped;
            block.truncated = true;
        }
        if !tail.is_empty() && !block.fullscreen {
            block.pending.push_str(&tail);
        }
        let added = flush_pending(block, redactor, true);
        let removed = trim_block(block);
        self.total_bytes = self
            .total_bytes
            .saturating_add(added)
            .saturating_sub(removed);
        block.ended_at = Some(util::now());
        block.exit_code = code;
        let id = block.id.clone();
        let bytes = block.text.len();
        tracing::debug!(
            thread_id = %self.thread_id,
            terminal_id = %self.terminal_id,
            block_id = %id,
            bytes,
            exit_code = ?code,
            "terminal command block ended"
        );
        enforce_total(&mut self.blocks, &mut self.total_bytes);
    }

    /// What a clear would drop: the finished blocks and the bytes of their kept output.
    pub(super) fn clear_outcome(&self) -> ClearOutcome {
        let mut outcome = ClearOutcome::default();
        for block in self.blocks.iter().filter(|block| block.ended()) {
            outcome.blocks += 1;
            outcome.bytes += block.text.len();
        }
        outcome
    }

    /// Drops the finished blocks and takes their bytes off the terminal's total, as
    /// eviction does. A running block and its counters stay.
    pub(super) fn drop_finished(&mut self) -> ClearOutcome {
        let outcome = self.clear_outcome();
        self.blocks.retain(|block| !block.ended());
        self.total_bytes = self.total_bytes.saturating_sub(outcome.bytes);
        outcome
    }

    fn fullscreen(&mut self, on: bool) {
        self.alternate_screen = on;
        if !on {
            return;
        }
        self.cleaner = TextCleaner::default();
        let Some(block) = self.blocks.back_mut() else {
            return;
        };
        if block.ended() {
            return;
        }
        let cleared = block.text.len();
        block.fullscreen = true;
        block.text.clear();
        block.pending.clear();
        block.dropped_bytes = block.dropped_bytes.saturating_add(cleared);
        block.dropped_lines = 0;
        block.truncated = false;
        block.hidden_text = 0;
        self.total_bytes = self.total_bytes.saturating_sub(cleared);
    }
}

/// Appends the redacted part of a block's pending text that is safe to keep. Every
/// complete line goes in at once; a partial last line waits for its newline or the
/// command's end, so a secret printed across two reads is seen whole. A span that
/// crosses the commit point, or runs to the pending end, holds that part back too.
fn flush_pending(block: &mut Block, redactor: &Redactor, force: bool) -> usize {
    if block.pending.is_empty() {
        return 0;
    }
    let commit = if force {
        block.pending.len()
    } else {
        let mut candidate = if block.pending.ends_with('\n') {
            block.pending.len()
        } else {
            last_line_start(&block.pending)
        };
        for span in redactor.span_ranges(&block.pending) {
            if span.end == block.pending.len() {
                candidate = candidate.min(span.start);
            } else if span.start < candidate && span.end > candidate {
                candidate = span.start;
            }
        }
        while candidate > 0 && !block.pending.is_char_boundary(candidate) {
            candidate -= 1;
        }
        candidate
    };
    if commit == 0 {
        return 0;
    }
    let head = block.pending[..commit].to_owned();
    block.hidden_text += redactor.span_ranges(&head).len();
    let redacted = redact(redactor, &head);
    block.pending.drain(..commit);
    block.text.push_str(&redacted);
    redacted.len()
}

/// Where the unfinished last line starts: it stays pending for a cross-chunk
/// secret, while the complete lines before it can be committed.
fn last_line_start(text: &str) -> usize {
    text.rfind('\n').map_or(0, |at| at + 1)
}

/// Drops the top of a block's text at a line boundary when it is over the cap.
/// Returns the bytes removed.
fn trim_block(block: &mut Block) -> usize {
    if block.text.len() <= MAX_BLOCK_BYTES {
        return 0;
    }
    let mut cut = block.text.len() - MAX_BLOCK_BYTES;
    while cut < block.text.len() && !block.text.is_char_boundary(cut) {
        cut += 1;
    }
    if let Some(newline) = block.text[cut..].find('\n') {
        cut += newline + 1;
    }
    let dropped = block.text[..cut].matches('\n').count();
    block.dropped_lines += dropped;
    block.dropped_bytes += cut;
    block.truncated = true;
    block.text.drain(..cut);
    cut
}

/// Drops the oldest finished blocks until the terminal fits. A running block is
/// never dropped.
fn enforce_total(blocks: &mut VecDeque<Block>, total: &mut usize) {
    while *total > MAX_TOTAL_BYTES {
        let Some(at) = blocks.iter().position(Block::ended) else {
            break;
        };
        let Some(removed) = blocks.remove(at) else {
            break;
        };
        *total = total.saturating_sub(removed.text.len());
    }
}
