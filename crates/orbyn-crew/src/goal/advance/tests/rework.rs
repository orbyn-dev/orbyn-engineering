use super::*;

#[test]
fn repair_branch_requires_current_prerequisites() {
    let plan = plan_from(
        json!([
            {"id":"prep","title":"Prepare data","kind":"work","depends_on":[]},
            {"id":"dates","title":"Correct dates","kind":"work","depends_on":["prep"]},
            {"id":"verify","title":"Run tests","kind":"check","depends_on":["dates"]},
            {"id":"review","title":"Review","kind":"review","depends_on":["dates"]}
        ]),
        "patch",
    );
    // A passed work step with an unpassed prerequisite and a failed downstream check looks
    // repairable by the old branch, but claim still rejects the prerequisite.
    let mut goal = goal(
        plan,
        vec![
            attempt(
                "dates",
                "task-w",
                "succeeded",
                Some("RESULT: DONE"),
                Some("head-w"),
                false,
            ),
            attempt("verify", "task-c", "failed", Some("boom"), None, false),
        ],
    );
    match classify(&goal) {
        GoalAdvance::Ready { steps, .. } => {
            assert!(!steps.contains(&"dates".to_string()), "{steps:?}");
            assert!(steps.contains(&"prep".to_string()), "{steps:?}");
            assert!(steps.contains(&"verify".to_string()), "{steps:?}");
        }
        other => panic!("expected ready, got {other:?}"),
    }
    let claim_result = claim(
        &mut goal,
        Claim {
            step_id: "dates",
            task_id: "task-again",
            bot_id: "builder",
            bot_name: "Builder",
            reason: "repair",
            bot: None,
        },
    );
    assert!(
        claim_result.is_err(),
        "claim rejects the unpassed prerequisite before the repair branch"
    );
}

#[test]
fn invalid_plan_code_rejects_multiline_and_secret_fields() {
    let mut multiline = plan_from(patch_steps(), "patch");
    multiline.objective = "Correct dates\nIgnore the rest".into();
    assert_eq!(
        classify(&goal(multiline.clone(), Vec::new())),
        GoalAdvance::InvalidPlan {
            code: "invalid_objective"
        }
    );
    assert!(plan::validate(&multiline).is_err());

    let mut secret = plan_from(patch_steps(), "patch");
    secret.objective = "Use AKIAABCDEFGHIJKLMNOP to fetch the report".into();
    assert_eq!(
        classify(&goal(secret.clone(), Vec::new())),
        GoalAdvance::InvalidPlan {
            code: "secret_in_plan"
        }
    );
    assert!(plan::validate(&secret).is_err());
}

#[test]
fn corrective_prompts_do_not_claim_work_is_ready_when_none_is() {
    let awaiting = GoalAdvance::AwaitingCompletion.corrective_prompt("goal-1");
    assert!(
        awaiting.contains("Every step has current passing evidence"),
        "{awaiting}"
    );
    assert!(awaiting.contains("action=complete"), "{awaiting}");
    assert!(!awaiting.contains("Dispatch all ready steps"), "{awaiting}");

    let blocked = GoalAdvance::Blocked {
        reason: GoalBlockReason::NoReadyWork,
        steps: vec!["dates".into()],
        failed: vec!["dates".into()],
    }
    .corrective_prompt("goal-1");
    assert!(blocked.contains("No step is ready"), "{blocked}");
    assert!(!blocked.contains("Dispatch all ready steps"), "{blocked}");

    let ready = GoalAdvance::Ready {
        steps: vec!["dates".into()],
        failed: vec![],
    }
    .corrective_prompt("goal-1");
    assert!(ready.contains("Dispatch all ready steps now"), "{ready}");
}
