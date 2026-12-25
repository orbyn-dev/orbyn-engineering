use std::sync::Arc;

use orbyn_contracts::ActionKind;
use serde_json::json;

use super::*;
use crate::governance::approvals::ActionAsk;

/// The key a hold is bound with. The key is drawn from the OS at the first call; a test process has one.
fn bound(task: &str, thread: &str, ask: &ActionAsk) -> String {
    bind(task, thread, ask).expect("this process draws its binding key")
}

fn ask(command: &str) -> ActionAsk {
    ActionAsk {
        kind: ActionKind::Command,
        target: command.to_owned(),
        summary: String::new(),
        detail: json!({ "cwd": "/w", "args": ["a"] }),
        paths: Vec::new(),
    }
}

fn new_hold(command: &str, thread: &str) -> NewHold {
    NewHold {
        task_id: "t-1".into(),
        crew_id: "c-1".into(),
        thread_id: thread.into(),
        ask: ask(command),
        shown: command.into(),
        readable: true,
        reason: "no".into(),
        guard: None,
    }
}

fn held(book: &mut HeldBook, command: &str) -> String {
    match book.add(new_hold(command, "w-1"), 100) {
        Added::New(id) => id,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_binding_covers_the_command_its_arguments_and_its_working_directory() {
    let base = bound("t-1", "w-1", &ask("make deploy"));
    assert_eq!(base, bound("t-1", "w-1", &ask("make deploy")));
    assert_ne!(base, bound("t-1", "w-1", &ask("make deploy ")));
    assert_ne!(base, bound("t-1", "w-2", &ask("make deploy")));
    assert_ne!(base, bound("t-2", "w-1", &ask("make deploy")));
    let mut other_args = ask("make deploy");
    other_args.detail = json!({ "cwd": "/w", "args": ["b"] });
    assert_ne!(base, bound("t-1", "w-1", &other_args));
    let mut reordered = ask("make deploy");
    reordered.detail = json!({ "args": ["a"], "cwd": "/w" });
    assert_eq!(base, bound("t-1", "w-1", &reordered));
    let mut other_cwd = ask("make deploy");
    other_cwd.detail = json!({ "cwd": "/elsewhere", "args": ["a"] });
    assert_ne!(base, bound("t-1", "w-1", &other_cwd));
    let mut with_path = ask("make deploy");
    with_path.paths = vec!["x".into()];
    assert_ne!(base, bound("t-1", "w-1", &with_path));
}

/// A real retry repeats the command and its effect, not the engine's own item id, turn id, title or description: those change
/// on every request, so binding them makes an approval that never matches.
#[test]
fn the_binding_ignores_the_engine_s_item_id_turn_title_and_description() {
    let mut first = ask("make deploy");
    first.detail = json!({
        "itemId": "cmd-1", "threadId": "th-1", "turnId": "turn-1", "startedAtMs": 3,
        "command": "make deploy", "cwd": "/w", "reason": "deploy the app",
    });
    let mut retry = ask("make deploy");
    retry.detail = json!({
        "itemId": "cmd-2", "threadId": "th-1", "turnId": "turn-2", "startedAtMs": 9,
        "command": "make deploy", "cwd": "/w", "reason": "deploy the app, again",
    });
    assert_eq!(bound("t-1", "w-1", &first), bound("t-1", "w-1", &retry));
    let mcp = |description: &str| {
        let mut one = ask("make deploy");
        one.detail = json!({ "tool": "Bash", "input": { "command": "make deploy", "cwd": "/w", "description": description } });
        one
    };
    assert_eq!(
        bound("t-1", "w-1", &mcp("one")),
        bound("t-1", "w-1", &mcp("two"))
    );
    let acp = |tool_call: &str| {
        let mut one = ask("make deploy");
        one.detail = json!({ "sessionId": "s-1", "toolCall": { "toolCallId": tool_call, "title": "Run make", "kind": "execute", "rawInput": { "command": "make deploy", "cwd": "/w" } } });
        one
    };
    assert_eq!(
        bound("t-1", "w-1", &acp("c1")),
        bound("t-1", "w-1", &acp("c2"))
    );
}

/// A ledger reader knows every field a hold is bound to. What they must not get is the digest itself: it is keyed with a
/// secret this process draws at start, so a guess at a short redacted command cannot be tested against the row.
#[test]
fn the_ledger_binding_is_keyed_so_a_reader_cannot_test_a_guess() {
    // The unkeyed document of these same fields, which is what a reader can build before the change.
    let guess = json!([
        "t-1",
        "w-1",
        "command",
        "make deploy",
        [],
        [["args", ["a"]], ["cwd", "/w"]]
    ]);
    let guess = crate::util::sha256_hex(guess.to_string().as_bytes());
    let key = bound("t-1", "w-1", &ask("make deploy"));
    assert_eq!(
        key,
        bound("t-1", "w-1", &ask("make deploy")),
        "stable in this process"
    );
    assert_ne!(key, guess, "a reader's unkeyed guess does not match");
    assert_eq!(key.chars().count(), 64);
}

/// Both landing orders: whichever decision arrives first is the one decision, and the loser is told the hold is decided.
#[test]
fn an_approve_and_a_deny_landing_in_either_order_have_one_winner() {
    let mut book = HeldBook::default();
    let id = held(&mut book, "first-approve");
    book.decide(&id, 101, Stage::Approved).unwrap();
    assert_eq!(
        book.decide(&id, 102, Stage::Denied).unwrap_err(),
        Failure::Decided(Stage::Approved)
    );
    assert_eq!(book.get(&id).unwrap().stage, Stage::Approved);

    let mut book = HeldBook::default();
    let id = held(&mut book, "first-deny");
    book.decide(&id, 101, Stage::Denied).unwrap();
    assert_eq!(
        book.decide(&id, 102, Stage::Approved).unwrap_err(),
        Failure::Decided(Stage::Denied)
    );
    assert_eq!(book.get(&id).unwrap().stage, Stage::Denied);
}

#[test]
fn an_approval_is_used_once_and_only_by_the_same_request() {
    let mut book = HeldBook::default();
    let id = held(&mut book, "make deploy");
    let key = bound("t-1", "w-1", &ask("make deploy"));
    assert!(
        book.take("t-1", "w-1", &key, 101).is_none(),
        "not approved yet"
    );
    book.decide(&id, 110, Stage::Approved).unwrap();
    assert!(
        book.get(&id).unwrap().ask.is_none(),
        "the raw request is dropped"
    );
    let other = bound("t-1", "w-1", &ask("make deploy now"));
    assert!(book.take("t-1", "w-1", &other, 111).is_none());
    assert!(
        book.take("t-1", "w-2", &key, 111).is_none(),
        "another thread"
    );
    assert!(book.take("t-2", "w-1", &key, 111).is_none(), "another task");
    assert_eq!(book.take("t-1", "w-1", &key, 112).unwrap().id, id);
    assert!(book.take("t-1", "w-1", &key, 113).is_none(), "used up");
    assert_eq!(book.get(&id).unwrap().stage, Stage::Used);
}

#[test]
fn a_hold_and_an_approval_expire() {
    let mut book = HeldBook::default();
    let id = held(&mut book, "a");
    assert_eq!(book.sweep(100 + HELD_LIFETIME_SECS - 1).len(), 0);
    assert_eq!(book.sweep(100 + HELD_LIFETIME_SECS).len(), 1);
    assert_eq!(
        book.decide(&id, 100 + HELD_LIFETIME_SECS, Stage::Approved)
            .unwrap_err(),
        Failure::Over
    );
    let id = held(&mut book, "b");
    book.decide(&id, 200, Stage::Approved).unwrap();
    let key = bound("t-1", "w-1", &ask("b"));
    assert!(
        book.take("t-1", "w-1", &key, 200 + APPROVAL_LIFETIME_SECS)
            .is_none()
    );
}

#[test]
fn a_hold_is_decided_once_and_a_denial_stands() {
    let mut book = HeldBook::default();
    let id = held(&mut book, "a");
    book.decide(&id, 101, Stage::Denied).unwrap();
    assert_eq!(
        book.decide(&id, 102, Stage::Approved).unwrap_err(),
        Failure::Decided(Stage::Denied)
    );
    assert_eq!(book.add(new_hold("a", "w-1"), 103), Added::Denied);
    assert_eq!(
        book.decide("nope", 102, Stage::Denied).unwrap_err(),
        Failure::Unknown
    );
}

#[test]
fn the_same_request_is_one_hold_and_a_task_holds_a_bounded_number() {
    let mut book = HeldBook::default();
    let id = held(&mut book, "a");
    assert_eq!(book.add(new_hold("a", "w-1"), 101), Added::Existing(id));
    for n in 0..OPEN_PER_TASK - 1 {
        held(&mut book, &format!("c{n}"));
    }
    assert_eq!(book.add(new_hold("zzz", "w-1"), 102), Added::Full);
}

#[test]
fn eviction_keeps_an_approval_an_open_hold_and_a_denial_in_force() {
    let mut book = HeldBook::default();
    let approved = held(&mut book, "approved");
    book.decide(&approved, 101, Stage::Approved).unwrap();
    let denied = held(&mut book, "denied");
    book.decide(&denied, 101, Stage::Denied).unwrap();
    for n in 0..KEPT + 10 {
        let mut hold = new_hold(&format!("n{n}"), "w-1");
        hold.task_id = format!("t-{n}");
        if let Added::New(id) = book.add(hold, 102) {
            book.decide(&id, 103, Stage::Dismissed).unwrap();
        }
    }
    assert!(book.items.len() <= KEPT + 1);
    assert_eq!(book.get(&approved).unwrap().stage, Stage::Approved);
    assert_eq!(book.get(&denied).unwrap().stage, Stage::Denied);
}

#[test]
fn a_racing_approve_and_deny_have_exactly_one_winner() {
    for _ in 0..50 {
        let book = Arc::new(Mutex::new(HeldBook::default()));
        let id = held(&mut lock(&book), "a");
        let mut threads = Vec::new();
        for to in [
            Stage::Approved,
            Stage::Denied,
            Stage::Approved,
            Stage::Dismissed,
        ] {
            let (book, id) = (book.clone(), id.clone());
            threads.push(std::thread::spawn(move || {
                lock(&book).decide(&id, 101, to).is_ok()
            }));
        }
        let wins = threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(|won| *won)
            .count();
        assert_eq!(wins, 1);
    }
}

#[tokio::test]
async fn store_error_in_live_worker_does_not_expire_open_hold() {
    use crate::app::{Core, CoreConfig};
    use crate::error::CoreError;

    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    let core = Core::open(cfg).unwrap();
    let (lines, _rx) = tokio::sync::mpsc::unbounded_channel();
    core.shell.attach(lines);
    let now = 1_000_000;
    let hold_id = match core.held_book().add(new_hold("make deploy", "w-1"), now) {
        Added::New(id) => id,
        other => panic!("{other:?}"),
    };
    let nonce = "test-presence-nonce";
    core.held_grant_for_test(&hold_id, nonce, now);

    // Drop `crew_runs` so `crew_task_for_worker` fails with a store error rather than `Ok(None)`.
    let db_path = dir.path().join("orbyn.sqlite3");
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute_batch("DROP TABLE crew_runs")
        .unwrap();

    assert!(core.live_worker("w-1").is_err());
    core.held_sweep(now + 1);
    assert_eq!(core.held_book().get(&hold_id).unwrap().stage, Stage::Held);

    let facts = core.presence_facts(&hold_id, now + 1);
    assert_eq!(facts.unwrap_err(), "unavailable");
    assert_eq!(core.held_book().get(&hold_id).unwrap().stage, Stage::Held);

    let approved = core
        .autopilot_approve_once_at(&hold_id, Some(nonce), now + 1)
        .await;
    assert!(matches!(approved, Err(CoreError::Store(_))), "{approved:?}");
    assert_eq!(core.held_book().get(&hold_id).unwrap().stage, Stage::Held);
}
