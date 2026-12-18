//! Consecutive Chief wake ceiling: independent default, one-time legacy migration and saves.

use std::sync::Arc;

use orbyn_contracts::{
    AuthState, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, DEFAULT_CHIEF_WAKE_CEILING,
    ProjectCrewProfile, ProjectCrewProfileState,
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

/// A stored legacy profile: no `chief_wake_ceiling` field, fixed `turn_budget`.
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

#[test]
fn new_probe_pins_ceiling_twenty_independent_of_global_turn_budget() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let mut settings = crew_store.global_settings().unwrap();
    settings.turn_budget = 60;
    crew_store
        .save_global_settings(&settings, "person")
        .unwrap();

    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let proposal = crew_store
        .probe_and_propose(&project_id, Some(dir.path()), &statuses, "person")
        .unwrap();
    assert_eq!(proposal.profile.state, ProjectCrewProfileState::Proposed);
    assert_eq!(proposal.profile.turn_budget, 60);
    assert_eq!(
        proposal.profile.chief_wake_ceiling,
        Some(DEFAULT_CHIEF_WAKE_CEILING)
    );
    assert_eq!(proposal.profile.effective_chief_wake_ceiling(), 20);
    assert_eq!(
        crew_store.profile(&project_id).unwrap().chief_wake_ceiling,
        Some(20)
    );
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches("\"chief_wake_ceiling\":20").count(), 1, "{raw}");
}

#[test]
fn legacy_profile_reads_old_effective_cap_without_rewriting_and_first_save_pins_it() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let legacy = legacy_profile(&project_id, 40);
    assert_eq!(legacy.chief_wake_ceiling, None);
    store.save_project_crew_profile(&legacy, "test").unwrap();
    assert!(!stored_json(&store, &project_id).contains("chief_wake_ceiling"));

    // Reading returns the old effective cap without rewriting stored JSON.
    let read = crew_store.profile(&project_id).unwrap();
    assert_eq!(read.chief_wake_ceiling, Some(40));
    assert_eq!(read.turn_budget, 40);
    assert_eq!(read.effective_chief_wake_ceiling(), 40);
    assert!(!stored_json(&store, &project_id).contains("chief_wake_ceiling"));

    // The first save that omits the ceiling pins 40; later turn-window edits keep it.
    let mut save = read;
    save.state = ProjectCrewProfileState::Ready;
    save.turn_budget = 10;
    save.chief_wake_ceiling = None;
    let saved = crew_store
        .save_profile(&project_id, save, None, "person")
        .unwrap();
    assert_eq!(saved.state, ProjectCrewProfileState::Ready);
    assert_eq!(saved.turn_budget, 10);
    assert_eq!(saved.chief_wake_ceiling, Some(40));
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches("\"chief_wake_ceiling\":40").count(), 1, "{raw}");

    let mut second = saved;
    second.turn_budget = 25;
    second.chief_wake_ceiling = None;
    let saved_again = crew_store
        .save_profile(&project_id, second, None, "person")
        .unwrap();
    assert_eq!(saved_again.turn_budget, 25);
    assert_eq!(saved_again.chief_wake_ceiling, Some(40));
}

#[test]
fn legacy_zero_turn_budget_resolves_and_pins_twenty() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let mut legacy = legacy_profile(&project_id, 0);
    store.save_project_crew_profile(&legacy, "test").unwrap();
    assert!(!stored_json(&store, &project_id).contains("chief_wake_ceiling"));

    let read = crew_store.profile(&project_id).unwrap();
    assert_eq!(read.chief_wake_ceiling, Some(DEFAULT_CHIEF_WAKE_CEILING));
    assert_eq!(read.effective_chief_wake_ceiling(), 20);

    legacy.state = ProjectCrewProfileState::Ready;
    legacy.turn_budget = 10;
    let saved = crew_store
        .save_profile(&project_id, legacy, None, "person")
        .unwrap();
    assert_eq!(saved.turn_budget, 10);
    assert_eq!(saved.chief_wake_ceiling, Some(20));
}

#[test]
fn explicit_ceiling_survives_turn_budget_edits_and_reprobe() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());

    let mut profile = ProjectCrewProfile::unconfigured(&project_id);
    profile.state = ProjectCrewProfileState::Ready;
    profile.roster = vec![codex_bot()];
    profile.turn_budget = 40;
    profile.chief_wake_ceiling = Some(30);
    let saved = crew_store
        .save_profile(&project_id, profile, None, "person")
        .unwrap();
    assert_eq!(saved.chief_wake_ceiling, Some(30));

    let mut edit = saved;
    edit.turn_budget = 10;
    edit.chief_wake_ceiling = None;
    let edited = crew_store
        .save_profile(&project_id, edit, None, "person")
        .unwrap();
    assert_eq!(edited.turn_budget, 10);
    assert_eq!(edited.chief_wake_ceiling, Some(30));
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches("\"chief_wake_ceiling\":30").count(), 1, "{raw}");

    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let reproposed = crew_store
        .probe_and_propose(&project_id, None, &statuses, "person")
        .unwrap();
    assert_eq!(reproposed.profile.state, ProjectCrewProfileState::Proposed);
    assert_eq!(reproposed.profile.chief_wake_ceiling, Some(30));
    assert_eq!(reproposed.profile.effective_chief_wake_ceiling(), 30);
    assert_eq!(
        crew_store.profile(&project_id).unwrap().chief_wake_ceiling,
        Some(30)
    );
}

#[test]
fn reprobe_pins_legacy_effective_ceiling() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let legacy = legacy_profile(&project_id, 40);
    store.save_project_crew_profile(&legacy, "test").unwrap();
    assert!(!stored_json(&store, &project_id).contains("chief_wake_ceiling"));

    let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
    let proposal = crew_store
        .probe_and_propose(&project_id, None, &statuses, "person")
        .unwrap();
    assert_eq!(proposal.profile.chief_wake_ceiling, Some(40));
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches("\"chief_wake_ceiling\":40").count(), 1, "{raw}");
}

#[test]
fn staleness_write_pins_legacy_effective_ceiling() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let mut legacy = legacy_profile(&project_id, 40);
    legacy.state = ProjectCrewProfileState::Ready;
    store.save_project_crew_profile(&legacy, "test").unwrap();
    assert!(!stored_json(&store, &project_id).contains("chief_wake_ceiling"));

    let signed_out = vec![fake_engine("codex", true, AuthState::LoggedOut, true)];
    let stale = crew_store
        .profile_with_staleness(&project_id, &signed_out)
        .unwrap();
    assert_eq!(stale.state, ProjectCrewProfileState::Stale);
    assert_eq!(stale.chief_wake_ceiling, Some(40));
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches("\"chief_wake_ceiling\":40").count(), 1, "{raw}");
}

#[test]
fn save_rejects_zero_chief_wake_ceiling() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let mut profile = ProjectCrewProfile::unconfigured(&project_id);
    profile.state = ProjectCrewProfileState::Ready;
    profile.roster = vec![codex_bot()];
    profile.chief_wake_ceiling = Some(0);
    let err = crew_store
        .save_profile(&project_id, profile, None, "person")
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)), "{err:?}");
    assert!(
        err.to_string()
            .contains("chief_wake_ceiling must be at least 1"),
        "{err}"
    );
    assert!(store.project_crew_profile(&project_id).unwrap().is_none());
}

#[test]
fn new_profile_saved_without_ceiling_pins_twenty() {
    let dir = TempDir::new();
    let (store, project_id) = open_project(&dir);
    let crew_store = ProjectCrewStore::new(store.clone());
    let mut profile = ProjectCrewProfile::unconfigured(&project_id);
    profile.state = ProjectCrewProfileState::Ready;
    profile.roster = vec![codex_bot()];
    profile.turn_budget = 10;
    profile.chief_wake_ceiling = None;
    let saved = crew_store
        .save_profile(&project_id, profile, None, "person")
        .unwrap();
    assert_eq!(saved.turn_budget, 10);
    assert_eq!(saved.chief_wake_ceiling, Some(DEFAULT_CHIEF_WAKE_CEILING));
    let raw = stored_json(&store, &project_id);
    assert_eq!(raw.matches("\"chief_wake_ceiling\":20").count(), 1, "{raw}");
}
