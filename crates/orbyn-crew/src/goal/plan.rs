//! Validate the entire dependency graph before it can claim any worker.

use std::collections::BTreeSet;

use orbyn_contracts::CrewGoalPlan;

use super::{invalid, line, secret_check};
use orbyn_util::error::Result;

const MAX_STEPS: usize = 24;

/// Walk the reverse edges, including the starting step. Bounded by the plan's step cap.
pub fn affected<'a>(plan: &'a CrewGoalPlan, id: &'a str) -> BTreeSet<&'a str> {
    let mut reached = BTreeSet::from([id]);
    loop {
        let before = reached.len();
        for step in &plan.steps {
            if step
                .depends_on
                .iter()
                .any(|dep| reached.contains(dep.as_str()))
            {
                reached.insert(&step.id);
            }
        }
        if reached.len() == before {
            return reached;
        }
    }
}

/// Walk prerequisite edges transitively from `id`, excluding `id` itself.
pub fn upstream<'a>(plan: &'a CrewGoalPlan, id: &'a str) -> BTreeSet<&'a str> {
    let mut reached = BTreeSet::new();
    let mut frontier = vec![id];
    while let Some(current) = frontier.pop() {
        if let Some(step) = plan.steps.iter().find(|s| s.id == current) {
            for dep in &step.depends_on {
                if reached.insert(dep.as_str()) {
                    frontier.push(dep.as_str());
                }
            }
        }
    }
    reached
}

fn check(
    plan: &CrewGoalPlan,
) -> std::result::Result<(), (&'static str, orbyn_util::error::CoreError)> {
    line(&plan.objective, "objective", 200).map_err(|err| ("invalid_objective", err))?;
    line(&plan.acceptance, "acceptance", 2000).map_err(|err| ("invalid_acceptance", err))?;
    if !matches!(plan.delivery.as_str(), "patch" | "pr" | "merge") {
        return Err((
            "invalid_delivery",
            invalid("Choose patch, pr or merge for delivery."),
        ));
    }
    if plan.steps.len() < 3 {
        return Err((
            "too_few_steps",
            invalid("Provide 3 to 24 steps including work, check and review."),
        ));
    }
    if plan.steps.len() > MAX_STEPS {
        return Err((
            "too_many_steps",
            invalid("Provide 3 to 24 steps including work, check and review."),
        ));
    }
    let mut ids = BTreeSet::new();
    for step in &plan.steps {
        if !(1..=48).contains(&step.id.len())
            || !step
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || !ids.insert(step.id.as_str())
        {
            return Err((
                "invalid_step_id",
                invalid("Use unique step IDs of 1–48 letters, digits, hyphens or underscores."),
            ));
        }
        line(&step.title, "step title", 200).map_err(|err| ("invalid_step_title", err))?;
        if !matches!(step.kind.as_str(), "work" | "check" | "review" | "delivery") {
            return Err((
                "invalid_step_kind",
                invalid("Each step must be work, check, review or delivery."),
            ));
        }
    }
    for step in &plan.steps {
        let mut seen = BTreeSet::new();
        for dep in &step.depends_on {
            if !ids.contains(dep.as_str()) {
                return Err((
                    "unknown_dependency",
                    invalid(format!(
                        "Step {} needs distinct, known prerequisites.",
                        step.id
                    )),
                ));
            }
            if !seen.insert(dep) {
                return Err((
                    "duplicate_dependency",
                    invalid(format!(
                        "Step {} needs distinct, known prerequisites.",
                        step.id
                    )),
                ));
            }
        }
    }
    secret_check(plan).map_err(|err| ("secret_in_plan", err))?;
    // Topological admission is independent of the order chosen for display.
    let mut ready = BTreeSet::new();
    while ready.len() < plan.steps.len() {
        let before = ready.len();
        for step in &plan.steps {
            if step
                .depends_on
                .iter()
                .all(|dep| ready.contains(dep.as_str()))
            {
                ready.insert(step.id.as_str());
            }
        }
        if before == ready.len() {
            return Err((
                "circular_dependency",
                invalid("Remove the circular dependency from the goal plan."),
            ));
        }
    }
    if !plan.steps.iter().any(|step| step.kind == "work") {
        return Err(("missing_work", invalid("Add a work step.")));
    }
    let deliveries = plan.steps.iter().filter(|s| s.kind == "delivery").count();
    if deliveries != usize::from(plan.delivery != "patch") {
        return Err((
            "bad_delivery_count",
            invalid("Use one final delivery step for a PR or merge, and none for a local patch."),
        ));
    }
    for step in &plan.steps {
        let downstream = affected(plan, &step.id);
        let follows = |kind: &str| {
            plan.steps
                .iter()
                .any(|s| s.kind == kind && downstream.contains(s.id.as_str()))
        };
        if step.kind == "work" && !(follows("check") && follows("review")) {
            return Err((
                "missing_check_or_review",
                invalid(format!(
                    "Make check and review depend on the work in {}.",
                    step.id
                )),
            ));
        }
        if deliveries == 1 && !follows("delivery") {
            return Err((
                "delivery_not_last",
                invalid("Make delivery depend on all work, checks and reviews."),
            ));
        }
    }
    Ok(())
}

pub fn validate(plan: &CrewGoalPlan) -> Result<()> {
    check(plan).map_err(|(_, err)| err)
}

/// Closed code for a stored plan that no longer satisfies the creation topology rules.
pub(super) fn invalid_code(plan: &CrewGoalPlan) -> Option<&'static str> {
    check(plan).err().map(|(code, _)| code)
}
