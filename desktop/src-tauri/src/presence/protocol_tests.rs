use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tauri_plugin_dialog::MessageDialogResult;

use super::protocol::{CODE_LIMIT, wipe};
use super::runtime::{Requests, locked};
use super::test_support::*;
use super::*;

#[test]
fn a_second_approval_while_one_is_open_is_busy_and_the_next_one_can_start_after() {
    let presence = Arc::new(Presence::default());
    let first = presence.begin().unwrap();
    let shell = Fake::new(&presence);
    assert_eq!(
        approve(&presence, &shell, "h-1", SHORT),
        Err(PresenceError::Busy)
    );
    assert!(locked(&shell.sent).is_empty());
    drop(first);
    // A cancelled approval frees the next one too.
    *locked(&shell.click) = Ok(false);
    assert_eq!(
        approve(&presence, &shell, "h-1", SHORT),
        Err(PresenceError::Cancelled)
    );
    assert!(presence.begin().is_ok());
}

#[test]
fn concurrent_begins_have_exactly_one_winner() {
    let presence = Arc::new(Presence::default());
    let gate = Arc::new(std::sync::Barrier::new(2));
    let runs: Vec<_> = (0..2)
        .map(|_| {
            let (presence, gate) = (presence.clone(), gate.clone());
            std::thread::spawn(move || {
                let flight = presence.begin();
                // Neither lets go until both have tried.
                gate.wait();
                flight.map(|_| ())
            })
        })
        .collect();
    let results: Vec<_> = runs.into_iter().map(|run| run.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(results.contains(&Err(PresenceError::Busy)));
}

#[test]
fn an_answer_is_matched_by_request_id_and_a_stranger_is_ignored() {
    let requests = Requests::default();
    let one = requests.open();
    let two = requests.open();
    assert_ne!(one.id(), two.id());
    assert!(!requests.deliver("presence-99", Answer::Ready));
    assert!(!requests.deliver("", Answer::Ready));
    // Answered out of order, each reaches its own request.
    assert!(requests.deliver(two.id(), Answer::Refused("gone".into())));
    assert!(requests.deliver(one.id(), Answer::Ready));
    assert_eq!(one.wait(SHORT), Ok(Answer::Ready));
    assert_eq!(two.wait(SHORT), Ok(Answer::Refused("gone".into())));
    assert_eq!(requests.waiting(), 0);
}

#[test]
fn a_late_or_repeated_answer_finds_no_request() {
    let requests = Requests::default();
    let pending = requests.open();
    let id = pending.id().to_owned();
    assert_eq!(
        pending.wait(Duration::from_millis(10)),
        Err(PresenceError::Timeout)
    );
    assert!(!requests.deliver(&id, Answer::Ready));
    let again = requests.open();
    let id = again.id().to_owned();
    assert!(requests.deliver(&id, Answer::Ready));
    assert!(!requests.deliver(&id, Answer::Ready));
}

#[test]
fn request_ids_are_ids_the_service_accepts() {
    let requests = Requests::default();
    for _ in 0..5 {
        assert!(valid_id(requests.open().id()));
    }
}

#[test]
fn the_nonce_is_32_lowercase_hex_and_never_repeats() {
    let first = Nonce::mint().unwrap();
    let second = Nonce::mint().unwrap();
    assert!(is_nonce(first.as_str()));
    assert!(is_nonce(second.as_str()));
    assert_ne!(first.as_str(), second.as_str());
    // The encoding, checked against bytes made now: each byte is two lowercase hex digits, in order.
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).unwrap();
    let expected: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(Nonce::from_bytes(&bytes).as_str(), expected);
}

#[test]
fn a_nonce_shows_nothing_of_itself_and_is_wiped_when_dropped() {
    let nonce = Nonce::mint().unwrap();
    let text = nonce.as_str().to_owned();
    assert!(!format!("{nonce:?}").contains(&text));
    let mut buffer = [0u8; 32];
    getrandom::fill(&mut buffer).unwrap();
    wipe(&mut buffer);
    assert_eq!(buffer, [0u8; 32]);
}

#[test]
fn no_error_can_show_a_nonce() {
    let nonce = Nonce::mint().unwrap();
    let text = nonce.as_str().to_owned();
    for error in [
        PresenceError::InvalidHold,
        PresenceError::Forbidden,
        PresenceError::Busy,
        PresenceError::Unavailable,
        PresenceError::Timeout,
        PresenceError::Cancelled,
        PresenceError::refused("gone"),
        PresenceError::refused(&text),
        PresenceError::InvalidAnswer,
        PresenceError::Dialog,
        PresenceError::Nonce,
    ] {
        for shown in [
            format!("{error}"),
            format!("{error:?}"),
            serde_json::to_string(&error).unwrap(),
        ] {
            assert!(!shown.contains(&text), "{shown}");
        }
    }
}

#[test]
fn codes_are_stable_and_a_strange_service_code_becomes_unknown() {
    assert_eq!(PresenceError::Cancelled.code(), "cancelled");
    assert_eq!(PresenceError::Busy.code(), "busy");
    assert_eq!(PresenceError::Timeout.code(), "timeout");
    assert_eq!(
        PresenceError::refused("not_found").code(),
        "presence_refused:not_found"
    );
    for code in [
        "",
        "Gone",
        "gone now",
        "a:b",
        "<b>",
        &"x".repeat(CODE_LIMIT + 1),
    ] {
        assert_eq!(
            PresenceError::refused(code).code(),
            "presence_refused:unknown"
        );
    }
    // The page gets the code as a plain string.
    assert_eq!(
        serde_json::to_value(PresenceError::Busy).unwrap(),
        json!("busy")
    );
}

#[test]
fn the_dialog_says_exactly_what_the_designer_wrote() {
    assert_eq!(DIALOG_TITLE, "Approve this command once?");
    assert_eq!(
        dialog_body(&hold()),
        "make deploy --to prod\n\nWorker: Maya\nTask: Ship the release\n\nThis approves this one command. It cannot be reused."
    );
    assert_eq!(APPROVE_LABEL, "Approve once");
    assert_eq!(CANCEL_LABEL, "Cancel");
}

#[test]
fn a_cut_command_ends_with_an_ellipsis_and_a_whole_one_does_not() {
    let cut = dialog_body(&Hold {
        truncated: true,
        ..hold()
    });
    assert!(cut.starts_with("make deploy --to prod\u{2026}\n\nWorker:"));
    assert!(!dialog_body(&hold()).contains('\u{2026}'));
}

#[test]
fn the_body_is_plain_text_nothing_is_escaped_or_interpreted() {
    let text = Hold {
        command_shown: "echo <b>x</b> &amp; [a](http://e.test) `y` %s {0} \\n".into(),
        worker_name: "<i>Maya</i>".into(),
        task_title: "&lt;t&gt; **bold**".into(),
        ..hold()
    };
    assert_eq!(
        dialog_body(&text),
        "echo <b>x</b> &amp; [a](http://e.test) `y` %s {0} \\n\n\nWorker: <i>Maya</i>\nTask: &lt;t&gt; **bold**\n\nThis approves this one command. It cannot be reused."
    );
}

#[test]
fn the_dialog_never_makes_a_forbidden_claim_or_names_a_time() {
    let body = dialog_body(&hold()).to_lowercase();
    let text = format!("{body} {} {} {}", DIALOG_TITLE, APPROVE_LABEL, CANCEL_LABEL).to_lowercase();
    for word in [
        "secure", "tamper", "sandbox", "isolated", "only", "minute", "second", "expire", "time",
    ] {
        assert!(!text.contains(word), "{word}");
    }
}

#[test]
fn only_a_click_on_approve_once_counts() {
    assert!(approved(&MessageDialogResult::Custom(APPROVE_LABEL.into())));
    for other in [
        MessageDialogResult::Custom(CANCEL_LABEL.into()),
        MessageDialogResult::Cancel,
        MessageDialogResult::Ok,
        MessageDialogResult::Yes,
        MessageDialogResult::No,
        MessageDialogResult::default(),
    ] {
        assert!(!approved(&other));
    }
}

#[test]
fn the_lines_to_the_service_have_the_agreed_shape() {
    assert_eq!(
        describe_line("r1", "h-1"),
        json!({ "type": "presence_describe", "request_id": "r1", "hold_id": "h-1" })
    );
    let nonce = Nonce::mint().unwrap();
    assert_eq!(
        grant_line("r2", &nonce, &hold()),
        json!({
            "type": "presence_grant",
            "request_id": "r2",
            "nonce": nonce.as_str(),
            "hold_id": "h-1",
            "thread_id": "w-1",
            "task_id": "t-1",
            "command_sha256": "ab".repeat(32),
        })
    );
}

#[test]
fn the_service_answers_are_read() {
    use crate::core_process::ServiceMessage as M;
    let read = |value: Value| serde_json::from_value::<M>(value).unwrap();
    assert!(matches!(
        read(json!({ "type": "presence_ready", "request_id": "r1" })),
        M::PresenceReady { request_id } if request_id == "r1"
    ));
    assert!(matches!(
        read(json!({ "type": "presence_refused", "request_id": "r1", "code": "gone" })),
        M::PresenceRefused { request_id, code } if request_id == "r1" && code == "gone"
    ));
    let held = read(json!({
        "type": "presence_hold", "request_id": "r1", "hold_id": "h-1", "thread_id": "w-1",
        "task_id": "t-1", "command_shown": "ls", "command_sha256": "ab", "worker_name": "Maya",
        "task_title": "T", "truncated": true,
    }));
    assert!(
        matches!(held, M::PresenceHold { truncated: true, ref command_shown, .. } if command_shown == "ls")
    );
    // An older service that says nothing about a cut means not cut.
    let older = read(json!({
        "type": "presence_hold", "request_id": "r1", "hold_id": "h-1", "thread_id": "w-1",
        "task_id": "t-1", "command_shown": "ls", "command_sha256": "ab", "worker_name": "Maya",
        "task_title": "T",
    }));
    assert!(matches!(
        older,
        M::PresenceHold {
            truncated: false,
            ..
        }
    ));
}
