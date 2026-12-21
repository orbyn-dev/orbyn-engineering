use orbyn_contracts::{CrewGoal, CrewGoalAttempt, CrewGoalPlan};
use serde_json::{Value, json};

use super::*;
use crate::goal::{Claim, claim, control, plan};

mod rework;

fn patch_steps() -> Value {
    json!([
        {"id":"dates","title":"Correct dates","kind":"work","depends_on":[]},
        {"id":"verify","title":"Run tests","kind":"check","depends_on":["dates"]},
        {"id":"review","title":"Review","kind":"review","depends_on":["dates"]}
    ])
}

fn pr_steps() -> Value {
    json!([
        {"id":"dates","title":"Correct dates","kind":"work","depends_on":[]},
        {"id":"verify","title":"Run tests","kind":"check","depends_on":["dates"]},
        {"id":"review","title":"Review","kind":"review","depends_on":["dates"]},
        {"id":"deliver","title":"Open PR","kind":"delivery","depends_on":["dates","verify","review"]}
    ])
}

fn plan_from(steps: Value, delivery: &str) -> CrewGoalPlan {
    serde_json::from_value(json!({
        "objective": "Correct dates",
        "acceptance": "Midnight is respected",
        "delivery": delivery,
        "steps": steps
    }))
    .unwrap()
}

fn goal(plan: CrewGoalPlan, attempts: Vec<CrewGoalAttempt>) -> CrewGoal {
    CrewGoal {
        id: "goal-1".into(),
        plan,
        baseline_head: "base-head".into(),
        baseline_branch: Some("lead".into()),
        checks: vec!["true".into()],
        origin: None,
        state: "active".into(),
        attempts,
        created_at: "2026-12-18T00:00:00Z".into(),
        updated_at: "2026-12-18T00:00:00Z".into(),
        summary: None,
    }
}

fn attempt(
    step: &str,
    task: &str,
    state: &str,
    evidence: Option<&str>,
    writer: Option<&str>,
    superseded: bool,
) -> CrewGoalAttempt {
    CrewGoalAttempt {
        task_id: task.into(),
        step_id: step.into(),
        attempt_number: None,
        bot_id: if step == "deliver" {
            "chief".into()
        } else {
            "builder".into()
        },
        bot_name: "Builder".into(),
        reason: "reason".into(),
        wait_reason: None,
        provider: Some("codex".into()),
        model: Some("model".into()),
        effort: None,
        state: state.into(),
        queued_at: "2026-12-18T00:00:00Z".into(),
        started_at: (!matches!(state, "queued")).then(|| "2026-12-18T00:01:00Z".into()),
        ended_at: matches!(state, "succeeded" | "failed" | "cancelled" | "interrupted")
            .then(|| "2026-12-18T00:02:00Z".into()),
        evidence: evidence.map(str::to_owned),
        writer_head: writer.map(str::to_owned),
        superseded_at: superseded.then(|| "2026-12-18T00:03:00Z".into()),
    }
}

fn passed_work(task: &str) -> CrewGoalAttempt {
    attempt(
        "dates",
        task,
        "succeeded",
        Some("RESULT: DONE"),
        Some("head-w"),
        false,
    )
}

fn passed_gate(step: &str, task: &str) -> CrewGoalAttempt {
    attempt(
        step,
        task,
        "succeeded",
        Some("Verified HEAD base-head\nok"),
        Some("head-w"),
        false,
    )
}

#[test]
fn ready_goal_lists_claimable_steps_and_failed_attempts() {
    let ready = classify(&goal(plan_from(patch_steps(), "patch"), Vec::new()));
    assert_eq!(
        ready,
        GoalAdvance::Ready {
            steps: vec!["dates".into()],
            failed: vec![]
        }
    );
    assert_eq!(ready.code(), "ready");

    let failed = classify(&goal(
        plan_from(patch_steps(), "patch"),
        vec![attempt(
            "dates",
            "task-f",
            "failed",
            Some("boom"),
            None,
            false,
        )],
    ));
    assert_eq!(
        failed,
        GoalAdvance::Ready {
            steps: vec!["dates".into()],
            failed: vec!["dates".into()]
        }
    );
    assert!(failed.detail().contains("advance=ready; ready=[dates]"));
    assert!(failed.detail().contains("failed=[dates]"));

    let after_work = classify(&goal(
        plan_from(patch_steps(), "patch"),
        vec![passed_work("task-w")],
    ));
    assert_eq!(
        after_work,
        GoalAdvance::Ready {
            steps: vec!["verify".into(), "review".into()],
            failed: vec![]
        }
    );
}

#[test]
fn progress_key_ignores_attempt_count_failures_and_clocks_but_tracks_passes() {
    let base_plan = plan_from(patch_steps(), "patch");
    let empty = goal(base_plan.clone(), Vec::new());
    let one_failure = goal(
        base_plan.clone(),
        vec![attempt(
            "dates",
            "task-1",
            "failed",
            Some("boom"),
            None,
            false,
        )],
    );
    let two_failures = goal(
        base_plan.clone(),
        vec![
            attempt("dates", "task-1", "failed", Some("boom"), None, false),
            attempt("dates", "task-2", "failed", Some("boom"), None, false),
        ],
    );
    let mut later_clock = goal(base_plan.clone(), Vec::new());
    later_clock.updated_at = "2026-12-19T12:00:00Z".into();
    assert_eq!(progress_key(&empty), progress_key(&one_failure));
    assert_eq!(progress_key(&empty), progress_key(&two_failures));
    assert_eq!(progress_key(&empty), progress_key(&later_clock));

    let passed = goal(base_plan.clone(), vec![passed_work("task-1")]);
    assert_ne!(progress_key(&empty), progress_key(&passed));

    let passed_same_pass_new_attempt = goal(
        base_plan.clone(),
        vec![passed_work("task-1"), passed_work("task-2")],
    );
    assert_eq!(
        progress_key(&passed),
        progress_key(&passed_same_pass_new_attempt),
        "a redundant attempt without new evidence must not re-arm the corrective turn"
    );

    let passed_new_evidence = goal(
        base_plan.clone(),
        vec![attempt(
            "dates",
            "task-1",
            "succeeded",
            Some("RESULT: DONE\nmore"),
            Some("head-w2"),
            false,
        )],
    );
    assert_ne!(progress_key(&passed), progress_key(&passed_new_evidence));

    let superseded = goal(
        base_plan,
        vec![attempt(
            "dates",
            "task-1",
            "succeeded",
            Some("RESULT: DONE"),
            Some("head-w"),
            true,
        )],
    );
    assert_ne!(progress_key(&passed), progress_key(&superseded));
}

#[test]
fn invalid_plan_codes_reject_circular_and_unknown_dependencies() {
    let cycle = plan_from(
        json!([
            {"id":"dates","title":"Work","kind":"work","depends_on":["review"]},
            {"id":"verify","title":"Check","kind":"check","depends_on":["dates"]},
            {"id":"review","title":"Review","kind":"review","depends_on":["verify"]}
        ]),
        "patch",
    );
    assert_eq!(
        classify(&goal(cycle.clone(), Vec::new())),
        GoalAdvance::InvalidPlan {
            code: "circular_dependency"
        }
    );
    assert!(plan::validate(&cycle).is_err());
    assert!(
        goal(cycle, Vec::new())
            .plan
            .steps
            .iter()
            .all(|s| s.kind != "delivery")
    );

    let unknown = plan_from(
        json!([
            {"id":"dates","title":"Work","kind":"work","depends_on":["missing"]},
            {"id":"verify","title":"Check","kind":"check","depends_on":["dates"]},
            {"id":"review","title":"Review","kind":"review","depends_on":["dates"]}
        ]),
        "patch",
    );
    assert_eq!(
        classify(&goal(unknown.clone(), Vec::new())),
        GoalAdvance::InvalidPlan {
            code: "unknown_dependency"
        }
    );
    assert!(plan::validate(&unknown).is_err());

    let duplicate = plan_from(
        json!([
            {"id":"dates","title":"Work","kind":"work","depends_on":["verify","verify"]},
            {"id":"verify","title":"Check","kind":"check","depends_on":["dates"]},
            {"id":"review","title":"Review","kind":"review","depends_on":["dates"]}
        ]),
        "patch",
    );
    assert_eq!(
        classify(&goal(duplicate, Vec::new())),
        GoalAdvance::InvalidPlan {
            code: "duplicate_dependency"
        }
    );
}

#[test]
fn stale_prerequisite_is_rejected_for_claim_and_is_not_a_valid_wait() {
    let plan = plan_from(patch_steps(), "patch");
    let stale = goal(
        plan.clone(),
        vec![
            attempt(
                "dates",
                "task-w",
                "succeeded",
                Some("RESULT: DONE"),
                Some("head-w"),
                true,
            ),
            attempt("verify", "task-v", "running", Some("working"), None, false),
        ],
    );
    let advance = classify(&stale);
    assert_eq!(
        advance,
        GoalAdvance::Blocked {
            reason: GoalBlockReason::StaleWait,
            steps: vec!["verify".into()],
            failed: vec![]
        }
    );
    let reason = advance.terminal_blocker(true).expect("stale wait blocker");
    assert!(reason.contains("stale wait"));
    assert!(reason.contains("advance=blocked; reason=stale_wait; steps=[verify]"));

    let mut no_live = goal(
        plan,
        vec![attempt(
            "dates",
            "task-w",
            "succeeded",
            Some("RESULT: DONE"),
            Some("head-w"),
            true,
        )],
    );
    let advance = classify(&no_live);
    assert_eq!(
        advance,
        GoalAdvance::Ready {
            steps: vec!["dates".into()],
            failed: vec![]
        },
        "only the prerequisite is retryable; the dependent is not ready on a stale pass"
    );
    let claim_result = claim(
        &mut no_live,
        Claim {
            step_id: "verify",
            task_id: "task-v",
            bot_id: "qa",
            bot_name: "QA",
            reason: "run checks",
            bot: None,
        },
    );
    assert!(
        claim_result.is_err(),
        "claim must reject a stale prerequisite"
    );
}

#[test]
fn live_attempts_are_valid_waits_only_with_current_prerequisites_and_ci_has_its_own_code() {
    let plan = plan_from(patch_steps(), "patch");
    let valid = goal(
        plan.clone(),
        vec![
            passed_work("task-w"),
            attempt("verify", "task-v", "running", Some("working"), None, false),
        ],
    );
    assert_eq!(
        classify(&valid),
        GoalAdvance::Waiting {
            steps: vec!["verify".into()]
        }
    );
    assert!(classify(&valid).terminal_blocker(true).is_none());

    let queued = goal(
        plan.clone(),
        vec![
            passed_work("task-w"),
            attempt("verify", "task-v", "queued", None, None, false),
        ],
    );
    assert_eq!(
        classify(&queued),
        GoalAdvance::Waiting {
            steps: vec!["verify".into()]
        }
    );

    let delivery_plan = plan_from(pr_steps(), "pr");
    let mut delivery_goal = goal(
        delivery_plan.clone(),
        vec![
            passed_work("task-w"),
            passed_gate("verify", "task-c"),
            passed_gate("review", "task-r"),
            attempt(
                "deliver",
                "task-d",
                "running",
                Some("Waiting for CI digest run-1\nPending"),
                None,
                false,
            ),
        ],
    );
    let advance = classify(&delivery_goal);
    assert_eq!(
        advance,
        GoalAdvance::DeliveryWaiting {
            step: "deliver".into(),
            task: "task-d".into()
        }
    );
    assert!(advance.terminal_blocker(true).is_none());
    assert!(
        advance
            .terminal_blocker(false)
            .unwrap()
            .contains("missing_wake_condition")
    );

    delivery_goal.attempts[1].superseded_at = Some("2026-12-18T00:03:00Z".into());
    assert_eq!(
        classify(&delivery_goal),
        GoalAdvance::Blocked {
            reason: GoalBlockReason::StaleWait,
            steps: vec!["deliver".into()],
            failed: vec![]
        },
        "a CI wait whose prerequisite pass is stale is rejected"
    );
}

#[test]
fn awaiting_completion_exhausted_and_inactive_are_closed_states() {
    let plan = plan_from(patch_steps(), "patch");
    let all_passed = goal(
        plan.clone(),
        vec![
            passed_work("task-w"),
            passed_gate("verify", "task-c"),
            passed_gate("review", "task-r"),
        ],
    );
    assert_eq!(classify(&all_passed), GoalAdvance::AwaitingCompletion);
    assert!(classify(&all_passed).terminal_blocker(true).is_none());

    let exhausted = goal(
        plan.clone(),
        vec![
            attempt("dates", "task-1", "failed", Some("a"), None, false),
            attempt("dates", "task-2", "failed", Some("b"), None, false),
            attempt("dates", "task-3", "failed", Some("c"), None, false),
        ],
    );
    let advance = classify(&exhausted);
    assert_eq!(
        advance,
        GoalAdvance::Exhausted {
            failed: vec!["dates".into()]
        }
    );
    assert!(
        advance
            .terminal_blocker(true)
            .unwrap()
            .contains("advance=exhausted")
    );

    let mut paused = goal(plan.clone(), Vec::new());
    paused.state = "paused".into();
    assert_eq!(classify(&paused), GoalAdvance::Inactive);
    let mut completed = goal(plan, Vec::new());
    completed.state = "completed".into();
    assert_eq!(classify(&completed), GoalAdvance::Inactive);
    assert!(classify(&completed).terminal_blocker(true).is_none());
}

#[test]
fn blocker_pause_and_reminder_name_closed_codes_and_bound_ids() {
    let ready = GoalAdvance::Ready {
        steps: vec!["dates".into(), "verify".into()],
        failed: vec!["review".into()],
    };
    let prompt = ready.corrective_prompt("goal-1");
    assert!(prompt.starts_with("<crew-goal-wake id=\"goal-1\"/>"));
    assert!(prompt.contains("advance=ready; ready=[dates,verify]; failed=[review]"));
    assert!(prompt.contains("action=ask"));
    assert!(prompt.contains("text-only reply does not complete or advance the goal"));
    let pause = ready.corrective_pause_reason();
    assert!(pause.contains("after one corrective planning turn"));
    assert!(pause.contains("no_progress_after_corrective_turn"));
    assert!(pause.contains("advance=ready"));
    assert!(ready.terminal_blocker(true).is_none());

    let awaiting = GoalAdvance::AwaitingCompletion;
    assert!(
        awaiting
            .corrective_prompt("goal-1")
            .contains("advance=awaiting_completion")
    );

    let invalid = GoalAdvance::InvalidPlan {
        code: "circular_dependency",
    };
    let reason = invalid.terminal_blocker(true).unwrap();
    assert!(reason.contains("code=circular_dependency"));
    assert!(reason.contains("no task was fabricated"));

    let no_ready = GoalAdvance::Blocked {
        reason: GoalBlockReason::NoReadyWork,
        steps: vec!["dates".into()],
        failed: vec![],
    };
    assert!(no_ready.detail().contains("reason=no_ready_work"));

    let many = GoalAdvance::Ready {
        steps: (0..12).map(|n| format!("step-{n}")).collect(),
        failed: (0..10).map(|n| format!("fail-{n}")).collect(),
    };
    let detail = many.detail();
    assert!(detail.contains("step-7"));
    assert!(detail.contains("(+4 more)"));
    assert!(detail.contains("fail-7"));
    assert!(!detail.contains("step-8"));
    assert!(detail.len() < 500);
}

#[test]
fn unmet_goal_cannot_complete_from_a_text_summary_but_normal_completion_still_works() {
    let mut unmet = goal(plan_from(patch_steps(), "patch"), Vec::new());
    let err = control(&mut unmet, "complete", Some("done")).unwrap_err();
    assert!(
        err.to_string()
            .contains("still needs current passing evidence")
    );
    assert_eq!(unmet.state, "active");

    let mut ready = goal(
        plan_from(patch_steps(), "patch"),
        vec![
            passed_work("task-w"),
            passed_gate("verify", "task-c"),
            passed_gate("review", "task-r"),
        ],
    );
    control(&mut ready, "complete", Some("Verified externally.")).unwrap();
    assert_eq!(ready.state, "completed");
}
