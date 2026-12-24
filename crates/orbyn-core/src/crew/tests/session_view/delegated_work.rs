//! G11 delegated-work status: states, disjoint counts, honest verification, unknown cases, and
//! additive contract roundtrip. Synthetic Lighthouse state only; never real text.

use orbyn_contracts::{
    AgUiEvent, CrewThreadMode, CrewWorkMode, DirectBotAction, DirectBotMessageStatus,
    ProjectCrewProfile, ProjectCrewProfileState, SessionDelegatedWork, ThreadSessionView,
};
use serde_json::json;

use super::super::replay::{
    HEAD, arc, board, claim_step, lighthouse, single_lane, start_attempt, succeed_attempt,
};
use crate::crew::autopilot::{Mode, ModeScope};
use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::support::harness::{Turn, World};
use crate::store::{NewDirectBotMessage, NewThread};

fn save_profile(w: &World, project_id: &str) {
    w.core
        .store
        .save_project_crew_profile(
            &ProjectCrewProfile {
                project_id: project_id.to_owned(),
                state: ProjectCrewProfileState::Ready,
                stale_reasons: Vec::new(),
                default_thread_mode: Some(CrewThreadMode::Team),
                chief_comms_mode: None,
                work_mode: CrewWorkMode::Isolated,
                max_parallel_bots: 4,
                turn_budget: 20,
                chief_wake_ceiling: None,
                execution_policy: None,
                cleanup_worktrees: true,
                max_depth: 1,
                checks: Vec::new(),
                detected_stack: Vec::new(),
                roster: Vec::new(),
                updated_at: None,
                bot_sunglasses: Default::default(),
            },
            "test",
        )
        .unwrap();
}

pub(super) async fn base_world() -> World {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project);
    w.core
        .set_crew_autopilot_mode(&ModeScope::Crew(w.lead.clone()), Mode::Full)
        .unwrap();
    w
}

async fn status(w: &World) -> SessionDelegatedWork {
    w.core
        .crew_thread_session(&w.lead)
        .await
        .unwrap()
        .delegated_work
        .expect("delegated_work is always present")
}

fn assert_counts(got: &SessionDelegatedWork, expected: (u32, u32, u32, u32, u32, u32, u32, u32)) {
    assert_eq!(
        (
            got.running_workers,
            got.waiting_workers,
            got.open_tasks,
            got.awaiting_verification,
            got.blocked_tasks,
            got.ready_tasks,
            got.running_jobs,
            got.queued_direct_messages,
        ),
        expected,
        "running, waiting, open, awaiting, blocked, ready, jobs, queued"
    );
}

/// Claim, start and succeed all three steps of the minimal lane with fresh HEAD evidence.
pub(super) fn complete_lane(w: &World) {
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, single_lane(), None)
        .unwrap();
    for (step, task) in [
        ("u1-work", "t-u1-work"),
        ("u1-check", "t-u1-check"),
        ("u1-review", "t-u1-review"),
    ] {
        claim_step(w, &goal.id, step, task).unwrap();
        start_attempt(w, task);
        succeed_attempt(w, task, HEAD);
    }
}

pub(super) fn pending_work(w: &World) {
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    claim_step(w, &goal.id, "T-controls", "task-controls").unwrap();
    start_attempt(w, "task-controls");
    succeed_attempt(w, "task-controls", HEAD);
}

#[tokio::test]
async fn no_delegation_reads_none_with_zero_counts() {
    let w = base_world().await;
    let s = status(&w).await;
    assert_eq!(s.state, "none");
    assert_eq!(s.reason, None);
    assert_counts(&s, (0, 0, 0, 0, 0, 0, 0, 0));
    assert!(!s.at.is_empty());
}

#[tokio::test]
async fn running_worker_and_open_blocked_ready_tasks_are_exact_and_disjoint() {
    let w = base_world().await;
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    claim_step(&w, &goal.id, "T-controls", "task-controls").unwrap();
    start_attempt(&w, "task-controls");
    let s = status(&w).await;
    assert_eq!(s.state, "work_remaining");
    assert_eq!(s.reason, None);
    // T-controls open; T-a11y/T-review/T-integrate/T-verify/T-final blocked; T-docs/T-fixtures ready.
    assert_counts(&s, (1, 0, 1, 0, 5, 2, 0, 0));
}

#[tokio::test]
async fn queued_worker_counts_as_waiting_and_open() {
    let w = base_world().await;
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    // Claimed but never started: attempt queued -> waiting worker; live step -> open.
    claim_step(&w, &goal.id, "T-controls", "task-controls").unwrap();
    let s = status(&w).await;
    assert_eq!(s.state, "work_remaining");
    assert_counts(&s, (0, 1, 1, 0, 5, 2, 0, 0));
}

#[tokio::test]
async fn failed_attempt_keeps_worker_waiting_and_task_ready() {
    let w = base_world().await;
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    claim_step(&w, &goal.id, "T-controls", "task-controls").unwrap();
    start_attempt(&w, "task-controls");
    w.core
        .store
        .mark_crew_goal_attempt(&w.lead, "task-controls", "failed", Some("check failed"))
        .unwrap();
    let s = status(&w).await;
    assert_eq!(s.state, "work_remaining");
    // T-controls is not passed, so it is ready again; its worker needs attention.
    assert_counts(&s, (0, 1, 0, 0, 5, 3, 0, 0));
}

#[tokio::test]
async fn pending_verification_is_awaiting_and_never_complete() {
    let w = base_world().await;
    pending_work(&w);
    let s = status(&w).await;
    assert_eq!(s.state, "work_remaining");
    // T-controls checklist complete but required checks/reviews pending; downstream blocked/ready split.
    assert_counts(&s, (0, 0, 0, 1, 3, 4, 0, 0));
}

#[tokio::test]
async fn complete_only_with_verified_evidence_and_settled_workers() {
    let w = base_world().await;
    complete_lane(&w);
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let s = view.delegated_work.expect("delegated work");
    assert_eq!(s.state, "complete");
    assert_eq!(s.reason, None);
    assert_counts(&s, (0, 0, 0, 0, 0, 0, 0, 0));
    assert!(
        view.shared_tasks
            .iter()
            .all(|task| task.state == "completed")
    );
    assert!(
        view.shared_tasks
            .iter()
            .all(|task| matches!(task.verification.as_str(), "verified" | "not_required"))
    );
}

#[tokio::test]
async fn checklist_completed_without_required_verification_is_not_complete() {
    let w = base_world().await;
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    claim_step(&w, &goal.id, "T-controls", "task-controls").unwrap();
    start_attempt(&w, "task-controls");
    // The worker reports the step succeeded with a general summary, but its required review and
    // check have not run: a task checklist alone never completes delegated work.
    w.core
        .store
        .mark_crew_goal_attempt(&w.lead, "task-controls", "succeeded", Some("done"))
        .unwrap();
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let controls = view
        .shared_tasks
        .iter()
        .find(|task| task.id == "T-controls")
        .unwrap();
    assert_eq!(controls.state, "completed");
    assert_eq!(controls.verification, "pending");
    let s = view.delegated_work.expect("delegated work");
    assert_eq!(s.state, "work_remaining");
    // T-controls awaiting verification; three downstream steps blocked and four ready.
    assert_counts(&s, (0, 0, 0, 1, 3, 4, 0, 0));
}

#[tokio::test]
async fn queued_and_accepted_direct_messages_and_running_jobs_are_counted() {
    let w = base_world().await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    let mut ids = Vec::new();
    for (n, action) in [(1, DirectBotAction::Queue), (2, DirectBotAction::Queue)] {
        let (message, _) = w
            .core
            .store
            .begin_direct_bot_message(NewDirectBotMessage {
                thread_id: &w.lead,
                project_id: &project,
                bot_id: "builder",
                client_message_id: &format!("g11-direct-{n}"),
                action,
            })
            .unwrap();
        ids.push(message.id);
    }
    // One accepted is still waiting delivery; delivered/declined are not pending.
    w.core
        .store
        .set_direct_bot_message(&ids[1], DirectBotMessageStatus::Accepted, None, None, None)
        .unwrap();
    for (n, status) in [
        (3, DirectBotMessageStatus::Delivered),
        (4, DirectBotMessageStatus::Declined),
    ] {
        let (message, _) = w
            .core
            .store
            .begin_direct_bot_message(NewDirectBotMessage {
                thread_id: &w.lead,
                project_id: &project,
                bot_id: "builder",
                client_message_id: &format!("g11-direct-{n}"),
                action: DirectBotAction::Queue,
            })
            .unwrap();
        w.core
            .store
            .set_direct_bot_message(&message.id, status, None, None, None)
            .unwrap();
    }
    w.core
        .store
        .append_thread_event(
            &w.lead,
            &AgUiEvent::Custom {
                name: "background.task.started".into(),
                value: json!({
                    "taskId": "g11-job-1",
                    "kind": "shell",
                    "command": "cargo test secret-title-never-in-status",
                    "stoppable": true,
                }),
            },
        )
        .unwrap();
    let s = status(&w).await;
    assert_eq!(s.state, "work_remaining");
    assert_counts(&s, (0, 0, 0, 0, 0, 0, 1, 2));
    let wire = serde_json::to_string(&s).unwrap();
    assert!(
        !wire.contains("secret-title-never-in-status"),
        "no job title/text leak"
    );
}

#[tokio::test]
async fn untrusted_and_scratch_threads_read_unknown_with_zero_counts() {
    let w = base_world().await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    w.core.store.untrust_project_for_test(&project);
    let s = status(&w).await;
    assert_eq!(s.state, "unknown");
    assert_eq!(s.reason.as_deref(), Some("untrusted_project"));
    assert_counts(&s, (0, 0, 0, 0, 0, 0, 0, 0));
    w.core.store.trust_project(&project, "test").unwrap();
    let parent = w.core.store.thread(&w.lead).unwrap();
    let scratch = w
        .core
        .store
        .create_thread(NewThread {
            project_id: project,
            title: "scratch".into(),
            engine: "alpha".into(),
            model: None,
            cwd: parent.cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: true,
        })
        .unwrap()
        .id;
    let view = w.core.crew_thread_session(&scratch).await.unwrap();
    let s = view.delegated_work.expect("delegated work");
    assert_eq!(s.state, "unknown");
    assert_eq!(s.reason.as_deref(), Some("scratch_thread"));
    assert_counts(&s, (0, 0, 0, 0, 0, 0, 0, 0));
}

#[tokio::test]
async fn a_running_job_after_two_hundred_finished_ids_is_visible_and_blocks_completion() {
    let w = base_world().await;
    for n in 0..200 {
        w.core
            .store
            .append_thread_event(
                &w.lead,
                &AgUiEvent::Custom {
                    name: "background.task.ended".into(),
                    value: json!({"taskId": format!("a-{n}"), "state": "finished"}),
                },
            )
            .unwrap();
    }
    w.core
        .store
        .append_thread_event(
            &w.lead,
            &AgUiEvent::Custom {
                name: "background.task.started".into(),
                value: json!({"taskId": "z-running", "kind": "shell"}),
            },
        )
        .unwrap();

    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert_eq!(view.background_jobs.len(), 200);
    assert_eq!(view.background_jobs[0].task_id, "z-running");
    let work = view.delegated_work.unwrap();
    assert_eq!(work.state, "work_remaining");
    assert_eq!(work.running_jobs, 1);
}

#[tokio::test]
async fn capped_running_job_history_reads_unknown_data_incomplete() {
    let w = base_world().await;
    for n in 0..200 {
        w.core
            .store
            .append_thread_event(
                &w.lead,
                &AgUiEvent::Custom {
                    name: "background.task.started".into(),
                    value: json!({
                        "taskId": format!("g11-cap-{n}"),
                        "kind": "shell",
                        "command": format!("cargo test {n}"),
                        "stoppable": true,
                    }),
                },
            )
            .unwrap();
    }
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert_eq!(view.background_jobs.len(), 200);
    let s = view.delegated_work.expect("delegated work");
    assert_eq!(s.state, "unknown");
    assert_eq!(s.reason.as_deref(), Some("data_incomplete"));
    assert_eq!(s.running_jobs, 200);
}

#[tokio::test]
async fn session_view_roundtrips_additively_and_older_payloads_still_parse() {
    let w = base_world().await;
    pending_work(&w);
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let raw = serde_json::to_value(&view).unwrap();
    assert!(raw.get("delegated_work").is_some());
    let parsed: ThreadSessionView = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(&parsed.delegated_work).unwrap(),
        raw["delegated_work"]
    );
    // An older payload without the field still parses; the additive field stays optional.
    let mut older = raw;
    older.as_object_mut().unwrap().remove("delegated_work");
    let parsed: ThreadSessionView = serde_json::from_value(older).unwrap();
    assert!(parsed.delegated_work.is_none());
    // A full status roundtrips with reason and all counts.
    let full = SessionDelegatedWork {
        state: "unknown".into(),
        reason: Some("data_incomplete".into()),
        at: "2026-12-17T00:00:00Z".into(),
        running_workers: 1,
        waiting_workers: 2,
        open_tasks: 3,
        awaiting_verification: 4,
        blocked_tasks: 5,
        ready_tasks: 6,
        running_jobs: 7,
        queued_direct_messages: 8,
    };
    let json = serde_json::to_value(&full).unwrap();
    let back: SessionDelegatedWork = serde_json::from_value(json).unwrap();
    assert_eq!(
        serde_json::to_value(&back).unwrap(),
        serde_json::to_value(&full).unwrap()
    );
}
