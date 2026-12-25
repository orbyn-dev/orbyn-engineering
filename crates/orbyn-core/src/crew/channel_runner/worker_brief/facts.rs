use super::sections::{DependencySections, LastResult};
use super::*;

pub(super) fn changes_section(changes: &Changes) -> String {
    match changes {
        Changes::Unavailable => "changes_since_read: changes_unavailable;".to_owned(),
        Changes::NoneRecorded => "changes_since_read: none_recorded;".to_owned(),
        Changes::Paths(paths) => {
            let mut clean: Vec<String> = paths.iter().filter_map(|p| safe_relative(p)).collect();
            clean.sort();
            clean.dedup();
            let total = clean.len();
            clean.truncate(MAX_CHANGED_PATHS);
            if clean.is_empty() {
                return "changes_since_read: none_recorded;".to_owned();
            }
            let label = "observed changed paths from your previous runs on this thread (not per-file read telemetry)";
            let mut kept: Vec<&str> = Vec::new();
            for path in &clean {
                let dropped = total.saturating_sub(kept.len() + 1);
                let mut candidate = format!(
                    "changes_since_read: label=\"{label}\"; paths={}",
                    kept.join(", ")
                );
                if !kept.is_empty() {
                    candidate.push_str(", ");
                }
                candidate.push_str(path);
                if dropped > 0 {
                    candidate.push_str(&format!("; more_observed={dropped}"));
                }
                if candidate.chars().count() <= CHANGES_CAP {
                    kept.push(path);
                } else {
                    break;
                }
            }
            let dropped = total.saturating_sub(kept.len());
            let mut body = format!(
                "changes_since_read: label=\"{label}\"; paths={}",
                kept.join(", ")
            );
            if dropped > 0 {
                body.push_str(&format!("; more_observed={dropped}"));
            }
            clip(&body, CHANGES_CAP)
        }
    }
}

pub(super) fn shared_facts_section(goal: Option<&CrewGoal>, step: Option<&CrewGoalStep>) -> String {
    let Some(goal) = goal else {
        return "shared_facts: shared_facts_unavailable;".to_owned();
    };
    let mut refs: Vec<String> = Vec::new();
    if let Some(step) = step {
        for dep in &step.depends_on {
            let Some(attempt) = goal.attempts.iter().rev().find(|attempt| {
                attempt.step_id == *dep
                    && attempt.state == "succeeded"
                    && attempt.superseded_at.is_none()
            }) else {
                continue;
            };
            if let Some(evidence) = attempt.evidence.as_deref() {
                refs.push(format!(
                    "{}:{}",
                    short(&redact(dep), 48),
                    &sha256_hex(evidence.as_bytes())[..EVIDENCE_SHORT_CHARS]
                ));
            }
        }
    }
    refs.sort();
    refs.dedup();
    let body = format!(
        "shared_facts: refs_only goal={} baseline={} evidence_refs={} decisions=turn_context instructions=turn_context board=none;",
        short(&redact(&goal.id), 48),
        short(&goal.baseline_head, HEAD_SHORT_CHARS),
        if refs.is_empty() {
            "none".to_owned()
        } else {
            refs.join(",")
        },
    );
    clip(&body, SHARED_FACTS_CAP)
}

pub(super) fn evidence_gaps_section(
    input: &BriefInput<'_>,
    step: Option<&CrewGoalStep>,
    current: &str,
    last: &LastResult,
    deps: &DependencySections,
) -> String {
    let mut codes: Vec<String> = Vec::new();
    let mut push = |code: String| {
        if !codes.contains(&code) {
            codes.push(code);
        }
    };
    let Some(goal) = input.goal else {
        push("no_goal_step".into());
        push("evidence_none".into());
        push("last_result_unavailable".into());
        if matches!(input.changes, Changes::Unavailable) {
            push("changes_unavailable".into());
        }
        push("shared_facts_unavailable".into());
        return gap_body(codes);
    };
    let Some(_step) = step else {
        push("no_goal_step".into());
        push("dependency_unavailable".into());
        if goal.attempts.is_empty() {
            push("evidence_none".into());
        }
        if !last.available {
            push("last_result_unavailable".into());
        }
        return gap_body(codes);
    };
    if goal.attempts.is_empty() {
        push("evidence_none".into());
    }
    for view in &deps.views {
        if view.blocked {
            push(format!("prerequisite_not_passed:{}", view.step_id));
        }
    }
    // Evidence gaps for work steps: missing current check/review passes and stale verification.
    for work in goal.plan.steps.iter().filter(|s| s.kind == "work") {
        let affected = affected_steps(&goal.plan, &work.id);
        let has_check = goal.plan.steps.iter().any(|s| {
            s.kind == "check"
                && affected.contains(s.id.as_str())
                && passed_attempt(goal, &s.id).is_some()
        });
        let has_review = goal.plan.steps.iter().any(|s| {
            s.kind == "review"
                && affected.contains(s.id.as_str())
                && passed_attempt(goal, &s.id).is_some()
        });
        if !has_check {
            push(format!(
                "missing_check_evidence:{}",
                short(&redact(&work.id), 48)
            ));
        }
        if !has_review {
            push(format!(
                "missing_review_evidence:{}",
                short(&redact(&work.id), 48)
            ));
        }
    }
    let expected = if current.is_empty() {
        String::new()
    } else {
        format!("Verified HEAD {current}")
    };
    if !expected.is_empty() {
        for check in goal
            .plan
            .steps
            .iter()
            .filter(|s| matches!(s.kind.as_str(), "check" | "review"))
        {
            if let Some(attempt) = passed_attempt(goal, &check.id)
                && attempt.evidence.as_deref().and_then(|t| t.lines().next())
                    != Some(expected.as_str())
            {
                push(format!("evidence_stale:{}", short(&redact(&check.id), 48)));
            }
        }
    }
    let missing_writer = goal.plan.steps.iter().any(|work| {
        work.kind == "work"
            && passed_attempt(goal, &work.id).is_some_and(|attempt| attempt.writer_head.is_none())
    });
    if missing_writer {
        push("writer_history_missing".into());
    }
    if !last.available {
        push("last_result_unavailable".into());
    }
    if matches!(input.changes, Changes::Unavailable) {
        push("changes_unavailable".into());
    }
    gap_body(codes)
}

fn gap_body(codes: Vec<String>) -> String {
    if codes.is_empty() {
        return "evidence_gaps: none;".to_owned();
    }
    let mut body = "evidence_gaps:".to_owned();
    let mut dropped = 0usize;
    for code in &codes {
        let candidate = format!("{body} {code};");
        if candidate.chars().count() <= GAPS_CAP {
            body = candidate;
        } else {
            dropped += 1;
        }
    }
    if dropped > 0 {
        if body.ends_with(';') {
            body.pop();
        }
        body.push_str(&format!("; over_limit={dropped};"));
    }
    body
}

fn passed_attempt<'a>(goal: &'a CrewGoal, step_id: &str) -> Option<&'a CrewGoalAttempt> {
    goal.attempts.iter().rev().find(|attempt| {
        attempt.step_id == step_id
            && attempt.state == "succeeded"
            && attempt.superseded_at.is_none()
    })
}

pub(super) fn next_action_section(goal: Option<&CrewGoal>, step: Option<&CrewGoalStep>) -> String {
    let Some(goal) = goal else {
        return "next_action: no_goal_step: follow the task prompt; end with your concise result and touched files; the appended task and proof instructions are authoritative;".to_owned();
    };
    let Some(step) = step else {
        return "next_action: no_goal_step: follow the task prompt; the task prompt is authoritative (no goal step is appended for this task);".to_owned();
    };
    let baseline = short(&goal.baseline_head, HEAD_SHORT_CHARS);
    let action = match step.kind.as_str() {
        "work" => format!(
            "work step {}: implement within owned scope; end with RESULT: DONE only if complete and tests pass, else RESULT: BLOCKED",
            short(&redact(&step.id), 48)
        ),
        "check" => format!(
            "check step {}: run each configured check separately; end with one VERDICT: PASS or VERDICT: FAIL",
            short(&redact(&step.id), 48)
        ),
        "review" => format!(
            "review step {}: run git diff {baseline}...HEAD; end with VERDICT: APPROVE or VERDICT: REQUEST_CHANGES",
            short(&redact(&step.id), 48)
        ),
        "delivery" => format!(
            "delivery step {}: follow the delivery instruction; report the receipt; do not publish or merge beyond it",
            short(&redact(&step.id), 48)
        ),
        _ => format!(
            "goal step {}: follow the appended goal-step instruction",
            short(&redact(&step.id), 48)
        ),
    };
    clip(
        &format!("next_action: {action}; the appended goal-step instruction is authoritative;"),
        NEXT_ACTION_CAP,
    )
}
