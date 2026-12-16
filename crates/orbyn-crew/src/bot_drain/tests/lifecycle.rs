use orbyn_contracts::{BotEffort, BotSessionState, CrewBotConfig, DelegatedTaskState};

use super::super::{BotDrainScheduler, HelperModelOverride};
use super::item;

#[test]
fn fifo_queue_and_region_d_lifecycle_including_compacting_paused_retired() {
    let sched = BotDrainScheduler::new();
    let s = sched.register_dormant("th-1", "proj-1", "builder");
    assert_eq!(s.state, BotSessionState::Dormant);

    sched
        .enqueue(item(
            "t-1",
            "th-1",
            "proj-1",
            "builder",
            true,
            vec!["src/a.rs"],
            Some("/wt/b1"),
        ))
        .unwrap();
    let s = sched
        .enqueue(item(
            "t-2",
            "th-1",
            "proj-1",
            "builder",
            true,
            vec!["src/b.rs"],
            Some("/wt/b1"),
        ))
        .unwrap();
    assert_eq!(s.state, BotSessionState::Queued);
    assert_eq!(s.queued_task_ids, vec!["t-1", "t-2"]);

    let s = sched.try_acquire("th-1", "builder", 2).unwrap();
    assert_eq!(s.state, BotSessionState::Acquiring);
    assert_eq!(s.active_task_id.as_deref(), Some("t-1"));
    assert_eq!(s.active_task_state, Some(DelegatedTaskState::Open));

    let s = sched.grant_execution("th-1", "builder").unwrap();
    assert_eq!(s.state, BotSessionState::Executing);
    assert_eq!(s.active_task_state, Some(DelegatedTaskState::Running));

    // Compacting round-trip
    let s = sched.begin_compacting("th-1", "builder").unwrap();
    assert_eq!(s.state, BotSessionState::Compacting);
    let s = sched.finish_compacting("th-1", "builder").unwrap();
    assert_eq!(s.state, BotSessionState::Executing);

    // WaitingApproval -> Running
    let s = sched.mark_waiting_approval("th-1", "builder").unwrap();
    assert_eq!(
        s.active_task_state,
        Some(DelegatedTaskState::WaitingApproval)
    );
    let s = sched.approve_waiting_task("th-1", "builder").unwrap();
    assert_eq!(s.active_task_state, Some(DelegatedTaskState::Running));

    // Pause -> Resume
    let s = sched.pause("th-1", "builder").unwrap();
    assert_eq!(s.state, BotSessionState::Paused);
    assert_eq!(s.active_task_state, Some(DelegatedTaskState::Stopped));
    let s = sched.resume("th-1", "builder", 2).unwrap();
    assert_eq!(s.state, BotSessionState::Executing);
    assert_eq!(s.active_task_state, Some(DelegatedTaskState::Running));

    // Complete t-1 -> queue still has t-2 -> Queued
    let s = sched.complete_turn("th-1", "builder").unwrap();
    assert_eq!(s.state, BotSessionState::Queued);
    assert_eq!(s.queued_task_ids, vec!["t-2"]);

    // Acquire + Execute + Complete t-2 -> queue empty -> Dormant
    sched.try_acquire("th-1", "builder", 2).unwrap();
    sched.grant_execution("th-1", "builder").unwrap();
    let s = sched.complete_turn("th-1", "builder").unwrap();
    assert_eq!(s.state, BotSessionState::Dormant);

    // Dormant -> Retired
    let s = sched.retire_session("th-1", "builder").unwrap();
    assert_eq!(s.state, BotSessionState::Retired);
    assert!(
        sched
            .enqueue(item("t-3", "th-1", "proj-1", "builder", true, vec![], None))
            .is_err()
    );
}

#[test]
fn max_parallel_bots_gates_slot_acquisition() {
    let sched = BotDrainScheduler::new();
    sched
        .enqueue(item(
            "t-1",
            "th-1",
            "proj-1",
            "b1",
            true,
            vec!["src/a.rs"],
            Some("/wt/1"),
        ))
        .unwrap();
    sched
        .enqueue(item(
            "t-2",
            "th-1",
            "proj-1",
            "b2",
            true,
            vec!["src/b.rs"],
            Some("/wt/2"),
        ))
        .unwrap();

    sched.try_acquire("th-1", "b1", 1).unwrap();
    sched.grant_execution("th-1", "b1").unwrap();

    // Project at capacity (1/1) -> refused
    let err = sched.try_acquire("th-1", "b2", 1).unwrap_err();
    assert!(err.to_string().contains("max_parallel_bots"));
}

#[test]
fn strict_depth_one_allows_task_lead_to_spawn_helper_and_blocks_recursion() {
    let sched = BotDrainScheduler::new();
    // TaskLead (depth 0) spawns helper -> allowed at depth 1
    let helper = item("t-sub", "th-1", "proj-1", "helper-1", false, vec![], None);
    let snap = sched.enqueue_helper(0, helper).unwrap();
    assert_eq!(snap.state, BotSessionState::Queued);

    // Sub-worker (depth 1) attempts to spawn another helper -> rejected!
    let nested = item(
        "t-sub-sub",
        "th-1",
        "proj-1",
        "helper-2",
        false,
        vec![],
        None,
    );
    let err = sched.enqueue_helper(1, nested).unwrap_err();
    assert!(err.to_string().contains("StrictDepthOne"));

    // Direct enqueue with depth 2 -> rejected!
    let mut bad = item("t-bad", "th-1", "proj-1", "helper-3", false, vec![], None);
    bad.depth = 2;
    assert!(sched.enqueue(bad).is_err());
}

#[test]
fn sub_worker_inherits_parent_crew_bot_provider_model_effort_and_honors_override() {
    use orbyn_contracts::{BotFaceShape, BotFaceStyle, CrewBotRole};

    let sched = BotDrainScheduler::new();
    let parent_builder = CrewBotConfig {
        id: "builder".to_owned(),
        name: "Builder".to_owned(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Squircle,
        face_style: BotFaceStyle::default(),
        face_color: "#4F8EF7".to_owned(),
        provider: "codex".to_owned(),
        model: "gpt-5.3-codex".to_owned(),
        effort: BotEffort::High,
        worktree_isolated: true,
        enabled: true,
        skill_profile: None,
    };

    // 1. Default inheritance from parent Crew Bot (not Chief of Staff).
    let helper = item("t-h1", "th-1", "proj-1", "helper-a", false, vec![], None);
    sched
        .enqueue_helper_from_parent(&parent_builder, 0, helper, None)
        .unwrap();
    let queued = sched.queued_items("th-1", "helper-a");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].depth, 1);
    assert_eq!(queued[0].provider.as_deref(), Some("codex"));
    assert_eq!(queued[0].model.as_deref(), Some("gpt-5.3-codex"));
    assert_eq!(queued[0].effort, Some(BotEffort::High));

    // 2. Explicit override replaces only specified fields, inheriting the rest from parent.
    let helper2 = item("t-h2", "th-1", "proj-1", "helper-b", false, vec![], None);
    sched
        .enqueue_helper_from_parent(
            &parent_builder,
            0,
            helper2,
            Some(HelperModelOverride {
                provider: None,
                model: Some("gpt-5.3-codex-mini".to_owned()),
                effort: Some(BotEffort::Low),
            }),
        )
        .unwrap();
    let queued2 = sched.queued_items("th-1", "helper-b");
    assert_eq!(queued2.len(), 1);
    assert_eq!(queued2[0].depth, 1);
    assert_eq!(queued2[0].provider.as_deref(), Some("codex"));
    assert_eq!(queued2[0].model.as_deref(), Some("gpt-5.3-codex-mini"));
    assert_eq!(queued2[0].effort, Some(BotEffort::Low));

    // 3. Sub-worker at depth 1 still cannot recurse further.
    let helper3 = item("t-h3", "th-1", "proj-1", "helper-c", false, vec![], None);
    let err = sched
        .enqueue_helper_from_parent(&parent_builder, 1, helper3, None)
        .unwrap_err();
    assert!(err.to_string().contains("StrictDepthOne"));
}

#[test]
fn queued_sessions_for_project_orders_deterministically_and_filters_state() {
    let sched = BotDrainScheduler::new();

    let mut i1 = item("t-1", "th-b", "proj-1", "bot-b", false, vec![], None);
    i1.enqueued_at = "2026-12-08T00:00:05Z".to_owned();
    let mut i2 = item("t-2", "th-a", "proj-1", "bot-z", false, vec![], None);
    i2.enqueued_at = "2026-12-08T00:00:05Z".to_owned();
    let mut i3 = item("t-3", "th-a", "proj-1", "bot-a", false, vec![], None);
    i3.enqueued_at = "2026-12-08T00:00:05Z".to_owned();
    let mut i4 = item("t-4", "th-c", "proj-1", "bot-early", false, vec![], None);
    i4.enqueued_at = "2026-12-08T00:00:01Z".to_owned();
    let mut i_other_proj = item("t-5", "th-d", "proj-2", "bot-x", false, vec![], None);
    i_other_proj.enqueued_at = "2026-12-08T00:00:00Z".to_owned();

    sched.enqueue(i1).unwrap();
    sched.enqueue(i2).unwrap();
    sched.enqueue(i3).unwrap();
    sched.enqueue(i4).unwrap();
    sched.enqueue(i_other_proj).unwrap();

    // Acquire bot-z so it leaves Queued state and is excluded.
    sched.try_acquire("th-a", "bot-z", 4).unwrap();

    let ordered = sched.queued_sessions_for_project("proj-1");
    assert_eq!(
        ordered,
        vec![
            ("th-c".to_owned(), "bot-early".to_owned()),
            ("th-a".to_owned(), "bot-a".to_owned()),
            ("th-b".to_owned(), "bot-b".to_owned()),
        ]
    );
}

#[test]
fn remove_thread_and_prune_retired_bound_sessions_while_preserving_active_work() {
    let sched = BotDrainScheduler::new();

    // th-retired: dormant -> retired with no active/queued items (should be pruned).
    sched.register_dormant("th-retired", "proj-1", "builder");
    sched.retire_session("th-retired", "builder").unwrap();

    // th-active: executing on builder, queued on reviewer (must stay on both prune and remove of others).
    sched
        .enqueue(item(
            "t-exec",
            "th-active",
            "proj-1",
            "builder",
            true,
            vec![],
            None,
        ))
        .unwrap();
    sched.try_acquire("th-active", "builder", 4).unwrap();
    sched.grant_execution("th-active", "builder").unwrap();
    sched
        .enqueue(item(
            "t-q",
            "th-active",
            "proj-1",
            "reviewer",
            false,
            vec![],
            None,
        ))
        .unwrap();

    // th-del: two bots on a deleted thread (should be removed by remove_thread).
    sched.register_dormant("th-del", "proj-1", "builder");
    sched
        .enqueue(item(
            "t-del",
            "th-del",
            "proj-1",
            "reviewer",
            false,
            vec![],
            None,
        ))
        .unwrap();

    assert_eq!(sched.session_count(), 5);
    assert_eq!(sched.prune_retired(), 1);
    assert_eq!(sched.session_count(), 4);
    assert!(sched.snapshot("th-retired", "builder").is_none());
    assert!(sched.snapshot("th-active", "builder").is_some());
    assert!(sched.snapshot("th-active", "reviewer").is_some());

    assert_eq!(sched.remove_thread("th-del"), 2);
    assert_eq!(sched.session_count(), 2);
    assert!(sched.snapshot("th-del", "builder").is_none());
    assert!(sched.snapshot("th-del", "reviewer").is_none());
    assert!(sched.snapshot("th-active", "builder").is_some());
    assert!(sched.snapshot("th-active", "reviewer").is_some());
}
