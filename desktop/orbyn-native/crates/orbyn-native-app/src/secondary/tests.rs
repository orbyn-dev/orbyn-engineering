//! Black-box unit tests for Phase 5A native GPUI secondary views.

use std::sync::{Arc, Mutex};

use orbyn_native_theme::{PaneSizes, ThemeMode};

use super::*;

#[test]
fn prs_issues_filtering_search_selection_and_open_thread_callback() {
    let opened: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let opened_cb = Arc::clone(&opened);

    let mut view = PrsIssuesView::sample().with_open_thread_callback(move |item| {
        if let Ok(mut log) = opened_cb.lock() {
            log.push(item.id.clone());
        }
    });

    assert_eq!(view.filtered_items().len(), 3);
    assert_eq!(view.open_counts(), (1, 1));

    view.set_filter(PrsIssuesFilter::Prs);
    assert_eq!(view.filtered_items().len(), 2);
    assert!(
        view.filtered_items()
            .iter()
            .all(|i| i.kind == ItemKind::PullRequest)
    );

    view.set_filter(PrsIssuesFilter::Issues);
    assert_eq!(view.filtered_items().len(), 1);
    assert_eq!(view.filtered_items()[0].id, "issue-3391");

    view.set_filter(PrsIssuesFilter::Open);
    assert_eq!(view.filtered_items().len(), 2);

    view.set_filter(PrsIssuesFilter::ClosedOrMerged);
    assert_eq!(view.filtered_items().len(), 1);
    assert_eq!(view.filtered_items()[0].status, ItemStatus::Merged);

    // Case-insensitive search across title, branch, and issue number.
    view.set_filter(PrsIssuesFilter::All);
    view.set_query("TRAY-PARITY");
    assert_eq!(view.filtered_items().len(), 1);
    assert_eq!(view.filtered_items()[0].id, "pr-3388");

    view.set_query("#3391");
    assert_eq!(view.filtered_items().len(), 1);
    assert_eq!(
        view.selected_item().map(|i| i.id.as_str()),
        Some("issue-3391")
    );

    // Selection and open-thread callback.
    view.set_query("");
    assert!(view.select_item("pr-3402"));
    assert!(!view.select_item("non-existent"));
    assert_eq!(view.selected_item().map(|i| i.id.as_str()), Some("pr-3402"));

    assert!(view.trigger_open_thread("pr-3402"));
    assert!(!view.trigger_open_thread("missing-id"));
    let log = opened.lock().expect("lock poisoned");
    assert_eq!(log.as_slice(), ["pr-3402"]);
}

#[test]
fn usage_percentages_formatting_totals_and_desktop_budgets() {
    assert!((usage_percent(74.0, 100.0) - 74.0).abs() < f32::EPSILON);
    assert!((usage_percent(150.0, 100.0) - 100.0).abs() < f32::EPSILON);
    assert!((usage_percent(-10.0, 100.0) - 0.0).abs() < f32::EPSILON);
    assert!((usage_percent(10.0, 0.0) - 0.0).abs() < f32::EPSILON);
    assert!((usage_percent(f64::NAN, 100.0) - 0.0).abs() < f32::EPSILON);

    assert_eq!(budget_status(0.0), BudgetLevel::Healthy);
    assert_eq!(budget_status(74.9), BudgetLevel::Healthy);
    assert_eq!(budget_status(75.0), BudgetLevel::Warning);
    assert_eq!(budget_status(89.9), BudgetLevel::Warning);
    assert_eq!(budget_status(90.0), BudgetLevel::Critical);
    assert_eq!(budget_status(100.0), BudgetLevel::Critical);

    assert_eq!(format_tokens(0), "0");
    assert_eq!(format_tokens(850), "850");
    assert_eq!(format_tokens(12_400), "12.4K");
    assert_eq!(format_tokens(1_250_000), "1.25M");

    assert_eq!(format_usd(0.0), "$0.00");
    assert_eq!(format_usd(-3.5), "$0.00");
    assert_eq!(format_usd(18.4), "$18.40");

    let view = UsageView::sample();
    assert_eq!(view.total_tokens(), 2_450_000);
    assert!((view.total_cost_usd() - 31.60).abs() < 1e-6);
    assert!(view.desktop_budgets_pass());

    // Exact boundary checks: strictly < 100 MiB RAM and < 250 ms launch.
    assert!(desktop_budgets_pass(&DesktopBudgetReadout {
        idle_ram_mib: 99.9,
        cold_launch_ms: 249,
    }));
    assert!(!desktop_budgets_pass(&DesktopBudgetReadout {
        idle_ram_mib: RAM_BUDGET_MIB,
        cold_launch_ms: 180,
    }));
    assert!(!desktop_budgets_pass(&DesktopBudgetReadout {
        idle_ram_mib: 80.0,
        cold_launch_ms: COLD_LAUNCH_BUDGET_MS,
    }));
}

#[test]
fn skills_memory_filtering_across_name_description_and_scope() {
    let mut view = SkillsMemoryView::sample();
    assert_eq!(view.filtered_skills().len(), 3);
    assert_eq!(view.filtered_memories().len(), 2);

    // Filter by scope tag.
    view.set_scope_filter(Some(ScopeTag::Project));
    assert_eq!(view.filtered_skills().len(), 1);
    assert_eq!(view.filtered_skills()[0].name, "rust-gpui");
    assert_eq!(view.filtered_memories().len(), 1);
    assert_eq!(view.filtered_memories()[0].id, "mem-tokens");

    // Search by description keyword with all scopes enabled.
    view.set_scope_filter(None);
    view.set_query("regression");
    assert_eq!(view.filtered_skills().len(), 1);
    assert_eq!(view.filtered_skills()[0].name, "tdd");
    assert!(view.filtered_memories().is_empty());

    // Search by scope name and memory content.
    view.set_query("worktrees");
    assert!(view.filtered_skills().is_empty());
    assert_eq!(view.filtered_memories().len(), 1);
    assert_eq!(view.filtered_memories()[0].scope, ScopeTag::Global);

    // Toggle skill enabled flag.
    assert_eq!(view.toggle_skill("skill-tdd"), Some(true));
    assert_eq!(view.toggle_skill("skill-tdd"), Some(false));
    assert_eq!(view.toggle_skill("unknown"), None);
}

#[test]
fn skills_memory_resolved_selection_falls_back_when_filter_hides_selected() {
    let mut view = SkillsMemoryView::sample();
    // Initial selection is the first skill (Global scope: "skill-ui-design").
    assert_eq!(
        view.resolved_selection(),
        Some(SkillsMemorySelection::Skill("skill-ui-design".into()))
    );

    // Filtering to Project hides "skill-ui-design" -> falls back to first visible skill.
    view.set_scope_filter(Some(ScopeTag::Project));
    assert_eq!(
        view.resolved_selection(),
        Some(SkillsMemorySelection::Skill("skill-rust-gpui".into()))
    );

    // Query that matches only a memory -> falls back to first visible memory.
    view.set_scope_filter(None);
    view.set_query("worktrees");
    assert_eq!(
        view.resolved_selection(),
        Some(SkillsMemorySelection::Memory("mem-prefs".into()))
    );

    // Query that matches nothing -> resolves to None.
    view.set_query("no-such-skill-or-memory");
    assert_eq!(view.resolved_selection(), None);
}

#[test]
fn settings_theme_reduce_motion_and_three_step_onboarding_flow() {
    let mut view = SettingsView::sample();
    assert_eq!(view.theme(), ThemeMode::Dark);
    assert!(!view.reduce_motion());
    assert_eq!(view.providers().len(), 6);

    view.set_theme(ThemeMode::Light);
    assert_eq!(view.theme(), ThemeMode::Light);
    view.set_theme(ThemeMode::Dim);
    assert_eq!(view.theme(), ThemeMode::Dim);

    assert!(view.toggle_reduce_motion());
    assert!(view.reduce_motion());
    assert!(!view.toggle_reduce_motion());
    assert!(!view.reduce_motion());

    assert!(view.set_provider_status("deepseek", ProviderConnectionStatus::Connected));
    assert!(!view.set_provider_status("unknown", ProviderConnectionStatus::Connected));

    assert!(!view.toggle_isolated_worktrees());
    view.set_auto_cleanup_days(14);
    view.set_approval_mode(ApprovalMode::Auto);
    assert_eq!(view.guardrails().auto_cleanup_days, 14);
    assert_eq!(view.guardrails().approval_mode, ApprovalMode::Auto);

    // 3-step onboarding state machine.
    let onboarding = view.onboarding_mut();
    assert_eq!(onboarding.step(), OnboardingStep::WelcomeAppearance);
    assert_eq!(onboarding.step_number(), 1);
    assert!(!onboarding.back());
    assert!(onboarding.can_advance());
    assert!(!onboarding.complete());

    // Step 1 -> Step 2
    assert!(onboarding.advance());
    assert_eq!(onboarding.step(), OnboardingStep::ConnectProvider);
    assert_eq!(onboarding.step_number(), 2);
    assert!(!onboarding.can_advance());
    assert!(!onboarding.advance());

    onboarding.set_connected_provider(Some("Claude".into()));
    assert!(onboarding.can_advance());

    // Step 2 -> Step 3
    assert!(onboarding.advance());
    assert_eq!(onboarding.step(), OnboardingStep::PickProject);
    assert_eq!(onboarding.step_number(), 3);
    assert!(!onboarding.can_advance());
    assert!(!onboarding.complete());

    // Step 3 -> Step 2 -> Step 3 round-trip
    assert!(onboarding.back());
    assert_eq!(onboarding.step(), OnboardingStep::ConnectProvider);
    assert!(onboarding.advance());
    assert_eq!(onboarding.step(), OnboardingStep::PickProject);

    // Complete Step 3
    onboarding.set_project_path(Some("/workspace/orbyn-engineering".into()));
    assert!(onboarding.can_advance());
    assert!(onboarding.advance());
    assert!(onboarding.is_completed());
}

#[test]
fn tray_popover_platform_shortcuts_width_and_thread_grouping() {
    assert!((TRAY_POPOVER_WIDTH_PX - PaneSizes::DEFAULT.tray_width).abs() < f32::EPSILON);

    let actions: Arc<Mutex<Vec<TrayAction>>> = Arc::new(Mutex::new(Vec::new()));
    let actions_cb = Arc::clone(&actions);

    let mut mac_tray =
        TrayPopoverView::sample(ShortcutPlatform::MacOs).with_action_callback(move |action| {
            if let Ok(mut log) = actions_cb.lock() {
                log.push(action);
            }
        });

    assert_eq!(mac_tray.running_count(), 1);
    assert_eq!(mac_tray.waiting_count(), 1);
    assert_eq!(mac_tray.active_threads().len(), 2);
    assert_eq!(mac_tray.finished_threads().len(), 1);

    assert_eq!(
        mac_tray.footer_shortcuts(),
        [
            ("Open Orbyn", "⌘O".to_owned()),
            ("New thread", "⌘N".to_owned()),
            ("Quit Orbyn", "⌘Q".to_owned()),
        ]
    );

    mac_tray.set_platform(ShortcutPlatform::Windows);
    assert_eq!(
        mac_tray.footer_shortcuts(),
        [
            ("Open Orbyn", "Ctrl+O".to_owned()),
            ("New thread", "Ctrl+N".to_owned()),
            ("Quit Orbyn", "Ctrl+Q".to_owned()),
        ]
    );

    mac_tray.set_platform(ShortcutPlatform::Linux);
    assert_eq!(
        mac_tray.footer_shortcuts(),
        [
            ("Open Orbyn", "Ctrl+O".to_owned()),
            ("New thread", "Ctrl+N".to_owned()),
            ("Quit Orbyn", "Ctrl+Q".to_owned()),
        ]
    );

    assert!(mac_tray.dispatch(TrayAction::FocusThread("thr-titlebar".into())));
    assert!(mac_tray.dispatch(TrayAction::NewThread));
    let log = actions.lock().expect("lock poisoned");
    assert_eq!(
        log.as_slice(),
        [
            TrayAction::FocusThread("thr-titlebar".into()),
            TrayAction::NewThread
        ]
    );
}

#[test]
fn secondary_tab_metadata_covers_all_five_views() {
    assert_eq!(SecondaryTab::ALL.len(), 5);
    for tab in SecondaryTab::ALL {
        assert!(!tab.label().is_empty());
        assert!(!tab.id().is_empty());
    }
}
