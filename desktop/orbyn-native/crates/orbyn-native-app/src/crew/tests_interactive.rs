//! Interactive control, callback, rollback, provider catalog, and BotPeek close/steer tests.

use std::sync::{Arc, Mutex};

use super::super::{
    BotPeekState, CrewHubAction, CrewRole, EffortLevel, LivingCrewWorkspace, ProviderCatalog,
    ProviderKind, TeamSetupState,
};

#[test]
fn living_crew_workspace_invokes_external_callbacks_and_ignores_blank_steer() {
    let new_threads: Arc<Mutex<Vec<CrewRole>>> = Arc::new(Mutex::new(Vec::new()));
    let applied_setups: Arc<Mutex<Vec<TeamSetupState>>> = Arc::new(Mutex::new(Vec::new()));
    let peeked_bots: Arc<Mutex<Vec<CrewRole>>> = Arc::new(Mutex::new(Vec::new()));
    let steered_bots: Arc<Mutex<Vec<(CrewRole, String)>>> = Arc::new(Mutex::new(Vec::new()));

    let nt = Arc::clone(&new_threads);
    let ap = Arc::clone(&applied_setups);
    let pk = Arc::clone(&peeked_bots);
    let st = Arc::clone(&steered_bots);

    let mut ws = LivingCrewWorkspace::new()
        .with_on_new_thread(move |role| nt.lock().expect("lock").push(role))
        .with_on_apply_team_setup(move |setup| ap.lock().expect("lock").push(setup.clone()))
        .with_on_peek_bot(move |role| pk.lock().expect("lock").push(role))
        .with_on_steer_bot(move |role, instruction| {
            st.lock()
                .expect("lock")
                .push((role, instruction.to_owned()));
        });

    ws.dispatch_action(CrewHubAction::NewThread(CrewRole::Chief));
    assert_eq!(*new_threads.lock().expect("lock"), vec![CrewRole::Chief]);

    ws.dispatch_action(CrewHubAction::PeekBot(CrewRole::Reviewer));
    assert_eq!(*peeked_bots.lock().expect("lock"), vec![CrewRole::Reviewer]);

    // Blank steer must not fire `on_steer_bot`.
    ws.dispatch_action(CrewHubAction::SteerBot {
        role: CrewRole::Reviewer,
        instruction: "   \t\n ".to_owned(),
    });
    assert!(steered_bots.lock().expect("lock").is_empty());

    // Non-empty steer trims and fires `on_steer_bot`.
    ws.dispatch_action(CrewHubAction::SteerBot {
        role: CrewRole::Reviewer,
        instruction: "  Verify clippy warnings  ".to_owned(),
    });
    assert_eq!(
        *steered_bots.lock().expect("lock"),
        vec![(CrewRole::Reviewer, "Verify clippy warnings".to_owned())]
    );

    let mut next_setup = ws.team_setup.clone();
    next_setup.set_bot_effort(CrewRole::Builder, EffortLevel::Max);
    ws.dispatch_action(CrewHubAction::ApplyTeamSetup(next_setup.clone()));
    assert_eq!(*applied_setups.lock().expect("lock"), vec![next_setup]);
}

#[test]
fn team_setup_snapshot_and_cancel_rollback_restores_state_without_firing_apply() {
    let apply_count: Arc<Mutex<usize>> = Arc::new(Mutex::new(0));
    let ac = Arc::clone(&apply_count);

    let mut ws = LivingCrewWorkspace::new().with_on_apply_team_setup(move |_| {
        *ac.lock().expect("lock") += 1;
    });
    let original_setup = ws.team_setup.clone();
    let original_builder_provider = ws.hub.card(CrewRole::Builder).provider_label.clone();
    let original_peek_provider = ws.bot_peek.provider_label.clone();

    // Opening Team Setup snapshots the pre-edit state.
    ws.dispatch_action(CrewHubAction::EditBot(CrewRole::Builder));
    assert_eq!(ws.editing_role, Some(CrewRole::Builder));
    assert_eq!(ws.team_setup_snapshot, Some(original_setup.clone()));

    // Mutate setup and live-sync hub/peek, then switch tabs (snapshot must remain original).
    ws.team_setup
        .select_bot_model(CrewRole::Builder, ProviderKind::DeepSeek, "deepseek-chat")
        .expect("DeepSeek enabled");
    ws.team_setup
        .set_bot_effort(CrewRole::Builder, EffortLevel::Low);
    ws.team_setup.add_check("cargo deny check");
    ws.custom_model_draft = "unsaved-model".to_owned();
    ws.check_draft = "unsaved-check".to_owned();
    ws.hub.sync_from_team_setup(&ws.team_setup);
    ws.sync_peek_provider_label();

    ws.dispatch_action(CrewHubAction::EditBot(CrewRole::Reviewer));
    assert_eq!(ws.editing_role, Some(CrewRole::Reviewer));
    assert_eq!(ws.team_setup_snapshot, Some(original_setup.clone()));

    // Cancel rolls back TeamSetup, Hub card, BotPeek provider label, and drafts.
    ws.dispatch_action(CrewHubAction::CancelTeamSetup);
    assert_eq!(ws.editing_role, None);
    assert_eq!(ws.team_setup_snapshot, None);
    assert_eq!(ws.team_setup, original_setup);
    assert_eq!(
        ws.hub.card(CrewRole::Builder).provider_label,
        original_builder_provider
    );
    assert_eq!(ws.bot_peek.provider_label, original_peek_provider);
    assert!(ws.custom_model_draft.is_empty());
    assert!(ws.check_draft.is_empty());
    assert_eq!(*apply_count.lock().expect("lock"), 0);

    // Toggling the same role closed via EditBot also discards unapplied edits.
    ws.dispatch_action(CrewHubAction::EditBot(CrewRole::Chief));
    ws.team_setup.toggle_bot_worktree(CrewRole::Chief);
    ws.dispatch_action(CrewHubAction::EditBot(CrewRole::Chief));
    assert_eq!(ws.editing_role, None);
    assert_eq!(ws.team_setup, original_setup);
}

#[test]
fn provider_catalog_toggles_custom_models_and_ui_provider_mapping() {
    let mut catalog = ProviderCatalog::new();
    assert!(!catalog.has_provider_models(ProviderKind::Custom));
    assert!(catalog.has_provider_models(ProviderKind::Claude));
    assert!(catalog.is_provider_enabled(ProviderKind::Claude));

    // Toggle provider off and back on.
    assert!(!catalog.toggle_provider_enabled(ProviderKind::Claude));
    assert!(!catalog.is_provider_enabled(ProviderKind::Claude));
    assert!(!catalog.is_model_enabled(ProviderKind::Claude, "claude-opus-4-6"));
    assert!(catalog.toggle_provider_enabled(ProviderKind::Claude));
    assert!(catalog.is_provider_enabled(ProviderKind::Claude));
    assert!(catalog.is_model_enabled(ProviderKind::Claude, "claude-opus-4-6"));

    // Blank custom model is ignored; valid custom model is trimmed and deduplicated.
    catalog.add_custom_model("   ", "Blank");
    assert!(!catalog.has_provider_models(ProviderKind::Custom));

    catalog.add_custom_model("  local-vllm-qwen  ", "  Qwen Local  ");
    assert!(catalog.has_provider_models(ProviderKind::Custom));
    assert!(catalog.is_provider_enabled(ProviderKind::Custom));
    let added = catalog
        .find_model(ProviderKind::Custom, "local-vllm-qwen")
        .expect("custom model registered");
    assert_eq!(added.display_name, "Qwen Local");

    // Duplicate ID does not insert a second entry.
    let count_before = catalog.all_models().len();
    catalog.add_custom_model("local-vllm-qwen", "Duplicate");
    assert_eq!(catalog.all_models().len(), count_before);

    // Blank display name falls back to model_id.
    catalog.add_custom_model("orbyn-custom-1", "   ");
    let fallback = catalog
        .find_model(ProviderKind::Custom, "orbyn-custom-1")
        .expect("fallback model registered");
    assert_eq!(fallback.display_name, "orbyn-custom-1");

    // Every crew ProviderKind maps round-trip through label and UI provider mark.
    for kind in ProviderKind::ALL {
        assert_eq!(ProviderKind::from_label(kind.label()), kind);
        assert_eq!(
            ProviderKind::from_label(&kind.label().to_ascii_lowercase()),
            kind
        );
        let _ = kind.ui_provider();
    }
}

#[test]
fn bot_peek_steer_draft_submit_and_close_peek_lifecycle() {
    let mut peek = BotPeekState::default();
    assert!(peek.open);
    peek.set_steer_draft("Check lock ordering");
    assert_eq!(peek.steer_draft, "Check lock ordering");
    assert_eq!(peek.submit_steer().as_deref(), Some("Check lock ordering"));
    assert!(peek.steer_draft.is_empty());
    assert_eq!(peek.steer_history, vec!["Check lock ordering".to_owned()]);

    let mut ws = LivingCrewWorkspace::new();
    assert!(ws.bot_peek.open);
    assert_eq!(ws.hub.selected_peek_role, Some(CrewRole::Builder));

    ws.dispatch_action(CrewHubAction::ClosePeek);
    assert!(!ws.bot_peek.open);
    assert_eq!(ws.hub.selected_peek_role, None);
    assert_eq!(
        ws.hub.recent_actions.last(),
        Some(&CrewHubAction::ClosePeek)
    );

    // Reopening via PeekBot restores open state and selected role.
    ws.dispatch_action(CrewHubAction::PeekBot(CrewRole::Researcher));
    assert!(ws.bot_peek.open);
    assert_eq!(ws.bot_peek.role, CrewRole::Researcher);
    assert_eq!(ws.hub.selected_peek_role, Some(CrewRole::Researcher));
}
