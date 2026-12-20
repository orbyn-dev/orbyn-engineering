//! Explicit execution policy: versioned finite/continuous choice, legacy reads and saves.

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

const FINITE_JSON: &str = r#""execution_policy":{"version":1,"mode":"finite"}"#;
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
    assert!(!raw.contains(FINITE_JSON), "{raw}");
}

#[test]
fn legacy_profile_reads_finite_without_rewriting_and_first_save_pins_finite() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let legacy = legacy_profile(&project_id, 20);
    assert_eq!(legacy.execution_policy, None);
    store.save_project_crew_profile(&legacy, "test").unwrap();
    assert!(!stored_json(&store, &project_id).contains("execution_policy"));

    // Reading preserves raw None for saved policy while resolving effective finite v1 without rewriting stored JSON.
    let read = crew_store.profile(&project_id).unwrap();
    assert_eq!(read.execution_policy, None);
    assert_eq!(read.policy_read().saved_policy, None);
    assert_eq!(
        read.effective_execution_policy().mode,
        CrewExecutionMode::Finite
    );
    assert_eq!(read.turn_budget, 20);
    assert!(!stored_json(&store, &project_id).contains("execution_policy"));

    // An old-client save that omits the field pins finite v1 and keeps the saved window.
    let mut save = read;
    save.state = ProjectCrewProfileState::Ready;
    save.execution_policy = None;
    let saved = crew_store
        .save_profile(&project_id, save, None, "person")
        .unwrap();
    assert_eq!(saved.execution_policy, Some(CrewExecutionPolicy::default()));
    assert_eq!(saved.turn_budget, 20);
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches(FINITE_JSON).count(), 1, "{raw}");
}

#[test]
fn legacy_twenty_turn_window_reads_finite() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let legacy = legacy_profile(&project_id, 20);
    store.save_project_crew_profile(&legacy, "test").unwrap();

    let read = crew_store.profile(&project_id).unwrap();
    assert_eq!(read.turn_budget, 20);
    assert_eq!(
        read.effective_execution_policy(),
        CrewExecutionPolicy::default()
    );
    assert_eq!(
        read.effective_execution_policy().mode,
        CrewExecutionMode::Finite
    );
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

    // An old-client save that omits the policy preserves the stored continuous policy while
    // editing the turn window; the window keeps its saved value for a later finite switch.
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

    // Switching back to explicit finite restores the saved window.
    let mut back = edited;
    back.execution_policy = Some(CrewExecutionPolicy::default());
    back.turn_budget = 20;
    let finite = crew_store
        .save_profile(&project_id, back, None, "person")
        .unwrap();
    assert_eq!(
        finite.execution_policy,
        Some(CrewExecutionPolicy::default())
    );
    assert_eq!(
        finite.effective_execution_policy().mode,
        CrewExecutionMode::Finite
    );
    assert_eq!(finite.turn_budget, 20);
}

#[test]
fn new_profile_saved_without_policy_inherits_continuous_default() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    // Brand-new project: omitted policy keeps the unconfigured default (continuous v1).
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
fn explicit_finite_stays_finite_across_save_and_reprobe() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let saved = crew_store
        .save_profile(
            &project_id,
            ready_profile(&project_id, Some(CrewExecutionPolicy::default())),
            None,
            "person",
        )
        .unwrap();
    assert_eq!(saved.execution_policy, Some(CrewExecutionPolicy::default()));
    assert_eq!(
        saved.effective_execution_policy().mode,
        CrewExecutionMode::Finite
    );
    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let proposal = crew_store
        .probe_and_propose(&project_id, None, &statuses, "person")
        .unwrap();
    assert_eq!(
        proposal.profile.execution_policy,
        Some(CrewExecutionPolicy::default()),
        "an existing explicit finite policy stays finite across re-probe"
    );
    assert_eq!(
        crew_store.profile(&project_id).unwrap().execution_policy,
        Some(CrewExecutionPolicy::default())
    );
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches(FINITE_JSON).count(), 1, "{raw}");
    assert!(!raw.contains(CONTINUOUS_JSON), "{raw}");
}

#[test]
fn reprobe_preserves_continuous() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    crew_store
        .save_profile(
            &project_id,
            ready_profile(&project_id, Some(continuous())),
            None,
            "person",
        )
        .unwrap();
    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let proposal = crew_store
        .probe_and_propose(&project_id, None, &statuses, "person")
        .unwrap();
    assert_eq!(proposal.profile.execution_policy, Some(continuous()));
    assert_eq!(
        crew_store.profile(&project_id).unwrap().execution_policy,
        Some(continuous())
    );
}

#[test]
fn reprobe_pins_finite_for_legacy() {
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
    assert_eq!(
        proposal.profile.execution_policy,
        Some(CrewExecutionPolicy::default())
    );
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches(FINITE_JSON).count(), 1, "{raw}");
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

    // A future mode under this build's version is refused too, never treated as finite.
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
fn unknown_version_and_mode_read_preserve_stored_value_and_reprobe_pins_finite() {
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
    let raw = stored_json(&store, &project_id);
    assert!(raw.contains(r#""version":2"#), "{raw}");
    assert!(raw.contains(r#""mode":"adaptive""#), "{raw}");

    // A future version with a future mode decodes, preserves the stored value, and is finite.
    let read = crew_store.profile(&project_id).unwrap();
    assert_eq!(read.execution_policy, Some(unknown.clone()));
    assert_eq!(
        read.effective_execution_policy(),
        CrewExecutionPolicy::default()
    );
    let raw = stored_json(&store, &project_id);
    assert!(raw.contains(r#""version":2"#), "{raw}");
    assert!(raw.contains(r#""mode":"adaptive""#), "{raw}");

    // A staleness write keeps the stored future policy intact rather than rewriting finite.
    let signed_out = vec![fake_engine("codex", true, AuthState::LoggedOut, true)];
    let stale = crew_store
        .profile_with_staleness(&project_id, &signed_out)
        .unwrap();
    assert_eq!(stale.state, ProjectCrewProfileState::Stale);
    assert_eq!(stale.execution_policy, Some(unknown));
    let raw = stored_json(&store, &project_id);
    assert!(raw.contains(r#""version":2"#), "{raw}");
    assert!(raw.contains(r#""mode":"adaptive""#), "{raw}");

    // Re-probing this build pins explicit finite v1, replacing the unsupported policy.
    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let proposal = crew_store
        .probe_and_propose(&project_id, None, &statuses, "person")
        .unwrap();
    assert_eq!(
        proposal.profile.execution_policy,
        Some(CrewExecutionPolicy::default())
    );
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches(FINITE_JSON).count(), 1, "{raw}");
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

    // An old client reads the profile, omits execution_policy on save, and edits the window.
    let mut omitted = crew_store.profile(&project_id).unwrap();
    omitted.execution_policy = None;
    omitted.turn_budget = 10;
    let saved = crew_store
        .save_profile(&project_id, omitted, None, "person")
        .unwrap();
    assert_eq!(saved.execution_policy, Some(unknown));
    assert_eq!(
        saved.effective_execution_policy(),
        CrewExecutionPolicy::default()
    );
    assert_eq!(saved.turn_budget, 10);
    let raw = stored_json(&store, &project_id);
    assert!(raw.contains(r#""version":2"#), "{raw}");
    assert!(raw.contains(r#""mode":"adaptive""#), "{raw}");
    assert!(raw.contains(r#""turn_budget":10"#), "{raw}");
}

#[test]
fn unknown_stored_version_reads_finite_and_reprobe_pins_finite() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let unknown = CrewExecutionPolicy {
        version: EXECUTION_POLICY_VERSION + 1,
        mode: CrewExecutionMode::Continuous,
    };
    let mut stored = ready_profile(&project_id, Some(unknown.clone()));
    stored.state = ProjectCrewProfileState::Proposed;
    store.save_project_crew_profile(&stored, "test").unwrap();
    let raw = stored_json(&store, &project_id);
    assert!(raw.contains("\"version\":2"), "{raw}");

    // The unknown stored version stays as written for the wire, but never runs continuous.
    let read = crew_store.profile(&project_id).unwrap();
    assert_eq!(read.execution_policy, Some(unknown));
    assert_eq!(
        read.effective_execution_policy(),
        CrewExecutionPolicy::default()
    );

    // Re-probing this build replaces the unknown version with explicit finite v1.
    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let proposal = crew_store
        .probe_and_propose(&project_id, None, &statuses, "person")
        .unwrap();
    assert_eq!(
        proposal.profile.execution_policy,
        Some(CrewExecutionPolicy::default())
    );
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches(FINITE_JSON).count(), 1, "{raw}");
    assert!(!raw.contains("\"version\":2"), "{raw}");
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
