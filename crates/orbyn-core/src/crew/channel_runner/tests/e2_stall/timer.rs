//! Paused-time tests for the one bounded E2 grace timer and its cancellation on a human stop.
use std::time::Duration;

use orbyn_contracts::{BotSessionState, DelegationOrigin};

use super::super::wait_until;
use super::*;
use crate::crew::stall::runtime::evaluate;
use crate::util::unix_now;

/// Three deterministic failures ask once; the bounded grace timer then pauses the non-goal
/// episode with the closed repeated_failure cause/label and summary. No second ask, no
/// fabricated goal/task, no duplicate active notice, and no real sleep.
#[tokio::test(start_paused = true)]
async fn bounded_grace_timer_pauses_one_e2_failure_episode_without_real_sleep() {
    let f = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    assert!(f.core.store.crew_goal(&f.parent).unwrap().is_none());
    three_failures(&f, "timer", "{\"cmd\":\"false\"}");
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(requests(&f).len(), 1, "one durable ask at streak 3");
    assert!(
        pause_record(&f).is_none(),
        "not paused before the grace timer"
    );
    let grace = f.core.config.crew_quiet_secs.clamp(1, 300) as u64;
    // Let the spawned bounded timer register its sleep before advancing paused time; advancing
    // then fires it and its evaluation uses the deadline as the logical now.
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    tokio::time::advance(Duration::from_secs(grace + 1)).await;
    assert!(
        wait_until(100, Duration::from_millis(1), || {
            (bot(&f).state == BotSessionState::Paused).then_some(())
        })
        .await
        .is_some(),
        "the grace timer should pause the unresolved non-goal failure episode"
    );
    assert!(
        !f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .contains_key(&f.task),
        "no-live-run fallback cleans up stall_episodes"
    );
    let state = bot(&f);
    assert_eq!(state.state, BotSessionState::Paused);
    assert_eq!(state.status_label, "Stopped · repeated failure");
    let summary = state.last_error.unwrap_or_default();
    assert!(
        summary
            .contains("stall pause: repeated_failure; kind=repeated_failure; tool=Bash; count=3"),
        "{summary}"
    );
    assert!(
        !summary.contains("false"),
        "no raw tool arguments in the pause summary"
    );
    assert_eq!(requests(&f).len(), 1, "the timer never sends a second ask");
    assert!(
        f.core.store.crew_goal(&f.parent).unwrap().is_none(),
        "no goal fabricated"
    );
    // Pausing the non-goal worker does not duplicate or re-arm the notice: the paused bot is
    // excluded from active notices and the durable ask stays single.
    let view = f.core.crew_thread_session(&f.parent).await.unwrap();
    let requested_after = view
        .notices
        .iter()
        .filter(|notice| notice.code == "checkpoint_requested")
        .count();
    assert!(
        requested_after <= 1,
        "paused non-goal worker must not add a duplicate notice: {:?}",
        view.notices
    );
    assert!(f.core.store.list_queue(&f.parent).unwrap().is_empty());
    assert!(
        f.core.store.thread(&f.parent).unwrap().active_run.is_none(),
        "no lead wake for a non-goal pause"
    );
    f.core.runs.shutdown().await;
}

/// A human message/stop clears the episode and cancels the pending E2 timer: advancing past the
/// grace leaves no stall pause record, no second ask and no episode state.
#[tokio::test(start_paused = true)]
async fn human_stop_cancels_the_pending_e2_bounded_timer() {
    let f = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    three_failures(&f, "cancel", "{\"cmd\":\"false\"}");
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(requests(&f).len(), 1);
    f.core.note_crew_human_message(&f.parent);
    f.core.crew.channels.pause_bot_task(
        &f.parent,
        "builder",
        &f.task,
        "Stopped by a person".into(),
        None,
        None,
    );
    let grace = f.core.config.crew_quiet_secs.clamp(1, 300) as u64;
    tokio::time::advance(Duration::from_secs(grace + 2)).await;
    // Give the woken timer task a chance to run; it must be a no-op because the episode was
    // cleared by the human message/stop.
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert_eq!(bot(&f).state, BotSessionState::Paused);
    assert!(
        pause_record(&f).is_none(),
        "no stall pause after a human stop"
    );
    assert_eq!(requests(&f).len(), 1, "only the pre-stop ask exists");
    assert!(
        f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .is_empty(),
        "human stop clears the E2 episode/timer state"
    );
    assert!(f.core.store.crew_goal(&f.parent).unwrap().is_none());
    assert!(!evaluate(&f.core, &f.worker, unix_now() + 10_000).await);
    assert_eq!(requests(&f).len(), 1);
    f.core.runs.shutdown().await;
}

/// `schedule_timer` holds only `Weak<Core>` + `store.epoch()` so dropping `Core` is never blocked
/// by a pending grace timer.
#[tokio::test(start_paused = true)]
async fn schedule_timer_captures_weak_core_and_does_not_leak_arc() {
    let f = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    three_failures(&f, "weak", "{\"cmd\":\"false\"}");
    let before = std::sync::Arc::strong_count(&f.core);
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(
        std::sync::Arc::strong_count(&f.core),
        before,
        "schedule_timer must hold Weak<Core>, not Arc<Core>"
    );
    let weak = std::sync::Arc::downgrade(&f.core);
    let grace = f.core.config.crew_quiet_secs.clamp(1, 300) as u64;
    f.core.runs.shutdown().await;
    drop(f);
    assert!(
        weak.upgrade().is_none(),
        "Core must drop even with a pending stall grace timer"
    );
    tokio::time::advance(Duration::from_secs(grace + 1)).await;
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
}
