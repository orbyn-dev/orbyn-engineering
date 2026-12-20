use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

use tauri_plugin_dialog::MessageDialogResult;

use super::protocol::{COMMAND_LIMIT, ID_LIMIT, double_percent};
use super::runtime::{ask_with_limit_then, locked};
use super::test_support::*;
use super::*;

#[test]
fn approve_never_reopens_the_dialog() {
    let presence = Arc::new(Presence::default());
    // Cancelled: one dialog, no second one, nothing sent after.
    let shell = Fake::new(&presence);
    *locked(&shell.click) = Ok(false);
    assert!(approve(&presence, &shell, "h-1", SHORT).is_err());
    assert_eq!(locked(&shell.shown).len(), 1);
    assert_eq!(locked(&shell.sent).len(), 1);
    // The service refuses the grant: still one dialog.
    let shell = Fake::new(&presence);
    *locked(&shell.grant) = Some(Answer::Refused("gone".into()));
    assert!(approve(&presence, &shell, "h-1", SHORT).is_err());
    assert_eq!(locked(&shell.shown).len(), 1);
    // The grant times out: still one dialog.
    let shell = Fake::new(&presence);
    *locked(&shell.grant) = None;
    assert_eq!(
        approve(&presence, &shell, "h-1", SHORT),
        Err(PresenceError::Timeout)
    );
    assert_eq!(locked(&shell.shown).len(), 1);
    // Refused or silent before the dialog: none at all.
    for describe in [Some(Answer::Refused("gone".into())), None] {
        let shell = Fake::new(&presence);
        *locked(&shell.describe) = describe;
        assert!(approve(&presence, &shell, "h-1", SHORT).is_err());
        assert!(locked(&shell.shown).is_empty());
    }
    // A dialog that failed to show is not shown again.
    let shell = Fake::new(&presence);
    *locked(&shell.click) = Err(PresenceError::Unavailable);
    assert!(approve(&presence, &shell, "h-1", SHORT).is_err());
    assert_eq!(locked(&shell.shown).len(), 1);
}

/// What `rfd` 0.17.2 hands the plugin and what `tauri-plugin-dialog` 2.8.4 (`desktop.rs`, `show_message_dialog`) makes of it for
/// `OkCancelCustom(ok, cancel)`: its `Ok` becomes `Custom(ok)`, its `Cancel` becomes `Custom(cancel)`, anything else passes on.
#[derive(Clone, Debug)]
enum Rfd {
    Ok,
    Cancel,
    Custom(String),
}

fn plugin(result: Rfd, ok: &str, cancel: &str) -> MessageDialogResult {
    match result {
        Rfd::Ok => MessageDialogResult::Custom(ok.into()),
        Rfd::Cancel => MessageDialogResult::Custom(cancel.into()),
        Rfd::Custom(label) => MessageDialogResult::Custom(label),
    }
}

#[test]
fn dismissals_never_read_as_approval() {
    let (ok, cancel) = (APPROVE_LABEL, CANCEL_LABEL);
    // (platform, what the person did, what rfd returns for OkCancelCustom(ok, cancel), is an approval)
    let table = [
        // macOS: first button -> Custom(first label), second -> Custom(second label), Escape and anything else -> Cancel.
        ("macos", "click first", Rfd::Custom(ok.into()), true),
        ("macos", "click second", Rfd::Custom(cancel.into()), false),
        ("macos", "escape", Rfd::Cancel, false),
        (
            "macos",
            "return (default button)",
            Rfd::Custom(ok.into()),
            true,
        ),
        ("macos", "other modal response", Rfd::Cancel, false),
        // Windows: the OK button -> Custom(ok), the cancel button -> Custom(cancel), close box, Alt+F4, a failed call -> Cancel.
        ("windows", "click ok", Rfd::Custom(ok.into()), true),
        ("windows", "click cancel", Rfd::Custom(cancel.into()), false),
        ("windows", "close box", Rfd::Cancel, false),
        ("windows", "alt+f4", Rfd::Cancel, false),
        ("windows", "failed call", Rfd::Cancel, false),
        (
            "windows",
            "return (default button)",
            Rfd::Custom(ok.into()),
            true,
        ),
        // Linux (GTK): rfd gives Ok or Cancel and the plugin maps them to the labels; delete-event is Cancel.
        ("linux", "click ok", Rfd::Ok, true),
        ("linux", "click cancel", Rfd::Cancel, false),
        ("linux", "close or escape", Rfd::Cancel, false),
    ];
    for (platform, event, result, expected) in table {
        let seen = plugin(result, ok, cancel);
        assert_eq!(approved(&seen), expected, "{platform}: {event}: {seen:?}");
    }
    // Whatever else could come back, only a click on the Approve label approves.
    for other in [
        MessageDialogResult::Cancel,
        MessageDialogResult::Ok,
        MessageDialogResult::Custom(CANCEL_LABEL.into()),
        MessageDialogResult::Custom(String::new()),
        MessageDialogResult::Custom(format!("{APPROVE_LABEL} ")),
    ] {
        assert!(!approved(&other), "{other:?}");
    }
}

#[test]
fn invisible_characters_in_the_text_are_refused() {
    for c in concat!(
        "\u{0}\u{7}\u{1B}\u{85}\t\n\u{00AD}\u{200B}\u{200E}\u{200F}\u{2028}\u{2029}\u{202A}\u{202E}",
        "\u{2066}\u{2067}\u{2069}\u{2060}\u{3164}\u{FE0F}\u{FEFF}\u{E0041}\u{FFA0}",
        "\u{0600}\u{0605}\u{06DD}\u{070F}\u{08E2}\u{13430}\u{1343F}"
    )
    .chars()
    {
        for bad in [
            Hold {
                command_shown: format!("a{c}b"),
                ..hold()
            },
            Hold {
                worker_name: format!("a{c}b"),
                ..hold()
            },
            Hold {
                task_title: format!("a{c}b"),
                ..hold()
            },
        ] {
            assert!(!bad.is_showable(), "U+{:04X}", c as u32);
        }
    }
    // The service's visible marks and other scripts are fine.
    let ok = Hold {
        command_shown: "echo \u{23CE}\u{FFFD} \u{65E5}\u{672C} \u{1F680}".into(),
        ..hold()
    };
    assert!(ok.is_showable());
}

#[test]
fn a_dialog_nobody_answers_ends_the_approval_but_not_the_dialog() {
    let presence = Presence::default();
    let flag = presence.dialog_flag();
    let (release, held) = channel::<()>();
    let (closed, wait_closed) = channel::<()>();
    let result = ask_with_limit_then(
        &flag,
        Duration::from_millis(30),
        move || {
            let _ = held.recv();
            true
        },
        move || {
            let _ = closed.send(());
        },
    );
    // The late click is thrown away: the person's wait ended in a timeout, not an approval.
    assert_eq!(result, Err(PresenceError::Timeout));
    // The dialog is still up: nothing new starts, and no second dialog opens.
    assert_eq!(presence.begin().err(), Some(PresenceError::Busy));
    assert_eq!(
        ask_with_limit(&flag, SHORT, || true),
        Err(PresenceError::Busy)
    );
    // Once it is gone, the next approval can.
    drop(release);
    wait_closed
        .recv_timeout(Duration::from_secs(1))
        .expect("the dialog thread exited");
    assert!(presence.begin().is_ok());
    assert_eq!(ask_with_limit(&flag, SHORT, || true), Ok(true));
}

#[test]
fn a_percent_sign_in_a_command_is_never_a_format() {
    for text in ["date +%s", "%n", "%.0s", "100%", "%%", "a%sb%nc", "%", ""] {
        let safe = double_percent(text);
        // Read as a printf format, every `%` must be the start of `%%`.
        let mut chars = safe.chars();
        while let Some(c) = chars.next() {
            if c == '%' {
                assert_eq!(chars.next(), Some('%'), "{text:?} -> {safe:?}");
            }
        }
        // And the person still reads the same text once the format is applied.
        assert_eq!(safe.replace("%%", "%"), text);
    }
    let hold = Hold {
        command_shown: "date +%s; echo %n".into(),
        worker_name: "50%".into(),
        task_title: "%s".into(),
        ..hold()
    };
    let body = platform_body(dialog_body(&hold));
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        assert_eq!(body, dialog_body(&hold));
    } else {
        assert_eq!(body, double_percent(&dialog_body(&hold)));
        assert!(!body.replace("%%", "").contains('%'));
    }
}

#[test]
fn the_labels_differ_and_the_limit_is_generous() {
    assert_ne!(APPROVE_LABEL, CANCEL_LABEL);
    assert!(PERSON_LIMIT >= Duration::from_secs(300));
}

#[test]
fn approving_returns_the_nonce_the_service_was_given_bound_to_its_own_hold() {
    let presence = Arc::new(Presence::default());
    let shell = Fake::new(&presence);
    let nonce = approve(&presence, &shell, "h-1", SHORT).unwrap();
    assert!(is_nonce(&nonce));
    let sent = locked(&shell.sent);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["type"], "presence_describe");
    assert_eq!(sent[0]["hold_id"], "h-1");
    let grant = &sent[1];
    assert_eq!(grant["type"], "presence_grant");
    assert_eq!(grant["nonce"], nonce.as_str());
    for (key, value) in [
        ("hold_id", "h-1"),
        ("thread_id", "w-1"),
        ("task_id", "t-1"),
        ("command_sha256", &"ab".repeat(32)),
    ] {
        assert_eq!(grant[key], value, "{key}");
    }
    assert_ne!(sent[0]["request_id"], grant["request_id"]);
    assert_eq!(presence.requests().waiting(), 0);
}

#[test]
fn the_grant_takes_its_ids_from_the_service_not_the_caller() {
    let presence = Arc::new(Presence::default());
    let shell = Fake::new(&presence);
    *locked(&shell.describe) = Some(Answer::Hold(Hold {
        thread_id: "w-from-service".into(),
        ..hold()
    }));
    approve(&presence, &shell, "h-1", SHORT).unwrap();
    assert_eq!(locked(&shell.sent)[1]["thread_id"], "w-from-service");
}

#[test]
fn cancel_returns_cancelled_and_sends_no_grant() {
    let presence = Arc::new(Presence::default());
    let shell = Fake::new(&presence);
    *locked(&shell.click) = Ok(false);
    assert_eq!(
        approve(&presence, &shell, "h-1", SHORT),
        Err(PresenceError::Cancelled)
    );
    let sent = locked(&shell.sent);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["type"], "presence_describe");
}

#[test]
fn a_service_refusal_names_its_code_and_shows_nothing() {
    let presence = Arc::new(Presence::default());
    let shell = Fake::new(&presence);
    *locked(&shell.describe) = Some(Answer::Refused("gone".into()));
    let error = approve(&presence, &shell, "h-1", SHORT).unwrap_err();
    assert_eq!(error.code(), "presence_refused:gone");
    assert!(locked(&shell.shown).is_empty());
}

#[test]
fn a_refused_grant_returns_no_nonce() {
    let presence = Arc::new(Presence::default());
    let shell = Fake::new(&presence);
    *locked(&shell.grant) = Some(Answer::Refused("mismatch".into()));
    assert_eq!(
        approve(&presence, &shell, "h-1", SHORT),
        Err(PresenceError::Refused("mismatch".into()))
    );
}

#[test]
fn a_silent_service_times_out_at_either_step() {
    let presence = Arc::new(Presence::default());
    let shell = Fake::new(&presence);
    *locked(&shell.describe) = None;
    assert_eq!(
        approve(&presence, &shell, "h-1", SHORT),
        Err(PresenceError::Timeout)
    );
    assert!(locked(&shell.shown).is_empty());
    assert_eq!(presence.requests().waiting(), 0);

    let shell = Fake::new(&presence);
    *locked(&shell.grant) = None;
    assert_eq!(
        approve(&presence, &shell, "h-1", SHORT),
        Err(PresenceError::Timeout)
    );
    assert_eq!(presence.requests().waiting(), 0);
}

#[test]
fn no_service_is_unavailable_and_sends_nothing() {
    let presence = Arc::new(Presence::default());
    let mut shell = Fake::new(&presence);
    shell.running = false;
    assert_eq!(
        approve(&presence, &shell, "h-1", SHORT),
        Err(PresenceError::Unavailable)
    );
    assert!(locked(&shell.sent).is_empty());
}

#[test]
fn an_answer_for_another_hold_or_with_control_characters_is_refused() {
    let presence = Arc::new(Presence::default());
    for bad in [
        Hold {
            hold_id: "h-2".into(),
            ..hold()
        },
        Hold {
            command_shown: "ls\nWorker: someone else".into(),
            ..hold()
        },
        Hold {
            task_title: "x\u{1b}[2J".into(),
            ..hold()
        },
        Hold {
            command_sha256: "not hex".into(),
            ..hold()
        },
        Hold {
            command_shown: String::new(),
            ..hold()
        },
        Hold {
            command_shown: "x".repeat(COMMAND_LIMIT + 1),
            ..hold()
        },
    ] {
        let shell = Fake::new(&presence);
        *locked(&shell.describe) = Some(Answer::Hold(bad));
        assert_eq!(
            approve(&presence, &shell, "h-1", SHORT),
            Err(PresenceError::InvalidAnswer)
        );
        assert!(locked(&shell.shown).is_empty());
    }
    // The wrong kind of answer for a request is refused too.
    let shell = Fake::new(&presence);
    *locked(&shell.describe) = Some(Answer::Ready);
    assert_eq!(
        approve(&presence, &shell, "h-1", SHORT),
        Err(PresenceError::InvalidAnswer)
    );
}

#[test]
fn a_bad_hold_id_never_reaches_the_service() {
    let presence = Arc::new(Presence::default());
    let shell = Fake::new(&presence);
    for id in [
        "",
        "a b",
        "../x",
        "h\n1",
        &"h".repeat(ID_LIMIT + 1),
        "h\u{e9}",
    ] {
        assert_eq!(
            approve(&presence, &shell, id, SHORT),
            Err(PresenceError::InvalidHold)
        );
    }
    assert!(locked(&shell.sent).is_empty());
}
