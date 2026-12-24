//! Store-level selection tests: atomic save, audit and stale-key pruning.

use super::*;

#[test]
fn selection_store_save_is_atomic_audited_and_prunes_stale_keys() {
    use crate::error::CoreError;
    use crate::store::Store;
    use orbyn_contracts::{
        CrewGlobalSettings, CrewThreadMode, CrewWorkMode, ProjectCrewProfile,
        ProjectCrewProfileState,
    };

    let dir = crate::testing::TempDir::new();
    let store = Store::open(&dir.path().join("selection.sqlite3"), "selection-store").unwrap();
    let work = dir.path().join("project");
    std::fs::create_dir_all(&work).unwrap();
    let project = store
        .add_project(crate::store::NewProject {
            path: work.to_str().unwrap(),
            name: "p1",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap()
        .id;
    let subject = format!("project:{project}");
    let chief = bot("chief", "Claude SDK", "m0", BotEffort::High);
    let build = bot("build", "Codex", "m", BotEffort::Low);
    let profile = ProjectCrewProfile {
        project_id: project.as_str().into(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        roster: vec![chief.clone(), build.clone()],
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
    store.save_project_crew_profile(&profile, "person").unwrap();

    let record = stored_record("claude", "m", ("off", "Off"), "1.0.0");
    store
        .save_project_crew_selection(
            project.as_str(),
            "chief",
            Some(&record),
            Some(("Claude SDK", "m", BotEffort::Default)),
            "person",
        )
        .unwrap();
    assert_eq!(
        store.crew_bot_selection(subject.as_str(), "chief").unwrap(),
        Some(record.clone())
    );
    let mirrored = store
        .project_crew_profile(project.as_str())
        .unwrap()
        .unwrap();
    assert_eq!(mirrored.roster[0].model, "m");
    assert_eq!(mirrored.roster[0].effort, BotEffort::Default);
    let actions: Vec<String> = store
        .list_audit(None, 10)
        .unwrap()
        .into_iter()
        .map(|event| event.action)
        .collect();
    assert!(actions.contains(&"crew.bot_selection.save".to_owned()));
    assert!(actions.contains(&"crew.project_profile.save".to_owned()));

    // A mirror that cannot find its bot rolls the whole write back and keeps the prior record.
    let other = stored_record("codex", "m", ("high", "High"), "1.0.0");
    let error = store
        .save_project_crew_selection(
            project.as_str(),
            "ghost",
            Some(&other),
            Some(("Codex", "m", BotEffort::High)),
            "person",
        )
        .unwrap_err();
    assert!(matches!(error, CoreError::NotFound(_)), "{error:?}");
    assert_eq!(
        store.crew_bot_selection(subject.as_str(), "chief").unwrap(),
        Some(record.clone())
    );
    assert_eq!(
        store.crew_bot_selection(subject.as_str(), "ghost").unwrap(),
        None
    );

    // Removing a bot from the roster prunes its stale record; reset prunes the rest.
    store
        .set_crew_bot_selection(subject.as_str(), "build", Some(&other))
        .unwrap();
    let mut trimmed = mirrored;
    trimmed.roster.retain(|bot| bot.id == "chief");
    store.save_project_crew_profile(&trimmed, "person").unwrap();
    assert_eq!(
        store.crew_bot_selection(subject.as_str(), "build").unwrap(),
        None
    );
    assert!(
        store
            .delete_project_crew_profile(project.as_str(), "person")
            .unwrap()
    );
    assert_eq!(
        store.crew_bot_selection(subject.as_str(), "chief").unwrap(),
        None
    );

    // The global default roster follows the same pruning rules.
    let mut settings = CrewGlobalSettings {
        default_roster: vec![chief.clone(), build.clone()],
        ..Default::default()
    };
    store
        .save_crew_global_settings(&settings, "person")
        .unwrap();
    store
        .set_crew_bot_selection("global", "chief", Some(&record))
        .unwrap();
    store
        .set_crew_bot_selection("global", "build", Some(&other))
        .unwrap();
    settings.default_roster = vec![chief];
    store
        .save_crew_global_settings(&settings, "person")
        .unwrap();
    assert_eq!(store.crew_bot_selection("global", "build").unwrap(), None);
    assert_eq!(
        store.crew_bot_selection("global", "chief").unwrap(),
        Some(record)
    );

    // Corrupt stored JSON fails closed instead of silently reading as absent.
    store
        .set_setting("crew_selection:global:chief", "{not json")
        .unwrap();
    let error = store.crew_bot_selection("global", "chief").unwrap_err();
    assert!(
        matches!(error, CoreError::StoredDataDamaged(_)),
        "{error:?}"
    );
}

#[test]
fn removing_or_deleting_a_project_prunes_only_its_crew_selections() {
    use crate::store::Store;
    use orbyn_contracts::{
        CrewThreadMode, CrewWorkMode, ProjectCrewProfile, ProjectCrewProfileState,
    };

    let dir = crate::testing::TempDir::new();
    let store = Store::open(
        &dir.path().join("selection-removal.sqlite3"),
        "selection-removal",
    )
    .unwrap();
    let add = |name: &str| {
        let path = dir.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        store
            .add_project(crate::store::NewProject {
                path: path.to_str().unwrap(),
                name,
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap()
            .id
    };
    let one = add("one");
    let two = add("two");
    let chief = bot("chief", "Claude SDK", "m", BotEffort::High);
    let build = bot("build", "Codex", "m", BotEffort::Low);
    let profile = |project_id: &str| ProjectCrewProfile {
        project_id: project_id.into(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        roster: vec![chief.clone(), build.clone()],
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
    let record = stored_record("claude", "m", ("high", "High"), "1.0.0");
    for project_id in [one.as_str(), two.as_str()] {
        store
            .save_project_crew_profile(&profile(project_id), "person")
            .unwrap();
        store
            .save_project_crew_selection(
                project_id,
                "chief",
                Some(&record),
                Some(("Claude SDK", "m", BotEffort::High)),
                "person",
            )
            .unwrap();
    }
    store
        .set_crew_bot_selection("global", "chief", Some(&record))
        .unwrap();

    // Removing a project (tombstone keeps threads) prunes its selection records in the same
    // transaction and records the count on the project.remove audit row.
    store
        .remove_project_keeping_threads(&one, "person")
        .unwrap();
    assert_eq!(
        store
            .crew_bot_selection(&format!("project:{one}"), "chief")
            .unwrap(),
        None
    );
    assert_eq!(
        store
            .crew_bot_selection(&format!("project:{two}"), "chief")
            .unwrap(),
        Some(record.clone())
    );
    assert_eq!(
        store.crew_bot_selection("global", "chief").unwrap(),
        Some(record.clone())
    );
    assert!(store.project_crew_profile(&one).unwrap().is_none());
    let audit = store
        .list_audit(None, 5)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(audit.action, "project.remove");
    assert_eq!(audit.actor, "person");
    assert_eq!(audit.detail["crew_selections_pruned"], 1);

    // Hard deletion prunes the remaining project's records; the global record stays.
    store.delete_project(&two).unwrap();
    assert_eq!(
        store
            .crew_bot_selection(&format!("project:{two}"), "chief")
            .unwrap(),
        None
    );
    assert_eq!(
        store.crew_bot_selection("global", "chief").unwrap(),
        Some(record)
    );
}
