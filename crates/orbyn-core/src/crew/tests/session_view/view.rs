//! Thread-scoped session view integration test on synthetic Lighthouse state.

use orbyn_contracts::AgUiEvent;
use serde_json::json;

use super::super::replay::{
    HEAD, arc, board, claim_step, lighthouse, start_attempt, succeed_attempt,
};
use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::support::harness::{Turn, World, brief, key};

fn append(w: &World, thread: &str, event: &AgUiEvent) {
    w.core.store.append_thread_event(thread, event).unwrap();
}

/// A worker thread that is not titled `Crew @<bot>`, so it is not a channel bot summary.
fn plain_worker(w: &World, title: &str) -> String {
    let parent = w.core.store.thread(&w.lead).unwrap();
    w.core
        .store
        .create_thread(crate::store::NewThread {
            project_id: parent.project_id,
            title: title.to_owned(),
            engine: "alpha".into(),
            model: None,
            cwd: parent.cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(w.lead.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap()
        .id
}

#[tokio::test]
async fn session_view_keeps_lists_independent_scopes_jobs_by_thread_and_reports_notices() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    for (step, task) in [("T-docs", "t-docs"), ("T-fixtures", "t-fixtures")] {
        claim_step(&w, &goal.id, step, task).unwrap();
        start_attempt(&w, task);
        succeed_attempt(&w, task, HEAD);
    }

    // U2 owns T-controls through a linked crew run and worker thread.
    let worker = plain_worker(&w, "worker-u2");
    let s = crate::crew::tests::fake::stamper();
    let draft = s
        .brief(&brief(json!({ "outcome": "Own the shared controls." })))
        .unwrap();
    let answer_key = s.answer_key(&key(), &draft.id).unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&draft, &answer_key, &crate::util::new_id())
        .unwrap();
    let cwd = w.core.store.thread(&w.lead).unwrap().cwd;
    w.core.store.add_crew_run(&task.id, &w.lead, "U2").unwrap();
    w.core
        .store
        .set_crew_worker(&task.id, &worker, &cwd, None)
        .unwrap();
    claim_step(&w, &goal.id, "T-controls", &task.id).unwrap();
    start_attempt(&w, &task.id);

    // A loop of three identical calls on U2's thread, plus jobs on the parent and U2.
    for n in 1..=3 {
        let id = format!("g-{n}");
        append(
            &w,
            &worker,
            &AgUiEvent::ToolCallStart {
                tool_call_id: id.clone(),
                tool_call_name: "Grep".into(),
            },
        );
        append(
            &w,
            &worker,
            &AgUiEvent::ToolCallArgs {
                tool_call_id: id.clone(),
                delta: "{\"pattern\":\"focus\"}".into(),
            },
        );
        append(&w, &worker, &AgUiEvent::ToolCallEnd { tool_call_id: id });
    }
    for (thread, task_id, tool) in [
        (&w.lead, "bg-parent-1", "cargo test"),
        (&worker, "bg-worker-1", "cargo clippy"),
    ] {
        append(
            &w,
            thread,
            &AgUiEvent::Custom {
                name: "background.task.started".into(),
                value: json!({ "taskId": task_id, "kind": "shell", "command": tool, "stoppable": true }),
            },
        );
        let ended = if thread == &w.lead {
            json!({ "taskId": task_id, "state": "failed", "elapsedSecs": 9, "exitCode": 2, "reason": "test failed", "outputTail": "FAIL src/x" })
        } else {
            json!({ "taskId": task_id, "state": "finished", "elapsedSecs": 9, "exitCode": 0, "logPath": "/tmp/job.log" })
        };
        append(
            &w,
            thread,
            &AgUiEvent::Custom {
                name: "background.task.ended".into(),
                value: ended,
            },
        );
    }

    let runs_before = w.core.store.run_count(&w.lead).unwrap();
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert_eq!(view.thread_id, w.lead);
    assert_eq!(view.project_id, project);
    assert_eq!(view.environment.project_name, "Lighthouse");
    assert!(view.environment.trusted);
    assert_eq!(view.environment.goal_state.as_deref(), Some("active"));
    assert_eq!(
        view.goal_acceptance.as_deref(),
        Some("Release checklist and calibration evidence are reviewed.")
    );
    assert_eq!(
        view.environment.execution_host.as_deref(),
        Some("local_service")
    );
    assert!(view.environment.execution_host_os.is_some());
    assert_eq!(view.environment.runtime_engine.as_deref(), Some("alpha"));
    assert!(view.environment.runtime_name.is_some());
    assert!(view.environment.runtime_tier.is_some());
    assert!(view.environment.profile_kind.is_some());

    // Workers: one per bot, the running U2 links its attempt and worker session.
    assert_eq!(view.workers.len(), 1);
    let u2 = &view.workers[0];
    assert_eq!(
        (u2.bot_id.as_str(), u2.group.as_str(), u2.source.as_str()),
        ("U2", "running", "goal")
    );
    assert_eq!(u2.task_id.as_deref(), Some(task.id.as_str()));
    assert_eq!(u2.worker_thread_id.as_deref(), Some(worker.as_str()));
    assert!(
        u2.last_activity_at.is_some(),
        "worker activity is scoped to its thread"
    );

    // Shared tasks: eight steps, two complete, one in progress, five blocked by unmet deps.
    assert_eq!(view.shared_tasks.len(), 8);
    let state_of = |id: &str| {
        view.shared_tasks
            .iter()
            .find(|task| task.id == id)
            .map(|task| task.state.as_str())
            .unwrap()
    };
    assert_eq!(state_of("T-docs"), "completed");
    assert_eq!(state_of("T-fixtures"), "completed");
    assert_eq!(state_of("T-controls"), "in_progress");
    for blocked in ["T-a11y", "T-review", "T-integrate", "T-verify", "T-final"] {
        assert_eq!(state_of(blocked), "blocked", "{blocked}");
    }
    let a11y = view
        .shared_tasks
        .iter()
        .find(|task| task.id == "T-a11y")
        .unwrap();
    assert_eq!(a11y.blocked_by, vec!["T-controls".to_owned()]);
    assert_eq!(a11y.owner_bot_id, None);
    let controls = view
        .shared_tasks
        .iter()
        .find(|task| task.id == "T-controls")
        .unwrap();
    assert_eq!(controls.owner_bot_id.as_deref(), Some("U2"));
    assert_eq!(controls.attempts.len(), 1);
    assert_eq!(controls.verification, "pending");
    assert_eq!(controls.brief.as_deref(), Some("Own the shared controls."));
    assert_eq!(controls.write_scope, vec!["src/**".to_owned()]);
    assert_eq!(controls.planned_role.as_deref(), Some("Builder"));
    assert!(
        controls.planned_owner.is_none(),
        "goal steps do not persist a planned owner"
    );
    assert!(controls.task_revision.is_some());
    assert!(controls.candidate_revision.is_none());
    assert!(controls.acceptance_checks.is_empty());

    // Background jobs: two rows, each attached by its reporting thread, never by text.
    assert_eq!(view.background_jobs.len(), 2);
    let parent_job = view
        .background_jobs
        .iter()
        .find(|job| job.task_id == "bg-parent-1")
        .unwrap();
    assert_eq!(parent_job.worker_thread_id, None);
    assert!(parent_job.worker_thread_id.is_none());
    assert_eq!(
        (parent_job.kind.as_str(), parent_job.state.as_str()),
        ("shell", "failed")
    );
    assert_eq!(parent_job.title, "cargo test");
    assert_eq!(parent_job.elapsed_secs, Some(9));
    assert!(parent_job.stoppable);
    assert_eq!(parent_job.exit_code, Some(2));
    assert_eq!(parent_job.failure_reason.as_deref(), Some("test failed"));
    assert_eq!(parent_job.output_available, Some(true));
    assert_eq!(parent_job.output_tail.as_deref(), Some("FAIL src/x"));
    let worker_job = view
        .background_jobs
        .iter()
        .find(|job| job.task_id == "bg-worker-1")
        .unwrap();
    assert_eq!(
        worker_job.worker_thread_id.as_deref(),
        Some(worker.as_str())
    );
    assert_eq!(worker_job.title, "cargo clippy");
    assert_eq!(worker_job.exit_code, Some(0));
    assert!(worker_job.failure_reason.is_none());
    assert_eq!(
        worker_job.output_available,
        Some(true),
        "a recorded log path makes output available"
    );
    assert!(worker_job.output_tail.is_none());

    // Notices: the repeated-call loop is reported once for U2's attempt; no quiet notice is
    // emitted for the looping item, and completed work with missing checks is pending.
    let repeats: Vec<_> = view
        .notices
        .iter()
        .filter(|notice| notice.code == "repeat_calls")
        .collect();
    assert_eq!(repeats.len(), 1, "{:?}", view.notices);
    assert_eq!(repeats[0].attempt_id.as_deref(), Some(task.id.as_str()));
    assert_eq!(
        repeats[0].worker_thread_id.as_deref(),
        Some(worker.as_str())
    );
    assert!(repeats[0].reason.contains("Grep"));
    assert!(
        view.notices
            .iter()
            .all(|notice| !matches!(notice.code.as_str(), "stuck_quiet" | "possible_stall"))
    );
    let pending: Vec<_> = view
        .notices
        .iter()
        .filter(|notice| notice.code == "verification_pending")
        .collect();
    // Only completed tasks produce the checklist-complete notice: T-docs and T-fixtures are
    // complete with required checks missing, while T-controls is still in progress.
    assert!(
        pending
            .iter()
            .any(|notice| notice.task_id.as_deref() == Some("T-docs")
                && notice.reason == "Checklist complete · Verification pending.")
    );
    assert!(
        pending
            .iter()
            .all(|notice| notice.task_id.as_deref() != Some("T-controls"))
    );
    // Coalesced: at most one notice per (code, task, attempt, reason).
    let mut keys: Vec<_> = pending
        .iter()
        .map(|notice| {
            (
                notice.task_id.clone(),
                notice.attempt_id.clone(),
                notice.reason.clone(),
            )
        })
        .collect();
    let before = keys.len();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), before);
    assert_eq!(w.core.store.run_count(&w.lead).unwrap(), runs_before);
    // Reading the view again changes nothing.
    let again = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert_eq!(again.shared_tasks.len(), 8);
    assert_eq!(again.background_jobs.len(), 2);
    assert_eq!(w.core.store.run_count(&w.lead).unwrap(), runs_before);

    // Complete T-controls and every downstream gate: verification becomes verified, and the
    // pending notices and the repeat notice clear.
    w.core
        .store
        .finish_crew_goal_writer(&w.lead, &task.id, HEAD, &format!("Verified HEAD {HEAD}"))
        .unwrap();
    for (step, task_id) in [
        ("T-a11y", "t-a11y"),
        ("T-review", "t-review"),
        ("T-integrate", "t-integrate"),
        ("T-verify", "t-verify"),
        ("T-final", "t-final"),
    ] {
        claim_step(&w, &goal.id, step, task_id).unwrap();
        start_attempt(&w, task_id);
        succeed_attempt(&w, task_id, HEAD);
    }
    let verified = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert!(
        verified
            .shared_tasks
            .iter()
            .all(|task| task.verification == "verified"),
        "{verified:?}"
    );
    assert!(
        verified
            .notices
            .iter()
            .all(|notice| notice.code != "verification_pending" && notice.code != "repeat_calls"),
        "{:?}",
        verified.notices
    );
    let u2 = verified
        .workers
        .iter()
        .find(|worker| worker.bot_id == "U2")
        .unwrap();
    assert_eq!(u2.group, "settled");
    assert_eq!(u2.verified_result, Some(true));
    assert_eq!(u2.candidate_revision.as_deref(), Some(HEAD));
    let controls = verified
        .shared_tasks
        .iter()
        .find(|task| task.id == "T-controls")
        .unwrap();
    assert_eq!(controls.candidate_revision.as_deref(), Some(HEAD));
}
