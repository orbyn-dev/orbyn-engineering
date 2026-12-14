//! Black-box tests for Phase 3 Living Crew Hub, Team Setup, Auto Session Plan,
//! and Live Bot Session Peek.

use orbyn_contracts::{SessionPlan, SessionPlanState, SessionPlanStep, ShellEvent};
use orbyn_native_theme::{ThemeColors, ThemeMode};

use super::{
    BotPeekState, CrewBotStatus, CrewHubAction, CrewHubState, CrewRole, EffortLevel,
    LivingCrewWorkspace, MAX_PARALLEL_BOTS, MIN_PARALLEL_BOTS, PlanProgress, ProviderKind,
    SessionPlanViewState, TeamSetupError, TeamSetupState, ToolTraceStatus, step_owner_role,
};

#[test]
fn crew_hub_four_cards_independent_details_disclosure_and_actions() {
    let mut hub = CrewHubState::new();
    assert_eq!(hub.cards.len(), 4);
    assert_eq!(
        hub.cards.each_ref().map(|c| c.role),
        [
            CrewRole::Chief,
            CrewRole::Builder,
            CrewRole::Reviewer,
            CrewRole::Researcher,
        ]
    );
    assert!(hub.cards.iter().all(|c| !c.details_expanded));

    // Toggle Builder details independently of other roles.
    assert!(hub.toggle_details(CrewRole::Builder));
    assert!(hub.card(CrewRole::Builder).details_expanded);
    assert!(!hub.card(CrewRole::Chief).details_expanded);
    assert!(!hub.card(CrewRole::Reviewer).details_expanded);
    assert!(!hub.card(CrewRole::Researcher).details_expanded);

    // Collapse back.
    assert!(!hub.toggle_details(CrewRole::Builder));
    assert!(!hub.card(CrewRole::Builder).details_expanded);

    // Actions: New thread, Edit, Peek.
    let threads_before = hub.card(CrewRole::Chief).active_threads;
    hub.trigger_new_thread(CrewRole::Chief);
    assert_eq!(hub.card(CrewRole::Chief).active_threads, threads_before + 1);

    hub.trigger_edit(CrewRole::Reviewer);
    hub.trigger_peek(CrewRole::Researcher);
    assert_eq!(hub.selected_peek_role, Some(CrewRole::Researcher));

    assert_eq!(
        hub.recent_actions,
        vec![
            CrewHubAction::NewThread(CrewRole::Chief),
            CrewHubAction::EditBot(CrewRole::Reviewer),
            CrewHubAction::PeekBot(CrewRole::Researcher),
        ]
    );
}

#[test]
fn role_colors_and_status_badges_resolve_across_all_themes() {
    for mode in ThemeMode::ALL {
        let colors = ThemeColors::for_mode(mode);
        for role in CrewRole::ALL {
            assert!(role.color(&colors).is_valid());
        }
        for status in [
            CrewBotStatus::Ready,
            CrewBotStatus::Thinking,
            CrewBotStatus::Coding,
            CrewBotStatus::Reviewing,
            CrewBotStatus::Waiting,
            CrewBotStatus::Done,
            CrewBotStatus::Failed,
            CrewBotStatus::Paused,
        ] {
            let (fg, bg, border) = status.badge_colors(&colors);
            assert!(fg.is_valid());
            assert!(bg.is_valid());
            assert!(border.is_valid());
        }
    }
}

#[test]
fn team_setup_cross_provider_selection_and_disabled_rejection() {
    let mut setup = TeamSetupState::new();

    // Switch Builder across Claude -> DeepSeek -> Gemini -> Ollama.
    setup
        .select_bot_model(CrewRole::Builder, ProviderKind::Claude, "claude-opus-4-6")
        .expect("Claude model is enabled");
    assert_eq!(setup.bot(CrewRole::Builder).provider, ProviderKind::Claude);
    assert_eq!(setup.bot(CrewRole::Builder).model_id, "claude-opus-4-6");

    setup
        .select_bot_model(
            CrewRole::Builder,
            ProviderKind::DeepSeek,
            "deepseek-reasoner",
        )
        .expect("DeepSeek model is enabled");
    assert_eq!(
        setup.bot(CrewRole::Builder).provider,
        ProviderKind::DeepSeek
    );

    setup
        .select_bot_model(CrewRole::Builder, ProviderKind::Gemini, "gemini-2.5-pro")
        .expect("Gemini model is enabled");
    assert_eq!(setup.bot(CrewRole::Builder).provider, ProviderKind::Gemini);

    setup
        .select_bot_model(CrewRole::Builder, ProviderKind::Ollama, "qwen2.5-coder:32b")
        .expect("Ollama model is enabled");
    assert_eq!(setup.bot(CrewRole::Builder).provider, ProviderKind::Ollama);

    // Disable Ollama and ensure switching to it is rejected.
    setup
        .catalog
        .set_provider_enabled(ProviderKind::Ollama, false);
    assert!(
        !setup
            .catalog
            .is_model_enabled(ProviderKind::Ollama, "qwen2.5-coder:32b")
    );

    let err = setup
        .select_bot_model(CrewRole::Chief, ProviderKind::Ollama, "qwen2.5-coder:32b")
        .expect_err("disabled provider model must be rejected");
    assert_eq!(
        err,
        TeamSetupError::ModelDisabled {
            provider: ProviderKind::Ollama,
            model_id: "qwen2.5-coder:32b".to_owned(),
        }
    );

    // Unknown model is also rejected.
    let unknown = setup
        .select_bot_model(CrewRole::Chief, ProviderKind::Claude, "nonexistent-model")
        .expect_err("unknown model must be rejected");
    assert_eq!(
        unknown,
        TeamSetupError::UnknownModel {
            provider: ProviderKind::Claude,
            model_id: "nonexistent-model".to_owned(),
        }
    );
}

#[test]
fn team_setup_effort_toggles_parallel_clamping_and_checks() {
    let mut setup = TeamSetupState::new();

    setup.set_bot_effort(CrewRole::Researcher, EffortLevel::Max);
    assert_eq!(setup.bot(CrewRole::Researcher).effort, EffortLevel::Max);

    assert!(!setup.toggle_bot_enabled(CrewRole::Researcher));
    assert!(!setup.bot(CrewRole::Researcher).enabled);
    assert!(setup.toggle_bot_enabled(CrewRole::Researcher));

    assert!(setup.toggle_bot_worktree(CrewRole::Chief));
    assert!(setup.bot(CrewRole::Chief).isolated_worktree);

    // Parallel stepper clamps strictly to 1..=8.
    for _ in 0..20 {
        setup.decrement_parallel();
    }
    assert_eq!(setup.max_parallel_bots, MIN_PARALLEL_BOTS);

    for _ in 0..20 {
        setup.increment_parallel();
    }
    assert_eq!(setup.max_parallel_bots, MAX_PARALLEL_BOTS);

    // Checks before closing: trim, reject blank, reject duplicate, remove.
    assert!(!setup.add_check("   "));
    assert!(setup.add_check("  cargo nextest run  "));
    assert!(!setup.add_check("cargo nextest run"));
    assert!(
        setup
            .checks_before_closing
            .contains(&"cargo nextest run".to_owned())
    );

    assert!(setup.remove_check("cargo nextest run"));
    assert!(!setup.remove_check("cargo nextest run"));
}

#[test]
fn session_plan_revision_monotonicity_progress_math_and_owner_mapping() {
    let mut plan_view = SessionPlanViewState::default();
    assert_eq!(
        plan_view.progress(),
        PlanProgress {
            completed: 0,
            total: 0,
            percent: 0,
        }
    );

    // Attach Rev 3 with 5 steps (2 via `completed: true`, 1 via `status: Some("completed")`).
    let sample = SessionPlanViewState::sample();
    assert!(plan_view.apply_plan_state(sample.state.clone()));
    assert_eq!(
        plan_view.progress(),
        PlanProgress {
            completed: 3,
            total: 5,
            percent: 60,
        }
    );
    assert!(plan_view.auto_synced);
    assert_eq!(plan_view.updates_since_checkpoint, 1);

    // Stale lower revision (Rev 2) is ignored.
    let stale = SessionPlanState {
        revision: 2,
        plan: None,
    };
    assert!(!plan_view.apply_plan_state(stale));
    assert_eq!(plan_view.state.revision, 3);
    assert_eq!(plan_view.updates_since_checkpoint, 1);

    // Identical revision + plan is a no-op.
    assert!(!plan_view.apply_plan_state(sample.state.clone()));
    assert_eq!(plan_view.updates_since_checkpoint, 1);

    // Advance to Rev 4 with 5/5 completed -> 100%.
    let mut all_done = sample.state.plan.expect("sample has plan");
    for step in &mut all_done.steps {
        step.completed = true;
        step.status = Some("completed".to_owned());
    }
    assert!(plan_view.apply_plan_state(SessionPlanState {
        revision: 4,
        plan: Some(all_done.clone()),
    }));
    assert_eq!(
        plan_view.progress(),
        PlanProgress {
            completed: 5,
            total: 5,
            percent: 100,
        }
    );

    // Empty steps plan -> 0/0 = 0%.
    assert!(plan_view.apply_plan_state(SessionPlanState {
        revision: 5,
        plan: Some(SessionPlan {
            id: "empty".to_owned(),
            title: "Empty".to_owned(),
            markdown: String::new(),
            constraints: String::new(),
            steps: Vec::new(),
        }),
    }));
    assert_eq!(
        plan_view.progress(),
        PlanProgress {
            completed: 0,
            total: 0,
            percent: 0,
        }
    );

    // Owner role mapping.
    let chief_step = SessionPlanStep {
        owner_bot: Some("Chief_Of_Staff".to_owned()),
        ..SessionPlanStep::default()
    };
    let reviewer_step = SessionPlanStep {
        owner_bot: Some("reviewer".to_owned()),
        ..SessionPlanStep::default()
    };
    let unknown_step = SessionPlanStep {
        owner_bot: Some("unknown-bot".to_owned()),
        ..SessionPlanStep::default()
    };
    assert_eq!(step_owner_role(&chief_step), Some(CrewRole::Chief));
    assert_eq!(step_owner_role(&reviewer_step), Some(CrewRole::Reviewer));
    assert_eq!(step_owner_role(&unknown_step), None);
}

#[test]
fn session_plan_shell_events_and_checkpoint_reset() {
    let mut plan_view = SessionPlanViewState::sample();
    plan_view.set_checkpoint("14:30");
    assert_eq!(plan_view.updates_since_checkpoint, 0);
    assert_eq!(plan_view.checkpoint_label, "14:30");

    // Matching DataChanged marks sync pending without double-counting updates_since_checkpoint.
    let ev = ShellEvent::DataChanged {
        what: "session_plan:thread-1".to_owned(),
    };
    assert!(plan_view.apply_shell_event(&ev, "thread-1"));
    assert!(plan_view.sync_pending);
    assert_eq!(plan_view.updates_since_checkpoint, 0);

    // Scoped DataChanged for another thread must be ignored.
    let other_plan_ev = ShellEvent::DataChanged {
        what: "session_plan:other-thread".to_owned(),
    };
    assert!(!plan_view.apply_shell_event(&other_plan_ev, "thread-1"));
    let other_short_ev = ShellEvent::DataChanged {
        what: "plan:other-thread".to_owned(),
    };
    assert!(!plan_view.apply_shell_event(&other_short_ev, "thread-1"));

    // Unscoped plan/session_plan/workspace events match.
    assert!(plan_view.apply_shell_event(
        &ShellEvent::DataChanged {
            what: "session_plan".to_owned(),
        },
        "thread-1"
    ));

    // Matching ThreadEvent with increasing seq marks sync_pending; stale seq is ignored.
    let te1 = ShellEvent::ThreadEvent {
        thread_id: "thread-1".to_owned(),
        seq: 10,
    };
    assert!(plan_view.apply_shell_event(&te1, "thread-1"));
    assert!(plan_view.sync_pending);
    assert_eq!(plan_view.updates_since_checkpoint, 0);

    let te_stale = ShellEvent::ThreadEvent {
        thread_id: "thread-1".to_owned(),
        seq: 9,
    };
    assert!(!plan_view.apply_shell_event(&te_stale, "thread-1"));

    // Unrelated thread or non-plan event is ignored.
    let other_thread = ShellEvent::ThreadEvent {
        thread_id: "thread-2".to_owned(),
        seq: 99,
    };
    assert!(!plan_view.apply_shell_event(&other_thread, "thread-1"));
    assert!(!plan_view.apply_shell_event(&ShellEvent::Changed, "thread-1"));

    // Applying the actual updated plan snapshot increments updates_since_checkpoint once.
    assert!(plan_view.apply_plan_state(SessionPlanState {
        revision: 4,
        plan: plan_view.state.plan.clone(),
    }));
    assert!(!plan_view.sync_pending);
    assert_eq!(plan_view.updates_since_checkpoint, 1);

    plan_view.set_checkpoint("14:35");
    assert_eq!(plan_view.updates_since_checkpoint, 0);
}

#[test]
fn bot_peek_pause_resume_steer_and_tool_trace_lifecycle() {
    let mut peek = BotPeekState::new(CrewRole::Builder);
    assert!(!peek.open);

    peek.open_for(
        CrewRole::Builder,
        "Codex · GPT-5.2",
        CrewBotStatus::Coding,
        "1:15",
        "Refactoring splitter drag math",
    );
    assert!(peek.open);
    assert_eq!(peek.status, CrewBotStatus::Coding);
    assert!(!peek.paused);

    // Pause -> status becomes Paused; Resume -> restores Coding.
    assert!(peek.toggle_pause());
    assert!(peek.paused);
    assert_eq!(peek.status, CrewBotStatus::Paused);

    assert!(!peek.toggle_pause());
    assert!(!peek.paused);
    assert_eq!(peek.status, CrewBotStatus::Coding);

    // Pause again, then steer: blank steer is ignored; real steer trims, records, and unpauses.
    peek.pause();
    peek.set_steer_draft("   \n\t  ");
    assert_eq!(peek.submit_steer(), None);
    assert!(peek.paused);
    assert!(peek.steer_history.is_empty());

    peek.set_steer_draft("  Keep splitter handle width at 5px  ");
    let submitted = peek.submit_steer();
    assert_eq!(
        submitted.as_deref(),
        Some("Keep splitter handle width at 5px")
    );
    assert!(!peek.paused);
    assert_eq!(peek.status, CrewBotStatus::Coding);
    assert!(peek.steer_draft.is_empty());
    assert_eq!(
        peek.steer_history,
        vec!["Keep splitter handle width at 5px".to_owned()]
    );

    // Tool trace lifecycle.
    peek.push_tool_call("cargo clippy", "--workspace -- -D warnings");
    assert_eq!(peek.active_calls.len(), 1);
    assert_eq!(peek.active_calls[0].status, ToolTraceStatus::Running);

    assert!(peek.complete_tool_call("cargo clippy", ToolTraceStatus::Passed, "2.3s"));
    assert_eq!(peek.active_calls[0].status, ToolTraceStatus::Passed);
    assert_eq!(peek.active_calls[0].duration_label, "2.3s");

    // Completing an already-finished call returns false.
    assert!(!peek.complete_tool_call("cargo clippy", ToolTraceStatus::Failed, "0.0s"));

    // Switching roles via open_for to a Paused role must clear previous role's calls/history/draft
    // and reset pre_pause_status so resume() restores Ready instead of Builder's Coding.
    peek.set_steer_draft("stale draft for builder");
    peek.open_for(
        CrewRole::Reviewer,
        "DeepSeek · Reasoner",
        CrewBotStatus::Paused,
        "0:34",
        "Paused during audit",
    );
    assert_eq!(peek.role, CrewRole::Reviewer);
    assert!(peek.paused);
    assert!(peek.active_calls.is_empty());
    assert!(peek.steer_draft.is_empty());
    assert!(peek.steer_history.is_empty());
    peek.resume();
    assert_eq!(peek.status, CrewBotStatus::Ready);

    peek.close();
    assert!(!peek.open);
}

#[test]
fn living_crew_workspace_dispatches_end_to_end_actions() {
    let mut ws = LivingCrewWorkspace::new();
    assert_eq!(ws.editing_role, None);

    ws.dispatch_action(CrewHubAction::EditBot(CrewRole::Builder));
    assert_eq!(ws.editing_role, Some(CrewRole::Builder));

    let mut next_setup = ws.team_setup.clone();
    next_setup
        .select_bot_model(CrewRole::Builder, ProviderKind::Gemini, "gemini-2.5-pro")
        .expect("Gemini model enabled");
    ws.dispatch_action(CrewHubAction::ApplyTeamSetup(next_setup));
    assert_eq!(ws.editing_role, None);
    assert_eq!(ws.hub.card(CrewRole::Builder).provider_label, "Gemini");
    assert_eq!(ws.hub.card(CrewRole::Builder).model_label, "2.5 Pro");
    assert_eq!(ws.bot_peek.provider_label, "Gemini · 2.5 Pro");

    ws.dispatch_action(CrewHubAction::PeekBot(CrewRole::Reviewer));
    assert_eq!(ws.bot_peek.role, CrewRole::Reviewer);
    assert!(ws.bot_peek.open);

    ws.dispatch_action(CrewHubAction::PauseBot(CrewRole::Reviewer));
    assert_eq!(
        ws.hub.card(CrewRole::Reviewer).status,
        CrewBotStatus::Paused
    );
    assert!(ws.bot_peek.paused);

    // Steering a non-peeked role must not mutate bot_peek or unpause Reviewer.
    ws.hub.set_status(CrewRole::Chief, CrewBotStatus::Paused);
    ws.dispatch_action(CrewHubAction::SteerBot {
        role: CrewRole::Chief,
        instruction: "  Prioritize Phase 3 checks  ".to_owned(),
    });
    assert!(ws.bot_peek.paused);
    assert!(ws.bot_peek.steer_history.is_empty());
    assert_eq!(ws.hub.card(CrewRole::Chief).status, CrewBotStatus::Ready);

    ws.dispatch_action(CrewHubAction::SteerBot {
        role: CrewRole::Reviewer,
        instruction: "Focus on lock-path boundaries".to_owned(),
    });
    assert!(!ws.bot_peek.paused);
    assert_eq!(ws.bot_peek.steer_history.len(), 1);

    ws.dispatch_action(CrewHubAction::SetCheckpoint);
    assert_eq!(ws.session_plan.updates_since_checkpoint, 0);
}

#[path = "tests_interactive.rs"]
mod interactive;
