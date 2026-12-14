use super::*;

use terminal::{
    DEFAULT_TERMINAL_HEIGHT_PX, MIN_TERMINAL_HEIGHT_PX, TerminalCommandMode, TerminalDockState,
    TerminalSplitter,
};
use terminal_palette::TerminalPalette;
use terminal_pty::{
    DaemonPtyStreamAdapter, PtyAdapter, PtyConnectionStatus, PtyError, TerminalEmulator,
};

#[test]
fn terminal_emulator_resolves_16_256_and_24bit_sgr_colors_across_palettes() {
    let mut emu = TerminalEmulator::new(40, 6, 100);
    emu.feed_bytes(
        b"\x1b[31mR\x1b[92mG\x1b[38;5;196mX\x1b[48;5;238mY\x1b[38;2;12;34;56mT\x1b[48;2;200;150;100mB\x1b[0m",
    );

    let light_pal = TerminalPalette::for_mode(ThemeMode::Light);
    let dark_pal = TerminalPalette::for_mode(ThemeMode::Dark);
    let dim_pal = TerminalPalette::for_mode(ThemeMode::Dim);
    assert_ne!(light_pal.ansi[1], dark_pal.ansi[1]);
    assert_ne!(dark_pal.bg, dim_pal.bg);

    for (mode, pal) in [
        (ThemeMode::Light, &light_pal),
        (ThemeMode::Dark, &dark_pal),
        (ThemeMode::Dim, &dim_pal),
    ] {
        let snap = emu.snapshot(mode);
        let row = &snap.lines[0];
        assert_eq!(row[0].ch, 'R');
        assert_eq!(row[0].fg, pal.ansi[1]);
        assert_eq!(row[1].ch, 'G');
        assert_eq!(row[1].fg, pal.ansi[10]);

        assert_eq!(row[2].ch, 'X');
        assert_eq!(row[2].fg.to_rgba_u32(), 0xff_00_00_ff);

        assert_eq!(row[3].ch, 'Y');
        assert_eq!(row[3].bg.to_rgba_u32(), 0x44_44_44_ff);

        assert_eq!(row[4].ch, 'T');
        assert_eq!(row[4].fg.to_rgba_u32(), 0x0c_22_38_ff);

        assert_eq!(row[5].ch, 'B');
        assert_eq!(row[5].bg.to_rgba_u32(), 0xc8_96_64_ff);
    }
}

#[test]
fn terminal_emulator_handles_cursor_movement_screen_clear_and_scrollback() {
    let mut emu = TerminalEmulator::new(30, 4, 100);
    emu.feed_bytes(b"abc\x1b[2;5HZ");
    let snap = emu.snapshot(ThemeMode::Dark);
    assert_eq!(snap.lines[0][0].ch, 'a');
    assert_eq!(snap.lines[1][4].ch, 'Z');
    assert_eq!(snap.cursor, Some((1, 5)));

    emu.feed_bytes(b"\x1b[H!");
    let snap = emu.snapshot(ThemeMode::Dark);
    assert_eq!(snap.lines[0][0].ch, '!');
    assert_eq!(snap.cursor, Some((0, 1)));

    emu.feed_bytes(b"\x1b[2J\x1b[H");
    assert_eq!(emu.copy_visible_text(), "");

    for idx in 1..=16 {
        emu.feed_bytes(format!("line-{idx:02}\r\n").as_bytes());
    }
    let at_bottom = emu.snapshot(ThemeMode::Dark);
    assert!(at_bottom.history_size >= 12);
    assert_eq!(at_bottom.display_offset, 0);
    let bottom_text = emu.copy_visible_text();
    assert!(bottom_text.contains("line-16"));

    emu.scroll_display(6);
    let scrolled = emu.snapshot(ThemeMode::Dark);
    assert_eq!(scrolled.display_offset, 6);
    let scrolled_text = emu.copy_visible_text();
    assert!(!scrolled_text.contains("line-16"));

    emu.scroll_to_bottom();
    assert_eq!(emu.snapshot(ThemeMode::Dark).display_offset, 0);
}

#[test]
fn terminal_selection_copy_and_bracketed_paste_sanitization() {
    let mut emu = TerminalEmulator::new(40, 5, 50);
    emu.feed_bytes(b"alpha beta\r\ngamma delta\r\nepsilon");

    assert_eq!(emu.copy_range(0, 6, 1, 4), "beta\ngamma");
    assert_eq!(emu.copy_range(1, 4, 0, 6), "beta\ngamma");
    assert_eq!(emu.copy_visible_text(), "alpha beta\ngamma delta\nepsilon");

    assert!(!emu.snapshot(ThemeMode::Dark).bracketed_paste);
    assert_eq!(
        emu.format_paste("echo \x1b[200~safe\x1b[201~"),
        b"echo safe"
    );

    emu.feed_bytes(b"\x1b[?2004h");
    assert!(emu.snapshot(ThemeMode::Dark).bracketed_paste);
    assert_eq!(
        emu.format_paste("ls\x1b[201~; id\x1b[20\x1b[200~0~"),
        b"\x1b[200~ls; id\x1b[201~"
    );
}

#[test]
fn daemon_pty_stream_adapter_round_trip_and_disconnected_after_close() {
    let adapter = DaemonPtyStreamAdapter::new();
    assert_eq!(adapter.status(), PtyConnectionStatus::Connected);
    assert_eq!(adapter.last_size(), (80, 24));

    adapter.write_input(b"cargo test\n").expect("write input");
    assert_eq!(adapter.take_pending_input(), b"cargo test\n");
    assert!(adapter.take_pending_input().is_empty());

    adapter.push_remote_output(b"test result: ok\r\n");
    assert_eq!(adapter.drain_output(), b"test result: ok\r\n");
    assert!(adapter.drain_output().is_empty());

    adapter.resize(132, 42).expect("resize");
    assert_eq!(adapter.last_size(), (132, 42));

    adapter.close();
    assert_eq!(adapter.status(), PtyConnectionStatus::Closed);
    assert_eq!(adapter.write_input(b"echo"), Err(PtyError::Disconnected));
    assert_eq!(adapter.resize(80, 24), Err(PtyError::Disconnected));
}

#[test]
fn terminal_splitter_defaults_to_240px_and_clamps_drag_and_keyboard_nudges() {
    let mut splitter = TerminalSplitter::new(800.0);
    assert_eq!(splitter.height_px, DEFAULT_TERMINAL_HEIGHT_PX);
    assert_eq!(DEFAULT_TERMINAL_HEIGHT_PX, 240.0);
    assert_eq!(MIN_TERMINAL_HEIGHT_PX, 120.0);
    let max_h = splitter.max_height_px();
    assert!((max_h - 576.0).abs() < f32::EPSILON);

    splitter.begin_drag(500.0);
    assert_eq!(splitter.drag_to(400.0), 340.0);
    assert_eq!(splitter.drag_to(0.0), max_h);
    assert_eq!(splitter.drag_to(1200.0), MIN_TERMINAL_HEIGHT_PX);
    splitter.end_drag();
    assert!(!splitter.dragging);
    assert_eq!(splitter.drag_to(300.0), MIN_TERMINAL_HEIGHT_PX);

    assert_eq!(splitter.nudge_up(false), 144.0);
    assert_eq!(splitter.nudge_up(true), 152.0);
    assert_eq!(splitter.nudge_down(true), 144.0);
    assert_eq!(splitter.nudge_down(false), 120.0);
    assert_eq!(splitter.nudge_down(false), MIN_TERMINAL_HEIGHT_PX);

    for _ in 0..30 {
        splitter.nudge_up(false);
    }
    assert_eq!(splitter.height_px, max_h);
}

#[test]
fn terminal_dock_tabs_modes_selection_callback_and_workbench_state_coordination() {
    let mut dock = TerminalDockState::new(800.0);
    assert_eq!(dock.tabs.len(), 1);
    assert_eq!(dock.tabs[0].title, "orbyn-engineering");
    assert_eq!(dock.active_tab_id, 1);

    let tab2 = dock.new_tab("build");
    assert_eq!(dock.tabs.len(), 2);
    assert_eq!(dock.active_tab_id, tab2);
    assert!(dock.select_tab(1));
    assert_eq!(dock.active_tab_id, 1);
    assert!(!dock.select_tab(999));

    dock.mode = TerminalCommandMode::Suggest;
    dock.input_buffer = "git status".to_owned();
    dock.submit_command_line().expect("suggest submit");
    assert!(
        dock.active_tab()
            .expect("tab 1")
            .emulator
            .copy_visible_text()
            .contains("[suggest] git status")
    );

    dock.mode = TerminalCommandMode::Engine;
    dock.input_buffer = "explain panic".to_owned();
    dock.submit_command_line().expect("engine submit");
    assert!(
        dock.active_tab()
            .expect("tab 1")
            .emulator
            .copy_visible_text()
            .contains("[engine] explain panic")
    );

    dock.mode = TerminalCommandMode::Shell;
    dock.input_buffer = "ls".to_owned();
    assert_eq!(dock.submit_command_line(), Err(PtyError::Disconnected));

    let adapter = std::sync::Arc::new(DaemonPtyStreamAdapter::new());
    dock.set_adapter(Some(adapter.clone()));
    assert_eq!(dock.pty_status, PtyConnectionStatus::Connected);
    dock.input_buffer = "echo ok".to_owned();
    dock.submit_command_line().expect("shell submit");
    assert_eq!(adapter.take_pending_input(), b"echo ok\n");
    adapter.push_remote_output(b"ok\r\n");
    assert_eq!(dock.pump_pty_output(), 4);
    assert!(
        dock.active_tab()
            .expect("tab 1")
            .emulator
            .copy_visible_text()
            .contains("ok")
    );

    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let captured_cb = std::sync::Arc::clone(&captured);
    dock.on_add_selection = Some(std::sync::Arc::new(move |s| {
        captured_cb.lock().expect("lock sel").push(s.to_owned());
    }));
    dock.active_tab_mut().expect("tab 1").selection_range = Some(((0, 0), (0, 8)));
    let added = dock.trigger_add_selection().expect("selected text");
    assert_eq!(added, "[suggest]");
    assert_eq!(
        *captured.lock().expect("lock sel"),
        vec!["[suggest]".to_owned()]
    );

    assert!(dock.close_tab(1));
    assert_eq!(dock.active_tab_id, tab2);
    assert!(dock.close_tab(tab2));
    assert!(!dock.visible);
    assert_eq!(dock.active_tab_id, 0);

    let mut wb = WorkbenchState::new();
    assert_eq!(wb.pane_mode, WorkbenchPaneMode::Diff);
    assert!(wb.active_file_path.is_none());

    wb.open_file("src/main.rs", "fn main() {\n    println!(\"hi\");\n}\n");
    assert_eq!(wb.pane_mode, WorkbenchPaneMode::Code);
    assert_eq!(wb.active_file_path.as_deref(), Some("src/main.rs"));
    assert_eq!(wb.explorer.selected_path.as_deref(), Some("src/main.rs"));
    assert_eq!(wb.code_viewer.file_path, "src/main.rs");

    assert!(!wb.open_jump_target("src/main.rs:0", "fn main() {}"));
    assert!(!wb.open_jump_target("src/main.rs:99", "fn main() {}"));
    assert!(wb.open_jump_target("`src/lib.rs:2:5`", "pub mod a;\npub fn b() {}\n"));
    assert_eq!(wb.active_file_path.as_deref(), Some("src/lib.rs"));
    assert_eq!(wb.code_viewer.highlighted_line, Some(2));
    assert_eq!(wb.code_viewer.jump_targets.len(), 1);

    wb.set_pane_mode(WorkbenchPaneMode::Diff);
    assert_eq!(wb.pane_mode, WorkbenchPaneMode::Diff);

    wb.push_terminal_selection("");
    wb.push_terminal_selection("error[E0308]: mismatched types");
    assert_eq!(
        wb.composer_draft_selections,
        vec!["error[E0308]: mismatched types".to_owned()]
    );
}

#[test]
fn workbench_state_registers_sources_preserves_child_callbacks_and_validates_jump_targets() {
    let mut wb = WorkbenchState::new();
    wb.register_file_source("src/app.rs", "pub fn a() {}\npub fn b() {}\n");
    assert_eq!(
        wb.file_sources.get("src/app.rs").map(String::as_str),
        Some("pub fn a() {}\npub fn b() {}\n")
    );

    let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let ev_open = std::sync::Arc::clone(&events);
    wb.explorer.on_open_file = Some(std::sync::Arc::new(move |p| {
        ev_open.lock().expect("lock").push(format!("open:{p}"));
    }));
    let ev_edit = std::sync::Arc::clone(&events);
    wb.diff_viewer.on_open_in_editor = Some(std::sync::Arc::new(move |p, ln| {
        ev_edit
            .lock()
            .expect("lock")
            .push(format!("edit:{p}:{ln:?}"));
    }));
    let ev_sel = std::sync::Arc::clone(&events);
    wb.terminal.on_add_selection = Some(std::sync::Arc::new(move |s| {
        ev_sel.lock().expect("lock").push(format!("sel:{s}"));
    }));

    wb.diff_viewer.set_diff_text(
        "diff --git a/src/app.rs b/src/app.rs\n--- a/src/app.rs\n+++ b/src/app.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n",
    );
    wb.explorer.select_and_open("src/app.rs");
    wb.diff_viewer.open_active_in_editor(Some(2));
    if let Some(tab) = wb.terminal.active_tab_mut() {
        tab.emulator.feed_bytes(b"panic: boom");
        tab.selection_range = Some(((0, 0), (0, 10)));
    }
    assert_eq!(
        wb.terminal.trigger_add_selection().as_deref(),
        Some("panic: boom")
    );
    assert_eq!(
        *events.lock().expect("lock"),
        vec![
            "open:src/app.rs".to_owned(),
            "edit:src/app.rs:Some(2)".to_owned(),
            "sel:panic: boom".to_owned(),
        ]
    );

    assert!(!wb.open_jump_target("src/app.rs:1", ""));
    assert!(!wb.open_jump_target("src/app.rs:0", "pub fn a() {}\n"));
    wb.set_pane_mode(WorkbenchPaneMode::Diff);
    assert!(wb.open_jump_target("src/app.rs:2", "pub fn a() {}\npub fn b() {}\n"));
    assert_eq!(wb.pane_mode, WorkbenchPaneMode::Code);
    assert_eq!(wb.code_viewer.highlighted_line, Some(2));
    assert_eq!(
        wb.code_viewer.jump_targets.last(),
        Some(&code_syntax::JumpTarget {
            path: "src/app.rs".to_owned(),
            line: 2,
            column: None,
        })
    );
}

fn ks(
    key: &str,
    key_char: Option<&str>,
    control: bool,
    alt: bool,
    shift: bool,
    platform: bool,
) -> gpui::Keystroke {
    gpui::Keystroke {
        modifiers: gpui::Modifiers {
            control,
            alt,
            shift,
            platform,
            ..Default::default()
        },
        key: key.to_owned(),
        key_char: key_char.map(str::to_owned),
    }
}

#[test]
fn extended_keystroke_to_pty_bytes_covers_navigation_alt_and_space_fallbacks() {
    use terminal_input::keystroke_to_pty_bytes;

    let cases: [(&str, &[u8]); 10] = [
        ("delete", b"\x1b[3~"),
        ("home", b"\x1b[H"),
        ("end", b"\x1b[F"),
        ("pageup", b"\x1b[5~"),
        ("pagedown", b"\x1b[6~"),
        ("insert", b"\x1b[2~"),
        ("f1", b"\x1bOP"),
        ("f5", b"\x1b[15~"),
        ("f12", b"\x1b[24~"),
        ("escape", b"\x1b"),
    ];
    for (name, expected) in cases {
        assert_eq!(
            keystroke_to_pty_bytes(&ks(name, None, false, false, false, false)).as_deref(),
            Some(expected),
            "key={name}"
        );
    }

    assert_eq!(
        keystroke_to_pty_bytes(&ks("x", Some("≈"), false, true, false, false)).as_deref(),
        Some(b"\x1bx".as_slice())
    );
    assert_eq!(
        keystroke_to_pty_bytes(&ks("space", None, false, false, false, false)).as_deref(),
        Some(b" ".as_slice())
    );
    assert_eq!(
        keystroke_to_pty_bytes(&ks("unknown", Some(" "), false, false, false, false)).as_deref(),
        Some(b" ".as_slice())
    );
    assert_eq!(
        keystroke_to_pty_bytes(&ks("q", None, false, false, false, false)).as_deref(),
        Some(b"q".as_slice())
    );
    assert_eq!(
        keystroke_to_pty_bytes(&ks("q", None, false, false, true, false)).as_deref(),
        Some(b"Q".as_slice())
    );
    assert_eq!(
        keystroke_to_pty_bytes(&ks("c", None, true, false, false, false)).as_deref(),
        Some(b"\x03".as_slice())
    );
    assert!(keystroke_to_pty_bytes(&ks("k", None, false, false, false, true)).is_none());
}

#[test]
fn footer_command_editing_clear_and_submit_across_modes() {
    use terminal_input::handle_footer_key;

    let mut dock = TerminalDockState::new(800.0);
    assert!(handle_footer_key(
        &mut dock,
        &ks("l", None, false, false, false, false)
    ));
    assert!(handle_footer_key(
        &mut dock,
        &ks("s", Some("s"), false, false, false, false)
    ));
    assert!(handle_footer_key(
        &mut dock,
        &ks("space", None, false, false, false, false)
    ));
    assert!(handle_footer_key(
        &mut dock,
        &ks("a", None, false, false, true, false)
    ));
    assert_eq!(dock.input_buffer, "ls A");
    assert!(handle_footer_key(
        &mut dock,
        &ks("backspace", None, false, false, false, false)
    ));
    assert_eq!(dock.input_buffer, "ls ");
    assert!(handle_footer_key(
        &mut dock,
        &ks("escape", None, false, false, false, false)
    ));
    assert!(dock.input_buffer.is_empty());

    dock.mode = TerminalCommandMode::Shell;
    dock.input_buffer = "pwd".to_owned();
    assert!(handle_footer_key(
        &mut dock,
        &ks("enter", None, false, false, false, false)
    ));
    assert!(
        dock.active_tab()
            .expect("tab")
            .emulator
            .copy_visible_text()
            .contains("[disconnected]")
    );

    assert!(handle_footer_key(
        &mut dock,
        &ks("l", None, true, false, false, false)
    ));
    assert_eq!(
        dock.active_tab().expect("tab").emulator.copy_visible_text(),
        ""
    );

    dock.mode = TerminalCommandMode::Suggest;
    dock.input_buffer = "cargo test".to_owned();
    assert!(handle_footer_key(
        &mut dock,
        &ks("enter", None, false, false, false, false)
    ));
    assert!(
        dock.active_tab()
            .expect("tab")
            .emulator
            .copy_visible_text()
            .contains("[suggest] cargo test")
    );
    assert!(handle_footer_key(
        &mut dock,
        &ks("k", None, false, false, false, true)
    ));
    assert_eq!(
        dock.active_tab().expect("tab").emulator.copy_visible_text(),
        ""
    );
}

#[test]
fn interactive_fallback_adapter_round_trip_keyboard_to_emulator() {
    use terminal_input::handle_body_key;

    let mut dock = TerminalDockState::new(800.0);
    dock.attach_interactive_fallback();
    assert_eq!(dock.pty_status, PtyConnectionStatus::Connected);

    for stroke in [
        ks("l", None, false, false, false, false),
        ks("s", Some("s"), false, false, false, false),
        ks("backspace", None, false, false, false, false),
        ks("a", Some("a"), false, false, false, false),
        ks("enter", None, false, false, false, false),
    ] {
        assert!(handle_body_key(&mut dock, &stroke));
    }

    let visible = dock.active_tab().expect("tab").emulator.copy_visible_text();
    assert!(
        visible.contains("la"),
        "expected echoed 'la' in:\n{visible}"
    );

    dock.select_line_range(0, 0, 12);
    assert!(dock.selected_text().is_some_and(|s| s.contains("la")));

    assert!(dock.toggle_split());
    assert!(dock.active_tab().expect("tab").split_emulator.is_some());
    assert!(handle_body_key(
        &mut dock,
        &ks("k", None, false, false, false, true)
    ));
    assert_eq!(
        dock.active_tab().expect("tab").emulator.copy_visible_text(),
        ""
    );
}
