use super::*;

#[test]
fn default_shortcut_is_option_space_on_mac_and_alt_space_on_windows() {
    let chord = default_shortcut();
    assert_eq!(chord.key, " ");
    assert!(chord.alt);
    assert!(!chord.mod_key);
    assert!(!chord.shift);
    assert!(!chord.ctrl);
    assert_eq!(format_shortcut_label(&chord, "macos"), "⌥ Space");
    assert_eq!(format_shortcut_label(&chord, "windows"), "Alt+Space");
    assert!(chord_helpers::parse_chord(&chord).is_ok());
}

#[test]
fn conflict_message_names_shortcut_and_settings() {
    let chord = default_shortcut();
    assert_eq!(
        shortcut_conflict_message(&chord, "macos"),
        "Global shortcut ⌥ Space is held by another app — choose a new key in Settings."
    );
    assert_eq!(
        shortcut_conflict_message(&chord, "windows"),
        "Global shortcut Alt+Space is held by another app — choose a new key in Settings."
    );
}

#[test]
fn settings_validation_requires_modifier_and_valid_key() {
    let mut settings = QuickLauncherSettings::default();
    assert!(settings.validate().is_ok());

    settings.quick_launcher_shortcut.alt = false;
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
    let state = compute_state(
        &settings,
        false,
        Some(shortcut_conflict_message(
            &settings.quick_launcher_shortcut,
            "macos",
        )),
        true,
        "macos",
    );
    let value = serde_json::to_value(&state).unwrap();
    assert_eq!(value["supported"], true);
    assert_eq!(value["platform"], "macos");
    assert_eq!(value["shortcut_registered"], false);
    assert_eq!(
        value["shortcut_message"],
        "Global shortcut ⌥ Space is held by another app — choose a new key in Settings."
    );
    assert_eq!(value["shortcut"]["key"], " ");
    assert_eq!(value["shortcut"]["alt"], true);
}
