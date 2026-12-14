//! Black-box unit and integration tests for Phase 6B shell routing, `path:line` -> Workbench
//! handoff, theme/motion toggling, Command Palette execution, and CLI readiness checks.

use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::ToastTone;

use crate::cli::{CliCommand, parse_cli_args, run_smoke_exit, version_string};
use crate::shell::daemon::default_service_file_candidates;
use crate::shell::render::synced_sidebar_state;
use crate::shell::{AppRoute, OrbynShellState, resolve_mono_font_family, resolve_ui_font_family};
use crate::thread::{OpenFileTarget, SidebarNavItem, ThreadFilter, WorkspaceMode};

#[test]
fn route_navigation_covers_all_nine_routes_and_workspace_mode_toggle() {
    let mut state = OrbynShellState::demo(ThemeMode::Dark, false);
    assert_eq!(AppRoute::ALL.len(), 9);
    assert_eq!(state.route, AppRoute::Thread);
    assert_eq!(state.workspace_mode, WorkspaceMode::Ade);

    for route in AppRoute::ALL {
        state.navigate(route);
        assert_eq!(state.route, route);
        assert_eq!(AppRoute::from_id(route.id()), Some(route));
        assert!(!route.label().is_empty());
    }

    state.set_workspace_mode(WorkspaceMode::Ide);
    assert_eq!(state.workspace_mode, WorkspaceMode::Ide);
    assert_eq!(state.inspector.mode, WorkspaceMode::Ide);

    state.set_workspace_mode(WorkspaceMode::Ade);
    assert_eq!(state.workspace_mode, WorkspaceMode::Ade);
    assert_eq!(state.inspector.mode, WorkspaceMode::Ade);
}

#[test]
fn path_line_handoff_opens_workbench_at_exact_line_and_rejects_traversal() {
    let mut state = OrbynShellState::demo(ThemeMode::Dark, false);
    assert_eq!(state.route, AppRoute::Thread);
    assert_eq!(state.workspace_mode, WorkspaceMode::Ade);

    let opened = state.open_path_line("src/workbench/code_viewer.rs:8");
    assert!(opened);
    assert_eq!(state.route, AppRoute::Workbench);
    assert_eq!(state.workspace_mode, WorkspaceMode::Ide);
    assert_eq!(
        state.workbench.active_file_path.as_deref(),
        Some("src/workbench/code_viewer.rs")
    );
    assert_eq!(state.workbench.code_viewer.highlighted_line, Some(8));
    assert_eq!(state.toasts.len(), 1);
    assert!(
        state.toasts[0]
            .message
            .contains("src/workbench/code_viewer.rs:8")
    );

    // Return to Thread and verify unsafe paths are strictly rejected.
    state.navigate(AppRoute::Thread);
    state.set_workspace_mode(WorkspaceMode::Ade);
    for unsafe_spec in [
        "../etc/passwd:1",
        "/etc/passwd:1",
        "file:///etc/passwd:1",
        "~/secret.txt:2",
        "C:\\Windows\\win.ini:1",
        "src/shell/mod.rs:0",
    ] {
        assert!(
            !state.open_path_line(unsafe_spec),
            "expected unsafe spec to be rejected: {unsafe_spec}"
        );
    }

    // Direct OpenFileTarget construction with traversal must also be rejected.
    let bad_target = OpenFileTarget {
        path: "../secrets.env".into(),
        line: Some(1),
    };
    assert!(!state.open_file_target(&bad_target));
    assert_eq!(state.route, AppRoute::Thread);
    assert_eq!(state.workspace_mode, WorkspaceMode::Ade);

    // Safe workspace-relative path not pre-seeded in file_sources with line > 1 opens cleanly at line 1.
    assert!(state.open_path_line("src/unseeded_module.rs:42"));
    assert_eq!(state.route, AppRoute::Workbench);
    assert_eq!(state.workspace_mode, WorkspaceMode::Ide);
    assert_eq!(
        state.workbench.active_file_path.as_deref(),
        Some("src/unseeded_module.rs")
    );
    assert_eq!(state.workbench.code_viewer.highlighted_line, Some(1));
}

#[test]
fn theme_cycling_and_reduce_motion_toggling_are_deterministic() {
    let mut state = OrbynShellState::demo(ThemeMode::Light, false);
    assert_eq!(state.theme_mode, ThemeMode::Light);
    assert!(!state.reduce_motion);

    assert_eq!(state.cycle_theme_mode(), ThemeMode::Dark);
    assert_eq!(state.theme_mode, ThemeMode::Dark);
    assert_eq!(state.cycle_theme_mode(), ThemeMode::Dim);
    assert_eq!(state.theme_mode, ThemeMode::Dim);
    assert_eq!(state.cycle_theme_mode(), ThemeMode::Light);
    assert_eq!(state.theme_mode, ThemeMode::Light);

    state.set_theme_mode(ThemeMode::Dim);
    assert_eq!(state.theme_mode, ThemeMode::Dim);

    assert!(state.toggle_reduce_motion());
    assert!(state.reduce_motion);
    assert!(!state.toggle_reduce_motion());
    assert!(!state.reduce_motion);
    state.set_reduce_motion(true);
    assert!(state.reduce_motion);
}

#[test]
fn command_palette_fuzzy_filter_and_command_execution() {
    let mut state = OrbynShellState::demo(ThemeMode::Dark, false);
    assert!(!state.command_palette_open);

    state.toggle_command_palette();
    assert!(state.command_palette_open);

    state.command_query = "workbench".to_owned();
    let matches = state.filtered_command_indices();
    assert!(!matches.is_empty());
    assert_eq!(state.command_items[matches[0]].id.as_ref(), "nav:workbench");

    assert!(state.execute_command("nav:crew"));
    assert_eq!(state.route, AppRoute::Crew);
    assert!(!state.command_palette_open);

    assert!(state.execute_command("mode:ide"));
    assert_eq!(state.workspace_mode, WorkspaceMode::Ide);

    assert!(state.execute_command("mode:ade"));
    assert_eq!(state.workspace_mode, WorkspaceMode::Ade);

    assert!(state.execute_command("theme:light"));
    assert_eq!(state.theme_mode, ThemeMode::Light);
    assert!(state.execute_command("theme:dim"));
    assert_eq!(state.theme_mode, ThemeMode::Dim);
    assert!(state.execute_command("theme:dark"));
    assert_eq!(state.theme_mode, ThemeMode::Dark);

    assert!(state.execute_command("motion:toggle"));
    assert!(state.reduce_motion);

    assert!(state.execute_command("daemon:reconnect"));
    assert!(state.reconnect_requested);

    assert!(!state.execute_command("unknown:command"));
}

#[test]
fn toast_push_and_dismiss_lifecycle() {
    let mut state = OrbynShellState::demo(ThemeMode::Dark, false);
    let id = state.push_toast(ToastTone::Success, "Saved settings");
    assert_eq!(state.toasts.len(), 1);
    assert!(state.dismiss_toast(id.as_ref()));
    assert!(state.toasts.is_empty());
    assert!(!state.dismiss_toast("missing-toast"));
}

#[test]
fn cli_arg_parsing_and_smoke_exit_summary() {
    assert_eq!(parse_cli_args::<[&str; 0], &str>([]), Ok(CliCommand::Run));
    assert_eq!(parse_cli_args(["--version"]), Ok(CliCommand::Version));
    assert_eq!(parse_cli_args(["-V"]), Ok(CliCommand::Version));
    assert_eq!(parse_cli_args(["--smoke-exit"]), Ok(CliCommand::SmokeExit));
    assert_eq!(parse_cli_args(["--help"]), Ok(CliCommand::Help));
    assert_eq!(parse_cli_args(["-h"]), Ok(CliCommand::Help));
    assert!(parse_cli_args(["--bogus"]).is_err());
    assert!(parse_cli_args(["--version", "--extra"]).is_err());

    let ver = version_string();
    assert!(ver.starts_with("orbyn-native-app "));

    let summary = run_smoke_exit();
    assert!(summary.ok);
    assert_eq!(summary.routes_count, 9);
    assert_eq!(summary.theme_mode, "light");
    assert!(summary.titlebar_height_px > 0.0);
    assert!(summary.modules_wired.contains(&"thread"));
    assert!(summary.modules_wired.contains(&"crew"));
    assert!(summary.modules_wired.contains(&"workbench"));
    assert!(summary.modules_wired.contains(&"command_palette"));

    let json = serde_json::to_string(&summary).expect("serialize SmokeSummary");
    assert!(json.contains("\"ok\":true"));

    // Verify service.json candidates list is well-formed on this platform.
    let _candidates = default_service_file_candidates();
}

#[test]
fn runtime_font_resolution_prefers_canonical_fonts_and_falls_back_safely() {
    let with_canonical = vec!["Geist".to_owned(), "JetBrains Mono".to_owned()];
    assert_eq!(resolve_ui_font_family(&with_canonical).as_ref(), "Geist");
    assert_eq!(
        resolve_mono_font_family(&with_canonical).as_ref(),
        "JetBrains Mono"
    );

    let empty: Vec<String> = Vec::new();
    let ui_fallback = resolve_ui_font_family(&empty);
    let mono_fallback = resolve_mono_font_family(&empty);
    #[cfg(target_os = "macos")]
    {
        assert_eq!(ui_fallback.as_ref(), ".SystemUIFont");
        assert_eq!(mono_fallback.as_ref(), "Menlo");
    }
    #[cfg(target_os = "windows")]
    {
        assert_eq!(ui_fallback.as_ref(), "Segoe UI");
        assert_eq!(mono_fallback.as_ref(), "Consolas");
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        assert_eq!(ui_fallback.as_ref(), "sans-serif");
        assert_eq!(mono_fallback.as_ref(), "monospace");
    }
}

#[test]
fn calm_shell_defaults_to_thread_with_seeded_sidebar_and_toggle() {
    let mut state = OrbynShellState::demo(ThemeMode::Light, false);
    assert_eq!(state.route, AppRoute::Thread);
    assert_ne!(state.route, AppRoute::Onboarding);
    assert!(state.sidebar_open);
    assert!(!state.offline_banner_dismissed);
    assert_eq!(state.sidebar.active_nav, SidebarNavItem::Workspace);
    assert_eq!(
        state.sidebar.selected_thread_id.as_deref(),
        Some("thread-calm-shell")
    );
    assert!(!state.sidebar.visible_projects().is_empty());
    assert!(!state.sidebar.settled_threads().is_empty());

    assert!(!state.toggle_sidebar());
    assert!(!state.sidebar_open);
    assert!(state.toggle_sidebar());
    assert!(state.sidebar_open);

    state.dismiss_offline_banner();
    assert!(state.offline_banner_dismissed);
}

#[test]
fn back_and_forward_navigation_history_tracks_routes_and_truncates_on_branch() {
    let mut state = OrbynShellState::demo(ThemeMode::Dark, false);
    assert!(!state.can_go_back());
    assert!(!state.can_go_forward());
    assert!(!state.go_back());
    assert!(!state.go_forward());

    // Navigating to the current route does not duplicate history.
    state.navigate(AppRoute::Thread);
    assert_eq!(state.nav_history, vec![AppRoute::Thread]);
    assert!(!state.can_go_back());

    state.navigate(AppRoute::Crew);
    state.navigate(AppRoute::PrsIssues);
    assert_eq!(
        state.nav_history,
        vec![AppRoute::Thread, AppRoute::Crew, AppRoute::PrsIssues]
    );
    assert!(state.can_go_back());
    assert!(!state.can_go_forward());

    assert!(state.go_back());
    assert_eq!(state.route, AppRoute::Crew);
    assert!(state.can_go_back());
    assert!(state.can_go_forward());

    assert!(state.go_back());
    assert_eq!(state.route, AppRoute::Thread);
    assert!(!state.can_go_back());
    assert!(state.can_go_forward());

    assert!(state.go_forward());
    assert_eq!(state.route, AppRoute::Crew);

    // Navigating to a new route truncates forward history.
    state.navigate(AppRoute::Settings);
    assert_eq!(
        state.nav_history,
        vec![AppRoute::Thread, AppRoute::Crew, AppRoute::Settings]
    );
    assert!(!state.can_go_forward());
    assert!(state.can_go_back());
}

#[test]
fn active_titlebar_context_tracks_selected_thread_new_thread_and_routes() {
    let mut state = OrbynShellState::demo(ThemeMode::Light, false);
    assert_eq!(
        state.active_titlebar_context(),
        (
            "Orbyn Engineering".to_owned(),
            "Calm native GPUI workspace shell".to_owned(),
        )
    );

    state.select_sidebar_thread("thread-release-notes");
    assert_eq!(state.route, AppRoute::Thread);
    assert_eq!(state.workspace_mode, WorkspaceMode::Ade);
    assert_eq!(
        state.active_titlebar_context(),
        (
            "Orbyn Docs".to_owned(),
            "Native desktop architecture notes".to_owned(),
        )
    );

    state.set_workspace_mode(WorkspaceMode::Ide);
    state.navigate(AppRoute::Crew);
    assert_eq!(state.active_titlebar_context().0, "Crew");

    state.start_new_thread();
    assert_eq!(state.route, AppRoute::Thread);
    assert_eq!(state.workspace_mode, WorkspaceMode::Ade);
    assert!(state.sidebar.selected_thread_id.is_none());
    assert_eq!(
        state.active_titlebar_context(),
        ("Orbyn Engineering".to_owned(), "New thread".to_owned())
    );

    state.navigate(AppRoute::Workbench);
    assert_eq!(
        state.active_titlebar_context(),
        ("Workbench".to_owned(), "src/shell/mod.rs".to_owned())
    );

    state.navigate(AppRoute::Settings);
    assert_eq!(state.active_titlebar_context().0, "Settings");
}

#[test]
fn sidebar_nav_mapping_routes_cleanly_and_hides_debug_routes() {
    let mut state = OrbynShellState::demo(ThemeMode::Light, false);

    // SidebarNavItem must never expose Onboarding, TrayPopover, or Workbench.
    let sidebar_ids: Vec<&str> = SidebarNavItem::ALL.iter().map(|i| i.id()).collect();
    assert_eq!(
        sidebar_ids,
        vec!["crew", "pull-requests", "issues", "workspace"]
    );
    for forbidden in [
        AppRoute::Onboarding.id(),
        AppRoute::TrayPopover.id(),
        AppRoute::Workbench.id(),
    ] {
        assert!(!sidebar_ids.contains(&forbidden));
    }

    state.select_sidebar_nav(SidebarNavItem::Crew);
    assert_eq!(state.route, AppRoute::Crew);
    assert_eq!(state.sidebar.active_nav, SidebarNavItem::Crew);

    state.select_sidebar_nav(SidebarNavItem::PullRequests);
    assert_eq!(state.route, AppRoute::PrsIssues);
    assert_eq!(state.sidebar.active_nav, SidebarNavItem::PullRequests);

    state.select_sidebar_nav(SidebarNavItem::Issues);
    assert_eq!(state.route, AppRoute::PrsIssues);
    assert_eq!(state.sidebar.active_nav, SidebarNavItem::Issues);

    state.set_workspace_mode(WorkspaceMode::Ide);
    state.select_sidebar_nav(SidebarNavItem::Workspace);
    assert_eq!(state.route, AppRoute::Thread);
    assert_eq!(state.workspace_mode, WorkspaceMode::Ade);
    assert_eq!(state.sidebar.active_nav, SidebarNavItem::Workspace);

    state.sidebar.set_filter(ThreadFilter::Active);
    assert_eq!(state.sidebar.filter, ThreadFilter::Active);
    assert_eq!(state.sidebar.visible_projects().len(), 1);
}

#[test]
fn synced_sidebar_state_tracks_active_route_and_clears_stale_highlights_on_settings() {
    let mut state = OrbynShellState::demo(ThemeMode::Light, false);

    // Default Thread route keeps Workspace nav and the selected thread.
    let thread_sidebar = synced_sidebar_state(&state);
    assert_eq!(thread_sidebar.active_nav, SidebarNavItem::Workspace);
    assert_eq!(
        thread_sidebar.selected_thread_id.as_deref(),
        Some("thread-calm-shell")
    );

    // Navigating to Crew highlights Crew.
    state.select_sidebar_nav(SidebarNavItem::Crew);
    assert_eq!(state.route, AppRoute::Crew);
    let crew_sidebar = synced_sidebar_state(&state);
    assert_eq!(crew_sidebar.active_nav, SidebarNavItem::Crew);

    // Navigating to Settings clears the stale Crew highlight and thread selection.
    state.navigate(AppRoute::Settings);
    assert_eq!(state.route, AppRoute::Settings);
    let settings_sidebar = synced_sidebar_state(&state);
    assert_eq!(settings_sidebar.active_nav, SidebarNavItem::Workspace);
    assert!(settings_sidebar.selected_thread_id.is_none());

    // Returning to Thread restores Workspace and the preserved thread selection.
    state.navigate(AppRoute::Thread);
    let restored_sidebar = synced_sidebar_state(&state);
    assert_eq!(restored_sidebar.active_nav, SidebarNavItem::Workspace);
    assert_eq!(
        restored_sidebar.selected_thread_id.as_deref(),
        Some("thread-calm-shell")
    );

    // PrsIssues preserves Issues when selected and defaults to PullRequests otherwise.
    state.select_sidebar_nav(SidebarNavItem::Issues);
    assert_eq!(
        synced_sidebar_state(&state).active_nav,
        SidebarNavItem::Issues
    );
    state.sidebar.active_nav = SidebarNavItem::Crew;
    assert_eq!(
        synced_sidebar_state(&state).active_nav,
        SidebarNavItem::PullRequests
    );
}

#[test]
fn hydrate_snapshot_into_state_populates_projects_threads_models_and_keeps_empty_demo() {
    use crate::shell::daemon::LiveSnapshot;
    use crate::shell::live_wiring::hydrate_snapshot_into_state;
    use orbyn_native_client::api::{CrossProviderModelCatalog, ModelCatalogEntry};

    let mut state = OrbynShellState::demo(ThemeMode::Light, false);
    let demo_count = state.sidebar.projects.len();
    hydrate_snapshot_into_state(&mut state, &LiveSnapshot::default());
    assert_eq!(state.sidebar.projects.len(), demo_count);

    let ts = "2026-01-01T00:00:00Z";
    let project: orbyn_contracts::Project = serde_json::from_value(serde_json::json!({
        "id": "proj_live", "name": "Live Repo", "path": "/tmp/live",
        "trusted": true, "is_git": true, "created_at": ts
    }))
    .expect("project");
    let thread: orbyn_contracts::Thread = serde_json::from_value(serde_json::json!({
        "id": "thr_live", "project_id": "proj_live", "title": "Wire live shell",
        "engine": "codex", "model": "gpt-5-codex", "cwd": "/tmp/live",
        "worktree": null, "skill_profile": null, "active_run": null,
        "last_run_state": "completed", "created_at": ts, "updated_at": ts
    }))
    .expect("thread");
    let model: orbyn_contracts::ModelInfo = serde_json::from_value(serde_json::json!({
        "id": "gpt-5-codex", "label": "GPT-5 Codex", "description": null,
        "is_default": true, "custom": false, "options": []
    }))
    .expect("model");
    let snapshot = LiveSnapshot {
        projects: vec![project],
        threads: vec![thread],
        model_catalog: CrossProviderModelCatalog {
            groups: Vec::new(),
            entries: vec![ModelCatalogEntry {
                engine_id: "codex".into(),
                engine_name: "Codex".into(),
                model,
            }],
        },
        ..LiveSnapshot::default()
    };

    hydrate_snapshot_into_state(&mut state, &snapshot);
    assert_eq!(state.sidebar.projects.len(), 1);
    assert_eq!(state.sidebar.projects[0].name.as_ref(), "Live Repo");
    assert_eq!(
        state.sidebar.selected_thread_id.as_deref(),
        Some("thr_live")
    );
    assert_eq!(state.composer.catalog.len(), 1);
    assert_eq!(state.composer.model_id.as_ref(), "gpt-5-codex");
}

#[test]
fn apply_thread_loaded_hydrates_messages_plan_and_diff() {
    use crate::shell::daemon::ThreadHydration;
    use crate::shell::live_wiring::apply_thread_loaded;

    let mut state = OrbynShellState::demo(ThemeMode::Dark, false);
    let plan: orbyn_contracts::SessionPlanState = serde_json::from_value(serde_json::json!({
        "revision": 9,
        "plan": {
            "id": "plan-live", "title": "Live Plan", "markdown": "", "constraints": "",
            "steps": [{"id": "s1", "title": "Ship wiring", "completed": true, "owner_bot": "builder"}]
        }
    }))
    .expect("plan");
    let hydration = ThreadHydration {
        thread_id: "thr_live".into(),
        thread: None,
        messages: vec![orbyn_contracts::ThreadMessage {
            message_id: "m1".into(),
            seq: 1,
            role: "assistant".into(),
            ts: "2026-01-01T00:00:00Z".into(),
            text: "Updated src/shell/mod.rs:10 cleanly.".into(),
        }],
        items: Vec::new(),
        session_plan: Some(plan),
        vcs_status: None,
        diff: vec![orbyn_contracts::FileDiff {
            path: "src/shell/mod.rs".into(),
            status: "modified".into(),
            additions: 1,
            deletions: 0,
            patch: "diff --git a/src/shell/mod.rs b/src/shell/mod.rs\n--- a/src/shell/mod.rs\n+++ b/src/shell/mod.rs\n@@ -1,1 +1,2 @@\n+fn live() {}\n".into(),
            hunk_staging: Vec::new(),
            repo_id: None,
        }],
        bots: None,
        warnings: Vec::new(),
    };

    let diff = apply_thread_loaded(&mut state, &hydration);
    assert!(diff.is_some());
    assert_eq!(state.thread_messages.len(), 1);
    assert_eq!(state.thread_messages[0].id.as_ref(), "m1");
    assert_eq!(state.session_plan.state.revision, 9);
    assert_eq!(state.workbench.diff_viewer.files.len(), 1);
}

#[test]
fn apply_stream_delta_and_file_loaded_update_state_incrementally() {
    use crate::shell::live_wiring::{apply_file_loaded, apply_stream_delta};
    use crate::thread::MessageBlock;

    let mut state = OrbynShellState::demo(ThemeMode::Light, false);
    state.start_new_thread();
    state.thread_messages.clear();
    assert!(!apply_stream_delta(
        &mut state,
        "thr_stream",
        "msg-0",
        "ignored",
        false
    ));

    state.sidebar.select_thread("thr_stream");
    assert!(!apply_stream_delta(
        &mut state,
        "other_thr",
        "msg-1",
        "ignored",
        false
    ));
    assert!(apply_stream_delta(
        &mut state,
        "thr_stream",
        "msg-1",
        "Hello ",
        false
    ));
    assert!(apply_stream_delta(
        &mut state,
        "thr_stream",
        "msg-1",
        "world",
        false
    ));
    assert!(state.composer.streaming);
    assert_eq!(state.thread_messages.len(), 1);
    assert!(state.thread_messages[0].streaming);
    assert_eq!(
        state.thread_messages[0].blocks[0],
        MessageBlock::Paragraph("Hello world".into())
    );

    let file = orbyn_contracts::FileContent {
        path: "src/live_file.rs".into(),
        content: "line1\nline2\nline3\n".into(),
        revision: "rev1".into(),
        size: 18,
        binary: false,
        truncated: false,
        max_bytes: 1024,
        read_only: false,
    };
    let opened = apply_file_loaded(&mut state, "src/live_file.rs", Some(&file), None, Some(2))
        .expect("file loaded");
    assert_eq!(opened.0.path.as_ref(), "src/live_file.rs");
    assert_eq!(opened.0.line, Some(2));
    assert_eq!(state.route, AppRoute::Workbench);
    assert_eq!(state.workbench.code_viewer.highlighted_line, Some(2));
}
