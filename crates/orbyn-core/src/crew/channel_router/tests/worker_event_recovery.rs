use std::sync::Arc;

use orbyn_contracts::CrewGlobalSettings;

use super::{post_req, ready_profile};
use crate::crew::bot_drain::BotDrainScheduler;
use crate::crew::channel_router::ThreadChannelService;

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
