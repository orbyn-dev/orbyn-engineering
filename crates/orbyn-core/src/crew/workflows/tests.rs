use orbyn_contracts::{
    CrewGoalPlan, CrewGoalStep, CrewWorkflowCheck, CrewWorkflowRole, CrewWorkflowStep,
    CrewWorkflowStepKind,
};

use super::*;

fn base_plan(delivery: &str) -> CrewGoalPlan {
    CrewGoalPlan {
        objective: "Correct CSV dates".into(),
        acceptance: "Midnight is respected".into(),
        delivery: delivery.into(),
        steps: Vec::new(),
    }
}

fn step(
    id: &str,
    kind: CrewWorkflowStepKind,
    role: CrewWorkflowRole,
    deps: &[&str],
) -> CrewWorkflowStep {
    CrewWorkflowStep {
        id: id.into(),
        label: format!("Step {id}"),
        kind,
        role,
        depends_on: deps.iter().map(|dep| (*dep).to_owned()).collect(),
        review: kind == CrewWorkflowStepKind::Review,
        review_kind: (kind == CrewWorkflowStepKind::Review).then(|| "independent".into()),
        check: (kind == CrewWorkflowStepKind::Check).then(|| CrewWorkflowCheck {
            kind: "project".into(),
            commands: vec!["cargo test".into()],
        }),
        prompt_template: Some(format!("For {{objective}}: {id}")),
    }
}

fn valid_steps() -> Vec<CrewWorkflowStep> {
    vec![
        step(
            "fix",
            CrewWorkflowStepKind::Work,
            CrewWorkflowRole::Builder,
            &[],
        ),
        step(
            "check",
            CrewWorkflowStepKind::Check,
            CrewWorkflowRole::Tester,
            &["fix"],
        ),
        step(
            "review",
            CrewWorkflowStepKind::Review,
            CrewWorkflowRole::Reviewer,
            &["fix", "check"],
        ),
    ]
}

#[test]
fn a_valid_template_passes_and_keeps_its_template_fields() {
    let steps = valid_steps();
    validate_workflow("Bug fix", &steps, &base_plan("patch")).unwrap();
    let workflow = CrewWorkflow {
        id: "wf-valid".into(),
        project_id: "p-1".into(),
        name: "Bug fix".into(),
        version: 1,
        revision: crew_workflow_revision("Bug fix", &steps),
        steps,
        created_at: "now".into(),
        updated_at: "now".into(),
    };
    let plan = plan_from_workflow(&workflow, &base_plan("patch"), None).unwrap();
    assert_eq!(plan.steps[0].role, Some(CrewWorkflowRole::Builder));
    assert!(!plan.steps[0].review);
    assert_eq!(plan.steps[1].role, Some(CrewWorkflowRole::Tester));
    assert_eq!(
        plan.steps[1]
            .check
            .as_ref()
            .map(|check| check.kind.as_str()),
        Some("project")
    );
    assert!(plan.steps[2].review);
    assert_eq!(plan.steps[2].review_kind.as_deref(), Some("independent"));
    assert_eq!(
        plan.steps[0].prompt_template.as_deref(),
        Some("For Correct CSV dates: fix")
    );
    let summarized = summary(workflow);
    assert_eq!(summarized.step_count, 3);
    assert_eq!(summarized.counts.work, 1);
    assert_eq!(summarized.counts.check, 1);
    assert_eq!(summarized.counts.review, 1);
    assert_eq!(summarized.counts.delivery, 0);
}

#[test]
fn invalid_templates_refuse_with_the_plan_and_template_voices() {
    // Name bounds.
    assert_eq!(
        validate_workflow("", &valid_steps(), &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Use a workflow name of 1–80 characters on one line."
    );
    assert!(validate_workflow(&"n".repeat(81), &valid_steps(), &base_plan("patch")).is_err());
    // Plan rules: missing review coverage, duplicate ids, unknown prerequisite.
    let mut no_review = valid_steps();
    no_review[2].kind = CrewWorkflowStepKind::Work;
    no_review[2].role = CrewWorkflowRole::Builder;
    no_review[2].review = false;
    no_review[2].review_kind = None;
    no_review[2].check = None;
    assert_eq!(
        validate_workflow("Bug fix", &no_review, &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Make check and review depend on the work in fix."
    );
    let mut duplicate = valid_steps();
    duplicate[1].id = "fix".into();
    assert_eq!(
        validate_workflow("Bug fix", &duplicate, &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Use unique step IDs of 1–48 letters, digits, hyphens or underscores."
    );
    let mut unknown_dep = valid_steps();
    unknown_dep[1].depends_on = vec!["missing".into()];
    assert_eq!(
        validate_workflow("Bug fix", &unknown_dep, &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Step check needs distinct, known prerequisites."
    );
    let two_steps = vec![valid_steps()[0].clone(), valid_steps()[1].clone()];
    assert_eq!(
        validate_workflow("Bug fix", &two_steps, &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Provide 3 to 24 steps including work, check and review."
    );
}

#[test]
fn role_review_check_prompt_and_secret_rules_are_strict() {
    let mut wrong_role = valid_steps();
    wrong_role[0].role = CrewWorkflowRole::Reviewer;
    assert_eq!(
        validate_workflow("Bug fix", &wrong_role, &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Keep Reviewer and Tester independent from work step fix."
    );
    let mut wrong_check_role = valid_steps();
    wrong_check_role[1].role = CrewWorkflowRole::Builder;
    assert_eq!(
        validate_workflow("Bug fix", &wrong_check_role, &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Assign check step check to a Tester."
    );
    let mut unflagged_review = valid_steps();
    unflagged_review[2].review = false;
    assert_eq!(
        validate_workflow("Bug fix", &unflagged_review, &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Mark exactly the review steps as independent review."
    );
    let mut stray_check = valid_steps();
    stray_check[0].check = Some(CrewWorkflowCheck {
        kind: "project".into(),
        commands: Vec::new(),
    });
    assert_eq!(
        validate_workflow("Bug fix", &stray_check, &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Check definitions belong only on check steps."
    );
    let mut bad_check = valid_steps();
    bad_check[1].check = Some(CrewWorkflowCheck {
        kind: "command".into(),
        commands: vec!["  ".into()],
    });
    assert_eq!(
        validate_workflow("Bug fix", &bad_check, &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Command check definitions list 1 to 24 non-empty commands."
    );
    let mut long_prompt = valid_steps();
    long_prompt[0].prompt_template = Some("p".repeat(2001));
    assert_eq!(
        validate_workflow("Bug fix", &long_prompt, &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Use a prompt template of up to 2000 characters for step fix."
    );
    let mut secret_name = valid_steps();
    secret_name[0].prompt_template = Some(format!("token ghp_{}", "b2".repeat(20)));
    assert_eq!(
        validate_workflow("Bug fix", &secret_name, &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Remove secrets from workflow fields before saving."
    );
    let mut secret = valid_steps();
    secret[0].label = format!("token ghp_{}", "b2".repeat(20));
    assert_eq!(
        validate_workflow("Bug fix", &secret, &base_plan("patch"))
            .unwrap_err()
            .public_message(),
        "Remove secrets from workflow fields before saving."
    );
}

#[test]
fn a_pr_plan_needs_its_delivery_step_and_delivery_is_the_lead() {
    let mut pr = valid_steps();
    pr.push(step(
        "deliver",
        CrewWorkflowStepKind::Delivery,
        CrewWorkflowRole::Lead,
        &["fix", "check", "review"],
    ));
    validate_workflow("Release", &pr, &base_plan("pr")).unwrap();
    let mut bot_delivery = pr.clone();
    bot_delivery[3].role = CrewWorkflowRole::Builder;
    assert_eq!(
        validate_workflow("Release", &bot_delivery, &base_plan("pr"))
            .unwrap_err()
            .public_message(),
        "Only the lead owns a delivery step."
    );
    let mut no_delivery = valid_steps();
    no_delivery[0].depends_on = Vec::new();
    assert_eq!(
        validate_workflow("Release", &no_delivery, &base_plan("pr"))
            .unwrap_err()
            .public_message(),
        "Use one final delivery step for a PR or merge, and none for a local patch."
    );
}

#[test]
fn prompt_substitution_keeps_plain_text_and_fills_only_the_placeholder() {
    let steps = valid_steps();
    let mut workflow = CrewWorkflow {
        id: "wf-1".into(),
        project_id: "p-1".into(),
        name: "Bug fix".into(),
        version: 1,
        revision: crew_workflow_revision("Bug fix", &steps),
        steps,
        created_at: "now".into(),
        updated_at: "now".into(),
    };
    workflow.steps[1].prompt_template = Some("Verify plain text only.".into());
    let plan = plan_from_workflow(&workflow, &base_plan("patch"), Some("the CSV export")).unwrap();
    assert_eq!(plan.objective, "Correct CSV dates");
    assert_eq!(
        plan.steps[0].prompt_template.as_deref(),
        Some("For the CSV export: fix")
    );
    assert_eq!(
        plan.steps[1].prompt_template.as_deref(),
        Some("Verify plain text only.")
    );
    assert_eq!(plan.steps[2].role, Some(CrewWorkflowRole::Reviewer));
    assert_eq!(plan.steps[2].review_kind.as_deref(), Some("independent"));
    assert_eq!(
        plan.steps[1].check.as_ref().unwrap().commands,
        vec!["cargo test"]
    );
    // Without an override, the goal request's objective substitutes.
    let plain = plan_from_workflow(&workflow, &base_plan("patch"), None).unwrap();
    assert_eq!(
        plain.steps[0].prompt_template.as_deref(),
        Some("For Correct CSV dates: fix")
    );
    // An invalid template row is still refused when planning.
    let mut bad = workflow.clone();
    bad.steps[0].role = CrewWorkflowRole::Reviewer;
    assert!(
        plan_from_workflow(&bad, &base_plan("patch"), None)
            .unwrap_err()
            .public_message()
            .contains("Keep Reviewer and Tester independent from work step fix.")
    );
}

#[test]
fn goal_plan_to_template_derives_roles_checks_and_objective_placeholders() {
    let goal = CrewGoal {
        id: "g-1".into(),
        plan: CrewGoalPlan {
            objective: "Correct CSV dates".into(),
            acceptance: "Midnight is respected".into(),
            delivery: "patch".into(),
            steps: vec![
                CrewGoalStep {
                    id: "fix".into(),
                    title: "Fix dates".into(),
                    kind: "work".into(),
                    depends_on: Vec::new(),
                    prompt_template: Some("Fix Correct CSV dates carefully.".into()),
                    ..Default::default()
                },
                CrewGoalStep {
                    id: "check".into(),
                    title: "Run tests".into(),
                    kind: "check".into(),
                    depends_on: vec!["fix".into()],
                    ..Default::default()
                },
                CrewGoalStep {
                    id: "review".into(),
                    title: "Review diff".into(),
                    kind: "review".into(),
                    depends_on: vec!["fix".into(), "check".into()],
                    ..Default::default()
                },
            ],
        },
        baseline_head: "abc".into(),
        baseline_branch: None,
        origin: None,
        checks: vec!["cargo test".into()],
        state: "active".into(),
        attempts: Vec::new(),
        created_at: "now".into(),
        updated_at: "now".into(),
        summary: None,
    };
    let workflow = workflow_from_goal(&goal, None, "Bug fix", true).unwrap();
    assert_eq!(workflow.steps[0].role, CrewWorkflowRole::Builder);
    assert_eq!(
        workflow.steps[0].prompt_template.as_deref(),
        Some("Fix {objective} carefully.")
    );
    assert_eq!(workflow.steps[1].role, CrewWorkflowRole::Tester);
    assert_eq!(
        workflow.steps[1].check.as_ref().unwrap().commands,
        vec!["cargo test"]
    );
    assert_eq!(workflow.steps[2].role, CrewWorkflowRole::Reviewer);
    assert!(workflow.steps[2].review);
    let no_prompts = workflow_from_goal(&goal, None, "Bug fix", false).unwrap();
    assert!(
        no_prompts
            .steps
            .iter()
            .all(|step| step.prompt_template.is_none())
    );
}
