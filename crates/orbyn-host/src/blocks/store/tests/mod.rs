use std::sync::Arc;

use super::*;
use crate::blocks::{NoopRedactor, TokenRedactor};

mod redaction_and_clear;

pub(super) fn plain() -> TerminalBlocks {
    TerminalBlocks::new(Some(Arc::new(NoopRedactor)), "thread", "main")
}

pub(super) fn redacting() -> TerminalBlocks {
    TerminalBlocks::new(Some(Arc::new(TokenRedactor)), "thread", "main")
}

pub(super) fn push_command(
    blocks: &TerminalBlocks,
    command: Option<&str>,
    output: &str,
    code: Option<i32>,
) {
    let mut chunk = Vec::new();
    if let Some(command) = command {
        chunk.extend_from_slice(b"\x1b]633;E;");
        chunk.extend_from_slice(command.as_bytes());
        chunk.push(0x07);
    }
    chunk.extend_from_slice(b"\x1b]133;C\x07");
    chunk.extend_from_slice(output.as_bytes());
    match code {
        Some(code) => chunk.extend_from_slice(format!("\x1b]133;D;{code}\x07").as_bytes()),
        None => chunk.extend_from_slice(b"\x1b]133;D\x07"),
    }
    blocks.push(&chunk);
}

pub(super) fn ids(blocks: &TerminalBlocks) -> Vec<String> {
    lock(&blocks.inner)
        .blocks
        .iter()
        .map(|block| block.id.clone())
        .collect()
}

pub(super) fn text_of(blocks: &TerminalBlocks, id: &str) -> String {
    blocks.output(id, None, MAX_OUTPUT_BYTES).unwrap().text
}

#[test]
fn a_block_counts_the_values_it_hid_and_says_nothing_when_none() {
    let blocks = redacting();
    let token = format!("sk-{}", "a".repeat(24));
    let other = format!("npm_{}", "b".repeat(36));
    push_command(
        &blocks,
        Some(&format!("deploy --key {token}")),
        &format!("one {token}\ntwo {other}\nplain\n"),
        Some(0),
    );
    push_command(&blocks, Some("ls"), "nothing secret\n", Some(0));
    let list = blocks.list(None, 10).unwrap();
    assert_eq!(
        list.blocks[0].hidden_count,
        Some(3),
        "one in the command, two in the output"
    );
    assert_eq!(list.blocks[1].hidden_count, None);
    let json = serde_json::to_value(&list.blocks[1]).unwrap();
    assert!(json.get("hidden_count").is_none(), "absent, not zero");
    let text = text_of(&blocks, &list.blocks[0].id);
    assert!(!text.contains(&token) && !text.contains(&other));
}

#[test]
fn five_hundred_blocks_is_the_cap_and_the_oldest_goes_whole() {
    let blocks = plain();
    for index in 0..(MAX_BLOCKS + 1) {
        push_command(&blocks, None, &format!("out-{index}\n"), Some(index as i32));
    }
    assert_eq!(blocks.count(), MAX_BLOCKS);
    let inner = lock(&blocks.inner);
    let first = inner.blocks.front().unwrap();
    assert_eq!(first.exit_code, Some(1), "block 0 was dropped");
    assert_eq!(first.text, "out-1\n");
    assert_eq!(inner.blocks.back().unwrap().exit_code, Some(500));
}

#[test]
fn a_blocks_top_is_dropped_at_the_byte_cap_and_counted() {
    let blocks = plain();
    let line = format!("{}\n", "x".repeat(99));
    let body = line.repeat((MAX_BLOCK_BYTES / line.len()) + 5_000);
    push_command(&blocks, None, &format!("FIRSTLINE\n{body}"), Some(0));
    let inner = lock(&blocks.inner);
    let block = inner.blocks.front().unwrap();
    assert!(block.truncated);
    assert!(block.dropped_lines >= 1);
    assert!(!block.text.contains("FIRSTLINE"));
    assert!(block.text.len() <= MAX_BLOCK_BYTES);
    assert!(block.pending.is_empty(), "the last line is flushed at D");
}

#[test]
fn the_terminal_total_drops_oldest_blocks_but_never_a_running_one() {
    let blocks = plain();
    let line = format!("{}\n", "y".repeat(99));
    let body = line.repeat((MAX_BLOCK_BYTES / line.len()) + 5_000);
    for _ in 0..9 {
        push_command(&blocks, None, &body, Some(0));
    }
    {
        let inner = lock(&blocks.inner);
        assert!(inner.blocks.len() < 9);
        assert!(inner.total_bytes <= MAX_TOTAL_BYTES);
        assert!(inner.blocks.front().is_none_or(|block| block.seq > 0));
    }
    blocks.push(b"\x1b]133;C\x07");
    blocks.push(body.as_bytes());
    let inner = lock(&blocks.inner);
    assert!(inner.blocks.back().is_some_and(|block| !block.ended()));
    assert!(
        inner.blocks.iter().any(|block| !block.ended()),
        "a running block is never dropped"
    );
    assert!(inner.total_bytes <= MAX_TOTAL_BYTES);
}

#[test]
fn the_list_pages_backwards_and_is_oldest_first_within_a_page() {
    let blocks = plain();
    for index in 0..5 {
        push_command(&blocks, None, &format!("out-{index}\n"), Some(index));
    }
    let newest = blocks.list(None, 2).unwrap();
    assert_eq!(newest.blocks.len(), 2);
    assert_eq!(newest.blocks[0].exit_code, Some(3));
    assert_eq!(newest.blocks[1].exit_code, Some(4));
    assert_eq!(newest.limits.max_blocks, MAX_BLOCKS);
    let older = blocks.list(newest.next_before.as_deref(), 2).unwrap();
    assert_eq!(
        older
            .blocks
            .iter()
            .map(|block| block.exit_code)
            .collect::<Vec<_>>(),
        vec![Some(1), Some(2)]
    );
    let oldest = blocks.list(older.next_before.as_deref(), 2).unwrap();
    assert_eq!(oldest.blocks.len(), 1);
    assert_eq!(oldest.blocks[0].exit_code, Some(0));
    assert!(oldest.next_before.is_none());
}

#[test]
fn output_pages_never_split_a_character_and_prefer_lines() {
    let blocks = plain();
    push_command(&blocks, None, "one\ntwo\n\u{e9}\u{e9}\u{e9}\n", Some(0));
    let id = ids(&blocks).remove(0);
    let first = blocks.output(&id, None, 6).unwrap();
    assert_eq!(first.text, "one\n");
    assert_eq!(first.total_lines, Some(3));
    assert_eq!(first.dropped_lines, 0);
    let second = blocks.output(&id, first.next.as_deref(), 6).unwrap();
    assert_eq!(second.text, "two\n");
    let third = blocks.output(&id, second.next.as_deref(), 6).unwrap();
    assert_eq!(third.text, "\u{e9}\u{e9}\u{e9}");
    let fourth = blocks.output(&id, third.next.as_deref(), 6).unwrap();
    assert_eq!(fourth.text, "\n");
    assert!(fourth.next.is_none());
    assert_eq!(
        format!("{}{}{}{}", first.text, second.text, third.text, fourth.text),
        "one\ntwo\n\u{e9}\u{e9}\u{e9}\n"
    );
}

#[test]
fn a_cursor_into_dropped_text_expires_and_a_malformed_one_is_refused() {
    let blocks = plain();
    let line = format!("{}\n", "z".repeat(99));
    let body = line.repeat((MAX_BLOCK_BYTES / line.len()) + 5_000);
    push_command(&blocks, None, &body, Some(0));
    let id = ids(&blocks).remove(0);
    assert!(lock(&blocks.inner).blocks.front().unwrap().dropped_bytes > 0);
    let expired = blocks
        .output(&id, Some(&format!("v1:{id}:0")), 100)
        .unwrap_err();
    assert_eq!((expired.status(), expired.code()), (410, "cursor_expired"));
    let malformed = blocks.output(&id, Some("nope"), 100).unwrap_err();
    assert_eq!((malformed.status(), malformed.code()), (422, "bad_cursor"));
    let wrong_block = blocks
        .output(&id, Some("v1:someone-else:0"), 100)
        .unwrap_err();
    assert_eq!(wrong_block.code(), "bad_cursor");
    let list_bad = blocks.list(Some("v1:nope"), 10).unwrap_err();
    assert_eq!(list_bad.code(), "bad_cursor");
    let unknown = blocks.output("no-such-block", None, 10).unwrap_err();
    assert_eq!((unknown.status(), unknown.code()), (404, "not_found"));
}

#[test]
fn a_list_cursor_before_the_oldest_kept_block_expires() {
    let blocks = plain();
    for _ in 0..(MAX_BLOCKS + 1) {
        push_command(&blocks, None, "x\n", Some(0));
    }
    let expired = blocks.list(Some("v1:0"), 10).unwrap_err();
    assert_eq!((expired.status(), expired.code()), (410, "cursor_expired"));
}

#[test]
fn a_secret_printed_across_two_reads_is_never_stored_or_answered() {
    let blocks = redacting();
    let secret = format!("sk-{}", "a1".repeat(12));
    let (left, right) = secret.split_at(10);
    let mut first = Vec::new();
    first.extend_from_slice(b"\x1b]633;E;echo ");
    first.extend_from_slice(secret.as_bytes());
    first.extend_from_slice(b"\x07\x1b]133;C\x07leak ");
    first.extend_from_slice(left.as_bytes());
    blocks.push(&first);
    let mut second = Vec::new();
    second.extend_from_slice(right.as_bytes());
    second.extend_from_slice(b"\n\x1b]133;D;0\x07");
    blocks.push(&second);
    let list = blocks.list(None, 10).unwrap();
    assert!(!list.blocks[0].command.as_deref().unwrap().contains(&secret));
    let output = blocks
        .output(&list.blocks[0].id, None, MAX_OUTPUT_BYTES)
        .unwrap();
    assert!(!output.text.contains(&secret));
    assert!(output.text.contains('\u{2022}'));
}

#[test]
fn a_complete_line_is_readable_before_the_running_block_ends() {
    let blocks = plain();
    blocks.push(b"\x1b]133;C\x07Compiling...\n");
    let list = blocks.list(None, 10).unwrap();
    let block = &list.blocks[0];
    assert!(block.ended_at.is_none(), "the command is still running");
    assert_eq!(block.output_bytes, "Compiling...\n".len());
    let output = blocks.output(&block.id, None, MAX_OUTPUT_BYTES).unwrap();
    assert_eq!(output.text, "Compiling...\n");
    assert_eq!(output.total_lines, None);

    blocks.push(b"still compiling");
    let output = blocks.output(&block.id, None, MAX_OUTPUT_BYTES).unwrap();
    assert_eq!(
        output.text, "Compiling...\n",
        "a partial last line stays out of the block until it ends"
    );

    blocks.push(b"\n");
    let output = blocks.output(&block.id, None, MAX_OUTPUT_BYTES).unwrap();
    assert_eq!(output.text, "Compiling...\nstill compiling\n");
}

#[test]
fn a_secret_in_the_working_directory_is_redacted() {
    let blocks = redacting();
    let secret = format!("sk-{}", "a1".repeat(12));
    let mut chunk = Vec::new();
    chunk.extend_from_slice(format!("\x1b]7;file:///tmp/{secret}\x07").as_bytes());
    chunk.extend_from_slice(b"\x1b]133;C\x07out\n\x1b]133;D;0\x07");
    blocks.push(&chunk);
    let list = blocks.list(None, 10).unwrap();
    let cwd = list.blocks[0].cwd.as_deref().unwrap_or_default().to_owned();
    assert!(!cwd.contains(&secret), "{cwd}");
    assert!(!cwd.is_empty(), "the cwd was dropped, not redacted");
}

#[test]
fn fullscreen_output_is_not_kept_even_when_the_screen_starts_later() {
    let blocks = plain();
    blocks.push(b"\x1b]133;C\x07before\n\x1b[?1049ha full screen\n\x1b]133;D;0\x07");
    let list = blocks.list(None, 10).unwrap();
    let block = &list.blocks[0];
    assert!(block.fullscreen);
    assert_eq!(block.output_bytes, 0);
    assert_eq!(block.exit_code, Some(0));
    let output = blocks.output(&block.id, None, MAX_OUTPUT_BYTES).unwrap();
    assert_eq!(output.text, "");
    assert!(output.next.is_none());
}

#[test]
fn a_prompt_or_a_new_command_ends_a_block_without_a_code() {
    let blocks = plain();
    blocks.push(b"\x1b]133;C\x07first\n\x1b]133;A\x07\x1b]133;C\x07second\n\x1b]133;D;0\x07");
    let list = blocks.list(None, 10).unwrap();
    assert_eq!(list.blocks.len(), 2);
    assert!(list.blocks[0].ended_at.is_some());
    assert_eq!(list.blocks[0].exit_code, None);
    assert_eq!(list.blocks[1].exit_code, Some(0));
}

#[test]
fn no_marks_means_no_blocks_and_never_an_error() {
    let blocks = plain();
    blocks.push(b"just a prompt\nand some output\n");
    blocks.finish();
    let list = blocks.list(None, 10).unwrap();
    assert!(list.blocks.is_empty());
    assert!(list.next_before.is_none());
    assert_eq!(list.limits.max_total_bytes, MAX_TOTAL_BYTES);
}

#[test]
fn closing_a_terminal_ends_its_running_block_without_a_code() {
    let blocks = plain();
    blocks.push(b"\x1b]133;C\x07partial");
    blocks.finish();
    let list = blocks.list(None, 10).unwrap();
    assert_eq!(list.blocks.len(), 1);
    assert!(list.blocks[0].ended_at.is_some());
    assert_eq!(list.blocks[0].exit_code, None);
    assert_eq!(text_of(&blocks, &list.blocks[0].id), "partial");
    blocks.push(b"\x1b]133;C\x07after close");
    assert_eq!(blocks.count(), 1, "the recorder keeps nothing after close");
}

#[test]
fn without_a_redactor_nothing_is_kept_and_the_list_is_empty() {
    let blocks = TerminalBlocks::new(None, "thread", "main");
    blocks.push(b"\x1b]133;C\x07secret sk-aaaaaaaaaaaaaaaaaaaaaaaa\n\x1b]133;D;0\x07");
    let list = blocks.list(None, 10).unwrap();
    assert!(list.blocks.is_empty());
    assert!(blocks.output("anything", None, 10).is_err());
}

#[test]
fn output_cuts_at_a_character_boundary() {
    let blocks = plain();
    push_command(&blocks, None, "\u{e9}\u{e9}\u{e9}\n", Some(0));
    let id = ids(&blocks).remove(0);
    let first = blocks.output(&id, None, 3).unwrap();
    assert_eq!(first.text, "\u{e9}");
    let second = blocks.output(&id, first.next.as_deref(), 3).unwrap();
    assert_eq!(second.text, "\u{e9}");
    let third = blocks.output(&id, second.next.as_deref(), 3).unwrap();
    assert_eq!(third.text, "\u{e9}\n");
    assert!(third.next.is_none());
    let tiny = blocks.output(&id, None, 1).unwrap();
    assert_eq!(tiny.text, "\u{e9}");
    assert!(tiny.next.is_some());
}

#[test]
fn a_running_blocks_output_grows_and_an_earlier_cursor_stays_valid() {
    let blocks = plain();
    blocks.push(b"\x1b]133;C\x07one\ntwo\nthree\nfour\n");
    let id = ids(&blocks).remove(0);
    let first = blocks.output(&id, None, 5).unwrap();
    assert_eq!(first.text, "one\n");
    assert_eq!(first.total_lines, None);
    let cursor = first.next.expect("a page before the running end");
    blocks.push(b"five\n");
    let second = blocks.output(&id, Some(&cursor), 4).unwrap();
    assert_eq!(second.text, "two\n");
    assert_eq!(second.total_lines, None);
}
