//! The answer to a waiting item, typed into its terminal for the person: what reaches the program, what clears the item,
//! what is refused, and what is never kept. The consoles are real ptys running a small shell script that records what it read.

#![cfg(unix)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use orbyn_contracts::{
    TerminalAnswerYesNo, TerminalAttentionAnswer, TerminalAttentionEvent, TerminalAttentionKind,
};
use serde_json::Value;

use super::tests::{console_program_absolute, core_with_thread};
use super::*;
use crate::error::CoreError;
use crate::host::terminal::{PtySpec, TerminalLabel};
use crate::redaction::Redactor;
use crate::testing::TempDir;

const TERMINAL: &str = "engine-console";

/// Opens a console running `script`, with the watcher on it, and waits for its item.
async fn waiting(
    core: &Arc<Core>,
    thread: &str,
    dir: &Path,
    script: &str,
) -> (String, TerminalAttentionKind) {
    let spec = PtySpec {
        program: console_program_absolute(),
        args: vec!["-c".into(), script.into()],
        cwd: dir.to_owned(),
        cols: 80,
        rows: 24,
        engine: true,
    };
    core.terminals
        .open_named(thread, TERMINAL, TerminalLabel::default(), spec)
        .unwrap();
    let watch = Watch {
        thread_id: thread.to_owned(),
        terminal_id: TERMINAL.into(),
        terminal_title: "Console".into(),
        engine: "claude".into(),
        quiet: Duration::from_millis(100),
        redactor: Arc::new(Redactor::default()),
        hub: core.attention.clone(),
        store: core.store.clone(),
        shell: core.shell.clone(),
        session: core.terminals.named(thread, TERMINAL).unwrap(),
        on_output: None,
    };
    tokio::spawn(run(watch));
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(TerminalAttentionEvent::Waiting { id, kind, .. }) =
            core.terminal_attention(thread).unwrap().into_iter().next()
        {
            return (id, kind);
        }
        assert!(Instant::now() < deadline, "no item appeared");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn text(item: &str, text: &str) -> TerminalAttentionAnswer {
    TerminalAttentionAnswer {
        item_id: item.into(),
        text: Some(text.into()),
        yes_no: None,
    }
}

fn choice(item: &str, choice: TerminalAnswerYesNo) -> TerminalAttentionAnswer {
    TerminalAttentionAnswer {
        item_id: item.into(),
        text: None,
        yes_no: Some(choice),
    }
}

fn audit_rows(core: &Core) -> Vec<Value> {
    core.store
        .list_audit(None, 100)
        .unwrap()
        .into_iter()
        .filter(|row| row.action == "terminal.attention_answer")
        .map(|row| serde_json::to_value(row).unwrap())
        .collect()
}

#[tokio::test]
async fn yes_is_typed_as_y_and_enter_the_item_clears_as_input_and_the_audit_row_names_ids_only() {
    let dir = TempDir::new();
    let (core, thread) = core_with_thread(&dir);
    let out = dir.path().join("read.txt");
    let script = format!(
        "printf 'Continue? (y/N)\\n'; read answer; echo \"got:$answer\" > '{}'",
        out.display()
    );
    let (item, kind) = waiting(&core, &thread, dir.path(), &script).await;
    assert_eq!(kind, TerminalAttentionKind::YesNo);
    core.answer_terminal_attention(
        &thread,
        TERMINAL,
        &choice(&item, TerminalAnswerYesNo::Yes),
        "tester",
    )
    .unwrap();
    until("the program read the answer", || {
        std::fs::read_to_string(&out).is_ok_and(|read| read.trim() == "got:y")
    })
    .await;
    until("the item cleared", || {
        core.terminal_attention(&thread).unwrap().is_empty()
    })
    .await;
    let rows = audit_rows(&core);
    assert_eq!(rows.len(), 1, "{rows:?}");
    let detail = rows[0]["detail"].as_object().unwrap();
    assert_eq!(
        detail.keys().collect::<Vec<_>>(),
        ["item", "kind", "terminal"]
    );
    assert_eq!(rows[0]["detail"]["kind"], "yes_no");
}

#[tokio::test]
async fn text_is_typed_as_given_and_kept_nowhere() {
    let dir = TempDir::new();
    let (core, thread) = core_with_thread(&dir);
    let out = dir.path().join("read.txt");
    let script = format!(
        "printf 'Which one?\\n'; read answer; echo \"got:$answer\" > '{}'",
        out.display()
    );
    let (item, kind) = waiting(&core, &thread, dir.path(), &script).await;
    assert_eq!(kind, TerminalAttentionKind::Question);
    core.answer_terminal_attention(
        &thread,
        TERMINAL,
        &text(&item, "the blue one-7731"),
        "tester",
    )
    .unwrap();
    until("the program read the text", || {
        std::fs::read_to_string(&out).is_ok_and(|read| read.trim() == "got:the blue one-7731")
    })
    .await;
    let stored = serde_json::to_string(&audit_rows(&core)).unwrap()
        + serde_json::to_string(&core.store.events_after(&thread, 0, 100).unwrap())
            .unwrap()
            .as_str();
    assert!(
        !stored.contains("blue one-7731"),
        "the text was kept: {stored}"
    );
}

#[tokio::test]
async fn a_secret_is_refused_before_anything_is_written_and_stays_open() {
    let dir = TempDir::new();
    let (core, thread) = core_with_thread(&dir);
    let out = dir.path().join("read.txt");
    let script = format!(
        "printf 'Password: '; stty -echo; read p; stty echo; echo \"got:$p\" > '{}'",
        out.display()
    );
    let (item, kind) = waiting(&core, &thread, dir.path(), &script).await;
    assert_eq!(kind, TerminalAttentionKind::Secret);
    let writes = core.terminals.named(&thread, TERMINAL).unwrap().writes();
    let before = *writes.borrow();
    let refused = core
        .answer_terminal_attention(&thread, TERMINAL, &text(&item, "hunter2-secret"), "tester")
        .unwrap_err();
    assert!(
        matches!(&refused, CoreError::Invalid(m) if m == "Open the terminal to answer this one."),
        "{refused:?}"
    );
    assert_eq!(
        *writes.borrow(),
        before,
        "something was written to the secret prompt"
    );
    assert!(!out.exists(), "something was written to the secret prompt");
    assert_eq!(core.terminal_attention(&thread).unwrap().len(), 1);
    assert!(audit_rows(&core).is_empty());
}

#[tokio::test]
async fn a_bad_answer_is_refused_with_its_own_sentence_and_the_item_stays() {
    let dir = TempDir::new();
    let (core, thread) = core_with_thread(&dir);
    let script = "printf 'Which one?\\n'; read answer";
    let (item, _) = waiting(&core, &thread, dir.path(), script).await;
    let asked = |answer: TerminalAttentionAnswer| {
        core.answer_terminal_attention(&thread, TERMINAL, &answer, "tester")
            .unwrap_err()
    };
    let sentence = |error: CoreError| match error {
        CoreError::Invalid(message) => message,
        other => panic!("not a refusal: {other:?}"),
    };
    assert_eq!(
        sentence(asked(text("stale", "x"))),
        "That question is not waiting any more."
    );
    assert_eq!(
        sentence(asked(choice(&item, TerminalAnswerYesNo::Yes))),
        "This question takes text."
    );
    assert_eq!(
        sentence(asked(text(&item, "two\nlines"))),
        "That answer has control characters."
    );
    assert_eq!(
        sentence(asked(text(&item, "\u{1b}[31m"))),
        "That answer has control characters."
    );
    assert_eq!(
        sentence(asked(text(&item, &"a".repeat(4097)))),
        "That answer is too long."
    );
    assert_eq!(
        sentence(asked(text(&item, ""))),
        "Answer with text or yes or no."
    );
    let both = TerminalAttentionAnswer {
        item_id: item.clone(),
        text: Some("x".into()),
        yes_no: Some(TerminalAnswerYesNo::No),
    };
    assert_eq!(sentence(asked(both)), "Answer with text or yes or no.");
    let neither = TerminalAttentionAnswer {
        item_id: item.clone(),
        text: None,
        yes_no: None,
    };
    assert_eq!(sentence(asked(neither)), "Answer with text or yes or no.");
    assert!(matches!(
        core.answer_terminal_attention(&thread, "no-such-terminal", &text(&item, "x"), "tester"),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        core.answer_terminal_attention("no-such-thread", TERMINAL, &text(&item, "x"), "tester"),
        Err(CoreError::NotFound(_))
    ));
    assert_eq!(core.terminal_attention(&thread).unwrap().len(), 1);
    assert!(audit_rows(&core).is_empty());
}

#[test]
fn the_eleventh_answer_in_a_minute_is_rate_limited_per_thread() {
    let dir = TempDir::new();
    let (core, thread) = core_with_thread(&dir);
    for _ in 0..answer::ANSWERS_PER_WINDOW {
        core.take_answer_slot(&thread).unwrap();
    }
    assert!(matches!(
        core.take_answer_slot(&thread),
        Err(CoreError::RateLimited(_))
    ));
    core.take_answer_slot("another-thread").unwrap();
}

#[tokio::test]
async fn an_answer_with_trailing_whitespace_is_written_as_given_plus_one_enter() {
    let dir = TempDir::new();
    let (core, thread) = core_with_thread(&dir);
    let out = dir.path().join("read.txt");
    // `IFS=` and `-r` keep the line exactly as it arrived; the terminal's own Enter ends it, so one `\r` and nothing else follows the text.
    let script = format!(
        "printf 'Which one?\\n'; IFS= read -r answer; printf '[%s]' \"$answer\" > '{}'",
        out.display()
    );
    let (item, _) = waiting(&core, &thread, dir.path(), &script).await;
    core.answer_terminal_attention(&thread, TERMINAL, &text(&item, "  blue  "), "tester")
        .unwrap();
    until("the program read the line", || {
        std::fs::read_to_string(&out).is_ok_and(|read| read == "[  blue  ]")
    })
    .await;
}

#[tokio::test]
async fn a_thread_over_its_limit_is_refused_with_the_item_open_and_nothing_written_while_another_thread_answers()
 {
    let dir = TempDir::new();
    let (core, thread) = core_with_thread(&dir);
    let out = dir.path().join("read.txt");
    let script = format!(
        "printf 'Which one?\\n'; read answer; echo got > '{}'",
        out.display()
    );
    let (item, _) = waiting(&core, &thread, dir.path(), &script).await;
    for _ in 0..answer::ANSWERS_PER_WINDOW {
        core.take_answer_slot(&thread).unwrap();
    }
    let writes = core.terminals.named(&thread, TERMINAL).unwrap().writes();
    let before = *writes.borrow();
    let refused = core
        .answer_terminal_attention(&thread, TERMINAL, &text(&item, "x"), "tester")
        .unwrap_err();
    assert!(matches!(refused, CoreError::RateLimited(_)), "{refused:?}");
    assert_eq!(
        *writes.borrow(),
        before,
        "a refused answer reached the program"
    );
    assert!(!out.exists(), "a refused answer reached the program");
    assert_eq!(core.terminal_attention(&thread).unwrap().len(), 1);
    // Another thread's window is its own.
    core.take_answer_slot("another-thread").unwrap();
}

#[tokio::test]
async fn an_answer_the_store_cannot_audit_is_not_typed_and_the_item_stays_open() {
    let dir = TempDir::new();
    let (core, thread) = core_with_thread(&dir);
    let out = dir.path().join("read.txt");
    let script = format!(
        "printf 'Continue? (y/N)\\n'; read answer; echo \"got:$answer\" > '{}'",
        out.display()
    );
    let (item, _) = waiting(&core, &thread, dir.path(), &script).await;
    // A second connection to the same database file, since the store's own writer is private to it.
    rusqlite::Connection::open(dir.path().join("data").join("orbyn.sqlite3"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_answer_audit BEFORE INSERT ON audit_events WHEN NEW.action = 'terminal.attention_answer' BEGIN SELECT RAISE(ABORT, 'test audit failure'); END;",
        )
        .unwrap();
    let writes = core.terminals.named(&thread, TERMINAL).unwrap().writes();
    let before = *writes.borrow();
    assert!(
        core.answer_terminal_attention(
            &thread,
            TERMINAL,
            &choice(&item, TerminalAnswerYesNo::Yes),
            "tester",
        )
        .is_err()
    );
    assert_eq!(
        *writes.borrow(),
        before,
        "nothing reached the program without its audit row"
    );
    assert!(
        !out.exists(),
        "nothing reached the program without its audit row"
    );
    assert_eq!(
        core.terminal_attention(&thread).unwrap().len(),
        1,
        "the item stays open"
    );
    assert!(audit_rows(&core).is_empty());
}
