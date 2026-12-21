use std::path::Path;

use orbyn_contracts::{ActionKind, CrewBotConfig, CrewBotRole, CrewGoal, CrewGoalPlan};
use serde_json::json;

use crate::autopilot::hard::Scene;
use crate::goal::advance::{GoalAdvance, classify};
use crate::goal::policy::{
    RoleToolPolicy, StepPolicyContext, StepPolicyDecision, StepRiskTier, ToolPolicyDecision,
    evaluate_role_tool_action, evaluate_step_policy, review_requirement, verify_independent_review,
};
use crate::goal::{
    Claim, MAX_REPAIR_ATTEMPTS, claim, invalidate_candidate_revision, mark, new, repair_attempts,
};

fn new_delivery_goal() -> CrewGoal {
    let plan: CrewGoalPlan = serde_json::from_value(json!({
        "objective": "Ship bounded repair and independent review",
        "acceptance": "All checks and independent review pass",
        "delivery": "pr",
        "steps": [
            {"id": "work-1", "title": "Implement feature", "kind": "work", "depends_on": []},
            {"id": "check-1", "title": "Run checks", "kind": "check", "depends_on": ["work-1"]},
            {"id": "review-1", "title": "Independent review", "kind": "review", "depends_on": ["work-1"]},
            {"id": "deliver-1", "title": "Open PR", "kind": "delivery", "depends_on": ["work-1", "check-1", "review-1"]}
        ]
    }))
    .unwrap();
    new(plan, Some("github.com/org/repo#main".into())).unwrap()
}

fn bot(id: &str, role: CrewBotRole, provider: &str, model: &str) -> CrewBotConfig {
    CrewBotConfig {
        id: id.into(),
        name: id.into(),
        role,
        provider: provider.into(),
        model: model.into(),
        enabled: true,
        ..CrewBotConfig::default()
    }
}

fn run(g: &mut CrewGoal, step: &str, task: &str, b: &CrewBotConfig, state: &str, ev: &str) {
    let c = Claim {
        step_id: step,
        task_id: task,
        bot_id: &b.id,
        bot_name: &b.name,
        reason: "step",
        bot: Some(b),
    };
    claim(g, c).unwrap();
    mark(g, task, "running", None).unwrap();
    mark(g, task, state, Some(ev)).unwrap();
}

#[test]
fn bounded_repair_allows_three_fixes_and_exhausts_on_fourth() {
    assert_eq!(MAX_REPAIR_ATTEMPTS, 3);
    let mut g = new_delivery_goal();
    let builder = bot("builder-1", CrewBotRole::default(), "codex", "gpt-5.4");
    let tester = bot("tester-1", CrewBotRole::Tester, "codex", "gpt-5.4");
    let reviewer = bot("reviewer-1", CrewBotRole::Reviewer, "codex", "gpt-5.4");

    run(&mut g, "work-1", "w-0", &builder, "succeeded", "DONE");
    assert_eq!(repair_attempts(&g, "work-1"), 0);

    // Fix #1 and #2 triggered by check failures; Fix #3 triggered by review failure.
    for (i, (gate, b)) in [
        ("check-1", &tester),
        ("check-1", &tester),
        ("review-1", &reviewer),
    ]
    .into_iter()
    .enumerate()
    {
        let n = i + 1;
        run(&mut g, gate, &format!("f-{n}"), b, "failed", "fail");
        run(
            &mut g,
            "work-1",
            &format!("w-{n}"),
            &builder,
            "succeeded",
            "DONE",
        );
        assert_eq!(repair_attempts(&g, "work-1"), n);
    }
    assert_eq!(g.state, "active");

    // Failing review after fix #3 exhausts the repair budget.
    run(&mut g, "review-1", "r-2", &reviewer, "failed", "still bad");
    assert_eq!(g.state, "exhausted");
    assert!(matches!(classify(&g), GoalAdvance::Exhausted { .. }));

    // Even if forced active, a 4th repair claim is refused and classify reports Exhausted.
    g.state = "active".into();
    assert!(matches!(classify(&g), GoalAdvance::Exhausted { .. }));
    let err = claim(
        &mut g,
        Claim {
            step_id: "work-1",
            task_id: "w-4",
            bot_id: &builder.id,
            bot_name: &builder.name,
            reason: "4th repair",
            bot: Some(&builder),
        },
    )
    .unwrap_err();
    assert!(err.public_message().contains("repair attempts"));
}

#[test]
fn author_exclusion_rejects_self_review_at_claim_and_policy() {
    let mut g = new_delivery_goal();
    let author = bot("bot-author", CrewBotRole::default(), "codex", "gpt-5.4");
    let reviewer = bot("bot-reviewer", CrewBotRole::Reviewer, "codex", "gpt-5.4");
    run(&mut g, "work-1", "w-1", &author, "succeeded", "DONE");

    let err = claim(
        &mut g,
        Claim {
            step_id: "review-1",
            task_id: "r-self",
            bot_id: &author.id,
            bot_name: &author.name,
            reason: "self review",
            bot: Some(&author),
        },
    )
    .unwrap_err();
    assert!(err.public_message().contains("independent"));
    assert!(verify_independent_review(&g, "review-1", &author.id).is_err());
    assert!(verify_independent_review(&g, "review-1", &reviewer.id).is_ok());

    let roster = [author.clone(), reviewer.clone()];
    let policy = RoleToolPolicy::read_only_reviewer();
    let eval = |b: &CrewBotConfig| {
        evaluate_step_policy(&StepPolicyContext {
            goal: &g,
            step_id: "review-1",
            risk_tier: StepRiskTier::Standard,
            bot: b,
            available_bots: &roster,
            role_policy: &policy,
        })
    };
    assert!(matches!(
        eval(&author),
        StepPolicyDecision::Deny {
            code: "author_cannot_review",
            ..
        }
    ));
    assert_eq!(
        eval(&reviewer),
        StepPolicyDecision::Allow {
            review: Some(review_requirement(StepRiskTier::Standard))
        }
    );
}

#[test]
fn absent_independent_reviewer_escalates_and_high_risk_prefers_distinct_model() {
    let mut g = new_delivery_goal();
    let author = bot("bot-a", CrewBotRole::Reviewer, "codex", "gpt-5.4");
    run(&mut g, "work-1", "w-1", &author, "succeeded", "DONE");

    let policy = RoleToolPolicy::read_only_reviewer();
    let escalated_empty = evaluate_step_policy(&StepPolicyContext {
        goal: &g,
        step_id: "review-1",
        risk_tier: StepRiskTier::Standard,
        bot: &author,
        available_bots: &[],
        role_policy: &policy,
    });
    assert!(matches!(
        escalated_empty,
        StepPolicyDecision::Escalate {
            code: "no_independent_reviewer",
            ..
        }
    ));
    let only_author = [author.clone()];
    let escalated = evaluate_step_policy(&StepPolicyContext {
        goal: &g,
        step_id: "review-1",
        risk_tier: StepRiskTier::High,
        bot: &author,
        available_bots: &only_author,
        role_policy: &policy,
    });
    assert!(matches!(
        escalated,
        StepPolicyDecision::Escalate {
            code: "no_independent_reviewer",
            ..
        }
    ));

    let same_rev = bot("rev-same", CrewBotRole::Reviewer, "codex", "gpt-5.4");
    let diff_rev = bot(
        "rev-diff",
        CrewBotRole::Reviewer,
        "claude",
        "claude-opus-4-6",
    );
    let roster = [author, same_rev.clone(), diff_rev.clone()];
    let eval = |b: &CrewBotConfig| {
        evaluate_step_policy(&StepPolicyContext {
            goal: &g,
            step_id: "review-1",
            risk_tier: StepRiskTier::High,
            bot: b,
            available_bots: &roster,
            role_policy: &policy,
        })
    };
    assert!(matches!(
        eval(&same_rev),
        StepPolicyDecision::Deny {
            code: "distinct_model_reviewer_available",
            ..
        }
    ));
    assert_eq!(
        eval(&diff_rev),
        StepPolicyDecision::Allow {
            review: Some(review_requirement(StepRiskTier::High))
        }
    );
}

#[test]
fn candidate_revision_change_after_review_resets_review_and_blocks_delivery() {
    let mut g = new_delivery_goal();
    let builder = bot("builder-1", CrewBotRole::default(), "codex", "gpt-5.4");
    let tester = bot("tester-1", CrewBotRole::Tester, "codex", "gpt-5.4");
    let reviewer = bot("reviewer-1", CrewBotRole::Reviewer, "codex", "gpt-5.4");
    let chief = bot("chief", CrewBotRole::default(), "codex", "gpt-5.4");

    let (rev1, rev2) = ("a".repeat(40), "b".repeat(40));
    run(&mut g, "work-1", "w-1", &builder, "succeeded", "DONE");
    run(
        &mut g,
        "check-1",
        "c-1",
        &tester,
        "succeeded",
        &format!("Verified HEAD {rev1}\nPASS"),
    );
    run(
        &mut g,
        "review-1",
        "r-1",
        &reviewer,
        "succeeded",
        &format!("Verified HEAD {rev1}\nAPPROVE"),
    );
    assert_eq!(
        classify(&g),
        GoalAdvance::Ready {
            steps: vec!["deliver-1".into()],
            failed: vec![]
        }
    );

    // Candidate revision changes to rev2 -> review and check gates are reset; delivery is blocked.
    assert!(invalidate_candidate_revision(&mut g, "work-1", &rev2).unwrap());
    let err = claim(
        &mut g,
        Claim {
            step_id: "deliver-1",
            task_id: "d-1",
            bot_id: &chief.id,
            bot_name: &chief.name,
            reason: "deliver stale",
            bot: Some(&chief),
        },
    )
    .unwrap_err();
    assert!(err.public_message().contains("prerequisite"));
    assert_eq!(
        classify(&g),
        GoalAdvance::Ready {
            steps: vec!["check-1".into(), "review-1".into()],
            failed: vec![]
        }
    );

    // Re-verifying and re-reviewing on rev2 unblocks delivery.
    run(
        &mut g,
        "check-1",
        "c-2",
        &tester,
        "succeeded",
        &format!("Verified HEAD {rev2}\nPASS"),
    );
    run(
        &mut g,
        "review-1",
        "r-2",
        &reviewer,
        "succeeded",
        &format!("Verified HEAD {rev2}\nAPPROVE"),
    );
    assert_eq!(
        classify(&g),
        GoalAdvance::Ready {
            steps: vec!["deliver-1".into()],
            failed: vec![]
        }
    );
}

#[test]
fn read_only_tester_tool_policy_model_allowlist_and_hard_protection_precedence() {
    let scene = Scene {
        worktree: Path::new("/tmp/repo"),
        protected: &[],
        allowed_hosts: &[],
        data_dir: None,
        branch: Some("main"),
        default_branch: Some("main"),
    };
    let policy = RoleToolPolicy {
        read_only: true,
        allowed_check_commands: vec![
            "cargo test -p orbyn-crew".into(),
            "git push --force origin main".into(), // Hard N5 must still win!
        ],
        allowed_tools: vec![],
        permitted_models: vec!["codex:gpt-5.4".into()],
        max_repair_attempts: None,
    };
    let eval = |kind: ActionKind, target: &str| {
        evaluate_role_tool_action("check", &policy, kind, target, &[], &scene, |_, _, _| false)
    };

    assert_eq!(
        eval(ActionKind::Command, "cargo test -p orbyn-crew"),
        ToolPolicyDecision::Allow
    );
    assert_eq!(
        eval(
            ActionKind::Command,
            "/bin/zsh -lc 'cargo test -p orbyn-crew'"
        ),
        ToolPolicyDecision::Allow
    );
    assert!(matches!(
        eval(ActionKind::Command, "cargo test --all"),
        ToolPolicyDecision::DenyRole {
            code: "check_command_not_allowed",
            ..
        }
    ));
    assert!(matches!(
        eval(ActionKind::FileChange, "src/lib.rs"),
        ToolPolicyDecision::DenyRole {
            code: "read_only_role_action_denied",
            ..
        }
    ));
    assert_eq!(
        eval(ActionKind::Tool, "read_file"),
        ToolPolicyDecision::Allow
    );
    for sem_tool in ["sem_diff", "mcp__orbyn_engineering__sem_find"] {
        assert_eq!(eval(ActionKind::Tool, sem_tool), ToolPolicyDecision::Allow);
    }
    for tool in [
        "write_file",
        "edit_file",
        "apply_patch",
        "deliver",
        "MultiEdit",
        "str_replace_editor",
        "notebook_edit",
        "file_change",
    ] {
        assert!(matches!(
            eval(ActionKind::Tool, tool),
            ToolPolicyDecision::DenyRole {
                code: "read_only_tool_denied",
                ..
            }
        ));
    }
    assert!(matches!(
        eval(ActionKind::Command, "git push --force origin main"),
        ToolPolicyDecision::DenyHard(r) if r.id == "N5"
    ));

    let g = new_delivery_goal();
    let ok_bot = bot("t-1", CrewBotRole::Tester, "codex", "gpt-5.4");
    let bad_bot = bot("t-2", CrewBotRole::Tester, "claude", "claude-haiku-4-5");
    let step_eval = |b: &CrewBotConfig| {
        evaluate_step_policy(&StepPolicyContext {
            goal: &g,
            step_id: "check-1",
            risk_tier: StepRiskTier::Standard,
            bot: b,
            available_bots: &[],
            role_policy: &policy,
        })
    };
    assert!(matches!(
        step_eval(&ok_bot),
        StepPolicyDecision::Allow { .. }
    ));
    assert!(matches!(
        step_eval(&bad_bot),
        StepPolicyDecision::Deny {
            code: "model_not_permitted",
            ..
        }
    ));

    // Some(0) forbids even the first repair reopen.
    let mut g_zero = new_delivery_goal();
    let builder = bot("b-0", CrewBotRole::default(), "codex", "gpt-5.4");
    let tester = bot("t-0", CrewBotRole::Tester, "codex", "gpt-5.4");
    run(&mut g_zero, "work-1", "w-0", &builder, "succeeded", "DONE");
    run(&mut g_zero, "check-1", "c-0", &tester, "failed", "boom");
    let zero_policy = RoleToolPolicy {
        max_repair_attempts: Some(0),
        ..RoleToolPolicy::default()
    };
    assert!(matches!(
        evaluate_step_policy(&StepPolicyContext {
            goal: &g_zero,
            step_id: "work-1",
            risk_tier: StepRiskTier::Standard,
            bot: &builder,
            available_bots: &[],
            role_policy: &zero_policy,
        }),
        StepPolicyDecision::Deny {
            code: "repair_budget_exhausted",
            ..
        }
    ));
}
