use std::sync::{Arc, Barrier, Mutex, mpsc};

use super::ShortcutApplyError::{Claim, RegisterFailed};
use super::ShortcutClaimError::{Conflict, InvalidShortcut};
use super::ShortcutConflict::{OwnedBy, ReservedPanicKey};
use super::ShortcutOwner::{PointAndChat, QuickLauncher, Voice};
use super::*;

#[test]
fn normalizes_aliases_case_whitespace_single_space_and_ordering() {
    for s in [
        "Alt+Space",
        "Option+Space",
        "option+space",
        " Opt + Spacebar ",
        "Option+Alt+Space",
        "Alt+ ",
        "Option+ ",
    ] {
        assert_eq!(normalize_shortcut_key(s), "alt+space", "{s}");
    }
    assert_eq!(normalize_shortcut_key(" "), "space");
    assert_eq!(normalize_shortcut_key("Ctrl+ "), "ctrl+space");
    assert_eq!(normalize_shortcut_key("Ctrl+Shift+ "), "ctrl+shift+space");

    for s in ["Cmd+Shift+9", "Meta+Shift+9", "Shift+Command+Digit9"] {
        assert_eq!(normalize_shortcut_key(s), "meta+shift+9", "{s}");
    }
    assert_eq!(normalize_shortcut_key("Control+Option+KeyK"), "ctrl+alt+k");
    for bad in [
        "",
        "  ",
        "   ",
        "\t",
        "Option+",
        "Alt+  ",
        " +Space",
        " +Alt",
        "+Space",
        "Cmd+Shift",
        "Cmd+A+B",
        "Double+A",
        "Double+ ",
        "A+ ",
    ] {
        assert_eq!(normalize_shortcut_key(bad), "", "{bad}");
    }
}

#[test]
fn rejects_reserved_panic_keys_and_invalid_chords() {
    let c = ShortcutCoordinator::new();
    c.try_claim(Voice, "Option+Shift+Space").unwrap();
    assert_eq!(c.try_claim(Voice, "   "), Err(InvalidShortcut));
    assert_eq!(c.try_claim(Voice, ""), Err(InvalidShortcut));
    for key in [
        "Escape",
        "esc",
        "Double-Esc",
        "double-escape",
        "Double Esc",
        "Double+Esc",
    ] {
        assert!(is_reserved_panic_key(key), "{key}");
        assert_eq!(c.conflicts_with(Voice, key), Some(ReservedPanicKey));
        assert_eq!(c.try_claim(Voice, key), Err(Conflict(ReservedPanicKey)));
    }
    assert_eq!(c.current_for(Voice).as_deref(), Some("alt+shift+space"));
}

#[test]
fn detects_conflicts_and_allows_reclaiming_own_chord() {
    let c = ShortcutCoordinator::new();
    let first = c.try_claim(QuickLauncher, "Option+Space").unwrap();
    assert_eq!(
        (first.claimed.as_str(), first.previous),
        ("alt+space", None)
    );
    assert_eq!(
        c.conflicts_with(Voice, "Alt+Space"),
        Some(OwnedBy(QuickLauncher))
    );
    assert_eq!(
        c.try_claim(Voice, "option+space"),
        Err(Conflict(OwnedBy(QuickLauncher)))
    );

    assert_eq!(c.conflicts_with(QuickLauncher, "Alt+Space"), None);
    let reclaimed = c.try_claim(QuickLauncher, "Alt+ ").unwrap();
    assert_eq!(reclaimed.previous.as_deref(), Some("alt+space"));
    assert!(reclaimed.generation > first.generation);

    c.try_claim(PointAndChat, "Cmd+Shift+9").unwrap();
    assert_eq!(
        c.try_claim(Voice, "Meta+Shift+9"),
        Err(Conflict(OwnedBy(PointAndChat)))
    );
    assert_eq!(c.release(QuickLauncher).as_deref(), Some("alt+space"));
    assert_eq!(c.release(QuickLauncher), None);
    assert!(c.try_claim(Voice, "Alt+Space").is_ok());
}

#[test]
fn rollback_restores_previous_and_rejects_stale_and_aba_claims() {
    let c = ShortcutCoordinator::new();
    c.try_claim(QuickLauncher, "Alt+Space").unwrap();
    let mut restored_os = Vec::new();
    let err = c
        .apply_with_rollback(
            QuickLauncher,
            "Option+Shift+K",
            |k, p| {
                assert_eq!((k, p), ("alt+shift+k", Some("alt+space")));
                Err::<(), _>("os busy")
            },
            |p| {
                restored_os.push(p.to_owned());
                Ok(())
            },
        )
        .unwrap_err();
    assert_eq!(
        err,
        RegisterFailed {
            error: "os busy",
            restored: Some("alt+space".into()),
            restore_error: None,
        }
    );
    assert_eq!(restored_os, vec!["alt+space"]);
    assert_eq!(c.current_for(QuickLauncher).as_deref(), Some("alt+space"));
    assert!(c.try_claim(Voice, "Alt+Shift+K").is_ok());

    // Brand-new owner rollback leaves it cleanly unbound without invoking restore_os.
    let mut called = false;
    let err = c
        .apply_with_rollback(
            PointAndChat,
            "Cmd+Shift+8",
            |_, _| Err::<(), _>("os busy"),
            |_| {
                called = true;
                Ok(())
            },
        )
        .unwrap_err();
    assert_eq!(
        err,
        RegisterFailed {
            error: "os busy",
            restored: None,
            restore_error: None,
        }
    );
    assert!(!called && c.current_for(PointAndChat).is_none());

    // Stale claim after moving to a different key is ignored.
    let stale = c.try_claim(Voice, "Alt+Shift+V").unwrap();
    let moved = c.try_claim(Voice, "Alt+Shift+M").unwrap();
    assert_eq!(c.rollback(&stale), Ok(None));
    assert_eq!(c.current_for(Voice).as_deref(), Some("alt+shift+m"));
    assert!(c.try_claim(QuickLauncher, "Alt+Shift+V").is_ok());
    assert_eq!(c.rollback(&moved), Err(Conflict(OwnedBy(QuickLauncher))));
    assert_eq!(c.current_for(Voice), None);

    // Stale ABA claim: release and re-claim of the same chord gets a newer generation.
    let aba_old = c.try_claim(PointAndChat, "Cmd+Shift+7").unwrap();
    assert_eq!(c.release(PointAndChat).as_deref(), Some("meta+shift+7"));
    let aba_new = c.try_claim(PointAndChat, "Cmd+Shift+7").unwrap();
    assert!(aba_new.generation > aba_old.generation);
    assert_eq!(c.rollback(&aba_old), Ok(None));
    assert_eq!(c.current_for(PointAndChat).as_deref(), Some("meta+shift+7"));
}

#[test]
fn apply_with_rollback_handles_failed_same_chord_fallible_restore_and_rollback_conflict() {
    let c = ShortcutCoordinator::new();
    c.try_claim(QuickLauncher, "Alt+Space").unwrap();

    // Failed same-chord re-claim releases owner cleanly without invoking restore_os.
    let mut restore_called = false;
    let err = c
        .apply_with_rollback(
            QuickLauncher,
            "Option+Space",
            |_, _| Err::<(), _>("os rejected"),
            |_| {
                restore_called = true;
                Ok(())
            },
        )
        .unwrap_err();
    assert_eq!(
        err,
        RegisterFailed {
            error: "os rejected",
            restored: None,
            restore_error: None,
        }
    );
    assert!(!restore_called);
    assert_eq!(c.current_for(QuickLauncher), None);

    // Fallible restore_os: if restore_os fails, release owner in state and report restore_error.
    c.try_claim(QuickLauncher, "Alt+Space").unwrap();
    let err = c
        .apply_with_rollback(
            QuickLauncher,
            "Option+Shift+K",
            |_, _| Err::<(), _>("register failed"),
            |prev| {
                assert_eq!(prev, "alt+space");
                Err("os restore failed".to_owned())
            },
        )
        .unwrap_err();
    assert_eq!(
        err,
        RegisterFailed {
            error: "register failed",
            restored: None,
            restore_error: Some("os restore failed".into()),
        }
    );
    assert_eq!(c.current_for(QuickLauncher), None);
    assert!(c.try_claim(Voice, "Alt+Space").is_ok());
    assert!(c.try_claim(PointAndChat, "Alt+Shift+K").is_ok());

    // Rollback conflict: if another owner claims `previous` mid-register, conflict is preserved.
    c.release(Voice);
    c.release(PointAndChat);
    c.try_claim(QuickLauncher, "Alt+Space").unwrap();
    let mut restore_called = false;
    let err = c
        .apply_with_rollback(
            QuickLauncher,
            "Option+Shift+K",
            |_, _| {
                c.try_claim(Voice, "Alt+Space").unwrap();
                Err::<(), _>("os busy")
            },
            |_| {
                restore_called = true;
                Ok(())
            },
        )
        .unwrap_err();
    assert_eq!(
        err,
        RegisterFailed {
            error: "os busy",
            restored: None,
            restore_error: Some(ShortcutConflict::OwnedBy(Voice).to_string()),
        }
    );
    assert!(!restore_called);
    assert_eq!(c.current_for(QuickLauncher), None);
    assert_eq!(c.current_for(Voice).as_deref(), Some("alt+space"));
}

#[test]
fn concurrent_claims_allow_only_one_owner_to_win() {
    let c = Arc::new(ShortcutCoordinator::new());
    let b = Arc::new(Barrier::new(3));
    let racers = [
        (Voice, "Option+Space"),
        (QuickLauncher, "Alt+Space"),
        (PointAndChat, "option+space"),
    ];
    let handles: Vec<_> = racers
        .into_iter()
        .map(|(owner, chord)| {
            let (c, b) = (Arc::clone(&c), Arc::clone(&b));
            std::thread::spawn(move || {
                b.wait();
                (owner, c.try_claim(owner, chord))
            })
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let winners: Vec<_> = results
        .iter()
        .filter_map(|(o, r)| r.is_ok().then_some(*o))
        .collect();
    assert_eq!(winners.len(), 1);
    assert_eq!(c.current_for(winners[0]).as_deref(), Some("alt+space"));
    for (owner, res) in results {
        if owner != winners[0] {
            assert_eq!(res, Err(Conflict(OwnedBy(winners[0]))));
        }
    }
}

#[test]
fn concurrent_apply_with_rollback_serializes_os_ops_and_keeps_reads_nonblocking() {
    let c = Arc::new(ShortcutCoordinator::new());
    c.try_claim(QuickLauncher, "Alt+Space").unwrap();

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let log = Arc::new(Mutex::new(Vec::<String>::new()));

    let c1 = Arc::clone(&c);
    let log1 = Arc::clone(&log);
    let t1 = std::thread::spawn(move || {
        c1.apply_with_rollback(
            QuickLauncher,
            "Option+Shift+K",
            |k, prev| {
                log1.lock()
                    .unwrap()
                    .push(format!("t1:register:{k}:prev={prev:?}"));
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Err::<(), _>("os busy")
            },
            |prev| {
                log1.lock().unwrap().push(format!("t1:restore:{prev}"));
                Ok(())
            },
        )
    });

    // Wait until t1 is inside `register`, then verify read queries do not block on `apply_lock`.
    entered_rx.recv().unwrap();
    assert_eq!(c.current_for(QuickLauncher).as_deref(), Some("alt+shift+k"));
    assert_eq!(
        c.conflicts_with(Voice, "Option+Shift+K"),
        Some(OwnedBy(QuickLauncher))
    );

    // Start t2 while t1 holds `apply_lock`: t2 must wait for t1's rollback+restore so it sees
    // committed `alt+space` as `previous` (never uncommitted `alt+shift+k`).
    let (t2_started_tx, t2_started_rx) = mpsc::channel();
    let c2 = Arc::clone(&c);
    let log2 = Arc::clone(&log);
    let t2 = std::thread::spawn(move || {
        t2_started_tx.send(()).unwrap();
        c2.apply_with_rollback(
            QuickLauncher,
            "Option+Shift+M",
            |k, prev| {
                log2.lock()
                    .unwrap()
                    .push(format!("t2:register:{k}:prev={prev:?}"));
                Ok::<_, &str>(())
            },
            |_| Ok(()),
        )
    });

    t2_started_rx.recv().unwrap();
    release_tx.send(()).unwrap();
    assert_eq!(
        t1.join().unwrap(),
        Err(RegisterFailed {
            error: "os busy",
            restored: Some("alt+space".into()),
            restore_error: None,
        })
    );
    assert_eq!(t2.join().unwrap(), Ok(()));
    assert_eq!(c.current_for(QuickLauncher).as_deref(), Some("alt+shift+m"));
    assert_eq!(
        *log.lock().unwrap(),
        vec![
            r#"t1:register:alt+shift+k:prev=Some("alt+space")"#,
            "t1:restore:alt+space",
            r#"t2:register:alt+shift+m:prev=Some("alt+space")"#,
        ]
    );

    // Cross-owner race on apply_with_rollback: exactly one owner wins and invokes `register`.
    let race_coord = Arc::new(ShortcutCoordinator::new());
    let barrier = Arc::new(Barrier::new(3));
    let register_calls = Arc::new(Mutex::new(Vec::<ShortcutOwner>::new()));
    let racers = [
        (Voice, "Option+Space"),
        (QuickLauncher, "Alt+ "),
        (PointAndChat, "option+space"),
    ];
    let handles: Vec<_> = racers
        .into_iter()
        .map(|(owner, chord)| {
            let (coord, barrier, calls) = (
                Arc::clone(&race_coord),
                Arc::clone(&barrier),
                Arc::clone(&register_calls),
            );
            std::thread::spawn(move || {
                barrier.wait();
                let res = coord.apply_with_rollback(
                    owner,
                    chord,
                    |_, _| {
                        calls.lock().unwrap().push(owner);
                        Ok::<_, &str>(())
                    },
                    |_| Ok(()),
                );
                (owner, res)
            })
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let calls = register_calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    let winner = calls[0];
    for (owner, res) in results {
        if owner == winner {
            assert_eq!(res, Ok(()));
        } else {
            assert_eq!(res, Err(Claim(Conflict(OwnedBy(winner)))));
        }
    }
}
