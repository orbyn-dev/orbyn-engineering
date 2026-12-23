//! Tolerant decode of unknown/future execution policies on read, and strict save rejection.

use std::sync::Arc;

use orbyn_contracts::{
    BotEffort, CrewExecutionMode, CrewExecutionPolicy, ProjectCrewProfile, ProjectCrewProfileState,
};
use serde_json::{Value, json};

use super::{TempDir, setup, test_bot, test_profile};
use crate::app::Core;

fn unknown_policy_profile(project_id: &str, policy: Value) -> ProjectCrewProfile {
    serde_json::from_value(json!({
        "project_id": project_id,
        "state": "ready",
        "roster": [{
            "id": "builder",
            "name": "Builder",
            "role": "builder",
            "face_shape": "squircle",
            "face_color": "#4F8EF7",
            "provider": "alpha",
            "model": "default",
            "effort": "medium",
            "enabled": true
        }],
        "max_parallel_bots": 4,
        "turn_budget": 20,
        "cleanup_worktrees": true,
        "max_depth": 1,
        "execution_policy": policy
    }))
    .unwrap()
}

fn stored_profile_json(core: &Arc<Core>, project_id: &str) -> String {
    core.store
        .reader()
        .query_row(
            "SELECT value FROM project_preferences WHERE project_id = ?1 AND key = 'crew_profile'",
            [project_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn assert_unrecognized_mode(policy: &CrewExecutionPolicy, expected: &str) {
    assert!(
        matches!(&policy.mode, CrewExecutionMode::Unrecognized(value) if value.as_str() == Some(expected)),
        "{policy:?}"
    );
}

#[tokio::test]
async fn unknown_stored_policy_get_preserves_policy_and_reads_continuous() {
    let dir = TempDir::new();
    let (core, project_id, _parent_id) = setup(&dir).await;
    let stored = unknown_policy_profile(&project_id, json!({ "version": 2, "mode": "adaptive" }));
    assert_eq!(
        stored.effective_execution_policy(),
        CrewExecutionPolicy::continuous()
    );
    core.store
        .save_project_crew_profile(&stored, "test")
        .unwrap();
    let raw_before = stored_profile_json(&core, &project_id);
    assert!(raw_before.contains(r#""version":2"#), "{raw_before}");
    assert!(raw_before.contains(r#""mode":"adaptive""#), "{raw_before}");

    // GET decodes the future policy without StoredDataDamaged and keeps it as stored.
    let profile = core.crew_project_profile(&project_id).await.unwrap();
    assert_eq!(profile.state, ProjectCrewProfileState::Ready);
    let kept = profile
        .execution_policy
        .clone()
        .expect("stored future policy is preserved");
    assert_eq!(kept.version, 2);
    assert_unrecognized_mode(&kept, "adaptive");
    assert_eq!(
        profile.effective_execution_policy(),
        CrewExecutionPolicy::continuous()
    );
    let raw_after = stored_profile_json(&core, &project_id);
    assert!(raw_after.contains(r#""version":2"#), "{raw_after}");
    assert!(raw_after.contains(r#""mode":"adaptive""#), "{raw_after}");

    core.runs.shutdown().await;
}

#[tokio::test]
async fn old_client_save_omitting_policy_preserves_unknown_stored_policy() {
    let dir = TempDir::new();
    let (core, project_id, _parent_id) = setup(&dir).await;
    let stored = unknown_policy_profile(&project_id, json!({ "version": 2, "mode": "adaptive" }));
    core.store
        .save_project_crew_profile(&stored, "test")
        .unwrap();

    // An old client omits execution_policy on save and edits only the turn window.
    let mut omitted = core.crew_project_profile(&project_id).await.unwrap();
    omitted.execution_policy = None;
    omitted.turn_budget = 10;
    let saved = core
        .crew_save_project_profile(&project_id, omitted)
        .await
        .unwrap();
    let kept = saved
        .execution_policy
        .clone()
        .expect("unknown stored policy survives an omitting save");
    assert_eq!(kept.version, 2);
    assert_unrecognized_mode(&kept, "adaptive");
    assert_eq!(
        saved.effective_execution_policy(),
        CrewExecutionPolicy::continuous()
    );
    assert_eq!(saved.turn_budget, 10);
    let raw = stored_profile_json(&core, &project_id);
    assert!(raw.contains(r#""version":2"#), "{raw}");
    assert!(raw.contains(r#""mode":"adaptive""#), "{raw}");
    assert!(raw.contains(r#""turn_budget":10"#), "{raw}");

    core.runs.shutdown().await;
}

#[tokio::test]
async fn save_rejects_supplied_unknown_execution_policy() {
    let dir = TempDir::new();
    let (core, project_id, _parent_id) = setup(&dir).await;

    // A supplied unknown version is refused before it can become stored state.
    let mut unknown_version = test_profile(&project_id, test_bot(BotEffort::Default));
    unknown_version.execution_policy = Some(CrewExecutionPolicy {
        version: 2,
        mode: CrewExecutionMode::Continuous,
    });
    let err = core
        .crew_save_project_profile(&project_id, unknown_version)
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("execution_policy version 2 is not supported"),
        "{err}"
    );
    assert!(
        core.store
            .project_crew_profile(&project_id)
            .unwrap()
            .is_none()
    );

    // Echoing a stored unknown mode back in a save is refused (400) instead of downgrading it.
    let stored = unknown_policy_profile(&project_id, json!({ "version": 1, "mode": "adaptive" }));
    core.store
        .save_project_crew_profile(&stored, "test")
        .unwrap();
    let echoed = core.crew_project_profile(&project_id).await.unwrap();
    assert_unrecognized_mode(
        echoed.execution_policy.as_ref().expect("stored policy"),
        "adaptive",
    );
    let err = core
        .crew_save_project_profile(&project_id, echoed)
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("execution_policy mode 'adaptive' is not supported"),
        "{err}"
    );
    let raw = stored_profile_json(&core, &project_id);
    assert!(raw.contains(r#""mode":"adaptive""#), "{raw}");

    core.runs.shutdown().await;
}
