//! New Chief conversation selection: the first-run model, opaque effort and options follow the same
//! project > global > legacy precedence as a bot run, request options overlay only for the same
//! model, and an ambiguous saved record holds thread creation instead of defaulting.

use std::collections::BTreeMap;

use orbyn_contracts::{
    BotEffort, BotFaceShape, CreateThread, CrewBotConfig, CrewBotRole, CrewThreadMode,
    CrewWorkMode, ProjectCrewProfile, ProjectCrewProfileState, SELECTION_RECORD_VERSION,
    SelectionRecord,
};

use super::replay::{arc, lighthouse};
use super::support::harness::{Turn, World};
use crate::error::CoreError;

fn save_roster(w: &World, project: &str, roster: Vec<CrewBotConfig>) {
    let profile = ProjectCrewProfile {
        project_id: project.to_owned(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        max_parallel_bots: 4,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        roster,
        updated_at: None,
        bot_sunglasses: Default::default(),
    };
    w.core
        .store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
}

fn chief_bot(model: &str) -> CrewBotConfig {
    CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
        id: "chief".into(),
        name: "Chief of Staff".into(),
        role: CrewBotRole::Custom,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".into(),
        provider: "alpha".into(),
        model: model.into(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
    }
}

fn record(model: &str, options: &[(&str, &str)]) -> SelectionRecord {
    SelectionRecord {
        version: SELECTION_RECORD_VERSION,
        provider: "alpha".into(),
        model: model.into(),
        effort: None,
        options: options
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect::<BTreeMap<_, _>>(),
        identity: None,
        legacy_original: None,
    }
}

fn chief_thread(project: &str, title: &str) -> CreateThread {
    CreateThread {
        project_id: Some(project.to_owned()),
        engine: "alpha".into(),
        model: None,
        title: Some(title.into()),
        worktree: None,
        branch_name_seed: None,
        skill_profile: None,
        base_branch: None,
        effort: None,
        options: BTreeMap::new(),
    }
}

/// A new Chief thread resolves its first-run selection through the same v2 rules as a bot run:
/// project record > global default-roster record > legacy Chief fields, with opaque model/options
/// preserved, request options overlaying only for the same model, and an ambiguous record holding
/// thread creation instead of silently falling back.
#[tokio::test]
async fn new_chief_thread_uses_project_then_global_then_legacy_selection() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_roster(&w, &project, vec![chief_bot("alpha-model")]);

    // Legacy fallback: no saved record, so the Chief's legacy model migrates against the catalog.
    let legacy = w
        .core
        .create_thread(chief_thread(&project, "Legacy Chief"))
        .await
        .unwrap();
    assert_eq!(legacy.model.as_deref(), Some("alpha-model"));
    assert!(legacy.options.is_empty(), "{:?}", legacy.options);

    // Global only: the global default-roster record supplies the model and non-effort options.
    w.core
        .save_crew_bot_selection(
            None,
            "chief",
            Some(&record("alpha-model", &[("service_tier", "priority")])),
        )
        .unwrap();
    let global = w
        .core
        .create_thread(chief_thread(&project, "Global Chief"))
        .await
        .unwrap();
    assert_eq!(global.model.as_deref(), Some("alpha-model"));
    assert_eq!(
        global.options.get("service_tier").map(String::as_str),
        Some("priority")
    );

    // Project overrides global.
    let _ = w
        .core
        .crew_save_bot_selection(
            &project,
            "chief",
            record("alpha-model", &[("service_tier", "standard")]),
        )
        .await
        .unwrap();
    let project_thread = w
        .core
        .create_thread(chief_thread(&project, "Project Chief"))
        .await
        .unwrap();
    assert_eq!(
        project_thread
            .options
            .get("service_tier")
            .map(String::as_str),
        Some("standard")
    );

    // A picker choice for the same model overlays the saved options.
    let mut draft = chief_thread(&project, "Draft Chief");
    draft.model = Some("alpha-model".into());
    draft
        .options
        .insert("service_tier".into(), "priority".into());
    let draft_thread = w.core.create_thread(draft).await.unwrap();
    assert_eq!(
        draft_thread.options.get("service_tier").map(String::as_str),
        Some("priority")
    );

    // A saved ambiguous record holds creation instead of silently defaulting. A global record
    // reaches the Chief without changing the project's legacy mirror (which stays Ready).
    w.core
        .save_crew_bot_selection(Some(&project), "chief", None)
        .unwrap();
    let mut ambiguous = record("alpha-model", &[]);
    ambiguous.legacy_original = Some("Extra high".into());
    w.core
        .save_crew_bot_selection(None, "chief", Some(&ambiguous))
        .unwrap();
    let refused = w
        .core
        .create_thread(chief_thread(&project, "Ambiguous Chief"))
        .await;
    assert!(
        matches!(&refused, Err(CoreError::Invalid(reason)) if reason.contains("no unique match")),
        "{refused:?}"
    );
    let title = "Ambiguous Chief";
    assert!(
        w.core
            .store
            .list_all_threads(&project)
            .unwrap()
            .iter()
            .all(|thread| thread.title != title),
        "an ambiguous selection must not create a Chief thread"
    );
}
