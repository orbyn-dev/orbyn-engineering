use super::super::inner::Block;
use super::super::*;
use super::{ids, plain, push_command, redacting, text_of};
use crate::blocks::text::MAX_COMMAND_CHARS;
use orbyn_util::error::CoreError;
use orbyn_util::util;

#[test]
fn clearing_an_empty_terminal_drops_nothing() {
    let blocks = plain();
    assert_eq!(blocks.clear(), ClearOutcome::default());
    assert_eq!(blocks.count(), 0);
    assert_eq!(lock(&blocks.inner).total_bytes, 0);
    assert!(!blocks.running());
}

#[test]
fn a_clear_keeps_the_running_block_and_its_counters() {
    let blocks = plain();
    blocks.push(b"\x1b]133;C\x07running\n");
    let (id, total) = {
        let inner = lock(&blocks.inner);
        (inner.blocks.back().unwrap().id.clone(), inner.total_bytes)
    };
    assert!(blocks.running());
    assert_eq!(blocks.clear(), ClearOutcome::default());
    assert_eq!(blocks.count(), 1);
    {
        let inner = lock(&blocks.inner);
        assert_eq!(inner.total_bytes, total);
        let block = inner.blocks.back().unwrap();
        assert_eq!(block.id, id);
        assert!(!block.ended());
    }
    assert!(blocks.running());
    blocks.push(b"more\n");
    assert_eq!(text_of(&blocks, &id), "running\nmore\n");
    assert_eq!(lock(&blocks.inner).total_bytes, 13);
}

#[test]
fn a_clear_drops_finished_blocks_and_their_bytes() {
    let blocks = plain();
    push_command(&blocks, None, "one\n", Some(0));
    push_command(&blocks, None, "two\n", Some(1));
    let dropped = ids(&blocks);
    assert_eq!(lock(&blocks.inner).total_bytes, 8);
    assert_eq!(
        blocks.clear(),
        ClearOutcome {
            blocks: 2,
            bytes: 8
        }
    );
    {
        let inner = lock(&blocks.inner);
        assert!(inner.blocks.is_empty());
        assert_eq!(inner.total_bytes, 0);
    }
    for id in dropped {
        let gone = blocks.output(&id, None, 10).unwrap_err();
        assert_eq!((gone.status(), gone.code()), (404, "not_found"));
    }
}

#[test]
fn a_block_finished_after_a_clear_is_recorded_normally() {
    let blocks = plain();
    push_command(&blocks, None, "before\n", Some(0));
    assert_eq!(
        blocks.clear(),
        ClearOutcome {
            blocks: 1,
            bytes: 7
        }
    );
    push_command(&blocks, None, "after\n", Some(0));
    let list = blocks.list(None, 10).unwrap();
    assert_eq!(list.blocks.len(), 1);
    assert_eq!(list.blocks[0].output_bytes, 6);
    assert_eq!(list.blocks[0].exit_code, Some(0));
    assert_eq!(lock(&blocks.inner).total_bytes, 6);
}

#[test]
fn cursors_from_before_a_clear_answer_as_after_eviction() {
    let blocks = plain();
    for index in 0..3 {
        push_command(&blocks, None, &format!("out-{index}\n"), Some(index));
    }
    let page = blocks.list(None, 1).unwrap();
    let cursor = page.next_before.expect("a page before the newest");
    let dropped = ids(&blocks).remove(0);
    blocks.clear();
    let expired = blocks.list(Some(&cursor), 10).unwrap_err();
    assert_eq!((expired.status(), expired.code()), (410, "cursor_expired"));
    let gone = blocks.output(&dropped, None, 10).unwrap_err();
    assert_eq!((gone.status(), gone.code()), (404, "not_found"));
    assert!(blocks.list(None, 10).unwrap().blocks.is_empty());
}

#[test]
fn a_clear_audits_the_counts_before_it_drops() {
    let blocks = plain();
    push_command(&blocks, None, "one\n", Some(0));
    push_command(&blocks, None, "two\n", Some(1));
    let mut audited = None;
    let outcome = blocks
        .clear_with_audit(|counts| {
            audited = Some(counts);
            Ok(())
        })
        .unwrap();
    let counts = ClearOutcome {
        blocks: 2,
        bytes: 8,
    };
    assert_eq!(audited, Some(counts));
    assert_eq!(outcome, counts);
    assert_eq!(blocks.count(), 0);
}

#[test]
fn a_failed_audit_drops_nothing() {
    let blocks = plain();
    push_command(&blocks, None, "one\n", Some(0));
    let failed = blocks
        .clear_with_audit(|_| Err(CoreError::Internal("the audit write failed".into())))
        .unwrap_err();
    assert_eq!((failed.status(), failed.code()), (500, "internal"));
    assert_eq!(blocks.count(), 1);
    assert_eq!(lock(&blocks.inner).total_bytes, 4);
}

#[test]
fn a_secret_straddling_the_command_cap_is_not_stored_in_part() {
    let blocks = redacting();
    let secret = format!("sk-{}", "a1".repeat(12));
    let command = format!("echo {} {secret}", "a".repeat(4070));
    assert_eq!(
        command.find(&secret),
        Some(4076),
        "the secret straddles the cut"
    );
    push_command(&blocks, Some(&command), "done\n", Some(0));
    let list = blocks.list(None, 10).unwrap();
    let stored = list.blocks[0].command.as_deref().expect("a stored command");
    assert!(!stored.contains("sk-"), "{stored}");
    assert!(!stored.contains(&secret[..10]), "{stored}");
    assert!(stored.chars().count() <= MAX_COMMAND_CHARS);
    assert_eq!(list.blocks[0].hidden_count, Some(1));
}

#[test]
fn a_secret_straddling_the_cwd_cap_is_not_stored_in_part() {
    let blocks = redacting();
    let secret = format!("sk-{}", "a1".repeat(12));
    let cwd = format!("/tmp/{}/{secret}", "a".repeat(4080));
    assert_eq!(
        cwd.find(&secret),
        Some(4086),
        "the secret straddles the cut"
    );
    let mut chunk = Vec::new();
    chunk.extend_from_slice(format!("\x1b]7;file://{cwd}\x07").as_bytes());
    chunk.extend_from_slice(b"\x1b]133;C\x07out\n\x1b]133;D;0\x07");
    blocks.push(&chunk);
    let list = blocks.list(None, 10).unwrap();
    let stored = list.blocks[0].cwd.as_deref().expect("a stored cwd");
    assert!(!stored.contains("sk-"), "{stored}");
    assert!(!stored.contains(&secret[..10]), "{stored}");
    assert!(stored.chars().count() <= MAX_CWD_CHARS);
    assert_eq!(list.blocks[0].hidden_count, Some(1));
}

#[test]
fn a_stored_cwd_is_redacted_again_when_answered() {
    let blocks = redacting();
    let secret = format!("sk-{}", "a1".repeat(12));
    {
        let mut inner = lock(&blocks.inner);
        let seq = inner.next_seq;
        inner.blocks.push_back(Block {
            seq,
            id: format!("block-{seq}"),
            command: None,
            started_at: util::now(),
            ended_at: Some(util::now()),
            exit_code: Some(0),
            cwd: Some(format!("/tmp/{secret}")),
            text: String::new(),
            pending: String::new(),
            dropped_bytes: 0,
            dropped_lines: 0,
            truncated: false,
            fullscreen: false,
            hidden_head: 0,
            hidden_text: 0,
        });
        inner.next_seq = seq + 1;
    }
    let list = blocks.list(None, 10).unwrap();
    let cwd = list.blocks[0].cwd.as_deref().expect("a stored cwd");
    assert!(!cwd.contains("sk-"), "{cwd}");
    assert!(cwd.starts_with("/tmp/"), "{cwd}");
}

#[test]
fn a_multibyte_command_is_redacted_before_the_cap() {
    let blocks = redacting();
    let secret = format!("sk-{}", "a1".repeat(12));
    let command = format!("echo {} {secret}", "à".repeat(4089));
    let at = command.find(&secret).expect("the secret");
    assert_eq!(
        command[..at].chars().count(),
        4095,
        "the secret straddles the cut"
    );
    push_command(&blocks, Some(&command), "done\n", Some(0));
    let list = blocks.list(None, 10).unwrap();
    let stored = list.blocks[0].command.as_deref().expect("a stored command");
    assert!(!stored.contains("sk-"), "{stored}");
    assert!(stored.chars().count() <= MAX_COMMAND_CHARS);
    assert_eq!(list.blocks[0].hidden_count, Some(1));
}

#[test]
fn a_value_starting_at_the_cut_is_not_kept_or_counted() {
    let blocks = redacting();
    let secret = format!("sk-{}", "a1".repeat(12));
    let command = format!("echo {} {secret}", "a".repeat(4090));
    let at = command.find(&secret).expect("the secret");
    assert_eq!(command[..at].chars().count(), MAX_COMMAND_CHARS);
    push_command(&blocks, Some(&command), "done\n", Some(0));
    let list = blocks.list(None, 10).unwrap();
    let stored = list.blocks[0].command.as_deref().expect("a stored command");
    assert!(!stored.contains("sk-"), "{stored}");
    assert_eq!(stored.chars().count(), MAX_COMMAND_CHARS);
    assert_eq!(list.blocks[0].hidden_count, None);
}

#[test]
fn a_long_command_that_hides_nothing_keeps_its_head() {
    let blocks = redacting();
    let command = format!("echo {}", "a".repeat(5000));
    push_command(&blocks, Some(&command), "done\n", Some(0));
    let list = blocks.list(None, 10).unwrap();
    let stored = list.blocks[0].command.as_deref().expect("a stored command");
    assert_eq!(stored.chars().count(), MAX_COMMAND_CHARS);
    assert!(stored.starts_with("echo aaaa"), "{stored}");
    assert_eq!(list.blocks[0].hidden_count, None);
}

#[test]
fn a_hidden_value_beyond_the_command_cap_is_not_counted() {
    let blocks = redacting();
    let secret = format!("sk-{}", "a1".repeat(12));
    let command = format!("echo {} {secret}", "a".repeat(5000));
    assert!(
        command
            .find(&secret)
            .is_some_and(|at| at > MAX_COMMAND_CHARS)
    );
    push_command(&blocks, Some(&command), "done\n", Some(0));
    let list = blocks.list(None, 10).unwrap();
    let stored = list.blocks[0].command.as_deref().expect("a stored command");
    assert!(!stored.contains(&secret), "{stored}");
    assert_eq!(stored.chars().count(), MAX_COMMAND_CHARS);
    assert_eq!(list.blocks[0].hidden_count, None);
}
