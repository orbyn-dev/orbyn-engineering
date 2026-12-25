use std::collections::HashMap;

use orbyn_contracts::{
    AuthState, BotEffort, BotFaceShape, BotFaceStyle, CREW_MAX_DEPTH, CompatibilityStatus,
    CrewBotConfig, CrewBotRole, CrewGlobalSettings, CrewWorkMode, EngineCompatibility,
    EngineStartIssue, EngineStartIssueKind, ProjectCrewProfile, ProjectCrewProfileState,
};

use super::super::{ReviewerSetupError, SetupProber, resolve_reviewer_bot};
use super::{fake_catalog, fake_engine, fake_model};

#[test]
fn setup_prober_uses_only_available_providers_and_detects_stack() {
    let dir = crate::testing::TempDir::new();
    std::fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"test":"vitest","typecheck":"tsc --noEmit"}}"#,
    )
    .unwrap();
    std::fs::write(dir.path().join("tsconfig.json"), "{}").unwrap();

    let statuses = vec![
        fake_engine("codex", true, AuthState::LoggedIn, true),
        fake_engine("claude", true, AuthState::LoggedOut, true),
        fake_engine("gemini", false, AuthState::LoggedIn, true),
        fake_engine("opencode", true, AuthState::LoggedIn, true),
    ];

    let proposal = SetupProber::probe_with_statuses(
        "proj-1",
        Some(dir.path()),
        &statuses,
        &CrewGlobalSettings::default(),
    );

    assert_eq!(proposal.profile.state, ProjectCrewProfileState::Proposed);
    assert_eq!(proposal.profile.max_depth, 1);
    assert_eq!(proposal.available_providers, vec!["codex", "opencode"]);
    assert!(proposal.detected_stack.contains(&"rust".to_owned()));
    assert!(proposal.detected_stack.contains(&"typescript".to_owned()));
    assert!(proposal.detected_checks.contains(&"cargo test".to_owned()));
    assert!(proposal.detected_checks.contains(&"npm test".to_owned()));
    assert!(
        proposal
            .detected_checks
            .contains(&"npm run typecheck".to_owned())
    );
    assert!(!proposal.profile.roster.is_empty());
    for bot in &proposal.profile.roster {
        assert!(
            proposal.available_providers.contains(&bot.provider),
            "bot {} used unavailable provider {}",
            bot.name,
            bot.provider
        );
    }
}

#[test]
fn no_silent_model_swap_marks_ready_profile_stale_without_mutating_provider() {
    let statuses_initial = vec![
        fake_engine("claude", true, AuthState::LoggedIn, true),
        fake_engine("codex", true, AuthState::LoggedIn, true),
    ];
    let mut proposal = SetupProber::probe_with_statuses(
        "proj-2",
        None,
        &statuses_initial,
        &CrewGlobalSettings::default(),
    );
    proposal.profile.state = ProjectCrewProfileState::Ready;
    let original_providers: Vec<(String, String)> = proposal
        .profile
        .roster
        .iter()
        .map(|b| (b.id.clone(), b.provider.clone()))
        .collect();

    // Now `claude` signs out and `codex` is broken.
    let mut broken_codex = fake_engine("codex", true, AuthState::LoggedIn, true);
    broken_codex.compatibility = Some(EngineCompatibility {
        status: CompatibilityStatus::Broken,
        message: "0.0.1 is broken".to_owned(),
        recommended_version: None,
        recommended_command: None,
    });
    let statuses_after = vec![
        fake_engine("claude", true, AuthState::LoggedOut, true),
        broken_codex,
        fake_engine("opencode", true, AuthState::LoggedIn, true),
    ];

    let reasons = SetupProber::evaluate_staleness(&mut proposal.profile, &statuses_after);
    assert!(!reasons.is_empty());
    assert_eq!(proposal.profile.state, ProjectCrewProfileState::Stale);
    assert_eq!(proposal.profile.stale_reasons, reasons);

    // Invariant: NoSilentModelSwap — providers were NOT swapped to opencode.
    let after_providers: Vec<(String, String)> = proposal
        .profile
        .roster
        .iter()
        .map(|b| (b.id.clone(), b.provider.clone()))
        .collect();
    assert_eq!(original_providers, after_providers);
}

#[test]
fn probe_with_models_picks_real_default_model_ids_and_normalizes_display_labels() {
    let statuses = vec![
        fake_engine("claude", true, AuthState::LoggedIn, true),
        fake_engine("codex", true, AuthState::LoggedIn, true),
    ];
    let mut models_by_engine = HashMap::new();
    models_by_engine.insert(
        "codex".to_owned(),
        fake_catalog(
            "codex",
            vec![
                fake_model("fake-big", "Fake Big", true),
                fake_model("fake-small", "Fake Small", false),
            ],
        ),
    );
    // `claude` omitted -> falls back to "default".

    let empty_proposal = SetupProber::probe_with_models(
        "proj-m1",
        None,
        &statuses,
        &models_by_engine,
        &HashMap::new(),
        &CrewGlobalSettings::default(),
    );
    assert_eq!(
        empty_proposal.profile.execution_policy,
        Some(orbyn_contracts::CrewExecutionPolicy::continuous()),
        "a fresh probe proposal seeds continuous v1"
    );
    assert_eq!(
        empty_proposal.profile.effective_execution_policy().mode,
        orbyn_contracts::CrewExecutionMode::Continuous
    );
    let builder = empty_proposal
        .profile
        .roster
        .iter()
        .find(|b| b.id == "builder")
        .unwrap();
    assert_eq!(builder.provider, "claude");
    assert_eq!(builder.model, "default");
    let reviewer = empty_proposal
        .profile
        .roster
        .iter()
        .find(|b| b.id == "reviewer")
        .unwrap();
    assert_eq!(reviewer.provider, "codex");
    assert_eq!(reviewer.model, "fake-big");

    let mut custom_by_engine = HashMap::new();
    custom_by_engine.insert("codex".to_owned(), vec!["my-custom".to_owned()]);
    let defaults = CrewGlobalSettings {
        default_roster: vec![
            CrewBotConfig {
                id: "default-sentinel".to_owned(),
                name: "Sentinel".to_owned(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Squircle,
                face_style: Default::default(),
                face_color: "#4F8EF7".to_owned(),
                provider: "codex".to_owned(),
                model: "default".to_owned(),
                effort: BotEffort::Medium,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            },
            CrewBotConfig {
                id: "label-bot".to_owned(),
                name: "LabelBot".to_owned(),
                role: CrewBotRole::Reviewer,
                face_shape: BotFaceShape::Hex,
                face_style: Default::default(),
                face_color: "#22C55E".to_owned(),
                provider: "codex".to_owned(),
                model: "Fake Small".to_owned(),
                effort: BotEffort::Low,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            },
            CrewBotConfig {
                id: "custom-bot".to_owned(),
                name: "CustomBot".to_owned(),
                role: CrewBotRole::Designer,
                face_shape: BotFaceShape::Circle,
                face_style: Default::default(),
                face_color: "#A855F7".to_owned(),
                provider: "codex".to_owned(),
                model: "my-custom".to_owned(),
                effort: BotEffort::Medium,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            },
            CrewBotConfig {
                id: "stale-model-bot".to_owned(),
                name: "StaleModel".to_owned(),
                role: CrewBotRole::Custom,
                face_shape: BotFaceShape::Diamond,
                face_style: Default::default(),
                face_color: "#F59E0B".to_owned(),
                provider: "codex".to_owned(),
                model: "DeepSeek V4".to_owned(),
                effort: BotEffort::Medium,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            },
            CrewBotConfig {
                id: "moved-provider-bot".to_owned(),
                name: "Moved".to_owned(),
                role: CrewBotRole::Reviewer,
                face_shape: BotFaceShape::Hex,
                face_style: Default::default(),
                face_color: "#22C55E".to_owned(),
                provider: "missing".to_owned(),
                model: "old-provider-model".to_owned(),
                effort: BotEffort::Medium,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            },
        ],
        ..CrewGlobalSettings::default()
    };

    let proposal = SetupProber::probe_with_models(
        "proj-m2",
        None,
        &statuses,
        &models_by_engine,
        &custom_by_engine,
        &defaults,
    );
    let by_id = |id: &str| proposal.profile.roster.iter().find(|b| b.id == id).unwrap();
    assert_eq!(by_id("default-sentinel").model, "fake-big");
    assert_eq!(by_id("label-bot").model, "fake-small");
    assert_eq!(by_id("custom-bot").model, "my-custom");
    assert_eq!(by_id("stale-model-bot").model, "fake-big");
    assert!(
        proposal
            .warnings
            .iter()
            .any(|w| w.contains("DeepSeek V4") && w.contains("fake-big")),
        "{:?}",
        proposal.warnings
    );
    assert_eq!(by_id("moved-provider-bot").provider, "codex");
    assert_eq!(by_id("moved-provider-bot").model, "fake-big");
}

#[test]
fn evaluate_staleness_with_models_flags_unrecognized_model_without_silent_swap() {
    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let mut models_by_engine = HashMap::new();
    models_by_engine.insert(
        "codex".to_owned(),
        fake_catalog(
            "codex",
            vec![
                fake_model("fake-big", "Fake Big", true),
                fake_model("fake-a", "Shared Label", false),
                fake_model("fake-b", "Shared Label", false),
            ],
        ),
    );

    let mut profile = ProjectCrewProfile {
        project_id: "proj-stale".to_owned(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: None,
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        roster: vec![
            CrewBotConfig {
                id: "builder".to_owned(),
                name: "Builder".to_owned(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Squircle,
                face_style: Default::default(),
                face_color: "#4F8EF7".to_owned(),
                provider: "codex".to_owned(),
                model: "DeepSeek V4".to_owned(),
                effort: BotEffort::Medium,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            },
            CrewBotConfig {
                id: "ambig".to_owned(),
                name: "Ambig".to_owned(),
                role: CrewBotRole::Reviewer,
                face_shape: BotFaceShape::Hex,
                face_style: Default::default(),
                face_color: "#22C55E".to_owned(),
                provider: "codex".to_owned(),
                model: "Shared Label".to_owned(),
                effort: BotEffort::Medium,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            },
        ],
        max_parallel_bots: 4,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        updated_at: None,
        bot_sunglasses: Default::default(),
    };

    let reasons = SetupProber::evaluate_staleness_with_models(
        &mut profile,
        &statuses,
        &models_by_engine,
        &HashMap::new(),
    );
    assert_eq!(reasons.len(), 2, "{reasons:?}");
    assert!(reasons[0].contains("DeepSeek V4") && reasons[0].contains("not offered"));
    assert!(reasons[1].contains("Shared Label") && reasons[1].contains("not offered"));
    assert_eq!(profile.state, ProjectCrewProfileState::Stale);
    assert_eq!(profile.stale_reasons, reasons);
    // Invariant: NoSilentModelSwap — bot models were NOT mutated.
    assert_eq!(profile.roster[0].model, "DeepSeek V4");
    assert_eq!(profile.roster[1].model, "Shared Label");
}

#[test]
fn runtime_start_issue_and_problem_transition_ready_profile_to_stale_without_swapping() {
    let make_ready = || ProjectCrewProfile {
        project_id: "proj-runtime".to_owned(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(orbyn_contracts::CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        roster: vec![CrewBotConfig {
            id: "reviewer".to_owned(),
            name: "Reviewer".to_owned(),
            role: CrewBotRole::Reviewer,
            face_shape: BotFaceShape::Hex,
            face_style: Default::default(),
            face_color: "#22C55E".to_owned(),
            provider: "claude".to_owned(),
            model: "claude-opus".to_owned(),
            effort: BotEffort::High,
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        }],
        max_parallel_bots: 4,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: CREW_MAX_DEPTH,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        updated_at: None,
        bot_sunglasses: Default::default(),
    };

    // 1. Runtime SignedOut start_issue (even when cached auth still says LoggedIn).
    let mut signed_out = fake_engine("claude", true, AuthState::LoggedIn, true);
    signed_out.start_issue = Some(EngineStartIssue {
        kind: EngineStartIssueKind::SignedOut,
        message: "Sign in to Claude again.".to_owned(),
        at: "2026-12-11T00:00:00Z".to_owned(),
    });
    let mut p1 = make_ready();
    let reasons1 = SetupProber::evaluate_staleness(&mut p1, std::slice::from_ref(&signed_out));
    assert_eq!(p1.state, ProjectCrewProfileState::Stale);
    assert_eq!(p1.roster[0].provider, "claude");
    assert_eq!(p1.roster[0].model, "claude-opus");
    assert!(
        reasons1.iter().any(|r| r.contains("signed out")),
        "{reasons1:?}"
    );
    assert!(matches!(
        resolve_reviewer_bot(&p1, std::slice::from_ref(&signed_out)),
        Err(ReviewerSetupError::Stale { .. })
    ));

    // 2. Runtime Failed start_issue.
    let mut failed_start = fake_engine("claude", true, AuthState::LoggedIn, true);
    failed_start.start_issue = Some(EngineStartIssue {
        kind: EngineStartIssueKind::Failed,
        message: "Claude binary exited immediately.".to_owned(),
        at: "2026-12-11T00:00:00Z".to_owned(),
    });
    let mut p2 = make_ready();
    let reasons2 = SetupProber::evaluate_staleness(&mut p2, std::slice::from_ref(&failed_start));
    assert_eq!(p2.state, ProjectCrewProfileState::Stale);
    assert!(
        reasons2
            .iter()
            .any(|r| r.contains("launch failed") && r.contains("exited immediately")),
        "{reasons2:?}"
    );
    assert!(matches!(
        resolve_reviewer_bot(&make_ready(), std::slice::from_ref(&failed_start)),
        Err(ReviewerSetupError::Stale { .. })
    ));

    // 3. Runtime status.problem without compatibility broken flag.
    let mut with_problem = fake_engine("claude", true, AuthState::LoggedIn, true);
    with_problem.problem = Some("The engine host stopped responding.".to_owned());
    let mut p3 = make_ready();
    let reasons3 = SetupProber::evaluate_staleness(&mut p3, std::slice::from_ref(&with_problem));
    assert_eq!(p3.state, ProjectCrewProfileState::Stale);
    assert!(
        reasons3
            .iter()
            .any(|r| r.contains("provider problem") && r.contains("stopped responding")),
        "{reasons3:?}"
    );
}

#[test]
fn setup_prober_inherits_default_face_style_and_preserves_roster_face_styles() {
    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let defaults = CrewGlobalSettings {
        default_face_style: BotFaceStyle::CapBaby,
        ..CrewGlobalSettings::default()
    };
    let proposal = SetupProber::probe_with_models(
        "proj-style",
        None,
        &statuses,
        &HashMap::new(),
        &HashMap::new(),
        &defaults,
    );
    assert_eq!(proposal.profile.roster.len(), 4);
    for bot in &proposal.profile.roster {
        assert_eq!(bot.face_style, BotFaceStyle::CapBaby);
    }
}

#[test]
fn fallback_proposal_includes_one_enabled_chief_and_preserves_custom_and_disabled_defaults() {
    let statuses = vec![
        fake_engine("claude", true, AuthState::LoggedIn, true),
        fake_engine("codex", true, AuthState::LoggedIn, true),
    ];

    // 1. Empty default_roster proposes one enabled Chief with an available provider.
    let fallback = SetupProber::probe_with_statuses(
        "proj-chief-fallback",
        None,
        &statuses,
        &CrewGlobalSettings::default(),
    );
    let chiefs: Vec<_> = fallback
        .profile
        .roster
        .iter()
        .filter(|b| b.id == "chief")
        .collect();
    assert_eq!(chiefs.len(), 1);
    assert_eq!(chiefs[0].role, CrewBotRole::Architect);
    assert!(chiefs[0].enabled);
    assert!(!chiefs[0].worktree_isolated);
    assert_eq!(chiefs[0].provider, "claude");

    // 2. Deliberate specialist-only default_roster and disabled entries are preserved untouched.
    let custom_defaults = CrewGlobalSettings {
        default_roster: vec![
            CrewBotConfig {
                id: "chief".to_owned(),
                name: "Chief of Staff".to_owned(),
                role: CrewBotRole::Architect,
                face_shape: BotFaceShape::Diamond,
                face_style: Default::default(),
                face_color: "#F59E0B".to_owned(),
                provider: "offline-provider".to_owned(),
                model: "custom-model".to_owned(),
                effort: BotEffort::Low,
                worktree_isolated: false,
                enabled: false,
                skill_profile: None,
            },
            CrewBotConfig {
                id: "builder".to_owned(),
                name: "Builder".to_owned(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Squircle,
                face_style: Default::default(),
                face_color: "#4F8EF7".to_owned(),
                provider: "codex".to_owned(),
                model: "default".to_owned(),
                effort: BotEffort::High,
                worktree_isolated: true,
                enabled: true,
                skill_profile: None,
            },
        ],
        ..CrewGlobalSettings::default()
    };
    let custom = SetupProber::probe_with_statuses("proj-custom", None, &statuses, &custom_defaults);
    assert_eq!(custom.profile.roster.len(), 2);
    assert!(!custom.profile.roster[0].enabled);
    assert_eq!(custom.profile.roster[0].provider, "offline-provider");
    assert_eq!(custom.profile.roster[0].model, "custom-model");
    assert_eq!(custom.profile.roster[1].provider, "codex");

    // 3. Specialist-only custom defaults do not inject Chief.
    let specialist_only = CrewGlobalSettings {
        default_roster: vec![custom_defaults.default_roster[1].clone()],
        ..CrewGlobalSettings::default()
    };
    let proposed_specialist =
        SetupProber::probe_with_statuses("proj-spec", None, &statuses, &specialist_only);
    assert_eq!(proposed_specialist.profile.roster.len(), 1);
    assert!(
        !proposed_specialist
            .profile
            .roster
            .iter()
            .any(|b| b.id == "chief")
    );

    // 4. An existing roster with an enabled Chief keeps exactly one Chief and its choices.
    let existing_with_chief = CrewGlobalSettings {
        default_roster: vec![
            CrewBotConfig {
                id: "chief".to_owned(),
                name: "Custom Chief".to_owned(),
                role: CrewBotRole::Architect,
                face_shape: BotFaceShape::Diamond,
                face_style: Default::default(),
                face_color: "#F59E0B".to_owned(),
                provider: "claude".to_owned(),
                model: "custom-chief-model".to_owned(),
                effort: BotEffort::High,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            },
            custom_defaults.default_roster[1].clone(),
        ],
        ..CrewGlobalSettings::default()
    };
    let kept = SetupProber::probe_with_statuses(
        "proj-existing-chief",
        None,
        &statuses,
        &existing_with_chief,
    );
    let kept_chiefs: Vec<_> = kept
        .profile
        .roster
        .iter()
        .filter(|b| b.id == "chief")
        .collect();
    assert_eq!(kept_chiefs.len(), 1);
    assert_eq!(kept_chiefs[0].name, "Custom Chief");
    assert_eq!(kept_chiefs[0].provider, "claude");
    assert_eq!(kept_chiefs[0].model, "custom-chief-model");
    assert_eq!(kept_chiefs[0].effort, BotEffort::High);
    assert!(kept_chiefs[0].enabled);
}
