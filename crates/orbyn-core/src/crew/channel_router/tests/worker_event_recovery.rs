use std::sync::Arc;

use orbyn_contracts::{
    BotFaceShape, BotFaceStyle, BotSessionState, CrewBotRole, CrewGlobalSettings,
    DelegatedBotSummary, SessionWorkspaceLease, SessionWorkspaceMode, ThreadChannelEvent,
};

use super::{post_req, ready_profile};
use crate::crew::bot_drain::BotDrainScheduler;
use crate::crew::channel_router::ThreadChannelService;
use crate::store::{NewProject, NewThread, Store};

#[test]
fn channel_router_resets_stale_attempt_metadata_and_keeps_seq_monotonic_across_retire() {
    let sched = Arc::new(BotDrainScheduler::new());
    let router = ThreadChannelService::new(sched.clone());
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();
    let thread_id = "thr-recovery-4434";
    let mut rx = router.subscribe();

    router
        .post(
            thread_id,
            &post_req("@Builder first task"),
            &profile,
            &global,
        )
        .unwrap();
    let ev1 = rx.try_recv().unwrap();
    let task1 = ev1.bots[0].active_task_id.clone().unwrap();

    // Acquire and start executing task 1 with an isolated worktree.
    let acq1 = sched.try_acquire(thread_id, "builder", 4).unwrap();
    router.sync_bot_acquiring(thread_id, "builder", &acq1);
    let ev_acq = rx.try_recv().unwrap();
    assert!(ev_acq.seq > ev1.seq);

    let exec1 = sched.grant_execution(thread_id, "builder").unwrap();
    router.sync_bot_executing(
        thread_id,
        "builder",
        &exec1,
        "thr-worker-1",
        Some("/tmp/wt/crew-builder".into()),
        vec![],
        None,
    );
    let ev2 = rx.try_recv().unwrap();
    assert!(ev2.seq > ev_acq.seq);
    assert_eq!(ev2.bots[0].attempt_id.as_deref(), Some(task1.as_str()));
    assert!(ev2.bots[0].started_at.is_some());
    assert!(ev2.bots[0].workspace.is_some());

    // Finish task 1 cleanly: sets ended_at.
    let done1 = sched.complete_turn(thread_id, "builder").unwrap();
    router.sync_bot_finished(
        thread_id,
        "builder",
        &done1,
        "Done".into(),
        Some("done".into()),
        None,
    );
    let ev3 = rx.try_recv().unwrap();
    assert!(ev3.seq > ev2.seq);
    assert!(ev3.bots[0].ended_at.is_some());

    // Dispatch task 2: must NOT inherit task 1's started_at or ended_at.
    router
        .post(
            thread_id,
            &post_req("@Builder second task"),
            &profile,
            &global,
        )
        .unwrap();
    let ev4 = rx.try_recv().unwrap();
    assert!(ev4.seq > ev3.seq);
    assert_eq!(ev4.bots[0].started_at, None);
    assert_eq!(ev4.bots[0].ended_at, None);

    // Pre-start failure on task 2 (while Acquiring, never Executing) must NOT fabricate ended_at.
    let acq2 = sched.try_acquire(thread_id, "builder", 4).unwrap();
    router.sync_bot_acquiring(thread_id, "builder", &acq2);
    let ev4b = rx.try_recv().unwrap();
    assert!(ev4b.seq > ev4.seq);
    let fail2 = sched
        .settle_interrupted_turn(thread_id, "builder", true)
        .unwrap();
    router.sync_bot_finished(
        thread_id,
        "builder",
        &fail2,
        "Failed".into(),
        None,
        Some("pre-start error".into()),
    );
    let ev5 = rx.try_recv().unwrap();
    assert!(ev5.seq > ev4b.seq);
    assert_eq!(ev5.bots[0].started_at, None);
    assert_eq!(ev5.bots[0].ended_at, None);

    // stop_all clears attempt/timing/workspace metadata cleanly.
    router.stop_all(thread_id);
    let ev6 = rx.try_recv().unwrap();
    assert!(ev6.seq > ev5.seq);
    assert_eq!(ev6.bots[0].attempt_id, None);
    assert_eq!(ev6.bots[0].attempt_number, None);
    assert_eq!(ev6.bots[0].started_at, None);
    assert_eq!(ev6.bots[0].ended_at, None);
    assert_eq!(ev6.bots[0].workspace, None);

    // retire_thread must emit a strictly higher seq (never reset to 1).
    let pre_retire_seq = ev6.seq.unwrap();
    let _ = router.retire_thread(thread_id);
    let ev7 = rx.try_recv().unwrap();
    assert_eq!(ev7.seq, Some(pre_retire_seq + 1));
    let snap = router.snapshot_event(thread_id);
    assert_eq!(snap.seq, Some(pre_retire_seq + 1));
}

#[test]
fn sync_bot_executing_filters_shared_parent_cwd_from_workspace_lease() {
    let dir = crate::testing::TempDir::new();
    let data = dir.path().join("data");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let repo_path = repo.to_string_lossy().into_owned();
    let store = Arc::new(Store::open(&data.join("orbyn.sqlite3"), "lease-filter").unwrap());
    let project = store
        .add_project(NewProject {
            path: &repo_path,
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id,
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: repo_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    let sched = Arc::new(BotDrainScheduler::new());
    let router = ThreadChannelService::with_store(sched.clone(), store);
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();
    let mut rx = router.subscribe();

    // Shared parent checkout passed as worktree must NOT receive a SessionWorkspaceLease.
    router
        .post(
            &thread.id,
            &post_req("@Builder shared turn"),
            &profile,
            &global,
        )
        .unwrap();
    let _ = rx.try_recv().unwrap();
    let _ = sched.try_acquire(&thread.id, "builder", 4).unwrap();
    let exec_shared = sched.grant_execution(&thread.id, "builder").unwrap();
    router.sync_bot_executing(
        &thread.id,
        "builder",
        &exec_shared,
        "thr-worker-shared",
        Some(repo_path),
        vec![],
        None,
    );
    let ev_shared = rx.try_recv().unwrap();
    assert_eq!(ev_shared.bots[0].workspace, None);

    let done_shared = sched.complete_turn(&thread.id, "builder").unwrap();
    router.sync_bot_finished(
        &thread.id,
        "builder",
        &done_shared,
        "Done".into(),
        None,
        None,
    );
    let _ = rx.try_recv().unwrap();

    // Distinct isolated worktree DOES receive a SessionWorkspaceLease starting at generation 1.
    router
        .post(
            &thread.id,
            &post_req("@Builder isolated turn"),
            &profile,
            &global,
        )
        .unwrap();
    let _ = rx.try_recv().unwrap();
    let _ = sched.try_acquire(&thread.id, "builder", 4).unwrap();
    let exec_iso = sched.grant_execution(&thread.id, "builder").unwrap();
    router.sync_bot_executing(
        &thread.id,
        "builder",
        &exec_iso,
        "thr-worker-iso",
        Some("/tmp/wt/crew-builder-iso".into()),
        vec![],
        None,
    );
    let ev_iso = rx.try_recv().unwrap();
    let lease = ev_iso.bots[0].workspace.as_ref().expect("isolated lease");
    assert_eq!(lease.checkout.as_deref(), Some("/tmp/wt/crew-builder-iso"));
    assert_eq!(lease.generation, 1);
}

#[test]
fn sync_bot_executing_keeps_workspace_generation_monotonic_across_non_isolated_turns() {
    let sched = Arc::new(BotDrainScheduler::new());
    let router = ThreadChannelService::new(sched.clone());
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();
    let thread_id = "thr-gen-monotonic";
    let mut rx = router.subscribe();

    let run_turn =
        |prompt: &str,
         wt: Option<&str>,
         worker: &str,
         rx: &mut tokio::sync::broadcast::Receiver<ThreadChannelEvent>| {
            router
                .post(thread_id, &post_req(prompt), &profile, &global)
                .unwrap();
            let _ = rx.try_recv().unwrap();
            let _ = sched.try_acquire(thread_id, "builder", 4).unwrap();
            let exec = sched.grant_execution(thread_id, "builder").unwrap();
            router.sync_bot_executing(
                thread_id,
                "builder",
                &exec,
                worker,
                wt.map(str::to_owned),
                vec![],
                None,
            );
            let ev = rx.try_recv().unwrap();
            let done = sched.complete_turn(thread_id, "builder").unwrap();
            router.sync_bot_finished(thread_id, "builder", &done, "Done".into(), None, None);
            let _ = rx.try_recv().unwrap();
            ev.bots[0].workspace.clone()
        };

    // Turn 1: isolated -> generation 1.
    let lease1 = run_turn("@Builder t1", Some("/tmp/wt/a"), "w-1", &mut rx).unwrap();
    assert_eq!(lease1.generation, 1);

    // Turn 2: non-isolated -> workspace clears to None.
    assert_eq!(run_turn("@Builder t2", None, "w-2", &mut rx), None);

    // Turn 3: isolated again -> generation advances to 2 (never resets to 1).
    let lease3 = run_turn("@Builder t3", Some("/tmp/wt/a"), "w-3", &mut rx).unwrap();
    assert_eq!(lease3.generation, 2);

    // Turn 4: consecutive isolated on the same checkout -> keeps generation 2.
    let lease4 = run_turn("@Builder t4", Some("/tmp/wt/a"), "w-4", &mut rx).unwrap();
    assert_eq!(lease4.generation, 2);

    // Turn 5: different isolated checkout -> advances to 3.
    let lease5 = run_turn("@Builder t5", Some("/tmp/wt/b"), "w-5", &mut rx).unwrap();
    assert_eq!(lease5.generation, 3);
}

#[test]
fn pause_bot_task_sets_ended_at_only_when_started() {
    let sched = Arc::new(BotDrainScheduler::new());
    let router = ThreadChannelService::new(sched.clone());
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();
    let thread_id = "thr-pause-ended-at";
    let mut rx = router.subscribe();

    // Builder starts executing, then is paused -> ended_at must be set.
    router
        .post(thread_id, &post_req("@Builder build"), &profile, &global)
        .unwrap();
    let ev_post = rx.try_recv().unwrap();
    let builder_task = ev_post.bots[0].active_task_id.clone().unwrap();
    let _ = sched.try_acquire(thread_id, "builder", 4).unwrap();
    let exec = sched.grant_execution(thread_id, "builder").unwrap();
    router.sync_bot_executing(
        thread_id,
        "builder",
        &exec,
        "w-builder",
        Some("/tmp/wt/b".into()),
        vec![],
        None,
    );
    let ev_exec = rx.try_recv().unwrap();
    assert!(ev_exec.bots[0].started_at.is_some());
    assert_eq!(ev_exec.bots[0].ended_at, None);

    router
        .pause_bot_task(
            thread_id,
            "builder",
            &builder_task,
            "Stopped".into(),
            None,
            None,
        )
        .unwrap();
    let ev_paused = rx.try_recv().unwrap();
    let paused_builder = ev_paused
        .bots
        .iter()
        .find(|b| b.bot_id == "builder")
        .unwrap();
    assert_eq!(paused_builder.state, BotSessionState::Paused);
    assert!(paused_builder.started_at.is_some());
    assert!(paused_builder.ended_at.is_some());

    // Reviewer is paused while still Acquiring (never started) -> ended_at must remain None.
    router
        .post(thread_id, &post_req("@Reviewer audit"), &profile, &global)
        .unwrap();
    let ev_rev_post = rx.try_recv().unwrap();
    let rev_task = ev_rev_post
        .bots
        .iter()
        .find(|b| b.bot_id == "reviewer")
        .and_then(|b| b.active_task_id.clone())
        .unwrap();
    let acq = sched.try_acquire(thread_id, "reviewer", 4).unwrap();
    router.sync_bot_acquiring(thread_id, "reviewer", &acq);
    let _ = rx.try_recv().unwrap();

    router
        .pause_bot_task(
            thread_id,
            "reviewer",
            &rev_task,
            "Stopped".into(),
            None,
            None,
        )
        .unwrap();
    let ev_rev_paused = rx.try_recv().unwrap();
    let paused_reviewer = ev_rev_paused
        .bots
        .iter()
        .find(|b| b.bot_id == "reviewer")
        .unwrap();
    assert_eq!(paused_reviewer.started_at, None);
    assert_eq!(paused_reviewer.ended_at, None);
}

#[test]
fn hydrated_persisted_workspace_generation_stays_monotonic_across_non_isolated_turn_and_stop_all() {
    let sched = Arc::new(BotDrainScheduler::new());
    let router = ThreadChannelService::new(sched.clone());
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();
    let thread_id = "thr-hydrated-gen";
    let mut rx = router.subscribe();

    router.merge_persisted_bots(
        thread_id,
        vec![DelegatedBotSummary {
            thread_id: thread_id.to_owned(),
            bot_id: "builder".to_owned(),
            bot_name: "Builder".to_owned(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Circle,
            face_style: BotFaceStyle::Mochi,
            face_color: "#38BDF8".to_owned(),
            state: BotSessionState::Dormant,
            status_label: "Done".to_owned(),
            active_task_id: None,
            queue_depth: 0,
            worker_thread_id: Some("w-prev".to_owned()),
            worktree: Some("crew-builder".to_owned()),
            owned_paths: vec![],
            context_percent: None,
            active_tool_calls: vec![],
            last_error: None,
            last_summary: None,
            subagents: None,
            helpers: vec![],
            attempt_id: None,
            attempt_number: None,
            started_at: None,
            ended_at: None,
            workspace: Some(SessionWorkspaceLease {
                workspace_id: "ws:code:builder".to_owned(),
                mode: SessionWorkspaceMode::Code,
                generation: 1,
                checkout: Some("/tmp/wt/hydrated".to_owned()),
                profile_id: None,
                preview_tab_id: None,
                expires_at: None,
                policy_revision: None,
            }),
        }],
    );

    // First live turn after restart is non-isolated -> clears workspace without losing gen 1.
    router
        .post(
            thread_id,
            &post_req("@Builder non-isolated"),
            &profile,
            &global,
        )
        .unwrap();
    let _ = rx.try_recv().unwrap();
    let _ = sched.try_acquire(thread_id, "builder", 4).unwrap();
    let exec_non_iso = sched.grant_execution(thread_id, "builder").unwrap();
    router.sync_bot_executing(
        thread_id,
        "builder",
        &exec_non_iso,
        "w-non-iso",
        None,
        vec![],
        None,
    );
    let ev_non_iso = rx.try_recv().unwrap();
    assert_eq!(ev_non_iso.bots[0].workspace, None);
    let done_non_iso = sched.complete_turn(thread_id, "builder").unwrap();
    router.sync_bot_finished(
        thread_id,
        "builder",
        &done_non_iso,
        "Done".into(),
        None,
        None,
    );
    let _ = rx.try_recv().unwrap();

    // Next isolated turn must advance generation to 2 (never regress to 1).
    router
        .post(thread_id, &post_req("@Builder isolated"), &profile, &global)
        .unwrap();
    let _ = rx.try_recv().unwrap();
    let _ = sched.try_acquire(thread_id, "builder", 4).unwrap();
    let exec_iso = sched.grant_execution(thread_id, "builder").unwrap();
    router.sync_bot_executing(
        thread_id,
        "builder",
        &exec_iso,
        "w-iso",
        Some("/tmp/wt/hydrated".into()),
        vec![],
        None,
    );
    let ev_iso = rx.try_recv().unwrap();
    let lease = ev_iso.bots[0].workspace.as_ref().expect("isolated lease");
    assert_eq!(lease.generation, 2);

    // stop_all before a fresh isolated turn also keeps generation monotonic (>= 3).
    router.stop_all(thread_id);
    let _ = rx.try_recv().unwrap();
    router
        .post(
            thread_id,
            &post_req("@Builder after stop_all"),
            &profile,
            &global,
        )
        .unwrap();
    let _ = rx.try_recv().unwrap();
    let _ = sched.try_acquire(thread_id, "builder", 4).unwrap();
    let exec_after_stop = sched.grant_execution(thread_id, "builder").unwrap();
    router.sync_bot_executing(
        thread_id,
        "builder",
        &exec_after_stop,
        "w-after-stop",
        Some("/tmp/wt/hydrated".into()),
        vec![],
        None,
    );
    let ev_after_stop = rx.try_recv().unwrap();
    let lease_after_stop = ev_after_stop.bots[0]
        .workspace
        .as_ref()
        .expect("isolated lease after stop_all");
    assert_eq!(lease_after_stop.generation, 3);
}
