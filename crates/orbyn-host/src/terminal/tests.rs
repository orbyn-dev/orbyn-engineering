use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::pty::{Scrollback, lock, retire_control};
use super::spawn::{fish_features, spawn, take_cursor_query};
use super::{cwd_of, *};

#[test]
fn a_quoted_program_path_with_plain_arguments_runs_without_a_shell() {
    let plain = |line: &str| plain_quoted_invocation(line);
    assert_eq!(
        plain(r#""C:\Program Files\Tool\tool.exe" --flag "two words" x"#),
        Some((
            r"C:\Program Files\Tool\tool.exe".to_string(),
            vec!["--flag".into(), "two words".into(), "x".into()]
        ))
    );
    assert_eq!(
        plain(r#"  "C:\a b\T.EXE"  "#),
        Some((r"C:\a b\T.EXE".to_string(), vec![]))
    );
    assert_eq!(
        plain(r#""C:\Program Files (x86)\Tool\tool.exe" --flag"#),
        Some((
            r"C:\Program Files (x86)\Tool\tool.exe".to_string(),
            vec!["--flag".into()]
        ))
    );
    assert_eq!(
        plain(r#""C:\a b\t.exe" "" y"#).map(|(_, args)| args),
        Some(vec![String::new(), "y".into()])
    );
}

#[test]
fn a_line_that_needs_cmd_keeps_its_shell() {
    for line in [
        "npm test",
        r"C:\tools\a.exe --x",
        r#""C:\a b\run.cmd" x"#,
        r#""C:\a b\t.exe" x && echo done"#,
        r#""C:\a b\t.exe" > out.txt"#,
        r#""C:\a b\t.exe" %PATH%"#,
        r#""%ProgramFiles%\Tool\tool.exe" --flag"#,
        r#""C:\a b\t.exe"x"#,
        r#""C:\a b\t.exe" "unclosed"#,
        r#""""#,
    ] {
        assert_eq!(plain_quoted_invocation(line), None, "{line}");
    }
}

#[test]
fn retiring_control_drops_once_without_holding_the_slot_lock() {
    struct Probe {
        slot: std::sync::Weak<Mutex<Option<Probe>>>,
        drops: Arc<std::sync::atomic::AtomicUsize>,
    }
    impl Drop for Probe {
        fn drop(&mut self) {
            let slot = self.slot.upgrade().unwrap();
            assert!(
                slot.try_lock().unwrap().is_none(),
                "teardown cannot retain the control lock"
            );
            self.drops.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let slot = Arc::new(Mutex::new(None));
    let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    *lock(&slot) = Some(Probe {
        slot: Arc::downgrade(&slot),
        drops: drops.clone(),
    });
    retire_control(&slot);
    retire_control(&slot);
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn a_terminal_with_run_secrets_keeps_no_command_blocks() {
    use crate::blocks::TerminalBlocks;
    use orbyn_util::util::primitives::literal_masker::LiteralMasker;

    let dir = orbyn_util::testing::TempDir::new();
    let spec = |engine| PtySpec {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "true".into()],
        cwd: dir.path().to_owned(),
        cols: 80,
        rows: 24,
        engine,
    };
    let blocks = || Some(Arc::new(TerminalBlocks::new(None, "t", "main")));
    let masker = LiteralMasker::new(&[("KEY", "value-1")]).unwrap();
    let secrets = RunSecrets {
        env: Vec::new(),
        mask: masker,
    };
    let plain = spawn(spec(false), None, blocks(), false).unwrap();
    assert!(plain.blocks().is_some());
    let masked = spawn(spec(false), Some(secrets), blocks(), false).unwrap();
    assert!(masked.blocks().is_none());
}

#[cfg(windows)]
#[tokio::test]
async fn conpty_child_exit_releases_control_and_drains_output_to_eof() {
    let dir = orbyn_util::testing::TempDir::new();
    let session = spawn(
        PtySpec {
            program: std::env::var_os("ComSpec")
                .map(PathBuf::from)
                .unwrap_or_else(|| "cmd.exe".into()),
            args: ["/D", "/C", "echo conpty-final-output"]
                .into_iter()
                .map(Into::into)
                .collect(),
            cwd: dir.path().to_owned(),
            cols: 80,
            rows: 24,
            engine: false,
        },
        None,
        None,
        false,
    )
    .unwrap();
    let mut exit = session.exited();
    let mut output = session.output_state();
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while exit.borrow().is_none() {
            exit.changed().await.unwrap();
        }
        while *output.borrow() == PtyOutputState::Reading {
            output.changed().await.unwrap();
        }
    })
    .await
    .expect("direct-child exit must retire ConPTY while its reader drains to EOF");
    assert_eq!(session.exit_code(), Some(0));
    assert_eq!(*output.borrow(), PtyOutputState::Ended);
    assert!(lock(&session.master).is_none());
    let (replay, _) = session.attach();
    assert!(String::from_utf8_lossy(&replay).contains("conpty-final-output"));
    assert!(!session.is_alive());
}

/// A command that starts a console and stays in it, so a resize has a live pty to act on.
fn keep_alive_command() -> &'static str {
    #[cfg(windows)]
    {
        "ping -n 30 127.0.0.1 >nul"
    }
    #[cfg(not(windows))]
    {
        "sleep 30"
    }
}

/// The repaint window is published under the terminal's control, not before taking it: a call
/// that is still queued for the control must not have a window open, or another resize's
/// rollback could find and close a window that call had not opened yet.
#[tokio::test]
async fn a_resize_publishes_its_window_under_the_control() {
    let dir = orbyn_util::testing::TempDir::new();
    let (program, args) = shell_command(keep_alive_command());
    let session = spawn(
        PtySpec {
            program,
            args,
            cwd: dir.path().to_owned(),
            cols: 80,
            rows: 24,
            engine: false,
        },
        None,
        None,
        false,
    )
    .unwrap();
    assert!(!session.repainting(), "nothing has been resized yet");
    // Held from the test, so the spawned resize cannot reach its native call.
    let control = lock(&session.master);
    let resizing = {
        let session = session.clone();
        std::thread::spawn(move || session.resize(80, 6))
    };
    // The resize is queued for the control, so its window stays unpublished: on the other
    // order it publishes before taking the control, and this sees it open.
    let deadline = Instant::now() + Duration::from_millis(250);
    while Instant::now() < deadline {
        assert!(
            session.resized_at().is_none(),
            "the window is published under the control, not before taking it"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(control);
    resizing.join().unwrap().unwrap();
    assert!(
        session.repainting(),
        "the call returns inside the window it opened"
    );
    assert!(session.resized_at().is_some());
}

/// A failed resize restores the record it found instead of clearing it. An older resize's
/// window can still be live with its repaint unread: clearing it would read that repaint as
/// the program printing and clear the item it was keeping.
#[tokio::test]
async fn a_failed_resize_puts_back_the_window_that_was_open() {
    let dir = orbyn_util::testing::TempDir::new();
    let (program, args) = shell_command(keep_alive_command());
    let session = spawn(
        PtySpec {
            program,
            args,
            cwd: dir.path().to_owned(),
            cols: 80,
            rows: 24,
            engine: false,
        },
        None,
        None,
        false,
    )
    .unwrap();
    session.resize(80, 6).unwrap();
    let first = session
        .resized_at()
        .expect("a resize that worked opens its window");
    // Teardown nulls the control, so the next call has nothing to resize and fails.
    retire_control(&session.master);
    let failed = session.resize(80, 8);
    assert!(failed.is_err(), "a resize with no control cannot run");
    assert_eq!(
        session.resized_at(),
        Some(first),
        "a failed call puts back the window it found, it does not clear it"
    );
    assert!(session.repainting(), "the older window is still live");
}

/// With no earlier window, the rollback leaves none: a failed resize must not leave a window
/// of its own either.
#[tokio::test]
async fn a_failed_resize_leaves_no_window_when_none_was_open() {
    let dir = orbyn_util::testing::TempDir::new();
    let (program, args) = shell_command(keep_alive_command());
    let session = spawn(
        PtySpec {
            program,
            args,
            cwd: dir.path().to_owned(),
            cols: 80,
            rows: 24,
            engine: false,
        },
        None,
        None,
        false,
    )
    .unwrap();
    retire_control(&session.master);
    let failed = session.resize(80, 8);
    assert!(failed.is_err(), "a resize with no control cannot run");
    assert!(
        session.resized_at().is_none(),
        "a failed resize opens no window and has none to restore"
    );
    assert!(!session.repainting());
}

#[test]
fn a_cursor_query_is_taken_once_and_the_rest_of_the_output_stays() {
    let mut chunk = b"\x1b[?9001h\x1b[6nready".to_vec();
    assert!(take_cursor_query(&mut chunk));
    assert_eq!(chunk, b"\x1b[?9001hready");
    assert!(!take_cursor_query(&mut chunk));
    assert_eq!(chunk, b"\x1b[?9001hready");
}

#[test]
fn windows_prefers_a_native_powershell_and_never_a_script_or_posix_path() {
    let comspec = || Some("C:\\Windows\\cmd.exe".into());
    let installed = |pwsh: Option<&str>, windows: Option<&str>| {
        let (pwsh, windows) = (pwsh.map(PathBuf::from), windows.map(PathBuf::from));
        move |name: &str| {
            if name == "pwsh" {
                pwsh.clone()
            } else {
                windows.clone()
            }
        }
    };
    assert_eq!(
        windows_shell(
            installed(Some("C:/p/pwsh.exe"), Some("C:/w/powershell.exe")),
            comspec()
        ),
        PathBuf::from("C:/p/pwsh.exe")
    );
    assert_eq!(
        windows_shell(
            installed(Some("C:/p/pwsh.cmd"), Some("C:/w/powershell.exe")),
            comspec()
        ),
        PathBuf::from("C:/w/powershell.exe"),
        "a shim is not a shell"
    );
    assert_eq!(
        windows_shell(installed(None, None), comspec()),
        PathBuf::from("C:\\Windows\\cmd.exe")
    );
    assert_eq!(
        windows_shell(installed(None, None), None),
        PathBuf::from("cmd.exe")
    );
}

#[test]
fn scrollback_is_cut_at_lines_and_at_bytes() {
    let mut back = Scrollback::default();
    back.push(b"one\ntwo\nthree\n", 100, 2);
    assert_eq!(
        back.bytes.iter().copied().collect::<Vec<u8>>(),
        b"two\nthree\n"
    );
    assert_eq!(back.lines, 2);
    let mut back = Scrollback::default();
    back.push(b"aaaa\nbbbb\n", 6, 100);
    assert_eq!(back.bytes.iter().copied().collect::<Vec<u8>>(), b"bbbb\n");
    assert_eq!(back.lines, 1);
}

#[test]
fn scrollback_byte_trim_preserves_utf8_and_complete_lines() {
    let trim = |input: &[u8], max_bytes: usize| {
        let mut back = Scrollback::default();
        back.push(input, max_bytes, 100);
        (back.bytes.iter().copied().collect::<Vec<u8>>(), back.lines)
    };
    let (kept, lines) = trim("🦀🦀🦀".as_bytes(), 10);
    assert_eq!((std::str::from_utf8(&kept).unwrap(), lines), ("🦀🦀", 0));

    let (kept, lines) = trim("🦀🦀\n".as_bytes(), 7);
    assert_eq!((std::str::from_utf8(&kept).unwrap(), lines), ("🦀\n", 1));

    assert_eq!(
        trim(b"\x1b[31mred\x1b[0m\nplain\n", 12),
        (b"plain\n".to_vec(), 1)
    );
    assert_eq!(
        trim(b"\x1b[31mhello\nworld\n", 15),
        (b"world\n".to_vec(), 1)
    );
    assert_eq!(trim(b"line\n", 0), (Vec::new(), 0));
}

#[test]
fn terminal_titles_are_trimmed_capped_and_reject_empty_or_control_chars() {
    assert_eq!(validate_title("  Build  ").unwrap(), "Build");
    assert_eq!(validate_title(&"a".repeat(120)).unwrap(), "a".repeat(80));
    assert_eq!(validate_title(&"🦀".repeat(90)).unwrap(), "🦀".repeat(80));
    assert_eq!(
        validate_title(&format!("{}   extra", "b".repeat(79))).unwrap(),
        "b".repeat(79)
    );
    for bad in [
        "",
        "   ",
        "bad\x00title",
        "bad\x1ftitle",
        "\x1b[31mred",
        "bad\x7ftitle",
        "line1\nline2",
        "tab\there",
        "cr\rhere",
    ] {
        assert!(
            matches!(validate_title(bad), Err(CoreError::Invalid(_))),
            "{bad:?}"
        );
    }
    let manager = TerminalManager::default();
    assert!(matches!(
        manager.rename("th", "x", "   "),
        Err(CoreError::Invalid(_))
    ));
    assert!(matches!(
        manager.rename("th", "x", "ok\x07"),
        Err(CoreError::Invalid(_))
    ));
}

#[test]
fn only_fish_gets_the_startup_flag() {
    assert!(fish_features(std::path::Path::new("/bin/zsh")).is_none());
    let flag = fish_features(std::path::Path::new("/usr/bin/fish")).unwrap();
    assert!(flag.ends_with("no-query-term"));
}

#[tokio::test]
async fn terminal_info_records_starting_cwd_for_each_terminal() {
    let dir_a = orbyn_util::testing::TempDir::new();
    let dir_b = orbyn_util::testing::TempDir::new();
    let manager = TerminalManager::default();
    let make_spec = |cwd: PathBuf| {
        let (program, args) = shell_command(keep_alive_command());
        PtySpec {
            program,
            args,
            cwd,
            cols: 80,
            rows: 24,
            engine: false,
        }
    };
    let label = |title: &str| TerminalLabel {
        title: Some(title.to_owned()),
        group: Some("g1".to_owned()),
        direction: None,
        script: None,
    };
    let first = manager
        .open_named("th", "t1", label("dev"), make_spec(dir_a.path().to_owned()))
        .unwrap();
    let second = manager
        .open_named("th", "t2", label("dev"), make_spec(dir_b.path().to_owned()))
        .unwrap();
    let expected_a = Some(dir_a.path().to_string_lossy().into_owned());
    let expected_b = Some(dir_b.path().to_string_lossy().into_owned());
    assert_eq!(first.cwd, expected_a);
    assert_eq!(second.cwd, expected_b);
    assert_ne!(first.cwd, second.cwd);

    let listed = manager.list("th");
    assert_eq!(listed.len(), 2);
    assert_eq!(
        listed
            .iter()
            .find(|info| info.id == "t1")
            .and_then(|info| info.cwd.as_ref()),
        expected_a.as_ref()
    );
    assert_eq!(
        listed
            .iter()
            .find(|info| info.id == "t2")
            .and_then(|info| info.cwd.as_ref()),
        expected_b.as_ref()
    );

    manager
        .open("th", make_spec(dir_a.path().to_owned()))
        .unwrap();
    let main = manager
        .list("th")
        .into_iter()
        .find(|info| info.id == MAIN_TERMINAL)
        .unwrap();
    assert_eq!(main.cwd, expected_a);
    assert_eq!(cwd_of(std::path::Path::new("")), None);

    manager.close_all();
}

#[cfg(unix)]
fn fake_session(alive: bool) -> Arc<PtySession> {
    let (output, _) = tokio::sync::broadcast::channel(1);
    let (exit, _) = tokio::sync::watch::channel(if alive { None } else { Some(0) });
    let (output_state, _) = tokio::sync::watch::channel(if alive {
        PtyOutputState::Reading
    } else {
        PtyOutputState::Ended
    });
    let (writes, _) = tokio::sync::watch::channel(0);
    Arc::new(PtySession {
        browser: None,
        writer: Mutex::new(Box::new(std::io::sink())),
        master: Mutex::new(None),
        output,
        scrollback: Mutex::new(Scrollback::default()),
        exit,
        output_state,
        blocks: None,
        engine: false,
        writes,
        resized: Mutex::new(None),
        tree: crate::process::ProcessTree::from_group(0),
    })
}

#[cfg(unix)]
fn seed(
    manager: &TerminalManager,
    owner: &str,
    prefix: &str,
    count: usize,
    alive: bool,
    base: u64,
) {
    let mut sessions = lock(&manager.sessions);
    for i in 0..count as u64 {
        let id = format!("{prefix}-{i}");
        insert(
            &mut sessions,
            owner,
            &id,
            TerminalLabel::default(),
            None,
            fake_session(alive),
            base + i,
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn exited_terminals_are_excluded_from_active_cap_and_pruned_oldest_first() {
    let dir = orbyn_util::testing::TempDir::new();
    let spec = || PtySpec {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "sleep 30".into()],
        cwd: dir.path().to_owned(),
        cols: 80,
        rows: 24,
        engine: false,
    };
    let manager = TerminalManager::default();
    seed(&manager, "ws", "dead", 40, false, 0);
    let label = |title: &str| TerminalLabel {
        title: Some(title.into()),
        ..TerminalLabel::default()
    };
    let opened = manager
        .open_named("ws", "live-real", label("  Shell  "), spec())
        .unwrap();
    assert_eq!(opened.title, "Shell");
    assert!(matches!(
        manager.open_named("ws", "bad", label("bad\x1btitle"), spec()),
        Err(CoreError::Invalid(_))
    ));
    seed(&manager, "ws", "live", MAX_TERMINALS - 1, true, 100);
    let overflow = manager.open_named("ws", "over", TerminalLabel::default(), spec());
    assert!(matches!(
        overflow,
        Err(CoreError::Invalid(ref msg)) if msg == "This workspace already has 32 active terminals."
    ));
    manager.close_all();

    let retained = TerminalManager::default();
    seed(&retained, "ws", "dead", MAX_RETAINED_TERMINALS, false, 0);
    retained
        .open_named("ws", "fresh", TerminalLabel::default(), spec())
        .unwrap();
    let listed = retained.list("ws");
    assert_eq!(listed.len(), MAX_RETAINED_TERMINALS);
    assert!(!listed.iter().any(|info| info.id == "dead-0"));
    assert!(listed.iter().any(|info| info.id == "dead-63"));
    assert!(listed.iter().any(|info| info.id == "fresh"));
    retained.close_all();
}
