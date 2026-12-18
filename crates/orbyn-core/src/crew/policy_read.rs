//! Order 5 P0 read-only projection: project policy and goal pause/stop codes.
//!
//! Pure derivations from records the session/channel reads already load. Nothing here writes,
//! starts a run, changes a policy/default or fabricates a cause: unknown facts stay `None` and
//! free-text summaries remain authoritative detail.

use orbyn_contracts::{
    CrewGoal, CrewGoalAttempt, CrewGoalStatusRead, CrewPolicyRead, CrewStopCode, ProjectCrewProfile,
};

/// Exact evidence sentence written when a person stops a goal (`orbyn-crew::goal::control`).
pub(crate) const HUMAN_STOP_EVIDENCE: &str = "Stopped by the person running this goal.";

/// The project policy read (saved/effective/fallback/turn window/ceiling) from the profile.
pub(crate) fn project_policy(profile: &ProjectCrewProfile) -> CrewPolicyRead {
    profile.policy_read()
}

fn is_human_stopped_attempt(attempt: &CrewGoalAttempt) -> bool {
    attempt
        .evidence
        .as_deref()
        .is_some_and(|evidence| evidence.contains(HUMAN_STOP_EVIDENCE))
}

fn stall_code(cause: &str) -> CrewStopCode {
    match cause {
        "repeated_failure" => CrewStopCode::RepeatedFailure,
        "unacknowledged_stall" => CrewStopCode::UnacknowledgedStall,
        "write_outcome_unknown" => CrewStopCode::WriteOutcomeUnknown,
        _ => CrewStopCode::Stalled,
    }
}

/// Minimal honest goal pause/stop read. Only closed summary prefixes and stored human-stop
/// evidence are classified; anything else leaves the code `None` while the stored state and
/// free-text summary stay visible.
pub(crate) fn goal_status_read(goal: &CrewGoal) -> CrewGoalStatusRead {
    let state = goal.state.clone();
    let (pause_code, stop_code) = match goal.state.as_str() {
        "paused" => (goal_pause_code(goal.summary.as_deref()), None),
        "stopped" => (
            None,
            Some(if goal.attempts.iter().any(is_human_stopped_attempt) {
                CrewStopCode::StoppedByYou
            } else {
                CrewStopCode::Stopped
            }),
        ),
        "exhausted" => (None, Some(CrewStopCode::AttemptBudgetExhausted)),
        _ => (None, None),
    };
    CrewGoalStatusRead {
        state,
        pause_code,
        stop_code,
    }
}

fn goal_pause_code(summary: Option<&str>) -> Option<CrewStopCode> {
    let summary = summary?.trim();
    if summary.is_empty() {
        return None;
    }
    if summary.starts_with("wake_ceiling_reached") {
        return Some(CrewStopCode::WakeCeilingReached);
    }
    if summary.contains("no_progress_after_corrective_turn") {
        return Some(CrewStopCode::NoProgressAfterCorrectiveTurn);
    }
    if summary.contains("advance=invalid_plan") {
        return Some(CrewStopCode::InvalidPlan);
    }
    if summary.contains("advance=exhausted") {
        return Some(CrewStopCode::AttemptBudgetExhausted);
    }
    if summary.contains("advance=blocked; reason=stale_wait") {
        return Some(CrewStopCode::StaleWait);
    }
    if summary.contains("missing_wake_condition") {
        return Some(CrewStopCode::MissingWakeCondition);
    }
    if let Some(stall) = summary.strip_prefix("stall pause:") {
        let cause = stall.split(';').next().unwrap_or("").trim();
        return Some(stall_code(cause));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::CrewExecutionPolicy;
    use serde_json::json;

    fn goal(state: &str, summary: Option<&str>, attempts: serde_json::Value) -> CrewGoal {
        serde_json::from_value(json!({
            "id": "goal-policy",
            "state": state,
            "created_at": "2026-12-18T00:00:00Z",
            "updated_at": "2026-12-18T00:00:01Z",
            "summary": summary,
            "plan": {"objective": "o", "acceptance": "a", "delivery": "patch", "steps": [
                {"id": "dates", "title": "D", "kind": "work", "depends_on": []},
                {"id": "verify", "title": "V", "kind": "check", "depends_on": ["dates"]},
                {"id": "review", "title": "R", "kind": "review", "depends_on": ["dates"]}
            ]},
            "attempts": attempts
        }))
        .unwrap()
    }

    fn attempt(evidence: &str) -> serde_json::Value {
        json!({
            "task_id": "task-1", "step_id": "dates", "bot_id": "builder", "bot_name": "Builder",
            "reason": "work", "state": "cancelled", "queued_at": "2026-12-18T00:00:00Z",
            "evidence": evidence
        })
    }

    #[test]
    fn policy_read_preserves_unknown_and_marks_only_unsupported_fallback() {
        let mut profile = ProjectCrewProfile::unconfigured("p-1");
        let read = profile.policy_read();
        assert_eq!(read.saved_policy, Some(CrewExecutionPolicy::default()));
        assert_eq!(read.effective_policy, CrewExecutionPolicy::default());
        assert!(!read.fallback);
        assert_eq!(read.turn_budget, 20);
        assert_eq!(read.chief_wake_ceiling, 20);

        let legacy: ProjectCrewProfile =
            serde_json::from_str(r#"{"project_id":"p-1","turn_budget":40}"#).unwrap();
        let read = legacy.policy_read();
        assert!(read.saved_policy.is_none());
        assert!(!read.fallback);
        assert_eq!(read.turn_budget, 40);
        assert_eq!(read.chief_wake_ceiling, 40);

        let unknown: ProjectCrewProfile = serde_json::from_str(
            r#"{"project_id":"p-1","turn_budget":40,"chief_wake_ceiling":30,"execution_policy":{"version":2,"mode":"adaptive"}}"#,
        )
        .unwrap();
        let read = unknown.policy_read();
        let saved = read.saved_policy.clone().expect("saved policy preserved");
        assert_eq!(saved.version, 2);
        assert_eq!(saved.mode.label(), "adaptive");
        assert_eq!(read.effective_policy, CrewExecutionPolicy::default());
        assert!(
            read.fallback,
            "unsupported saved policy falls back to finite"
        );
        assert_eq!(read.turn_budget, 40);
        assert_eq!(read.chief_wake_ceiling, 30);

        profile.execution_policy = None;
        let read = profile.policy_read();
        assert!(read.saved_policy.is_none());
        assert!(!read.fallback);
    }

    #[test]
    fn goal_status_maps_only_closed_pause_prefixes_and_human_stop_evidence() {
        let paused = |summary: &str| goal("paused", Some(summary), json!([]));
        assert_eq!(
            goal_status_read(&paused("wake_ceiling_reached: ...")).pause_code,
            Some(CrewStopCode::WakeCeilingReached)
        );
        assert_eq!(goal_status_read(&paused("The lead did not advance the goal after one corrective planning turn (no_progress_after_corrective_turn).")).pause_code, Some(CrewStopCode::NoProgressAfterCorrectiveTurn));
        assert_eq!(goal_status_read(&paused("The stored Crew goal plan is invalid. advance=invalid_plan; code=unknown_dependency")).pause_code, Some(CrewStopCode::InvalidPlan));
        assert_eq!(
            goal_status_read(&paused(
                "The Crew goal has no usable next step. advance=exhausted; failed=[dates]"
            ))
            .pause_code,
            Some(CrewStopCode::AttemptBudgetExhausted)
        );
        assert_eq!(
            goal_status_read(&paused(
                "The Crew goal has a stale wait. advance=blocked; reason=stale_wait; steps=[verify]"
            ))
            .pause_code,
            Some(CrewStopCode::StaleWait)
        );
        assert_eq!(goal_status_read(&paused("The Crew goal is waiting for CI without a scheduled recheck (missing_wake_condition).")).pause_code, Some(CrewStopCode::MissingWakeCondition));
        assert_eq!(
            goal_status_read(&paused(
                "stall pause: repeated_failure; kind=repeated_failure; tool=Bash; count=3"
            ))
            .pause_code,
            Some(CrewStopCode::RepeatedFailure)
        );
        assert_eq!(
            goal_status_read(&paused(
                "stall pause: unacknowledged_stall; kind=stall; tool=Bash; count=3"
            ))
            .pause_code,
            Some(CrewStopCode::UnacknowledgedStall)
        );
        assert_eq!(
            goal_status_read(&paused(
                "stall pause: write_outcome_unknown; kind=repeated_failure; tool=Bash; count=3"
            ))
            .pause_code,
            Some(CrewStopCode::WriteOutcomeUnknown)
        );
        assert_eq!(
            goal_status_read(&paused("A worker was stopped. Resume after reviewing it."))
                .pause_code,
            None,
            "worker-stopped copy stays free text"
        );
        assert_eq!(
            goal_status_read(&paused("Something novel happened")).pause_code,
            None
        );

        let human = goal("stopped", None, json!([attempt(HUMAN_STOP_EVIDENCE)]));
        assert_eq!(
            goal_status_read(&human).stop_code,
            Some(CrewStopCode::StoppedByYou)
        );
        assert_eq!(goal_status_read(&human).pause_code, None);
        let other = goal("stopped", None, json!([attempt("cancelled by service")]));
        assert_eq!(
            goal_status_read(&other).stop_code,
            Some(CrewStopCode::Stopped)
        );
        let exhausted = goal("exhausted", None, json!([attempt("failed")]));
        assert_eq!(
            goal_status_read(&exhausted).stop_code,
            Some(CrewStopCode::AttemptBudgetExhausted)
        );
        let active = goal("active", None, json!([]));
        let read = goal_status_read(&active);
        assert_eq!(read.state, "active");
        assert_eq!(read.pause_code, None);
        assert_eq!(read.stop_code, None);
        assert_eq!(
            goal_status_read(&goal("completed", None, json!([]))).stop_code,
            None
        );
        assert_eq!(
            goal_status_read(&goal("planning", None, json!([]))).state,
            "planning"
        );
    }
}
