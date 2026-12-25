//! `Thread` wire-payload budget regression test (`DTO-1`, Refs #3319).

use std::collections::BTreeMap;

use orbyn_contracts::{
    PermissionMode, ProfileApplication, Run, RunState, Thread, ThreadGoal, ThreadLifecycle,
    Worktree,
};

use crate::assert_budget;

#[test]
fn thread_stays_within_wire_budget() {
    // Pinned to the current 23 top-level fields on `Thread` (13 when optional
    // `skip_serializing_if` fields are absent/empty/false).
    // 2 KiB per thread row keeps sidebar thread lists fast at scale.
    const MAX_FIELDS: usize = 23;
    const MINIMAL_FIELDS: usize = 13;
    const MAX_BYTES: usize = 2048;

    let mut options = BTreeMap::new();
    options.insert("service_tier".to_owned(), "standard".to_owned());

    let representative = Thread {
        id: "thr_01j9examplethread0001".to_owned(),
        project_id: "proj_01j9example0001".to_owned(),
        title: "Add wire payload budget tests".to_owned(),
        engine: "codex".to_owned(),
        model: Some("gpt-5.4".to_owned()),
        cwd: "/workspace/orbyn-engineering".to_owned(),
        worktree: Some(Worktree {
            path: "/workspace/orbyn-engineering-wt/test-wire-payload-budgets".to_owned(),
            branch: "test/wire-payload-budgets".to_owned(),
            base: "main".to_owned(),
        }),
        skill_profile: Some("default".to_owned()),
        active_run: Some(Run {
            id: "run_01j9example0001".to_owned(),
            thread_id: "thr_01j9examplethread0001".to_owned(),
            state: RunState::Running,
            error: None,
            started_at: "2026-12-14T03:00:00Z".to_owned(),
            ended_at: None,
            chief_comms_mode: None,
            chief_silent_handoff: false,
        }),
        last_run_state: Some(RunState::Completed),
        created_at: "2026-12-14T02:55:00Z".to_owned(),
        updated_at: "2026-12-14T03:15:00Z".to_owned(),
        lifecycle: Some(ThreadLifecycle {
            pinned_at: None,
            archived_at: None,
            settled_at: None,
            snoozed_until: None,
            unread: true,
            auto_settle: Some(true),
            position: 1.0,
            parent_thread_id: None,
            relation: None,
            permission_mode: PermissionMode::AutoEdits,
            woke_at: None,
            limit: None,
            visited_at: Some("2026-12-14T03:10:00Z".to_owned()),
            watching: false,
        }),
        effort: Some("high".to_owned()),
        options,
        goal: Some(ThreadGoal {
            objective: "Keep hot wire DTOs bounded".to_owned(),
            status: "active".to_owned(),
            tokens_used: Some(15_000),
            token_budget: Some(100_000),
            seconds_used: Some(180),
        }),
        scratch: false,
        project_removed: true,
        removed_project_name: Some("old-repo".to_owned()),
        source: Some("orbyn-transcript".to_owned()),
        imported_at: Some("2026-12-14T02:55:00Z".to_owned()),
        profile_application: Some(ProfileApplication {
            profile_id: "builtin:balanced".to_owned(),
            name: "Balanced".to_owned(),
            revision: 1,
            customized: false,
            applied_at: "2026-12-14T02:56:00Z".to_owned(),
        }),
        last_run_silent_handoff: Some(true),
    };
    assert_budget(
        "Thread (representative)",
        &representative,
        MAX_FIELDS,
        MAX_BYTES,
    );

    let minimal = Thread {
        id: "thr_1".to_owned(),
        project_id: "proj_1".to_owned(),
        title: "Quick fix".to_owned(),
        engine: "codex".to_owned(),
        model: None,
        cwd: "/workspace/repo".to_owned(),
        worktree: None,
        skill_profile: None,
        active_run: None,
        last_run_state: None,
        created_at: "2026-12-14T03:00:00Z".to_owned(),
        updated_at: "2026-12-14T03:00:00Z".to_owned(),
        lifecycle: None,
        effort: None,
        options: BTreeMap::new(),
        goal: None,
        scratch: false,
        project_removed: false,
        removed_project_name: None,
        source: None,
        imported_at: None,
        profile_application: None,
        last_run_silent_handoff: None,
    };
    let minimal_val = serde_json::to_value(&minimal).unwrap();
    let minimal_obj = minimal_val.as_object().unwrap();
    for omitted in [
        "lifecycle",
        "effort",
        "options",
        "goal",
        "project_removed",
        "removed_project_name",
        "source",
        "imported_at",
        "profile_application",
        "last_run_silent_handoff",
    ] {
        assert!(
            !minimal_obj.contains_key(omitted),
            "Thread.{omitted} must be omitted when absent/empty/false"
        );
    }
    assert_eq!(minimal_obj.len(), MINIMAL_FIELDS);
    assert_budget("Thread (minimal)", &minimal, MINIMAL_FIELDS, 512);
}
