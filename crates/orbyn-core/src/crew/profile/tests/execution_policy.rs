//! Continuous-only execution policy: legacy reads, unknown versions, and wake ceiling preservation.

use std::sync::Arc;

use orbyn_contracts::{
    AuthState, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewExecutionMode,
    CrewExecutionPolicy, EXECUTION_POLICY_VERSION, ProjectCrewProfile, ProjectCrewProfileState,
};

use super::super::ProjectCrewStore;
use super::fake_engine;
use crate::error::CoreError;
use crate::store::Store;
use crate::testing::TempDir;

fn open_project(dir: &TempDir) -> (Arc<Store>, String) {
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
    (store, project.id)
}

fn codex_bot() -> CrewBotConfig {
    CrewBotConfig {
        id: "builder".to_owned(),
        name: "Builder".to_owned(),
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
    }
}

fn continuous() -> CrewExecutionPolicy {
    CrewExecutionPolicy {
        version: EXECUTION_POLICY_VERSION,
        mode: CrewExecutionMode::Continuous,
    }
}

fn ready_profile(project_id: &str, policy: Option<CrewExecutionPolicy>) -> ProjectCrewProfile {
    let mut profile = ProjectCrewProfile::unconfigured(project_id);
    profile.state = ProjectCrewProfileState::Ready;
    profile.roster = vec![codex_bot()];
    profile.turn_budget = 20;
    profile.execution_policy = policy;
    profile
}

/// A stored legacy profile: no `execution_policy` field, fixed `turn_budget`.
fn legacy_profile(project_id: &str, turn_budget: u32) -> ProjectCrewProfile {
    serde_json::from_value(serde_json::json!({
        "project_id": project_id,
        "state": "proposed",
        "roster": [{
            "id": "builder",
            "name": "Builder",
            "role": "builder",
            "provider": "codex",
            "model": "default",
            "face_shape": "squircle",
            "face_color": "#4F8EF7",
            "effort": "medium",
            "enabled": true
        }],
        "max_parallel_bots": 4,
        "turn_budget": turn_budget,
        "cleanup_worktrees": true,
        "max_depth": 1
    }))
    .unwrap()
}

fn stored_json(store: &Store, project_id: &str) -> String {
    store
        .reader()
        .query_row(
            "SELECT value FROM project_preferences WHERE project_id = ?1 AND key = 'crew_profile'",
            [project_id],
            |row| row.get(0),
        )
        .unwrap()
}

const CONTINUOUS_JSON: &str = r#""execution_policy":{"version":1,"mode":"continuous"}"#;

#[test]
fn new_probe_pins_explicit_continuous_version_one() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let global = crew_store.global_settings().unwrap();
    assert!(
        !serde_json::to_string(&global)
            .unwrap()
            .contains("execution_policy")
    );

    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let proposal = crew_store
        .probe_and_propose(&project_id, None, &statuses, "person")
        .unwrap();
    assert_eq!(
        proposal.profile.execution_policy,
        Some(continuous()),
        "a new profile proposal pins explicit continuous v1"
    );
    assert_eq!(
        proposal.profile.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches(CONTINUOUS_JSON).count(), 1, "{raw}");
}

#[test]
fn legacy_profile_reads_continuous_without_rewriting_and_first_save_pins_continuous() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let legacy = legacy_profile(&project_id, 20);
    assert_eq!(legacy.execution_policy, None);
    store.save_project_crew_profile(&legacy, "test").unwrap();
    assert!(!stored_json(&store, &project_id).contains("execution_policy"));

    // Reading preserves raw None for saved policy while resolving effective continuous v1.
    let read = crew_store.profile(&project_id).unwrap();
    assert_eq!(read.execution_policy, None);
    assert_eq!(read.policy_read().saved_policy, None);
    assert_eq!(
        read.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );
    assert_eq!(read.turn_budget, 20);
    assert!(!stored_json(&store, &project_id).contains("execution_policy"));

    // An old-client save that omits the field pins continuous v1.
    let mut save = read;
    save.state = ProjectCrewProfileState::Ready;
    save.execution_policy = None;
    let saved = crew_store
        .save_profile(&project_id, save, None, "person")
        .unwrap();
    assert_eq!(saved.execution_policy, Some(continuous()));
    assert_eq!(saved.turn_budget, 20);
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches(CONTINUOUS_JSON).count(), 1, "{raw}");
}

#[test]
fn legacy_stored_finite_json_loads_cleanly_as_continuous() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    for raw_policy in [
        serde_json::json!("finite"),
        serde_json::json!({"version": 1, "mode": "finite"}),
    ] {
        let raw_row = serde_json::json!({
            "project_id": project_id,
            "state": "ready",
            "roster": [{
                "id": "builder",
                "name": "Builder",
                "role": "builder",
                "provider": "codex",
                "model": "default",
                "face_shape": "squircle",
                "face_color": "#4F8EF7",
                "effort": "medium",
                "enabled": true
            }],
            "max_parallel_bots": 4,
            "turn_budget": 30,
            "execution_policy": raw_policy,
            "cleanup_worktrees": true,
            "max_depth": 1
        })
        .to_string();
        rusqlite::Connection::open(dir.path().join("state.db"))
            .unwrap()
            .execute(
                "INSERT INTO project_preferences (project_id, key, value) VALUES (?1, 'crew_profile', ?2)
                 ON CONFLICT (project_id, key) DO UPDATE SET value = excluded.value",
                rusqlite::params![project_id, raw_row],
            )
            .unwrap();

        let read = crew_store.profile(&project_id).unwrap();
        assert_eq!(read.execution_policy, Some(continuous()));
        assert_eq!(
            read.effective_execution_policy().mode,
            CrewExecutionMode::Continuous
        );
        assert_eq!(read.effective_chief_wake_ceiling(), 30);
    }
}

#[test]
fn explicit_continuous_round_trips_and_omitted_save_preserves_it() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let saved = crew_store
        .save_profile(
            &project_id,
            ready_profile(&project_id, Some(continuous())),
            None,
            "person",
        )
        .unwrap();
    assert_eq!(saved.execution_policy, Some(continuous()));
    assert_eq!(saved.turn_budget, 20);
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches(CONTINUOUS_JSON).count(), 1, "{raw}");

    let mut edit = saved;
    edit.execution_policy = None;
    edit.turn_budget = 10;
    let edited = crew_store
        .save_profile(&project_id, edit, None, "person")
        .unwrap();
    assert_eq!(edited.execution_policy, Some(continuous()));
    assert_eq!(
        edited.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );
    assert_eq!(edited.turn_budget, 10);
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches(CONTINUOUS_JSON).count(), 1, "{raw}");
    assert!(raw.contains("\"turn_budget\":10"), "{raw}");
}

#[test]
fn new_profile_saved_without_policy_inherits_continuous_default() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let mut profile = ready_profile(&project_id, None);
    profile.turn_budget = 10;
    let saved = crew_store
        .save_profile(&project_id, profile, None, "person")
        .unwrap();
    assert_eq!(saved.execution_policy, Some(continuous()));
    assert_eq!(saved.turn_budget, 10);
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches(CONTINUOUS_JSON).count(), 1, "{raw}");
}

#[test]
fn reprobe_pins_continuous_for_existing_and_legacy_profiles() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let legacy = legacy_profile(&project_id, 20);
    store.save_project_crew_profile(&legacy, "test").unwrap();
    assert!(!stored_json(&store, &project_id).contains("execution_policy"));

    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let proposal = crew_store
        .probe_and_propose(&project_id, None, &statuses, "person")
        .unwrap();
    assert_eq!(proposal.profile.execution_policy, Some(continuous()));
    assert_eq!(
        crew_store.profile(&project_id).unwrap().execution_policy,
        Some(continuous())
    );
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches(CONTINUOUS_JSON).count(), 1, "{raw}");
}

#[test]
fn save_rejects_unknown_execution_policy_version_or_mode() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let unknown_version = CrewExecutionPolicy {
        version: EXECUTION_POLICY_VERSION + 1,
        mode: CrewExecutionMode::Continuous,
    };
    let err = crew_store
        .save_profile(
            &project_id,
            ready_profile(&project_id, Some(unknown_version)),
            None,
            "person",
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)), "{err:?}");
    assert!(
        err.to_string()
            .contains("execution_policy version 2 is not supported"),
        "{err}"
    );
    assert!(store.project_crew_profile(&project_id).unwrap().is_none());

    let unknown_mode: CrewExecutionPolicy = serde_json::from_value(serde_json::json!({
        "version": EXECUTION_POLICY_VERSION,
        "mode": "adaptive",
    }))
    .unwrap();
    let err = crew_store
        .save_profile(
            &project_id,
            ready_profile(&project_id, Some(unknown_mode)),
            None,
            "person",
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)), "{err:?}");
    assert!(
        err.to_string()
            .contains("execution_policy mode 'adaptive' is not supported"),
        "{err}"
    );
    assert!(store.project_crew_profile(&project_id).unwrap().is_none());
}

#[test]
fn unknown_version_and_mode_read_preserve_stored_value_and_reprobe_pins_continuous() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let unknown: CrewExecutionPolicy = serde_json::from_value(serde_json::json!({
        "version": 2,
        "mode": "adaptive",
    }))
    .unwrap();
    let stored = ready_profile(&project_id, Some(unknown.clone()));
    store.save_project_crew_profile(&stored, "test").unwrap();

    let read = crew_store.profile(&project_id).unwrap();
    assert_eq!(read.execution_policy, Some(unknown.clone()));
    assert_eq!(read.effective_execution_policy(), continuous());

    let signed_out = vec![fake_engine("codex", true, AuthState::LoggedOut, true)];
    let stale = crew_store
        .profile_with_staleness(&project_id, &signed_out)
        .unwrap();
    assert_eq!(stale.state, ProjectCrewProfileState::Stale);
    assert_eq!(stale.execution_policy, Some(unknown));

    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let proposal = crew_store
        .probe_and_propose(&project_id, None, &statuses, "person")
        .unwrap();
    assert_eq!(proposal.profile.execution_policy, Some(continuous()));
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches(CONTINUOUS_JSON).count(), 1, "{raw}");
    assert!(!raw.contains(r#""version":2"#), "{raw}");
    assert!(!raw.contains(r#""adaptive""#), "{raw}");
}

#[test]
fn old_client_save_omitting_policy_preserves_unknown_stored_policy() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let unknown: CrewExecutionPolicy = serde_json::from_value(serde_json::json!({
        "version": 2,
        "mode": "adaptive",
    }))
    .unwrap();
    store
        .save_project_crew_profile(&ready_profile(&project_id, Some(unknown.clone())), "test")
        .unwrap();

    let mut omitted = crew_store.profile(&project_id).unwrap();
    omitted.execution_policy = None;
    omitted.turn_budget = 10;
    let saved = crew_store
        .save_profile(&project_id, omitted, None, "person")
        .unwrap();
    assert_eq!(saved.execution_policy, Some(unknown));
    assert_eq!(saved.effective_execution_policy(), continuous());
    assert_eq!(saved.turn_budget, 10);
    let raw = stored_json(&store, &project_id);
    assert!(raw.contains(r#""version":2"#), "{raw}");
    assert!(raw.contains(r#""mode":"adaptive""#), "{raw}");
    assert!(raw.contains(r#""turn_budget":10"#), "{raw}");
}

#[test]
fn continuous_keeps_turn_budget_and_zero_is_still_rejected() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let mut zero = ready_profile(&project_id, Some(continuous()));
    zero.turn_budget = 0;
    let err = crew_store
        .save_profile(&project_id, zero, None, "person")
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)), "{err:?}");
    assert!(
        err.to_string().contains("turn_budget must be at least 1"),
        "{err}"
    );
    assert!(store.project_crew_profile(&project_id).unwrap().is_none());

    let mut continuous = ready_profile(&project_id, Some(continuous()));
    continuous.turn_budget = 20;
    let saved = crew_store
        .save_profile(&project_id, continuous, None, "person")
        .unwrap();
    assert_eq!(saved.turn_budget, 20);
    assert_eq!(
        saved.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );
    let raw = stored_json(&store, &project_id);
    assert!(raw.contains("\"turn_budget\":20"), "{raw}");
}
