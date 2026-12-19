//! Paused-time tests for the one bounded stall timer and its cancellation on human stop.
use std::time::Duration;

use super::super::wait_until;
use super::*;
use crate::crew::stall::runtime::evaluate;
use crate::util::unix_now;

#[tokio::test(start_paused = true)]
async fn bounded_timer_pauses_one_failure_episode_at_grace_without_sleeping_for_real() {
    let f = fixture(None, false).await;
    for n in 0..3 {
        failed_call(&f, &format!("timer-{n}"), "Bash", "{\"cmd\":\"false\"}");
    }
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(requests(&f).len(), 1);
    assert_eq!(goal(&f).state, "active");
    let grace = f.core.config.crew_quiet_secs.clamp(1, 300) as u64;
    // Let the spawned bounded timer register its sleep before advancing paused time; advancing
    // then fires it and its evaluation uses the deadline as the logical now.
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    tokio::time::advance(Duration::from_secs(grace + 1)).await;
    assert!(
        wait_until(100, Duration::from_millis(1), || {
            (goal(&f).state == "paused").then_some(())
        })
        .await
        .is_some(),
        "the grace timer should pause the unresolved failure episode"
    );
    assert_eq!(requests(&f).len(), 1, "the timer never sends a second ask");
    let paused = goal(&f);
    assert_eq!(paused.attempts.len(), 1);
    assert!(
        !f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .contains_key(TASK)
    );
    let evidence = paused.attempts[0].evidence.as_deref().unwrap_or_default();
    assert!(evidence.contains("repeated_failure"), "{evidence}");
}

#[tokio::test(start_paused = true)]
async fn human_stop_cancels_the_pending_bounded_timer() {
    let f = fixture(None, false).await;
    for n in 0..3 {
        failed_call(&f, &format!("cancel-{n}"), "Bash", "{\"cmd\":\"false\"}");
    }
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(requests(&f).len(), 1);
    f.core.note_crew_human_message(&f.parent);
    f.core
        .pause_current_goal(&f.parent, "human stopped the goal");
    let grace = f.core.config.crew_quiet_secs.clamp(1, 300) as u64;
    tokio::time::advance(Duration::from_secs(grace + 2)).await;
    // Give the woken timer task a chance to run; it must be a no-op because the episode was
    // cleared by the human message/stop.
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert_eq!(goal(&f).state, "paused");
    assert_eq!(goal(&f).attempts[0].state, "running");
    assert!(pause_record(&f).is_none());
    assert_eq!(requests(&f).len(), 1);
    assert_eq!(
        f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .len(),
        0
    );
}
