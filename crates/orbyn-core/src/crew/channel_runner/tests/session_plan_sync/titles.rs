use orbyn_contracts::{RunState, SessionPlanStep, UpdateSessionPlan};

use super::super::TempDir;
use super::{finish_fake_bot_run, setup_team_thread};

#[tokio::test]
async fn delegate_title_cleans_paths_and_preserves_notes() {
    let dir = TempDir::new();
    let (core, _project_id, parent_id) = setup_team_thread(&dir);
    let parent = core.store.thread(&parent_id).unwrap();

    let long_prompt = "### 1. Task: Please inspect /Users/alice/repo/src/features/thread/ThreadView.tsx and C:\\work\\app\\main.rs then refactor header focus handling cleanly across all breakpoints\n\nSecond line details.";
    core.sync_session_plan_on_delegate(
        &parent,
        "task-clean-1",
        None,
        "builder",
        long_prompt,
        false,
    );

    let state = core.store.session_plan(&parent_id).unwrap();
    let plan = state.plan.unwrap();
    assert_eq!(plan.steps.len(), 1);
    let step = &plan.steps[0];
    assert!(step.title.chars().count() <= 72);
    assert!(step.title.ends_with('…'));
    assert!(step.title.contains("ThreadView.tsx"));
    assert!(step.title.contains("main.rs"));
    assert!(!step.title.contains("/Users/"));
    assert!(!step.title.contains("C:\\work"));
    assert!(!step.title.starts_with('#'));
    assert!(!step.title.starts_with("1."));
    assert!(!step.title.to_lowercase().starts_with("task:"));
    assert_eq!(step.evidence.as_deref(), Some(long_prompt));

    // Human edits the note; a subsequent re-delegation with the same step_id must preserve it.
    let mut edited = plan.clone();
    edited.steps[0].evidence = Some("Human edited note".into());
    core.store
        .update_session_plan(
            &parent_id,
            &UpdateSessionPlan {
                expected_revision: state.revision,
                plan: Some(edited),
            },
        )
        .unwrap();

    core.sync_session_plan_on_delegate(
        &parent,
        "task-clean-1",
        Some("task-clean-1"),
        "builder",
        long_prompt,
        false,
    );
    let after = core.store.session_plan(&parent_id).unwrap().plan.unwrap();
    assert_eq!(
        after.steps[0].evidence.as_deref(),
        Some("Human edited note")
    );
}

#[tokio::test]
async fn delegate_retries_reuse_failed_step_only() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup_team_thread(&dir);
    let parent = core.store.thread(&parent_id).unwrap();

    core.sync_session_plan_on_delegate(
        &parent,
        "task-r1",
        None,
        "builder",
        "Fix billing rounding",
        false,
    );
    finish_fake_bot_run(
        &core,
        &project_id,
        &parent_id,
        "task-r1",
        "builder",
        RunState::Failed,
    )
    .await;

    // Add a dependent step referencing task-r1 to verify rebinding preserves prerequisites.
    let current = core.store.session_plan(&parent_id).unwrap();
    let mut with_dep = current.plan.unwrap();
    with_dep.steps.push(SessionPlanStep {
        id: "review-after".into(),
        title: "Review billing fix".into(),
        depends_on: Some(vec!["task-r1".into()]),
        ..Default::default()
    });
    core.store
        .update_session_plan(
            &parent_id,
            &UpdateSessionPlan {
                expected_revision: current.revision,
                plan: Some(with_dep),
            },
        )
        .unwrap();

    // Retry with same owner and normalized title (different casing/whitespace) reuses the failed row.
    core.sync_session_plan_on_delegate(
        &parent,
        "task-r2",
        None,
        "builder",
        "  fix   billing   rounding  ",
        false,
    );
    // Distinct task with different title keeps its own row.
    core.sync_session_plan_on_delegate(
        &parent,
        "task-other",
        None,
        "builder",
        "Add billing regression test",
        false,
    );
    // Same title for a different owner_bot keeps its own row.
    core.sync_session_plan_on_delegate(
        &parent,
        "task-rev",
        None,
        "reviewer",
        "Fix billing rounding",
        false,
    );

    let mid = core.store.session_plan(&parent_id).unwrap().plan.unwrap();
    assert_eq!(mid.steps.len(), 4);
    assert_eq!(mid.steps[0].id, "task-r2");
    assert_eq!(mid.steps[0].status.as_deref(), Some("in_progress"));
    assert_eq!(
        mid.steps[1].depends_on.as_deref(),
        Some(&["task-r2".to_owned()][..])
    );

    // Completing task-r2 updates the reused row cleanly to completed.
    finish_fake_bot_run(
        &core,
        &project_id,
        &parent_id,
        "task-r2",
        "builder",
        RunState::Completed,
    )
    .await;
    let done = core.store.session_plan(&parent_id).unwrap().plan.unwrap();
    assert_eq!(done.steps[0].status.as_deref(), Some("completed"));
    assert!(done.steps[0].completed);
}
