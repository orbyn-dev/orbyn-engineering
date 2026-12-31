fn main() {
    println!("cargo:rerun-if-env-changed=ORBYN_UPDATE_PUBKEY");
    println!("cargo:rerun-if-env-changed=ORBYN_UPDATE_ENDPOINT");
    // The capture crate links Swift libraries that live in the system runtime folder. A dependency's own link
    // arguments do not reach this binary, so name the folder here or the app and its tests abort at launch.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
    // The main window capability grants these commands. Each also checks the current
    // document: startup gets retry/log/quit; product gets presence/person_key/pick_folder/save_run_page/reveal_saved_run_page/snapshot
    // and the window Menu and Maximize commands.
    let manifest = tauri_build::AppManifest::new().commands(&[
        "restart_core",
        "show_core_log",
        "quit_core",
        "code_quit_guard",
        "resolve_code_reload",
        "set_code_menu_state",
        "crew_presence",
        "person_key",
        "pick_folder",
        "pick_local_file",
        "take_chat_drop",
        "save_run_page",
        "reveal_saved_run_page",
        "snapshot_state",
        "snapshot_configure",
        "snapshot_capture",
        "snapshot_take",
        "snapshot_discard",
        "snapshot_setup",
        "point_chat_panel",
        "point_chat_action",
        "quick_launcher_state",
        "quick_launcher_configure",
        "quick_launcher_setup",
        "quick_launcher_open",
        "quick_launcher_hide",
        "menubar_action",
        "window_menu_run",
        "window_set_maximize_rect",
        "window_set_theme",
        "computer_overlay_dispatch",
        "computer_overlay_clear",
        "computer_overlay_set_mode",
        "computer_overlay_state",
        "computer_safety_start",
        "computer_safety_configure",
        "computer_safety_stop",
        "computer_safety_status",
        "computer_safety_panic_stop",
        "computer_permissions_status",
        "computer_permissions_open_pane",
        "computer_permissions_start_poll",
        "computer_permissions_stop_poll",
        "open_computer_use_grant_companion",
        "close_computer_use_grant_companion",
        "computer_use_tcc_status",
        "computer_preview_acquire",
        "computer_preview_release",
        "computer_preview_status",
        "voice_status",
        "voice_start",
        "voice_stop",
        "voice_cancel",
        "voice_configure_hotkey",
        "voice_list_models",
        "voice_live_capture_start",
        "voice_live_capture_set_muted",
        "voice_live_capture_set_speaking",
        "voice_live_capture_stop",
        "live_pill_show",
        "live_pill_hide",
        "live_pill_toggle",
        "live_pill_set_bounds",
        "live_pill_state",
        "live_pill_sync",
        "live_pill_action",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("run tauri-build");
}
