//! Verification reading tests: pending, verified, unknown, failed, stale, not required.

use orbyn_contracts::CrewGoalAttempt;

use super::super::replay::board;
use crate::crew::session_view::task_verification;

fn attempt(
    step: &str,
    task: &str,
    state: &str,
    evidence: Option<&str>,
    superseded: bool,
    queued_at: &str,
) -> CrewGoalAttempt {
    CrewGoalAttempt {
        task_id: task.into(),
        step_id: step.into(),
        attempt_number: None,
        bot_id: "U2".into(),
        bot_name: "U2".into(),
        reason: "Owns it.".into(),
        wait_reason: None,
        provider: None,
        model: None,
        effort: None,
        state: state.into(),
        queued_at: queued_at.into(),
        started_at: Some(queued_at.into()),
        ended_at: None,
        evidence: evidence.map(str::to_owned),
        superseded_at: superseded.then(|| "2026-12-16T10:10:00Z".into()),
        writer_head: None,
    }
}

#[test]
fn verification_distinguishes_pending_verified_unknown_failed_and_stale() {
    let plan = board();
    let ok = Some("Verified HEAD 1111111111111111111111111111111111111111");

    // Checklist complete but required checks not arrived: verification pending.
    let pending = vec![attempt(
        "T-controls",
        "t-c",
        "succeeded",
        ok,
        false,
        "2026-12-16T10:00:00Z",
    )];
    assert_eq!(task_verification(&plan, &pending, "T-controls"), "pending");
    assert_eq!(task_verification(&plan, &pending, "T-verify"), "pending");

    // A completed step with no recorded evidence is unknown, never verified.
    let unknown = vec![attempt(
        "T-controls",
        "t-c",
        "succeeded",
        None,
        false,
        "2026-12-16T10:00:00Z",
    )];
    assert_eq!(task_verification(&plan, &unknown, "T-controls"), "unknown");

    // A failed required check is failed; the work step is not verified.
    let failed = vec![
        attempt(
            "T-controls",
            "t-c",
            "succeeded",
            ok,
            false,
            "2026-12-16T10:00:00Z",
        ),
        attempt(
            "T-review",
            "t-r",
            "succeeded",
            ok,
            false,
            "2026-12-16T10:01:00Z",
        ),
        attempt(
            "T-verify",
            "t-v",
            "failed",
            Some("check failed"),
            false,
            "2026-12-16T10:02:00Z",
        ),
    ];
    assert_eq!(task_verification(&plan, &failed, "T-controls"), "failed");
    assert_eq!(task_verification(&plan, &failed, "T-verify"), "failed");

    // A superseded earlier pass is stale, never current verification.
    let stale = vec![
        attempt(
            "T-controls",
            "t-c",
            "succeeded",
            ok,
            false,
            "2026-12-16T10:00:00Z",
        ),
        attempt(
            "T-review",
            "t-r",
            "succeeded",
            ok,
            false,
            "2026-12-16T10:01:00Z",
        ),
        attempt(
            "T-verify",
            "t-v-old",
            "succeeded",
            ok,
            true,
            "2026-12-16T10:02:00Z",
        ),
        attempt(
            "T-verify",
            "t-v-new",
            "failed",
            Some("check failed"),
            false,
            "2026-12-16T10:03:00Z",
        ),
    ];
    assert_eq!(task_verification(&plan, &stale, "T-controls"), "stale");
    assert_eq!(task_verification(&plan, &stale, "T-verify"), "stale");

    // All required check and review steps passed for the current revision: verified.
    let verified = vec![
        attempt(
            "T-controls",
            "t-c",
            "succeeded",
            ok,
            false,
            "2026-12-16T10:00:00Z",
        ),
        attempt(
            "T-review",
            "t-r",
            "succeeded",
            ok,
            false,
            "2026-12-16T10:01:00Z",
        ),
        attempt(
            "T-a11y",
            "t-a",
            "succeeded",
            ok,
            false,
            "2026-12-16T10:02:00Z",
        ),
        attempt(
            "T-integrate",
            "t-i",
            "succeeded",
            ok,
            false,
            "2026-12-16T10:03:00Z",
        ),
        attempt(
            "T-verify",
            "t-v",
            "succeeded",
            ok,
            false,
            "2026-12-16T10:04:00Z",
        ),
        attempt(
            "T-final",
            "t-f",
            "succeeded",
            ok,
            false,
            "2026-12-16T10:05:00Z",
        ),
    ];
    assert_eq!(
        task_verification(&plan, &verified, "T-controls"),
        "verified"
    );
    assert_eq!(task_verification(&plan, &verified, "T-a11y"), "verified");
    assert_eq!(task_verification(&plan, &verified, "T-verify"), "verified");
    // A step that is not in the plan is not required here; delivery stays separate.
    assert_eq!(
        task_verification(&plan, &verified, "T-unknown"),
        "not_required"
    );
}
