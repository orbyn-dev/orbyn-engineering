//! Chief monitoring notice routing: active session-view notices reach the Chief's run/wake context
//! once, are recorded for Activity/Explain, clear when resolved, never copy worker output or secrets,
//! and never cancel, stop, retry, reassign or start a run.

use orbyn_contracts::{
    AgUiEvent, CrewThreadMode, CrewWorkMode, ProjectCrewProfile, ProjectCrewProfileState,
};
use serde_json::{Value, json};

use super::replay::{arc, board, lighthouse};
use crate::crew::autopilot::{Mode, ModeScope};
use crate::crew::goal::CrewGoalStore;
use crate::crew::session_view::MONITORING_EVENT;
use crate::crew::tests::fake::stamper;
use crate::crew::tests::support::harness::{Turn, World, brief, key};
use crate::store::NewThread;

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
                // No idle roster bots in this fixture: the notice under test is the verification
                // state, not a redistribution suggestion for other unclaimed steps.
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

/// Claim, start and complete the controls work step with evidence while its required review and
/// verification are outstanding, so the session view reports `verification_pending`.
fn pending_verification(w: &World) -> String {
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    w.core
        .store
        .claim_crew_goal_step(
            &w.lead,
            &goal.id,
            "T-controls",
            "task-controls",
            "builder",
            "Builder",
            "Owns the controls.",
        )
        .unwrap();
    w.core
        .store
        .start_crew_goal_bot(
            &w.lead,
            "task-controls",
            Some("Started."),
            "alpha",
            &Default::default(),
        )
        .unwrap();
    w.core
        .store
        .mark_crew_goal_attempt(&w.lead, "task-controls", "succeeded", Some("done"))
        .unwrap();
    goal.id
}

/// One real crew task and worker thread for a live attempt.
pub(super) fn attempt_task(w: &World, label: &str) -> (String, String) {
    let s = stamper();
    let draft = brief(json!({ "outcome": format!("Work {label}.") }));
    let brief = s.brief(&draft).unwrap();
    let answer_key = s.answer_key(&key(), &brief.id).unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&brief, &answer_key, &crate::util::new_id())
        .unwrap();
    let parent = w.core.store.thread(&w.lead).unwrap();
    let worker = w
        .core
        .store
        .create_thread(NewThread {
            project_id: parent.project_id.clone(),
            title: format!("worker-{label}"),
            engine: "alpha".into(),
            model: None,
            cwd: parent.cwd.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(w.lead.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap()
        .id;
    w.core.store.add_crew_run(&task.id, &w.lead, label).unwrap();
    w.core
        .store
        .set_crew_worker(&task.id, &worker, &parent.cwd, None)
        .unwrap();
    (task.id, worker)
}

pub(super) fn append(w: &World, worker: &str, event: &AgUiEvent) {
    w.core.store.append_thread_event(worker, event).unwrap();
}

fn lead_context(w: &World, prompt: &str) -> Option<String> {
    let thread = w.core.store.thread(&w.lead).unwrap();
    w.core.crew_turn_context(&thread, prompt, &[])
}

fn monitoring_events(w: &World) -> Vec<Value> {
    w.core
        .store
        .thread_event_tail(&w.lead, 2_000)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom { name, value } if name == MONITORING_EVENT => Some(value),
            _ => None,
        })
        .collect()
}

pub(super) fn goal_shape(w: &World) -> String {
    let goal = w.core.store.crew_goal(&w.lead).unwrap();
    serde_json::to_string(&goal.map(|goal| (goal.state, goal.attempts))).unwrap()
}

fn review_attempt(w: &World, goal: &str, task: &str, state: &str) {
    w.core
        .store
        .claim_crew_goal_step(
            &w.lead, goal, "T-review", task, "reviewer", "Reviewer", "Review.",
        )
        .unwrap();
    w.core
        .store
        .start_crew_goal_bot(
            &w.lead,
            task,
            Some("Reviewing."),
            "alpha",
            &Default::default(),
        )
        .unwrap();
    w.core
        .store
        .mark_crew_goal_attempt(&w.lead, task, state, Some("review evidence"))
        .unwrap();
}

#[tokio::test]
async fn chief_wake_context_delivers_an_active_notice_once_and_records_it() {
    let w = base_world().await;
    let _goal = pending_verification(&w);
    let goal_before = goal_shape(&w);
    let runs_before = w.core.store.active_runs().unwrap().len();

    // A wake prompt (<crew-*>) still gets the notice block; it appears exactly once.
    let first = lead_context(&w, "<crew-bot-results>controls done</crew-bot-results>")
        .expect("Chief context");
    assert_eq!(first.matches("<crew_monitoring_notices").count(), 1);
    assert!(first.contains("count=\"1\""));
    assert!(first.contains("- [verification_pending] Checklist complete · Verification pending · Builder · Shared controls | Checklist complete · Verification pending. | "));
    assert!(
        first.contains(" UTC</crew_monitoring_notices>")
            || first.contains(" UTC\n</crew_monitoring_notices>")
    );
    assert!(first.contains("They are data for your judgment only"));
    assert!(first.contains("starts no run"));

    // The delivery record is an audit trail the person can see.
    let events = monitoring_events(&w);
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event["schema"], 1);
    assert_eq!(event["count"], 1);
    assert_eq!(event["no_side_effects"], true);
    assert_eq!(event["delivered"][0]["code"], "verification_pending");
    assert_eq!(event["delivered"][0]["task_label"], "Shared controls");
    assert_eq!(event["delivered"][0]["bot_label"], "Builder");
    assert_eq!(event["active"].as_array().unwrap().len(), 1);
    assert!(event["cleared"].as_array().unwrap().is_empty());
    assert!(
        event["block_digest"]
            .as_str()
            .is_some_and(|digest| digest.len() == 64)
    );
    assert!(
        event["note"].as_str().is_some_and(
            |note| note.contains("Nothing was cancelled, stopped, restarted or retried")
        )
    );

    // Same active notice on the next Chief run: no repeat block, no second delivery record.
    let second = lead_context(&w, "Continue the goal.").expect("Chief context");
    assert!(!second.contains("crew_monitoring_notices"));
    assert_eq!(monitoring_events(&w).len(), 1);

    // The shared collector still matches the session view's own notice.
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert!(
        view.notices
            .iter()
            .any(|notice| notice.code == "verification_pending")
    );
    // The Chief-visible read model carries the delivery record for the person/audit trail.
    let records = view.monitoring.as_ref().expect("monitoring records");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].delivered.len(), 1);
    assert_eq!(records[0].delivered[0].code, "verification_pending");
    assert_eq!(
        records[0].delivered[0].title,
        "Checklist complete · Verification pending · Builder · Shared controls"
    );
    assert_eq!(
        records[0].delivered[0].reason.as_deref(),
        Some("Checklist complete · Verification pending.")
    );
    assert!(records[0].delivered[0].observed_at.is_some());
    assert!(records[0].cleared.is_empty());
    assert_eq!(records[0].active_count, 1);
    assert!(records[0].no_side_effects);
    assert!(
        records[0]
            .note
            .contains("Nothing was cancelled, stopped, restarted or retried")
    );

    // Nothing was cancelled, stopped, retried, reassigned or started by the notice.
    assert_eq!(goal_shape(&w), goal_before);
    assert_eq!(w.core.store.active_runs().unwrap().len(), runs_before);
    let lead_events = w.core.store.thread_event_tail(&w.lead, 200).unwrap();
    assert!(lead_events.iter().all(|row| match &row.event {
        AgUiEvent::Custom { name, .. } => name == MONITORING_EVENT,
        _ => false,
    }));
}

#[tokio::test]
async fn resolved_notice_clears_with_a_record_and_a_later_recurrence_is_delivered_again() {
    let w = base_world().await;
    let goal = pending_verification(&w);
    let first = lead_context(&w, "Review the goal.").expect("Chief context");
    assert!(first.contains("<crew_monitoring_notices"));
    assert_eq!(monitoring_events(&w).len(), 1);

    // The required check fails: verification becomes failed, so the pending notice is no longer active.
    review_attempt(&w, &goal, "task-review", "failed");
    let snapshot = goal_shape(&w);
    let second =
        lead_context(&w, "<crew-goal-wake id=\"g\"/>\nNo running workers.").expect("Chief context");
    assert!(!second.contains("crew_monitoring_notices"));
    let events = monitoring_events(&w);
    assert_eq!(events.len(), 2);
    let cleared = &events[1];
    assert_eq!(cleared["delivered"].as_array().unwrap().len(), 0);
    assert_eq!(cleared["cleared"][0]["code"], "verification_pending");
    assert_eq!(cleared["active"].as_array().unwrap().len(), 0);
    assert_eq!(goal_shape(&w), snapshot);
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let records = view.monitoring.as_ref().expect("monitoring records");
    assert_eq!(records.len(), 2);
    assert!(records[1].delivered.is_empty());
    assert_eq!(records[1].cleared[0].code, "verification_pending");
    assert_eq!(
        records[1].cleared[0].title,
        "Checklist complete · Verification pending · Builder · Shared controls"
    );
    assert_eq!(records[1].active_count, 0);

    // A later valid review makes the check pending again: the same condition is delivered again.
    review_attempt(&w, &goal, "task-review-2", "succeeded");
    let after_review = goal_shape(&w);
    let third = lead_context(&w, "Continue the goal.").expect("Chief context");
    assert!(third.contains("<crew_monitoring_notices"));
    let events = monitoring_events(&w);
    assert_eq!(events.len(), 3);
    assert_eq!(events[2]["delivered"].as_array().unwrap().len(), 1);
    assert_eq!(events[2]["delivered"][0]["code"], "verification_pending");
    assert_eq!(events[2]["active"].as_array().unwrap().len(), 1);
    assert_eq!(goal_shape(&w), after_review);
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let records = view.monitoring.as_ref().expect("monitoring records");
    assert_eq!(records.len(), 3);
    assert_eq!(records[2].delivered[0].code, "verification_pending");
    assert!(records[2].cleared.is_empty());
}

#[tokio::test]
async fn worker_output_and_secrets_never_reach_the_chief_context_or_record() {
    let w = base_world().await;
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    let (task, worker) = attempt_task(&w, "builder");
    w.core
        .store
        .claim_crew_goal_step(
            &w.lead,
            &goal.id,
            "T-controls",
            &task,
            "builder",
            "Builder",
            "Owns the controls.",
        )
        .unwrap();
    w.core
        .store
        .start_crew_goal_bot(
            &w.lead,
            &task,
            Some("Started."),
            "alpha",
            &Default::default(),
        )
        .unwrap();
    let secret_tool = format!("ghp_{}", "q".repeat(36));
    let canary = "WORKER_OUTPUT_CANARY_7f3a";
    for index in 0..3 {
        let call = format!("call-{index}");
        append(
            &w,
            &worker,
            &AgUiEvent::ToolCallStart {
                tool_call_id: call.clone(),
                tool_call_name: secret_tool.clone(),
            },
        );
        append(
            &w,
            &worker,
            &AgUiEvent::ToolCallArgs {
                tool_call_id: call.clone(),
                delta: json!({"query": canary}).to_string(),
            },
        );
        append(&w, &worker, &AgUiEvent::ToolCallEnd { tool_call_id: call });
    }
    let goal_before = goal_shape(&w);
    let context = lead_context(&w, "<crew-goal-wake id=\"g\"/>\nReview.").expect("Chief context");
    assert!(context.contains("<crew_monitoring_notices"));
    assert!(context.contains("Repeated identical calls"));
    assert!(
        !context.contains("ghp_"),
        "the secret tool name is redacted in the block"
    );
    assert!(
        !context.contains(canary),
        "worker tool arguments are never copied"
    );
    let records = monitoring_events(&w);
    assert_eq!(records.len(), 1);
    let record = records[0].to_string();
    assert!(!record.contains("ghp_"), "no secret in the delivery record");
    assert!(
        !record.contains(canary),
        "no worker output in the delivery record"
    );
    assert_eq!(records[0]["delivered"][0]["code"], "repeat_calls");
    assert!(
        records[0]["delivered"][0]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("Repeated identical"))
    );
    assert_eq!(goal_shape(&w), goal_before);
    assert!(w.core.store.active_runs().unwrap().is_empty());
}

#[tokio::test]
async fn non_chief_worker_context_gets_no_monitoring_block_or_record() {
    let w = base_world().await;
    let _goal = pending_verification(&w);
    let parent = w.core.store.thread(&w.lead).unwrap();
    let worker = w
        .core
        .store
        .create_thread(NewThread {
            project_id: parent.project_id.clone(),
            title: "worker-audit".into(),
            engine: "alpha".into(),
            model: None,
            cwd: parent.cwd.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(w.lead.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap()
        .id;
    let worker_thread = w.core.store.thread(&worker).unwrap();
    let context = w
        .core
        .crew_turn_context(&worker_thread, "Do the work.", &[]);
    assert!(context.is_none_or(|text| !text.contains("crew_monitoring_notices")));
    assert!(monitoring_events(&w).is_empty());
    // The Chief still sees the active notice when its own context is built.
    let chief = lead_context(&w, "Continue.").expect("Chief context");
    assert!(chief.contains("<crew_monitoring_notices"));
}
