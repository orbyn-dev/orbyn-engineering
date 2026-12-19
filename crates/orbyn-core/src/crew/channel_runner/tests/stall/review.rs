//! Review rework coverage (task-57): non-goal and queued/acquiring runtime exemptions, lease
//! rollback and approval set/clear lifecycle, pending-ask dedupe across failure/Chief keys, and
//! unknown-write evidence scoped to the current attempt/run. Deterministic explicit-now; no sleeps.

use orbyn_contracts::{DelegationOrigin, ReplaySafetyClass, SaveCheckpointRequest};

use super::*;
use crate::crew::stall::quiet_episode_key;
use crate::crew::stall::runtime::evaluate;
use crate::store::{CrewCheckpointRequest, NewCrewCheckpointRequest};
use crate::util::{format_unix, unix_now};

fn set_attempt_state(f: &Fixture, state: &str) {
    f.core
        .store
        .mutate_current_crew_goal(&f.parent, "goal-stall", false, |goal| {
            goal.attempts[0].state = state.to_owned();
            Ok(true)
        })
        .unwrap();
}

fn seed_chief_quiet_ask(f: &Fixture) -> CrewCheckpointRequest {
    let key = quiet_episode_key(TASK, 0);
    // The Chief ask is issued during the failure episode: its marker is the newest recorded event
    // at ask time, so earlier failures do not auto-acknowledge it.
    let marker = f
        .core
        .store
        .thread_event_tail(&f.worker, 5_000)
        .unwrap()
        .last()
        .map(|row| row.seq)
        .unwrap_or(0);
    let input = NewCrewCheckpointRequest {
        parent_thread_id: &f.parent,
        project_id: &f.project,
        goal_id: Some("goal-stall"),
        step_id: Some("dates"),
        task_id: TASK,
        bot_id: "builder",
        worker_thread_id: &f.worker,
        episode_key: &key,
        episode_kind: "stuck_quiet",
        note: Some("Brief progress checkpoint?"),
        requested_by: "chief",
        event_marker: marker,
    };
    f.core
        .store
        .record_crew_checkpoint_request(&input)
        .unwrap()
        .0
}

fn uncertain_checkpoint(run_id: &str, worker: &str) -> SaveCheckpointRequest {
    SaveCheckpointRequest {
        run_id: run_id.into(),
        bot_id: "builder".into(),
        thread_id: Some(worker.into()),
        objective: "Reconcile interrupted work".into(),
        completed_steps: vec![],
        changed_files: vec!["src/dates.rs".into()],
        assumptions: vec![],
        remaining_tasks: vec!["Check prior effects.".into()],
        verified_evidence: vec![],
        checkpoint_ref: Some(TASK.into()),
        replay_safety: ReplaySafetyClass::Unknown,
        interruption_reason: Some("provider interrupted".into()),
        status: None,
    }
}

#[tokio::test]
async fn direct_human_worker_is_exempt_from_stall_ask_and_pause() {
    let f = fixture_with(None, false, false, "running").await;
    // E2 covers non-goal channel crew_delegate workers; direct @bot/human origin stays outside.
    f.core
        .crew
        .channel_runs
        .lock()
        .unwrap()
        .active_by_child
        .get_mut(&f.worker)
        .unwrap()
        .origin = DelegationOrigin::Human;
    assert!(f.core.store.crew_goal(&f.parent).unwrap().is_none());
    for n in 0..3 {
        failed_call(&f, &format!("ng-{n}"), "Bash", "{\"cmd\":\"false\"}");
    }
    let quiet = f.core.config.crew_quiet_secs.max(1);
    let stall = f.core.config.crew_stall_secs.max(quiet);
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    assert!(!evaluate(&f.core, &f.worker, unix_now() + stall + quiet + 1).await);
    assert_eq!(requests(&f).len(), 0, "direct/human work is never asked");
    assert!(
        pause_record(&f).is_none(),
        "direct/human work is never paused"
    );
    assert!(
        f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .active_by_child
            .contains_key(&f.worker),
        "the non-goal channel worker keeps its active entry (E2 owns that scope)"
    );
}

#[tokio::test]
async fn queued_and_acquiring_work_is_exempt_and_lease_rollback_clears_episode() {
    // A queued goal attempt with an active channel entry and failing events reaches the runtime
    // queued/acquiring exemption (not an early missing-active-worker return).
    let queued = fixture_with(None, false, true, "queued").await;
    for n in 0..3 {
        failed_call(&queued, &format!("q-{n}"), "Bash", "{\"cmd\":\"false\"}");
    }
    assert!(!evaluate(&queued.core, &queued.worker, unix_now()).await);
    assert!(!evaluate(&queued.core, &queued.worker, unix_now() + 10_000).await);
    assert_eq!(requests(&queued).len(), 0);
    assert_eq!(goal(&queued).state, "active");
    assert_eq!(goal(&queued).attempts[0].state, "queued");
    assert!(pause_record(&queued).is_none());

    // Acquiring is the same exemption.
    set_attempt_state(&queued, "acquiring");
    assert!(!evaluate(&queued.core, &queued.worker, unix_now() + 20_000).await);
    assert_eq!(requests(&queued).len(), 0);
    assert_eq!(goal(&queued).state, "active");

    // Lease rollback/acquiring during an episode clears the in-memory episode and its timer, so
    // old failure evidence cannot pause after the work resumes.
    let rollback = fixture(None, false).await;
    for n in 0..3 {
        failed_call(&rollback, &format!("rb-{n}"), "Bash", "{\"cmd\":\"false\"}");
    }
    assert!(!evaluate(&rollback.core, &rollback.worker, unix_now()).await);
    assert_eq!(requests(&rollback).len(), 1);
    assert!(
        rollback
            .core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .contains_key(TASK)
    );
    set_attempt_state(&rollback, "queued");
    assert!(!evaluate(&rollback.core, &rollback.worker, unix_now() + 10_000).await);
    assert_eq!(requests(&rollback).len(), 1);
    assert_eq!(goal(&rollback).state, "active");
    assert!(pause_record(&rollback).is_none());
    assert!(
        !rollback
            .core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .contains_key(TASK),
        "lease rollback clears the episode and invalidates its pending timer"
    );
}

#[tokio::test]
async fn approval_set_and_clear_does_not_leave_a_stale_stall_pause() {
    let f = fixture(None, false).await;
    for n in 0..3 {
        failed_call(&f, &format!("ap-{n}"), "Bash", "{\"cmd\":\"false\"}");
    }
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(requests(&f).len(), 1);
    assert!(
        f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .contains_key(TASK)
    );
    // Real approval path: waiting clears the episode/timer; pending approval is exempt.
    f.core.crew_channel_observe_approval(&f.worker, true);
    assert!(
        !f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .contains_key(TASK),
        "approval wait clears the episode and invalidates its pending timer"
    );
    assert!(!evaluate(&f.core, &f.worker, unix_now() + 10_000).await);
    assert_eq!(goal(&f).state, "active");
    assert!(pause_record(&f).is_none());
    // Approval clears: old failure evidence must not immediately pause; the pending row is reused
    // as a fresh request with a new grace window, and no second row is created.
    f.core.crew_channel_observe_approval(&f.worker, false);
    assert!(!evaluate(&f.core, &f.worker, unix_now() + 10_000).await);
    assert_eq!(goal(&f).state, "active");
    assert!(pause_record(&f).is_none());
    assert_eq!(
        requests(&f).len(),
        1,
        "pending ask is reused after approval clears"
    );
}

#[tokio::test]
async fn pending_chief_quiet_ask_and_failure_episode_keep_one_pending_ask() {
    let f = fixture(None, false).await;
    for n in 0..3 {
        failed_call(&f, &format!("mix-{n}"), "Bash", "{\"cmd\":\"false\"}");
    }
    let chief = seed_chief_quiet_ask(&f);
    assert_eq!(requests(&f).len(), 1);
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    let rows = requests(&f);
    assert_eq!(
        rows.len(),
        1,
        "failure ask reuses the pending Chief quiet ask"
    );
    assert_eq!(rows[0].id, chief.id);
    assert_eq!(rows[0].episode_kind, "stuck_quiet");
    assert_eq!(goal(&f).state, "active");
    assert!(pause_record(&f).is_none());
    // Streak 8: one pause for the failure cause; still one ask row, never two.
    for n in 3..8 {
        failed_call(&f, &format!("mix-{n}"), "Bash", "{\"cmd\":\"false\"}");
    }
    assert!(evaluate(&f.core, &f.worker, unix_now() + 10_000).await);
    assert_eq!(requests(&f).len(), 1, "no second ask at pause");
    assert_eq!(requests(&f)[0].id, chief.id);
    let after = goal(&f);
    assert_eq!(after.state, "paused");
    assert_eq!(after.attempts.len(), 1);
    assert_eq!(after.attempts[0].state, "cancelled");
    assert!(
        !f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .contains_key(TASK)
    );
    let evidence = after.attempts[0].evidence.as_deref().unwrap_or_default();
    assert!(evidence.contains("repeated_failure"), "{evidence}");
}

#[tokio::test]
async fn stale_unknown_write_row_does_not_pause_a_clean_attempt() {
    let f = fixture(None, false).await;
    let stale = uncertain_checkpoint("old-run", &f.worker);
    f.core
        .store
        .save_crew_worker_checkpoint(&f.project, &stale, "test")
        .unwrap();
    // The new attempt starts after the stale row; with no live run, created_at < started_at makes
    // the old unknown-write row stale evidence that must not pause the clean attempt.
    let future = format_unix(unix_now() + 60);
    f.core
        .store
        .mutate_current_crew_goal(&f.parent, "goal-stall", false, |goal| {
            goal.attempts[0].started_at = Some(future);
            Ok(true)
        })
        .unwrap();
    for n in 0..3 {
        failed_call(&f, &format!("stale-{n}"), "Bash", "{\"cmd\":\"false\"}");
    }
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    let rows = requests(&f);
    assert_eq!(
        rows.len(),
        1,
        "clean attempt asks instead of pausing on an old row"
    );
    assert_eq!(rows[0].episode_kind, "repeated_failure");
    assert_eq!(goal(&f).state, "active");
    assert!(pause_record(&f).is_none());
}

#[test]
fn quiet_episode_key_is_not_the_failure_key() {
    // Documented per-key semantics: failure asks use the failure key; pending-ask dedupe across
    // keys is what keeps one pending row per attempt (tested above).
    let quiet = quiet_episode_key(TASK, 1);
    let failure = crate::crew::stall::failure_episode_key(TASK, "fingerprint", 1);
    assert_ne!(quiet, failure);
}
