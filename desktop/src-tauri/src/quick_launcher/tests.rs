use super::overlays::{HiddenOverlays, OVERLAY_IDLE_TIMEOUT, Overlay};
use super::*;

fn shortcut_conflict_message(chord: &Chord, platform: &str) -> String {
    let failure = crate::desktop_coord::ShortcutApplyError::RegisterFailed {
        error: String::from("busy"),
        restored: None,
        restore_error: None,
    };
    chord_helpers::coord_error(
        &format_shortcut_label(chord, platform),
        &failure,
        true,
        false,
    )
}

#[test]
fn default_shortcut_is_cmd_shift_k_on_mac_and_ctrl_shift_k_on_windows() {
    let chord = default_shortcut();
    assert_eq!(chord.key, "k");
    assert!(chord.mod_key);
    assert!(chord.shift);
    assert!(!chord.alt);
    assert!(!chord.ctrl);
    assert_eq!(format_shortcut_label(&chord, "macos"), "⌘⇧K");
    assert_eq!(format_shortcut_label(&chord, "windows"), "Ctrl+Shift+K");
    assert!(chord_helpers::parse_chord(&chord).is_ok());
}

#[test]
fn legacy_and_default_json_deserialize_under_deny_unknown_fields() {
    let empty: QuickLauncherSettings = serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!(empty.quick_launcher_shortcut, default_shortcut());

    let legacy_space: QuickLauncherSettings = serde_json::from_value(serde_json::json!({
        "quick_launcher_shortcut": { "kind": "chord", "key": " ", "alt": true }
    }))
    .unwrap();
    assert_eq!(legacy_space.quick_launcher_shortcut.key, " ");
    assert!(legacy_space.quick_launcher_shortcut.alt);

    let custom: QuickLauncherSettings = serde_json::from_value(serde_json::json!({
        "quick_launcher_shortcut": { "kind": "chord", "key": "g", "alt": true }
    }))
    .unwrap();
    assert_eq!(custom.quick_launcher_shortcut.key, "g");
    assert!(custom.quick_launcher_shortcut.alt);

    assert!(
        serde_json::from_value::<QuickLauncherSettings>(serde_json::json!({ "unknown": true }))
            .is_err()
    );
}

#[test]
fn conflict_message_names_shortcut_and_settings() {
    let chord = default_shortcut();
    assert_eq!(
        shortcut_conflict_message(&chord, "macos"),
        "Global shortcut ⌘⇧K is held by another app — choose a new key in Settings."
    );
    assert_eq!(
        shortcut_conflict_message(&chord, "windows"),
        "Global shortcut Ctrl+Shift+K is held by another app — choose a new key in Settings."
    );
}

#[test]
fn settings_validation_requires_modifier_and_valid_key() {
    let mut settings = QuickLauncherSettings::default();
    assert!(settings.validate().is_ok());

    settings.quick_launcher_shortcut.mod_key = false;
    settings.quick_launcher_shortcut.shift = false;
    assert_eq!(settings.validate(), Err(NEEDS_MODIFIER));

    settings.quick_launcher_shortcut.mod_key = true;
    settings.quick_launcher_shortcut.key = "nope".to_owned();
    assert_eq!(settings.validate(), Err(BAD_KEY));
}

#[test]
fn popover_position_clamps_within_monitor_bounds_for_macos_and_windows() {
    let primary = LogicalBounds {
        x: 0.0,
        y: 0.0,
        width: 1440.0,
        height: 900.0,
    };
    let (mx, my) = popover_position_in_bounds(
        LogicalBounds {
            x: 1200.0,
            y: 0.0,
            width: 32.0,
            height: 24.0,
        },
        primary,
        true,
    );
    assert!(mx >= 8.0 && mx + MENUBAR_WIDTH <= 1432.0);
    assert_eq!(my, 30.0);

    let (wx, wy) = popover_position_in_bounds(
        LogicalBounds {
            x: 1380.0,
            y: 860.0,
            width: 24.0,
            height: 40.0,
        },
        primary,
        false,
    );
    assert_eq!(wx, 1440.0 - MENUBAR_WIDTH - 8.0);
    assert_eq!(wy, 860.0 - MENUBAR_HEIGHT - 8.0);

    // Secondary monitor with negative X origin.
    let (sx, sy) = popover_position_in_bounds(
        LogicalBounds {
            x: -120.0,
            y: 0.0,
            width: 28.0,
            height: 24.0,
        },
        LogicalBounds {
            x: -1920.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        },
        true,
    );
    assert_eq!(sx, -MENUBAR_WIDTH - 8.0);
    assert_eq!(sy, 30.0);
}

#[test]
fn popover_position_flips_below_top_taskbar_on_non_macos() {
    let primary = LogicalBounds {
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
    };
    let (x, y) = popover_position_in_bounds(
        LogicalBounds {
            x: 1700.0,
            y: 0.0,
            width: 24.0,
            height: 40.0,
        },
        primary,
        false,
    );
    assert_eq!(x, 1542.0);
    assert_eq!(y, 48.0);

    // Secondary monitor with positive Y offset and a top-docked taskbar.
    let secondary = LogicalBounds {
        x: -1920.0,
        y: 200.0,
        width: 1920.0,
        height: 1080.0,
    };
    let (sx, sy) = popover_position_in_bounds(
        LogicalBounds {
            x: -100.0,
            y: 200.0,
            width: 24.0,
            height: 40.0,
        },
        secondary,
        false,
    );
    assert_eq!(sx, -MENUBAR_WIDTH - 8.0);
    assert_eq!(sy, 248.0);
}

#[test]
fn launcher_position_applies_multi_monitor_origin_offset() {
    let primary = LogicalBounds {
        x: 0.0,
        y: 0.0,
        width: 1440.0,
        height: 900.0,
    };
    let (px, py) = launcher_position_in_bounds(primary);
    assert_eq!(px, (1440.0 - LAUNCHER_WIDTH) / 2.0);
    assert_eq!(py, 900.0 * 0.16);

    // Secondary monitor positioned left and slightly below primary.
    let secondary = LogicalBounds {
        x: -1920.0,
        y: 120.0,
        width: 1920.0,
        height: 1080.0,
    };
    let (sx, sy) = launcher_position_in_bounds(secondary);
    assert_eq!(sx, -1920.0 + (1920.0 - LAUNCHER_WIDTH) / 2.0);
    assert_eq!(sy, 120.0 + 1080.0 * 0.16);
}

#[test]
fn overlay_background_color_matches_light_and_dark_themes() {
    assert_eq!(
        overlay_background_color(Some(tauri::Theme::Light)),
        tauri::window::Color(255, 255, 255, 255)
    );
    assert_eq!(
        overlay_background_color(Some(tauri::Theme::Dark)),
        tauri::window::Color(10, 10, 10, 255)
    );
    assert_eq!(
        overlay_background_color(None),
        tauri::window::Color(10, 10, 10, 255)
    );
}

#[test]
fn blur_debounce_only_suppresses_clicks_within_window() {
    let launcher = QuickLauncher::default();
    let now = Instant::now();
    assert!(!launcher.recently_blurred(BLUR_DEBOUNCE, now));
    launcher.note_menubar_blur();
    let recorded = launcher
        .last_menubar_blur
        .lock()
        .unwrap()
        .expect("blur instant");
    assert!(launcher.recently_blurred(BLUR_DEBOUNCE, recorded + Duration::from_millis(50)));
    assert!(!launcher.recently_blurred(BLUR_DEBOUNCE, recorded + Duration::from_millis(250)));
}

#[test]
fn valid_id_accepts_alphanumeric_and_rejects_traversal() {
    assert!(valid_id("thread-1_abc"));
    assert!(!valid_id(""));
    assert!(!valid_id("../etc/passwd"));
    assert!(!valid_id("a/b"));
    assert!(!valid_id(&"x".repeat(129)));
}

#[test]
fn validate_action_rejects_oversized_draft_and_bad_ids() {
    assert!(
        validate_action(&MenubarAction::NewThread {
            project_id: Some("p1".to_owned()),
            draft: Some("x".repeat(MAX_DRAFT_CHARS)),
        })
        .is_ok()
    );
    assert_eq!(
        validate_action(&MenubarAction::NewThread {
            project_id: Some("p1".to_owned()),
            draft: Some("x".repeat(MAX_DRAFT_CHARS + 1)),
        }),
        Err(INVALID_ACTION)
    );
    assert_eq!(
        validate_action(&MenubarAction::FocusThread {
            thread_id: "../bad".to_owned(),
        }),
        Err(INVALID_ACTION)
    );
}

#[test]
fn state_serializes_expected_fields() {
    let settings = QuickLauncherSettings::default();
    let state = QuickLauncherState {
        supported: true,
        platform: "macos",
        shortcut: settings.quick_launcher_shortcut.clone(),
        shortcut_registered: false,
        shortcut_message: Some(shortcut_conflict_message(
            &settings.quick_launcher_shortcut,
            "macos",
        )),
    };
    let value = serde_json::to_value(&state).unwrap();
    assert_eq!(value["supported"], true);
    assert_eq!(value["platform"], "macos");
    assert_eq!(value["shortcut_registered"], false);
    assert_eq!(
        value["shortcut_message"],
        "Global shortcut ⌘⇧K is held by another app — choose a new key in Settings."
    );
    assert_eq!(value["shortcut"]["key"], "k");
    assert_eq!(value["shortcut"]["mod"], true);
    assert_eq!(value["shortcut"]["shift"], true);
}

#[test]
fn quick_launcher_settings_deep_link_targets_keybindings_section() {
    let source = std::fs::read_to_string(format!(
        "{}/src/quick_launcher/mod.rs",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    assert!(source.contains("#/settings/keybindings/quick-launcher"));
    assert!(!source.contains("#/settings/maintenance/quick-launcher"));
    assert!(!source.contains("#/settings/general/quick-launcher"));
}

#[test]
fn hidden_overlay_eviction_waits_for_the_idle_timeout() {
    assert!(OVERLAY_IDLE_TIMEOUT >= Duration::from_secs(10 * 60));
    assert!(OVERLAY_IDLE_TIMEOUT <= Duration::from_secs(15 * 60));
    let start = Instant::now();
    let timeout = OVERLAY_IDLE_TIMEOUT;
    let mut hidden = HiddenOverlays::default();
    hidden.hidden(Overlay::Menubar, start);
    hidden.hidden(Overlay::Launcher, start + Duration::from_secs(60));
    assert_eq!(hidden.next_deadline(timeout), Some(start + timeout));
    assert!(
        hidden
            .take_due(start + timeout - Duration::from_millis(1), timeout)
            .is_empty()
    );
    assert_eq!(
        hidden.take_due(start + timeout, timeout),
        vec![Overlay::Menubar]
    );
    // The launcher has its own clock and is evicted only at its own deadline.
    let launcher_deadline = start + Duration::from_secs(60) + timeout;
    assert!(
        hidden
            .take_due(launcher_deadline - Duration::from_millis(1), timeout)
            .is_empty()
    );
    assert_eq!(
        hidden.take_due(launcher_deadline, timeout),
        vec![Overlay::Launcher]
    );
    assert_eq!(hidden.next_deadline(timeout), None);
}

#[test]
fn showing_an_overlay_preserves_it_and_clears_its_idle_timer() {
    let start = Instant::now();
    let timeout = OVERLAY_IDLE_TIMEOUT;
    let mut hidden = HiddenOverlays::default();
    hidden.hidden(Overlay::Menubar, start);
    hidden.active(Overlay::Menubar);
    assert_eq!(hidden.next_deadline(timeout), None);
    assert!(hidden.take_due(start + timeout, timeout).is_empty());
    // Hiding again starts a full fresh idle period with no stale deadline.
    let reopened = start + Duration::from_secs(5 * 60);
    hidden.hidden(Overlay::Menubar, reopened);
    assert!(
        hidden
            .take_due(reopened + timeout - Duration::from_secs(1), timeout)
            .is_empty()
    );
    assert_eq!(
        hidden.take_due(reopened + timeout, timeout),
        vec![Overlay::Menubar]
    );
}

#[test]
fn evicted_overlay_is_recreated_cleanly_on_its_next_open() {
    let start = Instant::now();
    let timeout = OVERLAY_IDLE_TIMEOUT;
    let mut hidden = HiddenOverlays::default();
    hidden.hidden(Overlay::Launcher, start);
    let evicted_at = start + timeout;
    assert_eq!(
        hidden.take_due(evicted_at, timeout),
        vec![Overlay::Launcher]
    );
    assert_eq!(hidden.next_deadline(timeout), None);
    // The next open builds a fresh window and marks it active: nothing is left to evict.
    hidden.active(Overlay::Launcher);
    assert_eq!(hidden.next_deadline(timeout), None);
    let rehidden = evicted_at + Duration::from_secs(30);
    hidden.hidden(Overlay::Launcher, rehidden);
    assert_eq!(hidden.next_deadline(timeout), Some(rehidden + timeout));
    assert!(
        hidden
            .take_due(evicted_at + Duration::from_secs(60), timeout)
            .is_empty()
    );
    assert_eq!(
        hidden.take_due(rehidden + timeout, timeout),
        vec![Overlay::Launcher]
    );
}

#[test]
fn repeated_hides_keep_the_first_instant_and_forget_all_drops_clocks() {
    let start = Instant::now();
    let timeout = OVERLAY_IDLE_TIMEOUT;
    let mut hidden = HiddenOverlays::default();
    hidden.hidden(Overlay::Menubar, start);
    hidden.hidden(Overlay::Menubar, start + Duration::from_secs(60));
    assert_eq!(hidden.next_deadline(timeout), Some(start + timeout));
    hidden.hidden(Overlay::Launcher, start);
    hidden.forget_all();
    assert_eq!(hidden.next_deadline(timeout), None);
    assert!(hidden.take_due(start + timeout, timeout).is_empty());
    assert_eq!(Overlay::from_label(MENUBAR_WINDOW), Some(Overlay::Menubar));
    assert_eq!(
        Overlay::from_label(LAUNCHER_WINDOW),
        Some(Overlay::Launcher)
    );
    assert_eq!(Overlay::from_label("main"), None);
}

#[test]
fn eviction_retries_failed_visibility_and_destroy_without_destroying_visible_windows() {
    use super::overlays::evict_if_hidden;

    assert_eq!(
        evict_if_hidden(Err("visibility"), || panic!("unknown visibility")),
        Err("visibility")
    );
    assert_eq!(
        evict_if_hidden(Ok(true), || -> Result<(), &str> { panic!("visible") }),
        Ok(())
    );
    assert_eq!(
        evict_if_hidden(Ok(false), || Err("destroy")),
        Err("destroy")
    );
    let mut destroyed = false;
    evict_if_hidden(Ok(false), || {
        destroyed = true;
        Ok::<_, ()>(())
    })
    .unwrap();
    assert!(destroyed);
}

#[test]
fn eviction_wiring_keeps_destroys_on_main_thread_and_marks_shows_and_hides() {
    let source = |path: &str| {
        std::fs::read_to_string(format!("{}/src/{path}", env!("CARGO_MANIFEST_DIR")))
            .unwrap()
            .replace("\r\n", "\n")
    };
    let overlays = source("quick_launcher/overlays.rs");
    assert!(overlays.contains("run_on_main_thread(move || evict_due(&handle))"));
    let sweep = overlays
        .split_once("fn evict_due(")
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .map(|(body, _)| body)
        .expect("evict_due is the idle sweep");
    let visible = sweep.find("is_visible()").expect("visibility checked");
    let destroy = sweep.find(".destroy()").expect("window destroyed");
    assert!(
        visible < destroy,
        "visible windows are preserved before destroy"
    );
    assert!(sweep.contains("take_due("));
    assert!(sweep.contains("mark_hidden("));
    let launcher = source("quick_launcher/mod.rs");
    assert_eq!(
        launcher
            .matches("overlays::show_window(app, &window)")
            .count(),
        4
    );
    let show = overlays
        .split_once("fn show_window(")
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .map(|(body, _)| body)
        .expect("all overlay opens share one show path");
    assert!(show.contains("window.show().is_err()"));
    assert!(show.contains("mark_hidden("));
    assert!(show.contains("mark_active("));
    let main = source("main.rs");
    let hide = "quick_launcher::hide_window(window.app_handle(), window.label())";
    assert_eq!(
        main.matches(hide).count(),
        2,
        "close and blur hides record hidden"
    );
}

#[test]
fn conflict_or_rollback_keeps_live_shortcut_but_marks_requested_unregistered_with_banner() {
    use crate::desktop_coord::{ShortcutCoordinator, ShortcutOwner};

    let coord = ShortcutCoordinator::new();
    let active = std::cell::RefCell::new(Vec::new());
    let ok = |sc, _| {
        active.borrow_mut().push(sc);
        Ok(())
    };
    let unreg = |sc| active.borrow_mut().retain(|s| *s != sc);
    let chord_a = default_shortcut();
    let chord_b = Chord::default();
    let sc_a = chord_helpers::parse_chord(&chord_a).unwrap();
    let sc_b = chord_helpers::parse_chord(&chord_b).unwrap();
    let owner = ShortcutOwner::QuickLauncher;
    let mut reg = Registration::default();

    let res = chord_helpers::apply_coordinated(
        &coord,
        (owner, &chord_helpers::chord_text(&chord_a), sc_a),
        &mut reg.shortcut,
        ok,
        unreg,
    );
    record_shortcut_result(&mut reg, &format_shortcut_label(&chord_a, "macos"), res);
    assert!(reg.registered);
    assert_eq!(reg.shortcut, Some(sc_a));
    assert!(reg.message.is_none());

    // Claiming Point and Chat's default (Alt+Space) causes conflict if Quick Launcher requests it, while A stays live.
    coord
        .try_claim(
            ShortcutOwner::PointAndChat,
            &chord_helpers::chord_text(&chord_b),
        )
        .unwrap();
    let res = chord_helpers::apply_coordinated(
        &coord,
        (owner, &chord_helpers::chord_text(&chord_b), sc_b),
        &mut reg.shortcut,
        |_, _| unreachable!(),
        |_| unreachable!(),
    );
    record_shortcut_result(&mut reg, &format_shortcut_label(&chord_b, "macos"), res);
    assert_eq!(reg.shortcut, Some(sc_a));
    assert!(!reg.registered);
    let msg = reg.message.as_deref().expect("conflict banner message");
    assert!(msg.contains("Point and Chat"));
    assert!(msg.contains("Previous shortcut remains active."));
}
