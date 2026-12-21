//! Core-side enforcement of Crew goal step policy: role checks, independent reviewer
//! author exclusion (at dispatch and completion proof), and read-only Tester/Reviewer guards.

use std::path::Path;

use orbyn_contracts::{CrewBotConfig, CrewBotRole, CrewGoal, CrewGoalStep, ProjectCrewProfile};
use orbyn_crew::goal::policy::{
    RoleToolPolicy, StepPolicyContext, StepPolicyDecision, StepRiskTier, evaluate_step_policy,
    is_disallowed_read_only_tool, is_shell_tool_name, matches_allowed_check_command,
    verify_independent_review,
};
use serde_json::Value;

use crate::crew::tool::invalid;

pub(super) fn ensure_role(kind: &str, role: CrewBotRole) -> super::Result<()> {
    match (kind, role) {
        ("review", CrewBotRole::Reviewer) | ("check", CrewBotRole::Tester) => Ok(()),
        ("review", _) => Err(invalid("Assign this step to an independent Reviewer.")),
        ("check", _) => Err(invalid("Assign this step to a Tester.")),
        ("work", CrewBotRole::Reviewer | CrewBotRole::Tester) => Err(invalid(
            "Keep the Reviewer and Tester independent from the work.",
        )),
        ("work", _) => Ok(()),
        _ => Err(invalid(
            "Only the lead can record delivery with action=deliver.",
        )),
    }
}

pub(super) fn step_risk_tier(goal: &CrewGoal, step: &CrewGoalStep) -> StepRiskTier {
    if goal.plan.delivery == "merge" || step.review_kind.as_deref() == Some("high_risk") {
        StepRiskTier::High
    } else {
        StepRiskTier::Standard
    }
}

pub(super) fn enforce_dispatch_policy(
    goal: &CrewGoal,
    step: &CrewGoalStep,
    bot: &CrewBotConfig,
    profile: Option<&ProjectCrewProfile>,
) -> super::Result<()> {
    let role_policy = match step.kind.as_str() {
        "check" => {
            RoleToolPolicy::read_only_tester(profile.map(|p| p.checks.clone()).unwrap_or_default())
        }
        "review" => RoleToolPolicy::read_only_reviewer(),
        _ => RoleToolPolicy::default(),
    };
    let available = profile.map(|p| p.roster.as_slice()).unwrap_or(&[]);
    match evaluate_step_policy(&StepPolicyContext {
        goal,
        step_id: &step.id,
        risk_tier: step_risk_tier(goal, step),
        bot,
        available_bots: available,
        role_policy: &role_policy,
    }) {
        StepPolicyDecision::Allow { .. } => Ok(()),
        StepPolicyDecision::Deny { reason, .. } => Err(invalid(reason)),
        StepPolicyDecision::Escalate { code, reason } => {
            Err(invalid(format!("[escalate:{code}] {reason}")))
        }
    }
}

pub(super) fn verify_review_independence(
    goal: &CrewGoal,
    step_id: &str,
    reviewer_bot_id: &str,
) -> std::result::Result<(), &'static str> {
    verify_independent_review(goal, step_id, reviewer_bot_id)
}

pub(super) fn is_disallowed_verifier_tool(tool_name: &str) -> bool {
    is_disallowed_read_only_tool(tool_name)
}

pub(super) fn is_shell_tool(tool_name: &str) -> bool {
    is_shell_tool_name(tool_name)
}

pub(super) fn verify_review_task_independence(
    goal: &CrewGoal,
    task_id: &str,
    reviewer_bot_id: &str,
) -> std::result::Result<(), &'static str> {
    let Some(attempt) = goal.attempts.iter().find(|a| a.task_id == task_id) else {
        return Err("Unknown review attempt cannot be verified for independence.");
    };
    verify_independent_review(goal, &attempt.step_id, reviewer_bot_id)
}

pub(super) fn requests_changes(summary: &str) -> bool {
    summary.lines().any(|line| {
        let upper = line.trim().to_ascii_uppercase();
        if upper.contains("NO CHANGES REQUESTED")
            || upper.contains("NO REQUEST_CHANGES")
            || upper.contains("0 CHANGES REQUESTED")
            || upper.contains("WITHOUT REQUEST_CHANGES")
        {
            return false;
        }
        upper.contains("REQUEST_CHANGES")
            || upper.contains("CHANGES_REQUESTED")
            || upper.contains("VERDICT: REQUEST CHANGES")
            || upper.contains("VERDICT: CHANGES REQUESTED")
            || upper.contains("VERDICT: REJECT")
    })
}

pub(super) fn in_checkout(data: &Value, cwd: &str) -> bool {
    let mut matched = false;
    for key in ["cwd", "workdir", "working_directory"] {
        if let Some(value) = data.get(key) {
            if value.as_str().map(Path::new) != Some(Path::new(cwd)) {
                return false;
            }
            matched = true;
        }
    }
    matched
}

pub(super) fn matches_check(args: &str, check: &str, cwd: &str) -> bool {
    let Ok(data) = serde_json::from_str::<Value>(args) else {
        return false;
    };
    if !in_checkout(&data, cwd) {
        return false;
    }
    let Some(command) = data
        .get("command")
        .or_else(|| data.get("cmd"))
        .and_then(Value::as_str)
    else {
        return false;
    };
    matches_allowed_check_command(command, &[check.to_owned()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::{CrewGoalPlan, ProjectCrewProfile};
    use orbyn_crew::goal::{Claim, claim, mark, new};
    use serde_json::json;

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

    #[test]
    fn dispatch_policy_rejects_self_review_escalates_when_absent_and_fails_closed_on_unknown_task()
    {
        let plan: CrewGoalPlan = serde_json::from_value(json!({
            "objective": "Gate independent review",
            "acceptance": "Review is independent",
            "delivery": "patch",
            "steps": [
                {"id": "work", "title": "Work", "kind": "work", "depends_on": []},
                {"id": "check", "title": "Check", "kind": "check", "depends_on": ["work"]},
                {"id": "review", "title": "Review", "kind": "review", "depends_on": ["work"]}
            ]
        }))
        .unwrap();
        let mut goal = new(plan, None).unwrap();
        let author = bot("bot-a", CrewBotRole::Builder, "codex", "gpt-5.4");
        let reviewer = bot("bot-r", CrewBotRole::Reviewer, "codex", "gpt-5.4");

        claim(
            &mut goal,
            Claim {
                step_id: "work",
                task_id: "t-w",
                bot_id: &author.id,
                bot_name: &author.name,
                reason: "work",
                bot: Some(&author),
            },
        )
        .unwrap();
        mark(&mut goal, "t-w", "running", None).unwrap();
        mark(&mut goal, "t-w", "succeeded", Some("RESULT: DONE")).unwrap();

        let review_step = &goal.plan.steps[2];

        // Empty / missing profile fails closed with escalation code.
        let esc_none = enforce_dispatch_policy(&goal, review_step, &reviewer, None).unwrap_err();
        assert!(
            esc_none
                .message
                .contains("[escalate:no_independent_reviewer]"),
            "{}",
            esc_none.message
        );

        // Roster with only author escalates instead of downgrading.
        let mut profile = ProjectCrewProfile::unconfigured("p1");
        profile.roster = vec![author.clone()];
        let esc_only_author =
            enforce_dispatch_policy(&goal, review_step, &author, Some(&profile)).unwrap_err();
        assert!(
            esc_only_author
                .message
                .contains("[escalate:no_independent_reviewer]"),
            "{}",
            esc_only_author.message
        );

        // Roster with an independent reviewer rejects self-review and allows independent reviewer.
        profile.roster.push(reviewer.clone());
        let self_err =
            enforce_dispatch_policy(&goal, review_step, &author, Some(&profile)).unwrap_err();
        assert!(self_err.message.contains("authored upstream work"));
        assert!(enforce_dispatch_policy(&goal, review_step, &reviewer, Some(&profile)).is_ok());

        // Unknown task_id fails closed in verify_review_task_independence.
        assert!(verify_review_task_independence(&goal, "missing-task", &reviewer.id).is_err());
    }

    #[test]
    fn finish_crew_goal_writer_resets_downstream_gates_in_transaction() {
        use crate::crew::goal::CrewGoalStore;
        use orbyn_store::{NewProject, NewThread, Store};

        let dir = crate::testing::TempDir::new();
        let store = Store::open(&dir.path().join("orbyn.db"), "epoch").unwrap();
        let project = store
            .add_project(NewProject {
                path: "/tmp/repo",
                name: "repo",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let thread = store
            .create_thread(NewThread {
                project_id: project.id,
                title: "lead".into(),
                engine: "codex".into(),
                model: None,
                cwd: "/tmp/repo".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let plan: CrewGoalPlan = serde_json::from_value(json!({
            "objective": "Reset review gate on new writer commit",
            "acceptance": "Delivery waits for fresh review",
            "delivery": "pr",
            "steps": [
                {"id": "work", "title": "Work", "kind": "work", "depends_on": []},
                {"id": "check", "title": "Check", "kind": "check", "depends_on": ["work"]},
                {"id": "review", "title": "Review", "kind": "review", "depends_on": ["work"]},
                {"id": "deliver", "title": "Deliver", "kind": "delivery", "depends_on": ["work", "check", "review"]}
            ]
        }))
        .unwrap();
        let goal = store
            .create_crew_goal(&thread.id, plan, Some("github.com/org/repo#main".into()))
            .unwrap();
        let rev1 = "a".repeat(40);
        let rev2 = "b".repeat(40);

        store
            .claim_crew_goal_step(&thread.id, &goal.id, "work", "w-1", "builder", "B", "init")
            .unwrap();
        store
            .mark_crew_goal_attempt(&thread.id, "w-1", "running", None)
            .unwrap();
        store
            .finish_crew_goal_writer(&thread.id, "w-1", &rev1, "RESULT: DONE")
            .unwrap();
        for (step, task, bot_id) in [("check", "c-1", "tester"), ("review", "r-1", "reviewer")] {
            store
                .claim_crew_goal_step(&thread.id, &goal.id, step, task, bot_id, bot_id, "verify")
                .unwrap();
            store
                .mark_crew_goal_attempt(&thread.id, task, "running", None)
                .unwrap();
            store
                .mark_crew_goal_attempt(
                    &thread.id,
                    task,
                    "succeeded",
                    Some(&format!("Verified HEAD {rev1}\nOK")),
                )
                .unwrap();
        }

        // Simulate a second writer commit landing on `work` via `finish_crew_goal_writer`:
        // first queue a second work attempt (e.g. after a check failure), or test directly
        // by verifying that when `finish_crew_goal_writer` records `rev2` while `review`
        // holds `Verified HEAD rev1`, `review` is superseded in-transaction.
        store
            .mutate_current_crew_goal(&thread.id, &goal.id, false, |g| {
                g.attempts.push(orbyn_contracts::CrewGoalAttempt {
                    task_id: "w-2".into(),
                    step_id: "work".into(),
                    attempt_number: Some(2),
                    bot_id: "builder".into(),
                    bot_name: "B".into(),
                    reason: "candidate update".into(),
                    wait_reason: None,
                    provider: Some("codex".into()),
                    model: Some("gpt-5.4".into()),
                    effort: None,
                    state: "running".into(),
                    queued_at: "2026-12-21T00:00:00Z".into(),
                    started_at: Some("2026-12-21T00:00:01Z".into()),
                    ended_at: None,
                    evidence: None,
                    writer_head: None,
                    superseded_at: None,
                });
                Ok(true)
            })
            .unwrap();

        store
            .finish_crew_goal_writer(&thread.id, "w-2", &rev2, "RESULT: DONE")
            .unwrap();
        let updated = store.crew_goal(&thread.id).unwrap().unwrap();
        assert!(
            updated
                .attempts
                .iter()
                .find(|a| a.task_id == "r-1")
                .unwrap()
                .superseded_at
                .is_some(),
            "prior review on rev1 must be superseded in-transaction when writer finishes rev2"
        );
        assert!(
            store
                .claim_crew_goal_step(&thread.id, &goal.id, "deliver", "d-1", "chief", "C", "ship")
                .is_err(),
            "delivery must be blocked until re-reviewed on rev2"
        );
    }
}
