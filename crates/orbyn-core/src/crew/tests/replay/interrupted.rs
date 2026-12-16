//! Replay: interrupted work.
//!
//! Resumes, a delayed prior result, a failed worker turn kept before a passing result, and an
//! errored worker whose task ends stopped. Baseline: explicit goal resumes never create attempts;
//! a delayed result for a failed attempt is ignored; a completion without current passing evidence
//! is refused with the step named; a failed turn stays counted before the retry. Difference
//! recorded in evidence: Orbyn's loop guard exhausts a goal after three unsuccessful attempts on
//! one step, so the plan's third resume becomes a review-and-new-goal refusal by design. Gap
//! recorded in evidence (F2/S10): a completed task whose worker errored and left no evidence has
//! no read model that says `Completed · Verification unknown`.

use serde_json::json;

use super::{HEAD, arc, claim_step, lighthouse, single_lane, start_attempt, succeed_attempt};
use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::support::harness::{Turn, brief, key, report};
use crate::error::CoreError;
use orbyn_contracts::{ResultState, RunState, StopReason};

#[tokio::test]
async fn explicit_resumes_keep_failed_attempts_and_the_loop_guard_stops_the_third() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, single_lane(), None)
        .unwrap();

    // Two failed attempts, each followed by an explicit resume of the goal.
    for (n, task) in [(1, "task-u1-1"), (2, "task-u1-2")] {
        claim_step(&w, &goal.id, "u1-work", task).unwrap();
        start_attempt(&w, task);
        w.core
            .store
            .mark_crew_goal_attempt(
                &w.lead,
                task,
                "failed",
                Some(&format!("Attempt {n} errored.")),
            )
            .unwrap();
        let paused = w
            .core
            .store
            .control_crew_goal(
                &w.lead,
                &goal.id,
                "pause",
                Some("Review the failed attempt."),
            )
            .unwrap();
        assert_eq!(paused.state, "paused");
        let resumed = w
            .core
            .store
            .control_crew_goal(&w.lead, &goal.id, "resume", None)
            .unwrap();
        assert_eq!(resumed.state, "active");
        // Resuming a goal is not a new attempt.
        assert_eq!(
            w.core
                .store
                .crew_goal(&w.lead)
                .unwrap()
                .unwrap()
                .attempts
                .len(),
            n
        );
    }

    // A delayed prior result cannot turn a failed attempt into a pass or borrow old evidence.
    w.core
        .store
        .mark_crew_goal_attempt(
            &w.lead,
            "task-u1-1",
            "succeeded",
            Some(&format!("Verified HEAD {HEAD}")),
        )
        .unwrap();
    let delayed = w.core.store.crew_goal(&w.lead).unwrap().unwrap();
    assert_eq!(delayed.attempts[0].state, "failed");
    assert!(delayed.attempts.iter().all(|a| a.state == "failed"));

    // A third failed attempt exhausts the goal: the guard refuses another resume and names the
    // limit. The failed attempts stay in history; the person must review before a new goal.
    claim_step(&w, &goal.id, "u1-work", "task-u1-3").unwrap();
    start_attempt(&w, "task-u1-3");
    w.core
        .store
        .mark_crew_goal_attempt(&w.lead, "task-u1-3", "failed", Some("Attempt 3 errored."))
        .unwrap();
    let exhausted = w.core.store.crew_goal(&w.lead).unwrap().unwrap();
    assert_eq!(exhausted.state, "exhausted");
    assert_eq!(exhausted.attempts.len(), 3);
    assert!(exhausted.attempts.iter().all(|a| a.state == "failed"));
    assert!(
        exhausted
            .summary
            .as_deref()
            .is_some_and(|text| text.contains("three unsuccessful attempts")),
        "{exhausted:?}"
    );
    let refused_resume = w
        .core
        .store
        .control_crew_goal(&w.lead, &goal.id, "resume", None)
        .unwrap_err();
    assert!(
        matches!(refused_resume, CoreError::CrewTaskBusy(ref message) if message.contains("no longer applies")),
        "{refused_resume:?}"
    );
}

#[tokio::test]
async fn completion_needs_current_evidence_and_a_delayed_prior_result_cannot_pass() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, single_lane(), None)
        .unwrap();

    // First attempt fails.
    claim_step(&w, &goal.id, "u1-work", "task-u1-1").unwrap();
    start_attempt(&w, "task-u1-1");
    w.core
        .store
        .mark_crew_goal_attempt(&w.lead, "task-u1-1", "failed", Some("Attempt 1 errored."))
        .unwrap();
    // A retry with current evidence succeeds; the failed attempt stays historical.
    claim_step(&w, &goal.id, "u1-work", "task-u1-2").unwrap();
    start_attempt(&w, "task-u1-2");
    succeed_attempt(&w, "task-u1-2", HEAD);
    // A delayed result from the failed attempt arrives afterwards and is ignored.
    w.core
        .store
        .mark_crew_goal_attempt(
            &w.lead,
            "task-u1-1",
            "succeeded",
            Some(&format!("Verified HEAD {HEAD}")),
        )
        .unwrap();
    let after_delay = w.core.store.crew_goal(&w.lead).unwrap().unwrap();
    assert_eq!(after_delay.attempts.len(), 2);
    assert_eq!(after_delay.attempts[0].state, "failed");
    assert_eq!(after_delay.attempts[1].state, "succeeded");

    // Completion is refused, and the refusal names the step whose evidence is missing.
    let refused = w
        .core
        .store
        .control_crew_goal(&w.lead, &goal.id, "complete", Some("Everything is done."))
        .unwrap_err();
    assert!(
        matches!(refused, CoreError::CrewTaskBusy(ref message) if message.contains("Step u1-check still needs current passing evidence")),
        "{refused:?}"
    );
    assert_eq!(
        w.core.store.crew_goal(&w.lead).unwrap().unwrap().state,
        "active"
    );

    for (step, task) in [
        ("u1-check", "task-u1-check"),
        ("u1-review", "task-u1-review"),
    ] {
        claim_step(&w, &goal.id, step, task).unwrap();
        start_attempt(&w, task);
        succeed_attempt(&w, task, HEAD);
    }
    let completed = w
        .core
        .store
        .control_crew_goal(
            &w.lead,
            &goal.id,
            "complete",
            Some("Recovered once with current evidence."),
        )
        .unwrap();
    assert_eq!(completed.state, "completed");
    assert_eq!(
        completed
            .attempts
            .iter()
            .filter(|a| a.state == "failed")
            .count(),
        1,
        "the failed attempt stays in history"
    );
    assert_eq!(
        completed
            .attempts
            .iter()
            .filter(|a| a.state == "succeeded")
            .count(),
        3
    );
}

#[tokio::test]
async fn a_failed_turn_is_kept_before_a_single_passing_result() {
    let w = lighthouse(arc(|n, root| {
        if n == 0 {
            Turn::Silent
        } else {
            std::fs::write(root.join("src/lighthouse.txt"), "readiness\n").unwrap();
            Turn::Report(report("Recovered the interrupted checklist."))
        }
    }))
    .await;
    let (answer, error) = w
        .start(
            brief(json!({ "outcome": "Recover the interrupted checklist." })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let task = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&task, "passed").await;

    // The first turn never reported; it stays counted as one failed attempt, not erased.
    let run = w.core.store.crew_run(&task).unwrap().unwrap();
    assert_eq!(run.attempts, 2, "one failed turn then one passing turn");
    let prompts = w.sent_to(&w.worker(&task));
    assert_eq!(prompts.len(), 2, "the brief and one retry");
    assert!(
        prompts[1].contains("without calling crew_report"),
        "the retry carries the reason"
    );
    // One final result is written; a retry does not append a second passing result.
    let results = w.core.store.crew_results(&task).unwrap();
    let finals: Vec<_> = results.iter().filter(|r| r.r#final).collect();
    assert_eq!(finals.len(), 1);
    assert_eq!(finals[0].state, ResultState::Passed);
    assert_eq!(w.task(&task).state, "passed");
}

#[tokio::test]
async fn an_errored_worker_leaves_a_stopped_task_and_keeps_the_error_in_history() {
    let w = lighthouse(arc(|_, _| Turn::Crash)).await;
    let (answer, error) = w
        .start(
            brief(json!({ "outcome": "Finish U1's interrupted release check." })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let task = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&task, "stopped").await;

    // Worker outcome, task outcome and verification evidence stay separate readings.
    let worker = w.worker(&task);
    let worker_run = w.core.store.latest_run(&worker).unwrap().unwrap();
    assert_eq!(worker_run.state, RunState::Failed);
    assert_eq!(w.task(&task).state, "stopped");
    assert_eq!(w.task(&task).stop_reason.as_deref(), Some("engine_error"));
    let result = w.core.store.crew_results(&task).unwrap().pop().unwrap();
    assert_eq!(result.stop_reason, Some(StopReason::EngineError));
    assert_eq!(result.state, ResultState::Stopped);
    assert!(
        result
            .summary
            .contains("The worker's engine stopped with an error"),
        "{}",
        result.summary
    );
    // The worker's thread keeps its history and is not reported as a passing verification.
    assert!(
        !w.core
            .store
            .events_after(&worker, 0, 500)
            .unwrap()
            .is_empty()
    );
    assert_ne!(w.task(&task).state, "passed");
}
