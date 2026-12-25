use std::sync::Arc;

use orbyn_contracts::CrewGlobalSettings;

use super::ready_profile;
use crate::crew::bot_drain::BotDrainScheduler;
use crate::crew::channel_router::ThreadChannelService;
use crate::store::Store;
use crate::testing::TempDir;

const THREAD: &str = "lead";
const BOT: &str = "reviewer";

fn executing(
    store: &Arc<Store>,
    scheduler: &Arc<BotDrainScheduler>,
) -> (ThreadChannelService, String) {
    let router = ThreadChannelService::with_store(scheduler.clone(), store.clone());
    let profile = ready_profile();
    let (task, _, _) = router
        .dispatch_bot_delegation(THREAD, &profile, &profile.roster[1], "check", vec![], 0)
        .unwrap();
    scheduler.try_acquire(THREAD, BOT, 4).unwrap();
    scheduler.grant_execution(THREAD, BOT).unwrap();
    store
        .record_channel_crew_run_turn(&task, THREAD, BOT)
        .unwrap();
    assert_eq!(router.record_task_turn_started(THREAD, &task), 1);
    router.record_task_turn_started(THREAD, "other");
    router.record_task_turn_started("other-thread", &task);
    (router, task)
}

fn check_reloaded(store: Arc<Store>, task: &str, expected: u32) {
    let reloaded =
        ThreadChannelService::with_store(Arc::new(BotDrainScheduler::new()), store.clone());
    assert_eq!(reloaded.task_turns_used(THREAD, task), expected);
    assert_eq!(reloaded.task_turns_used(THREAD, "other"), 1);
    assert_eq!(reloaded.task_turns_used("other-thread", task), 1);
    assert_eq!(store.crew_turns_spent_in_crew(THREAD).unwrap(), 1);
}

#[test]
fn checkpoint_resume_resets_only_its_window_before_the_next_launch() {
    for paused in [true, false] {
        let dir = TempDir::new();
        let db = dir.path().join("crew.sqlite3");
        let store = Arc::new(Store::open(&db, "checkpoint").unwrap());
        let scheduler = Arc::new(BotDrainScheduler::new());
        let (router, task) = executing(&store, &scheduler);
        let router = if paused {
            scheduler.stop_bot(THREAD, BOT).unwrap();
            router
        } else {
            // An interrupted worker can return from a checkpoint without a paused session.
            ThreadChannelService::with_store(Arc::new(BotDrainScheduler::new()), store.clone())
        };
        assert_eq!(router.task_turns_used(THREAD, &task), 1);
        let (resumed, _, _) = router
            .resume_checkpoint_task(
                THREAD,
                &ready_profile(),
                &CrewGlobalSettings::default(),
                BOT,
                Some(&task),
                "resume",
            )
            .unwrap()
            .unwrap();
        assert_eq!(resumed, task);
        // Drain checks the crew-wide and background budgets only at zero.
        assert_eq!(router.task_turns_used(THREAD, &task), 0);
        check_reloaded(store, &task, 0);
    }
}

#[test]
fn retry_without_a_tracked_task_resets_the_persisted_window() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("crew.sqlite3"), "retry").unwrap());
    let scheduler = Arc::new(BotDrainScheduler::new());
    let (router, task) = executing(&store, &scheduler);
    scheduler.fail_turn(THREAD, BOT).unwrap();
    drop(router);
    let router = ThreadChannelService::with_store(scheduler, store.clone());
    let profile = ready_profile();
    let (retried, _, _) = router
        .retry_or_reassign_failed_task(THREAD, BOT, &profile.roster[0], &profile, None)
        .unwrap();
    assert_eq!(retried, task);
    assert_eq!(router.task_turns_used(THREAD, &task), 0);
    check_reloaded(store, &task, 0);
}

#[test]
fn rejected_retry_and_checkpoint_leave_the_window_intact() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("crew.sqlite3"), "rejected").unwrap());
    let scheduler = Arc::new(BotDrainScheduler::new());
    let (router, task) = executing(&store, &scheduler);
    let profile = ready_profile();
    scheduler.complete_turn(THREAD, BOT).unwrap();
    scheduler.retire_session(THREAD, BOT).unwrap();
    assert!(
        router
            .retry_or_reassign_failed_task(THREAD, BOT, &profile.roster[1], &profile, None)
            .is_err()
    );
    assert!(
        router
            .resume_checkpoint_task(
                THREAD,
                &profile,
                &CrewGlobalSettings::default(),
                BOT,
                Some(&task),
                "resume"
            )
            .is_err()
    );
    assert_eq!(router.task_turns_used(THREAD, &task), 1);
    check_reloaded(store, &task, 1);
}
