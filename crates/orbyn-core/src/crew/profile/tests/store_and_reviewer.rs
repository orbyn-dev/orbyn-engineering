use std::collections::HashMap;
use std::sync::Arc;

use orbyn_contracts::{
    AuthState, BotEffort, BotFaceShape, BotFaceStyle, CrewBotConfig, CrewBotRole,
    CrewGlobalSettings, CrewThreadMode, CrewWorkMode, ProjectCrewProfile, ProjectCrewProfileState,
};

use super::super::{
    ProjectCrewStore, ReviewerSetupError, SetupProber, resolve_reviewer_bot,
    validate_profile_transition,
};
use super::{fake_catalog, fake_engine, fake_model};
use crate::error::CoreError;
use crate::store::Store;

#[test]
fn region_a_transitions_enforce_valid_edges_only() {
    use ProjectCrewProfileState::*;
    assert!(validate_profile_transition(Unconfigured, Probing).is_ok());
    assert!(validate_profile_transition(Probing, Proposed).is_ok());
    assert!(validate_profile_transition(Proposed, Ready).is_ok());
    assert!(validate_profile_transition(Ready, Stale).is_ok());
    assert!(validate_profile_transition(Stale, Probing).is_ok());
    assert!(validate_profile_transition(Ready, Probing).is_ok());

    // Forbidden transitions
    assert!(validate_profile_transition(Unconfigured, Ready).is_err());
    assert!(validate_profile_transition(Unconfigured, Stale).is_err());
    assert!(validate_profile_transition(Probing, Ready).is_err());
    assert!(validate_profile_transition(Proposed, Stale).is_err());
    assert!(validate_profile_transition(Stale, Ready).is_err());
}

#[test]
fn store_persists_global_settings_and_project_profile_with_audit() {
    let dir = crate::testing::TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("state.db"), "test-epoch").unwrap());
    let project = store
        .add_project(crate::store::NewProject {
            path: &dir.path().to_string_lossy(),
            name: "Demo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();

    let crew_store = ProjectCrewStore::new(store.clone());
    let mut settings = crew_store.global_settings().unwrap();
    assert_eq!(settings.max_parallel_bots, 4);
    assert_eq!(settings.turn_budget, 20);
    settings.max_parallel_bots = 6;
    settings.turn_budget = 25;
    crew_store
        .save_global_settings(&settings, "person")
        .unwrap();
    assert_eq!(crew_store.global_settings().unwrap().max_parallel_bots, 6);

    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let proposal = crew_store
        .probe_and_propose(&project.id, Some(dir.path()), &statuses, "person")
        .unwrap();
    assert_eq!(proposal.profile.state, ProjectCrewProfileState::Proposed);

    let mut confirmed = proposal.profile;
    confirmed.state = ProjectCrewProfileState::Ready;
    confirmed.max_depth = 9; // Must be clamped/enforced to 1.
    let saved = crew_store
        .save_profile(&project.id, confirmed, Some(&statuses), "person")
        .unwrap();
    assert_eq!(saved.state, ProjectCrewProfileState::Ready);
    assert_eq!(saved.max_depth, 1);

    // Now mark codex signed out -> profile_with_staleness transitions Ready -> Stale durably.
    let signed_out = vec![fake_engine("codex", true, AuthState::LoggedOut, true)];
    let stale = crew_store
        .profile_with_staleness(&project.id, &signed_out)
        .unwrap();
    assert_eq!(stale.state, ProjectCrewProfileState::Stale);
    assert!(!stale.stale_reasons.is_empty());
}

#[test]
fn reprobe_keeps_saved_work_mode_and_explicit_thread_mode() {
    let dir = crate::testing::TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("state.db"), "test-epoch").unwrap());
    let project = store
        .add_project(crate::store::NewProject {
            path: &dir.path().to_string_lossy(),
            name: "Demo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();

    let crew_store = ProjectCrewStore::new(store.clone());
    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];

    let proposal = crew_store
        .probe_and_propose(&project.id, Some(dir.path()), &statuses, "person")
        .unwrap();
    assert_eq!(proposal.profile.default_thread_mode, None);
    let mut defaults = crew_store.global_settings().unwrap();
    assert_eq!(defaults.default_thread_mode, CrewThreadMode::Team);
    let mut confirmed = proposal.profile;
    confirmed.state = ProjectCrewProfileState::Ready;
    confirmed.work_mode = CrewWorkMode::Parallel;
    confirmed.default_thread_mode = Some(CrewThreadMode::Team);
    let saved = crew_store
        .save_profile(&project.id, confirmed, Some(&statuses), "person")
        .unwrap();
    assert_eq!(saved.work_mode, CrewWorkMode::Parallel);

    defaults.default_thread_mode = CrewThreadMode::Solo;
    crew_store
        .save_global_settings(&defaults, "person")
        .unwrap();

    // The project still starts in Team after the global default changes.
    let reproposed = crew_store
        .probe_and_propose(&project.id, Some(dir.path()), &statuses, "person")
        .unwrap();
    assert_eq!(reproposed.profile.state, ProjectCrewProfileState::Proposed);
    assert_eq!(reproposed.profile.work_mode, CrewWorkMode::Parallel);
    assert_eq!(
        reproposed.profile.default_thread_mode,
        Some(CrewThreadMode::Team)
    );
    let stored = crew_store.profile(&project.id).unwrap();
    assert_eq!(stored.state, ProjectCrewProfileState::Proposed);
    assert_eq!(stored.work_mode, CrewWorkMode::Parallel);
    assert_eq!(stored.default_thread_mode, Some(CrewThreadMode::Team));

    // The next Save keeps the work mode too.
    let mut confirmed_again = reproposed.profile;
    confirmed_again.state = ProjectCrewProfileState::Ready;
    let saved_again = crew_store
        .save_profile(&project.id, confirmed_again, Some(&statuses), "person")
        .unwrap();
    assert_eq!(saved_again.work_mode, CrewWorkMode::Parallel);
    assert_eq!(saved_again.default_thread_mode, Some(CrewThreadMode::Team));
}

#[test]
fn resolve_reviewer_bot_returns_single_source_of_truth_and_refuses_stale_without_swapping() {
    let statuses_ok = vec![
        fake_engine("codex", true, AuthState::LoggedIn, true),
        fake_engine("claude", true, AuthState::LoggedIn, true),
    ];

    // Unconfigured -> ProfileNotReady with setup action
    let unconfigured = ProjectCrewProfile::unconfigured("proj-r");
    let err = resolve_reviewer_bot(&unconfigured, &statuses_ok).unwrap_err();
    assert!(matches!(
        err,
        ReviewerSetupError::ProfileNotReady {
            state: ProjectCrewProfileState::Unconfigured,
            ..
        }
    ));
    assert!(err.to_string().contains("Project Crew Setup"));

    // Ready with valid reviewer provider -> returns Reviewer bot config
    let mut profile = SetupProber::probe_with_statuses(
        "proj-r",
        None,
        &statuses_ok,
        &CrewGlobalSettings::default(),
    )
    .profile;
    profile.state = ProjectCrewProfileState::Ready;
    let reviewer = resolve_reviewer_bot(&profile, &statuses_ok).unwrap();
    assert_eq!(reviewer.role, CrewBotRole::Reviewer);
    let configured_provider = reviewer.provider.clone();

    // Reviewer's provider signs out (while another provider stays logged in) -> Stale, NO silent swap!
    let statuses_signed_out = vec![
        fake_engine(&configured_provider, true, AuthState::LoggedOut, true),
        fake_engine("opencode", true, AuthState::LoggedIn, true),
    ];
    let err = resolve_reviewer_bot(&profile, &statuses_signed_out).unwrap_err();
    match err {
        ReviewerSetupError::Stale {
            stale_reasons,
            action,
        } => {
            assert!(
                stale_reasons
                    .iter()
                    .any(|r| r.contains(&configured_provider) && r.contains("signed out"))
            );
            assert!(action.contains("Project Crew Setup"));
        }
        other => panic!("expected Stale error, got {other:?}"),
    }

    // Missing provider -> Stale, and converts to CoreError::Stale (409)
    let err = resolve_reviewer_bot(&profile, &[]).unwrap_err();
    assert!(matches!(err, ReviewerSetupError::Stale { .. }));
    let core_err: CoreError = err.into();
    assert!(matches!(core_err, CoreError::Stale(_)));
    assert_eq!(core_err.status(), 409);
}

#[test]
fn save_profile_rejects_empty_ready_roster_mismatched_project_id_and_corrupted_json() {
    let dir = crate::testing::TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("state.db"), "test-epoch").unwrap());
    let project = store
        .add_project(crate::store::NewProject {
            path: &dir.path().to_string_lossy(),
            name: "Hard",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let crew_store = ProjectCrewStore::new(store.clone());

    // 1. Empty enabled roster cannot be confirmed Ready.
    let mut empty_ready = ProjectCrewProfile::unconfigured(&project.id);
    empty_ready.state = ProjectCrewProfileState::Ready;
    assert!(
        crew_store
            .save_profile(&project.id, empty_ready, Some(&[]), "person")
            .is_err()
    );

    // 2. Mismatched body.project_id is rejected.
    let mut mismatched = ProjectCrewProfile::unconfigured("other-project");
    mismatched.state = ProjectCrewProfileState::Proposed;
    assert!(
        crew_store
            .save_profile(&project.id, mismatched, None, "person")
            .is_err()
    );

    // 3. Invalid Region A transition returns CoreError::InvalidTransition (409).
    let err = validate_profile_transition(
        ProjectCrewProfileState::Unconfigured,
        ProjectCrewProfileState::Ready,
    )
    .unwrap_err();
    assert!(matches!(err, CoreError::InvalidTransition { .. }));
    assert_eq!(err.status(), 409);

    // 4. Corrupted JSON in settings / project_preferences fails closed with StoredDataDamaged.
    store
        .set_setting("crew_global_settings", "{not valid json")
        .unwrap();
    assert!(matches!(
        crew_store.global_settings(),
        Err(CoreError::StoredDataDamaged(_))
    ));

    // 5. SetupProber respects defaults.default_roster.
    let defaults = CrewGlobalSettings {
        default_roster: vec![CrewBotConfig {
            id: "custom-builder".to_owned(),
            name: "CustomBuilder".to_owned(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Diamond,
            face_style: Default::default(),
            face_color: "#112233".to_owned(),
            provider: "missing-provider".to_owned(),
            model: "default".to_owned(),
            effort: BotEffort::Max,
            worktree_isolated: true,
            enabled: true,
            skill_profile: None,
        }],
        ..CrewGlobalSettings::default()
    };
    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let proposal = SetupProber::probe_with_statuses(&project.id, None, &statuses, &defaults);
    assert_eq!(proposal.profile.roster.len(), 1);
    assert_eq!(proposal.profile.roster[0].id, "custom-builder");
    assert_eq!(proposal.profile.roster[0].provider, "codex");
}

#[test]
fn save_profile_with_models_refuses_ready_with_unrecognized_model_and_normalizes_unique_label() {
    let dir = crate::testing::TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("state.db"), "test-epoch").unwrap());
    let project = store
        .add_project(crate::store::NewProject {
            path: &dir.path().to_string_lossy(),
            name: "ModelCheck",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let crew_store = ProjectCrewStore::new(store.clone());

    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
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

    let bot_with_model = |model: &str| CrewBotConfig {
        id: "builder".to_owned(),
        name: "Builder".to_owned(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Squircle,
        face_style: Default::default(),
        face_color: "#4F8EF7".to_owned(),
        provider: "codex".to_owned(),
        model: model.to_owned(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let ready_profile = |model: &str| ProjectCrewProfile {
        project_id: project.id.clone(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: None,
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        roster: vec![bot_with_model(model)],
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

    let err = crew_store
        .save_profile_with_models(
            &project.id,
            ready_profile("DeepSeek V4"),
            Some(&statuses),
            &models_by_engine,
            &HashMap::new(),
            "person",
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)), "{err:?}");
    assert!(err.to_string().contains("not offered by provider"), "{err}");

    let saved_label = crew_store
        .save_profile_with_models(
            &project.id,
            ready_profile("Fake Small"),
            Some(&statuses),
            &models_by_engine,
            &HashMap::new(),
            "person",
        )
        .unwrap();
    assert_eq!(saved_label.state, ProjectCrewProfileState::Ready);
    assert_eq!(saved_label.roster[0].model, "fake-small");

    let mut custom_by_engine = HashMap::new();
    custom_by_engine.insert("codex".to_owned(), vec!["gone".to_owned()]);
    let saved_custom = crew_store
        .save_profile_with_models(
            &project.id,
            ready_profile("gone"),
            Some(&statuses),
            &models_by_engine,
            &custom_by_engine,
            "person",
        )
        .unwrap();
    assert_eq!(saved_custom.state, ProjectCrewProfileState::Ready);
    assert_eq!(saved_custom.roster[0].model, "gone");
}

#[test]
fn store_round_trips_bot_face_styles_and_defaults_legacy_sqlite_json_to_mochi() {
    let dir = crate::testing::TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("state.db"), "test-epoch").unwrap());
    let project = store
        .add_project(crate::store::NewProject {
            path: &dir.path().to_string_lossy(),
            name: "StyleCompat",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();

    // 1. Legacy global settings & project profile JSON saved without face_style/default_face_style read as Mochi.
    store
        .set_setting(
            "crew_global_settings",
            r#"{"default_thread_mode":"team","default_roster":[{"id":"b1","name":"B1","provider":"codex"}]}"#,
        )
        .unwrap();
    let legacy_global = store.crew_global_settings().unwrap();
    assert_eq!(legacy_global.default_face_style, BotFaceStyle::Mochi);
    assert_eq!(
        legacy_global.default_roster[0].face_style,
        BotFaceStyle::Mochi
    );

    store
        .save_project_crew_profile(
            &serde_json::from_str::<ProjectCrewProfile>(&format!(
                r#"{{"project_id":"{}","state":"ready","roster":[{{"id":"b1","name":"B1","provider":"codex"}}]}}"#,
                project.id
            ))
            .unwrap(),
            "test",
        )
        .unwrap();
    let legacy_profile = store.project_crew_profile(&project.id).unwrap().unwrap();
    assert_eq!(legacy_profile.roster[0].face_style, BotFaceStyle::Mochi);

    // 2. Every BotFaceStyle variant round-trips through Store::save_crew_global_settings / crew_global_settings.
    let all_styles = [
        BotFaceStyle::Mochi,
        BotFaceStyle::BabyBoss,
        BotFaceStyle::PeekABoo,
        BotFaceStyle::CapBaby,
        BotFaceStyle::CoffeeHoodie,
        BotFaceStyle::Doodle,
        BotFaceStyle::Pixel,
        BotFaceStyle::Ahoge,
    ];
    for style in all_styles {
        let settings = CrewGlobalSettings {
            default_face_style: style,
            default_roster: vec![CrewBotConfig {
                id: "builder".to_owned(),
                name: "Builder".to_owned(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Squircle,
                face_style: style,
                face_color: "#4F8EF7".to_owned(),
                provider: "codex".to_owned(),
                model: "default".to_owned(),
                effort: BotEffort::Medium,
                worktree_isolated: true,
                enabled: true,
                skill_profile: None,
            }],
            ..CrewGlobalSettings::default()
        };
        store.save_crew_global_settings(&settings, "test").unwrap();
        let loaded = store.crew_global_settings().unwrap();
        assert_eq!(loaded.default_face_style, style);
        assert_eq!(loaded.default_roster[0].face_style, style);
    }
}
