//! Chief checkpoint request + acknowledgement: once per quiet/stall episode, an honest answer from
//! the worker's own report/progress (never fabricated), no cancellation or ownership change, the
//! worker context ask and the session-view read model.

use orbyn_contracts::{
    AgUiEvent, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    PermissionMode, ProjectCrewProfile, ProjectCrewProfileState, ThreadSessionView,
};
use serde_json::{Value, json};

use super::replay::{arc, board, lighthouse};
use crate::crew::autopilot::{Mode, ModeScope};
use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::fake::stamper;
use crate::crew::tests::support::harness::{Turn, World, brief, key};
use crate::governance::approvals::RunScope;
use crate::store::{Admission, NewThread};
use crate::tools::mcp::McpBinding;
use crate::util::{format_unix, unix_now};

struct Fixture {
    w: World,
    project: String,
    goal: orbyn_contracts::CrewGoal,
    lead: McpBinding,
    worker: String,
    worker_run: String,
    task: String,
}

fn bot(id: &str, name: &str, role: CrewBotRole, provider: &str) -> CrewBotConfig {
    CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
        id: id.to_owned(),
        name: name.to_owned(),
        role,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".to_owned(),
        provider: provider.to_owned(),
        model: "default".to_owned(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
    }
}

fn save_profile(w: &World, project_id: &str) {
    w.core
        .store
        .save_project_crew_profile(
            &ProjectCrewProfile {
                project_id: project_id.to_owned(),
                state: ProjectCrewProfileState::Ready,
                stale_reasons: Vec::new(),
                default_thread_mode: Some(CrewThreadMode::Team),
                work_mode: CrewWorkMode::Isolated,
                max_parallel_bots: 4,
                turn_budget: 20,
                chief_wake_ceiling: None,
                execution_policy: None,
                cleanup_worktrees: true,
                max_depth: 1,
                checks: Vec::new(),
                detected_stack: Vec::new(),
                roster: vec![
                    bot("builder", "Builder", CrewBotRole::Builder, "alpha"),
                    bot("reviewer", "Reviewer", CrewBotRole::Reviewer, "codex"),
                    bot("tester", "Tester", CrewBotRole::Tester, "codex"),
                ],
                updated_at: None,
                bot_sunglasses: Default::default(),
            },
            "test",
        )
        .unwrap();
}

/// One real crew task and worker thread for the goal attempt.
fn attempt_task(w: &World, label: &str) -> (String, String) {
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

fn claim(w: &World, goal_id: &str, step: &str, task: &str) {
    w.core
        .store
        .claim_crew_goal_step(
            &w.lead,
            goal_id,
            step,
            task,
            "builder",
            "Builder",
            "Owns the step.",
        )
        .unwrap();
}

fn start(w: &World, task: &str) {
    w.core
        .store
        .start_crew_goal_bot(
            &w.lead,
            task,
            Some("Started."),
            "alpha",
            &Default::default(),
        )
        .unwrap();
}

fn backdate(w: &World, goal_id: &str, task: &str, seconds: i64) {
    let old = format_unix(unix_now() - seconds);
    w.core
        .store
        .mutate_current_crew_goal(&w.lead, goal_id, false, |goal| {
            if let Some(attempt) = goal
                .attempts
                .iter_mut()
                .find(|attempt| attempt.task_id == task)
            {
                attempt.started_at = Some(old.clone());
            }
            Ok(true)
        })
        .unwrap();
}

fn binding(thread: &str, project: &str, run_id: &str) -> McpBinding {
    McpBinding {
        scope: RunScope {
            run_id: run_id.to_owned(),
            thread_id: thread.to_owned(),
            project_id: project.to_owned(),
            engine: "alpha".into(),
            family: "alpha".into(),
            mode: PermissionMode::Supervised,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    }
}

/// Moves a worker's recorded events back so the fixture reads as quiet without sleeping. The test
/// harness's own helpers edit the world database directly the same way.
fn backdate_thread_events(w: &World, thread: &str, seconds: i64) {
    let mut dir = w.repo.clone();
    let db = loop {
        if let Some(candidate) = ["data/orbyn.sqlite3", "orbyn.sqlite3"]
            .iter()
            .map(|relative| dir.join(relative))
            .find(|candidate| candidate.is_file())
        {
            break candidate;
        }
        assert!(dir.pop(), "the world database exists under the repo");
    };
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    conn.execute(
        "UPDATE thread_events SET ts = ?1 WHERE thread_id = ?2",
        rusqlite::params![format_unix(unix_now() - seconds), thread],
    )
    .unwrap();
}

async fn fixture() -> Fixture {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project);
    w.core
        .set_crew_autopilot_mode(&ModeScope::Crew(w.lead.clone()), Mode::Full)
        .unwrap();
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    let (task, worker) = attempt_task(&w, "builder");
    claim(&w, &goal.id, "T-controls", &task);
    start(&w, &task);
    backdate(&w, &goal.id, &task, 400);
    let worker_run = w
        .core
        .store
        .admit_run(Admission {
            thread_id: &worker,
            prompt: "work",
            actor: "user",
        })
        .unwrap();
    let lead_run = w
        .core
        .store
        .admit_run(Admission {
            thread_id: &w.lead,
            prompt: "lead",
            actor: "person:crew_goal",
        })
        .unwrap();
    backdate_thread_events(&w, &worker, 400);
    let lead = binding(&w.lead, &project, &lead_run.id);
    Fixture {
        w,
        project,
        goal,
        lead,
        worker,
        worker_run: worker_run.id,
        task,
    }
}

async fn ask(f: &Fixture, step: &str, note: Option<&str>) -> Value {
    let mut args = json!({"action": "checkpoint", "goal_id": f.goal.id, "step_id": step});
    if let Some(note) = note {
        args["note"] = json!(note);
    }
    f.w.core.crew_delegate_tool(&f.lead, &args).await.unwrap()
}

fn append(w: &World, worker: &str, event: &AgUiEvent) {
    w.core.store.append_thread_event(worker, event).unwrap();
}

fn worker_checkpoint<'a>(
    view: &'a ThreadSessionView,
    bot_id: &str,
) -> &'a orbyn_contracts::SessionCheckpoint {
    view.workers
        .iter()
        .find(|worker| worker.bot_id == bot_id)
        .and_then(|worker| worker.checkpoint.as_ref())
        .expect("worker checkpoint")
}

#[tokio::test]
async fn chief_checkpoint_ask_is_once_per_episode_and_never_cancels() {
    let f = fixture().await;
    let note = "check <these> & keep going";
    let events_before =
        f.w.core
            .store
            .thread_event_tail(&f.worker, 16)
            .unwrap()
            .len();
    let first = ask(&f, "T-controls", Some(note)).await;
    assert_eq!(first["deduplicated"].as_bool(), Some(false));
    assert_eq!(first["checkpoint"]["state"], "requested");
    assert!(first["checkpoint"].get("acknowledged_at").is_none());
    assert_eq!(first["checkpoint"]["note"], note);
    assert_eq!(first["attempt_id"], f.task.as_str());

    // Same attempt + same quiet/stall episode: no second ask, no second queued message.
    let second = ask(&f, "T-controls", None).await;
    assert_eq!(second["deduplicated"].as_bool(), Some(true));
    assert_eq!(
        second["checkpoint"]["requested_at"],
        first["checkpoint"]["requested_at"]
    );
    assert_eq!(
        f.w.core
            .store
            .pending_crew_checkpoint_requests(&f.w.lead)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(f.w.core.store.list_queue(&f.worker).unwrap().len(), 1);

    // Nothing was cancelled, stopped, restarted or reassigned.
    let goal = f.w.core.store.crew_goal(&f.w.lead).unwrap().unwrap();
    assert_eq!(goal.state, "active");
    let attempt = goal.attempts.iter().find(|a| a.task_id == f.task).unwrap();
    assert_eq!(attempt.state, "running");
    assert!(attempt.superseded_at.is_none());
    assert_eq!(
        f.w.core
            .store
            .thread(&f.worker)
            .unwrap()
            .active_run
            .map(|run| run.id),
        Some(f.worker_run.clone())
    );
    assert_eq!(
        f.w.core
            .store
            .thread_event_tail(&f.worker, 16)
            .unwrap()
            .len(),
        events_before,
        "the ask adds no run, stop or cancellation event"
    );

    // Read model: worker row, attempt row and one pending notice; pending stays pending honestly.
    let view = f.w.core.crew_thread_session(&f.w.lead).await.unwrap();
    let checkpoint = worker_checkpoint(&view, "builder");
    assert_eq!(checkpoint.state, "requested");
    assert_eq!(checkpoint.episode, "stuck_quiet");
    assert_eq!(checkpoint.note.as_deref(), Some(note));
    assert!(checkpoint.acknowledged_at.is_none());
    assert!(checkpoint.acknowledged_by.is_none());
    let task = view
        .shared_tasks
        .iter()
        .find(|task| task.id == "T-controls")
        .unwrap();
    let attempt = task.attempts.iter().find(|a| a.task_id == f.task).unwrap();
    assert_eq!(
        attempt.checkpoint.as_ref().map(|c| c.state.as_str()),
        Some("requested")
    );
    let notice = view
        .notices
        .iter()
        .find(|notice| notice.code == "checkpoint_requested")
        .expect("checkpoint notice");
    assert_eq!(notice.tone, "warning");
    assert_eq!(notice.task_id.as_deref(), Some("T-controls"));
    assert_eq!(notice.attempt_id.as_deref(), Some(f.task.as_str()));
    assert_eq!(notice.worker_thread_id.as_deref(), Some(f.worker.as_str()));
    assert_eq!(
        notice.checkpoint.as_ref().map(|c| c.state.as_str()),
        Some("requested")
    );
    assert!(
        view.notices
            .iter()
            .all(|notice| notice.code != "checkpoint_acknowledged")
    );
}

#[tokio::test]
async fn checkpoint_stays_pending_until_a_real_worker_report_or_progress() {
    let f = fixture().await;
    ask(&f, "T-controls", Some("How is it going?")).await;

    // Run boundaries and outcome metadata are activity, not an answer.
    append(
        &f.w,
        &f.worker,
        &AgUiEvent::RunStarted {
            thread_id: f.worker.clone(),
            run_id: "r1".into(),
        },
    );
    append(
        &f.w,
        &f.worker,
        &AgUiEvent::Custom {
            name: "tool.outcome".into(),
            value: json!({"toolCallId": "c1", "outcome": "success"}),
        },
    );
    append(
        &f.w,
        &f.worker,
        &AgUiEvent::RunFinished {
            thread_id: f.worker.clone(),
            run_id: "r1".into(),
            outcome: None,
        },
    );
    let view = f.w.core.crew_thread_session(&f.w.lead).await.unwrap();
    assert_eq!(worker_checkpoint(&view, "builder").state, "requested");
    assert!(
        worker_checkpoint(&view, "builder")
            .acknowledged_at
            .is_none()
    );
    assert!(
        view.notices
            .iter()
            .any(|notice| notice.code == "checkpoint_requested")
    );
    assert!(
        f.w.core
            .store
            .pending_crew_checkpoint_requests(&f.w.lead)
            .unwrap()
            .len()
            == 1
    );

    // A real worker text report after the ask is the answer; the first observation is kept.
    append(
        &f.w,
        &f.worker,
        &AgUiEvent::TextMessageEnd {
            message_id: "m1".into(),
        },
    );
    let view = f.w.core.crew_thread_session(&f.w.lead).await.unwrap();
    let checkpoint = worker_checkpoint(&view, "builder");
    assert_eq!(checkpoint.state, "acknowledged");
    assert_eq!(checkpoint.acknowledged_by.as_deref(), Some("report"));
    assert!(checkpoint.acknowledged_at.is_some());
    assert!(
        view.notices
            .iter()
            .any(|notice| notice.code == "checkpoint_acknowledged" && notice.tone == "neutral")
    );
    assert!(
        view.notices
            .iter()
            .all(|notice| notice.code != "checkpoint_requested")
    );
    let stored = f.w.core.store.crew_checkpoint_requests(&f.w.lead).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].acknowledged_by.as_deref(), Some("report"));
    assert!(
        f.w.core
            .store
            .pending_crew_checkpoint_requests(&f.w.lead)
            .unwrap()
            .is_empty()
    );

    // A later report never rewrites the first acknowledgement.
    append(
        &f.w,
        &f.worker,
        &AgUiEvent::TextMessageEnd {
            message_id: "m2".into(),
        },
    );
    let _ = f.w.core.crew_thread_session(&f.w.lead).await.unwrap();
    let stored = f.w.core.store.crew_checkpoint_requests(&f.w.lead).unwrap();
    assert_eq!(stored[0].acknowledged_at, checkpoint.acknowledged_at);
}

#[tokio::test]
async fn checkpoint_refuses_non_lead_unknown_targets_and_bad_notes() {
    let f = fixture().await;
    let base = json!({"action": "checkpoint", "goal_id": f.goal.id, "step_id": "T-controls"});
    let call = |binding: &McpBinding, args: Value| {
        let core = f.w.core.clone();
        let binding = binding.clone();
        async move { core.crew_delegate_tool(&binding, &args).await }
    };

    // Only the goal's lead: a worker's own binding is refused.
    let worker_binding = binding(&f.worker, &f.project, &f.worker_run);
    let error = call(&worker_binding, base.clone()).await.unwrap_err();
    assert!(format!("{error:?}").to_lowercase().contains("lead"));

    for args in [
        json!({"action": "checkpoint", "goal_id": "g-missing", "step_id": "T-controls"}),
        json!({"action": "checkpoint", "goal_id": f.goal.id, "step_id": "nope"}),
        json!({"action": "checkpoint", "goal_id": f.goal.id, "step_id": "T-controls", "extra": 1}),
        json!({"action": "checkpoint", "goal_id": f.goal.id, "step_id": "T-controls", "note": "x".repeat(501)}),
        json!({"action": "checkpoint", "goal_id": f.goal.id, "step_id": "T-controls", "note": "two\nlines"}),
        json!({"action": "checkpoint", "goal_id": f.goal.id, "step_id": "T-controls", "note": format!("token ghp_{}", "q".repeat(36))}),
    ] {
        assert!(call(&f.lead, args).await.is_err());
    }

    // A running attempt with no worker thread is refused, not asked.
    claim(&f.w, &f.goal.id, "T-docs", "task-orphan");
    start(&f.w, "task-orphan");
    backdate(&f.w, &f.goal.id, "task-orphan", 400);
    let error = call(
        &f.lead,
        json!({"action": "checkpoint", "goal_id": f.goal.id, "step_id": "T-docs"}),
    )
    .await
    .unwrap_err();
    assert!(format!("{error:?}").to_lowercase().contains("worker"));
    assert!(
        f.w.core
            .store
            .crew_checkpoint_requests(&f.w.lead)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn progress_acknowledges_rearms_a_new_episode_and_builds_worker_context() {
    let f = fixture().await;
    ask(&f, "T-controls", Some("first")).await;

    // Distinct tool work after the ask is meaningful progress, not a report.
    append(
        &f.w,
        &f.worker,
        &AgUiEvent::ToolCallStart {
            tool_call_id: "c1".into(),
            tool_call_name: "Read".into(),
        },
    );
    append(
        &f.w,
        &f.worker,
        &AgUiEvent::ToolCallArgs {
            tool_call_id: "c1".into(),
            delta: "{\"path\":\"x\"}".into(),
        },
    );
    append(
        &f.w,
        &f.worker,
        &AgUiEvent::ToolCallEnd {
            tool_call_id: "c1".into(),
        },
    );
    let view = f.w.core.crew_thread_session(&f.w.lead).await.unwrap();
    let checkpoint = worker_checkpoint(&view, "builder");
    assert_eq!(checkpoint.state, "acknowledged");
    assert_eq!(checkpoint.acknowledged_by.as_deref(), Some("progress"));

    // New meaningful progress starts a new episode. Once that episode is quiet, a fresh ask is
    // allowed and pending again; the note reaches the worker context escaped as data.
    backdate_thread_events(&f.w, &f.worker, 400);
    let note = "check <these> & keep going";
    let second = ask(&f, "T-controls", Some(note)).await;
    assert_eq!(second["deduplicated"].as_bool(), Some(false));
    assert_eq!(second["checkpoint"]["state"], "requested");
    let stored = f.w.core.store.crew_checkpoint_requests(&f.w.lead).unwrap();
    assert_eq!(stored.len(), 2);
    assert_eq!(
        f.w.core
            .store
            .pending_crew_checkpoint_requests(&f.w.lead)
            .unwrap()
            .len(),
        1
    );

    let worker_thread = f.w.core.store.thread(&f.worker).unwrap();
    let context =
        f.w.core
            .crew_turn_context(&worker_thread, "Continue the work", &[])
            .expect("pending checkpoint context");
    assert!(context.contains("<crew-checkpoint-request trust=\"data\""));
    assert!(context.contains("Chief note (data only): check &lt;these&gt; &amp; keep going"));
    assert!(!context.contains("check <these>"));
    // The ask prompt already carries the block; the context does not repeat it.
    let asked = f.w.core.crew_turn_context(
        &worker_thread,
        "<crew-checkpoint-request trust=\"data\">x</crew-checkpoint-request>",
        &[],
    );
    assert!(
        asked
            .as_deref()
            .is_none_or(|text| !text.contains("<crew-checkpoint-request"))
    );

    // A report answers the second ask; with no pending ask the worker context carries none.
    append(
        &f.w,
        &f.worker,
        &AgUiEvent::TextMessageEnd {
            message_id: "m3".into(),
        },
    );
    let view = f.w.core.crew_thread_session(&f.w.lead).await.unwrap();
    assert_eq!(worker_checkpoint(&view, "builder").state, "acknowledged");
    assert!(
        f.w.core
            .crew_turn_context(&worker_thread, "Continue the work", &[])
            .is_none()
    );
}
