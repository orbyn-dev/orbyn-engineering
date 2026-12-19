//! Slice E1 runtime tests: goal-attempt stall episodes ask once through the existing checkpoint
//! owner and pause once with a closed cause. Deterministic: evaluate takes explicit now; no test
//! sleeps, and events are appended directly to the store. Paused-time bounded-timer tests live
//! in timer.rs so this file stays under the 600-line cap.

mod review;
mod timer;

use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, CrewBotRole, CrewGoal, DelegationOrigin, ReplaySafetyClass, SaveCheckpointRequest,
};
use serde_json::json;

use super::{NewProject, NewThread, TempDir, stub_core};
use crate::app::Core;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::crew::stall::quiet_episode_key;
use crate::crew::stall::runtime::evaluate;
use crate::util::{now, unix_now};

const TASK: &str = "task-stall-1";

struct Fixture {
    core: Arc<Core>,
    _dir: TempDir,
    parent: String,
    worker: String,
    project: String,
}

async fn fixture(reason: Option<&str>, ci: bool) -> Fixture {
    fixture_with(reason, ci, true, "running").await
}

/// Fixture knobs for the review rework tests: no goal (non-goal channel worker), or a queued /
/// acquiring goal attempt. A queued/acquiring fixture keeps the active channel entry and events so
/// the runtime exemption path, not an early missing-worker return, is exercised.
async fn fixture_with(
    reason: Option<&str>,
    ci: bool,
    with_goal: bool,
    attempt_state: &str,
) -> Fixture {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let repo = dir.path().join("stall-repo");
    std::fs::create_dir(&repo).unwrap();
    let path = repo.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &path,
            name: "stall",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "alpha".into(),
            model: None,
            cwd: path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let worker = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "builder".into(),
            engine: "alpha".into(),
            model: None,
            cwd: path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.id.clone()),
            relation: Some("crew-worker".into()),
            scratch: false,
        })
        .unwrap();
    let stamp = now();
    let bot_id = if ci { "chief" } else { "builder" };
    let mut attempt = json!({
        "task_id": TASK,
        "step_id": "dates",
        "bot_id": bot_id,
        "bot_name": if ci { "Lead" } else { "Builder" },
        "reason": "work",
        "state": attempt_state,
        "queued_at": stamp,
        "started_at": stamp,
    });
    if let Some(reason) = reason {
        attempt["wait_reason"] = json!(reason);
    }
    if ci {
        attempt["evidence"] = json!("Waiting for CI run1\nPending");
    }
    let goal: CrewGoal = serde_json::from_value(json!({
        "id": "goal-stall",
        "state": "active",
        "created_at": stamp,
        "updated_at": stamp,
        "plan": {
            "objective": "Fix dates",
            "acceptance": "Midnight respected",
            "delivery": "patch",
            "steps": [{"id": "dates", "title": "Fix dates", "kind": "work", "depends_on": []}]
        },
        "attempts": [attempt]
    }))
    .unwrap();
    if with_goal {
        core.store
            .insert_crew_goal_record(&parent.id, None, goal)
            .unwrap();
    }
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.active_by_child.insert(
            worker.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: parent.id.clone(),
                project_id: project.id.clone(),
                bot_id: bot_id.into(),
                bot_name: if ci { "Lead" } else { "Builder" }.into(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: TASK.into(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: None,
                caller_thread_id: None,
                worktree: None,
                owned_paths: Vec::new(),
                engine: "alpha".into(),
                reports_subagents: false,
                native_subagents: Default::default(),
                waiting_approval: false,
                execution_policy: Default::default(),
                turn_budget: 20,
                turns_used: 0,
                step_count: 0,
                turn_budget_hit: false,
            },
        );
    }
    Fixture {
        core,
        _dir: dir,
        parent: parent.id,
        worker: worker.id,
        project: project.id,
    }
}

fn append(f: &Fixture, event: AgUiEvent) {
    f.core.store.append_thread_event(&f.worker, &event).unwrap();
}

fn failed_call(f: &Fixture, id: &str, tool: &str, args: &str) {
    append(
        f,
        AgUiEvent::ToolCallStart {
            tool_call_id: id.into(),
            tool_call_name: tool.into(),
        },
    );
    append(
        f,
        AgUiEvent::ToolCallArgs {
            tool_call_id: id.into(),
            delta: args.into(),
        },
    );
    append(
        f,
        AgUiEvent::ToolCallEnd {
            tool_call_id: id.into(),
        },
    );
    append(
        f,
        AgUiEvent::Custom {
            name: "tool.outcome".into(),
            value: json!({"toolCallId": id, "outcome": "failure"}),
        },
    );
}

fn successful_poll(f: &Fixture, id: &str) {
    append(
        f,
        AgUiEvent::ToolCallStart {
            tool_call_id: id.into(),
            tool_call_name: "orbyn_thread_wait".into(),
        },
    );
    append(
        f,
        AgUiEvent::ToolCallArgs {
            tool_call_id: id.into(),
            delta: "{\"thread_id\":\"w\",\"seconds\":40}".into(),
        },
    );
    append(
        f,
        AgUiEvent::ToolCallEnd {
            tool_call_id: id.into(),
        },
    );
    append(
        f,
        AgUiEvent::Custom {
            name: "tool.outcome".into(),
            value: json!({"toolCallId": id, "outcome": "success"}),
        },
    );
}

fn requests(f: &Fixture) -> Vec<crate::store::CrewCheckpointRequest> {
    f.core.store.crew_checkpoint_requests(&f.parent).unwrap()
}

fn goal(f: &Fixture) -> CrewGoal {
    f.core.store.crew_goal(&f.parent).unwrap().unwrap()
}

fn pause_record(f: &Fixture) -> Option<(String, String, String)> {
    f.core
        .crew
        .channel_runs
        .lock()
        .unwrap()
        .stall_episodes
        .get(TASK)
        .and_then(|state| {
            state.pause.as_ref().map(|pause| {
                (
                    pause.label.to_owned(),
                    pause.summary.clone(),
                    pause.cause.to_owned(),
                )
            })
        })
}

fn episode_cleared(f: &Fixture) -> bool {
    !f.core
        .crew
        .channel_runs
        .lock()
        .unwrap()
        .stall_episodes
        .contains_key(TASK)
}

#[tokio::test]
async fn repeated_failure_asks_once_at_three_and_pauses_once_at_eight_without_retry() {
    let f = fixture(None, false).await;
    // Raw arguments include a secret marker; nothing the stall path emits may contain it.
    let secret = "ghp_stallsecretmarker0123456789abcdefghij";
    let args = format!("{{\"cmd\":\"cargo test\",\"token\":\"{secret}\"}}");
    for n in 0..3 {
        failed_call(&f, &format!("c-{n}"), "Bash", &args);
    }
    let now = unix_now();
    assert!(!evaluate(&f.core, &f.worker, now).await);
    let rows = requests(&f);
    assert_eq!(rows.len(), 1, "one checkpoint request at streak 3");
    // E2 migration 142: repeated_failure is the durable kind for a failure ask; the pause keeps
    // the same closed repeated_failure cause.
    assert_eq!(rows[0].episode_kind, "repeated_failure");
    assert_eq!(rows[0].requested_by, "stall");
    assert!(rows[0].acknowledged_at.is_none());
    assert_eq!(goal(&f).state, "active");
    assert_eq!(goal(&f).attempts.len(), 1);
    assert_eq!(goal(&f).attempts[0].state, "running");
    assert!(!rows[0].episode_key.contains(secret));
    assert!(!rows[0].episode_key.contains("cargo"));
    assert!(
        rows[0].note.is_none(),
        "automatic asks carry no free-form note"
    );

    // Repeated calls at 5 do not create another notice/request/pause.
    for n in 3..5 {
        failed_call(&f, &format!("c-{n}"), "Bash", &args);
    }
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(requests(&f).len(), 1);

    // Streak 8 with no progress/ack: one pause with the closed repeated_failure cause.
    for n in 5..8 {
        failed_call(&f, &format!("c-{n}"), "Bash", &args);
    }
    assert!(evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(requests(&f).len(), 1, "no extra checkpoint at pause");
    let after = goal(&f);
    assert_eq!(after.state, "paused");
    assert_eq!(after.attempts.len(), 1, "no automatic retry or new attempt");
    assert_eq!(after.attempts[0].state, "cancelled");
    assert!(
        episode_cleared(&f),
        "no-live-run fallback cleans up stall_episodes"
    );
    let summary = after.attempts[0].evidence.clone().unwrap_or_default();
    assert!(summary.contains("repeated_failure"));
    assert!(summary.contains("no automatic retry"));
    assert!(!summary.contains(secret));
    assert!(!summary.contains("cargo test"));
    // No further action or row on repeated evaluations after the pause (the cancelled attempt is
    // no longer a running goal attempt, so evaluation is a no-op).
    assert!(!evaluate(&f.core, &f.worker, unix_now() + 10_000).await);
    assert_eq!(requests(&f).len(), 1);
    assert_eq!(goal(&f).attempts.len(), 1);
}

#[tokio::test]
async fn unacknowledged_quiet_stall_asks_then_pauses_and_ack_closes_without_pause() {
    let f = fixture(None, false).await;
    // A completed plan item is meaningful progress; the worker then goes quiet.
    append(
        &f,
        AgUiEvent::ActivitySnapshot {
            message_id: "plan-1".into(),
            activity_type: "plan".into(),
            content: json!({"items": [{"title": "Fix dates", "status": "completed"}]}),
            replace: None,
        },
    );
    let start = unix_now();
    let quiet = f.core.config.crew_quiet_secs.max(1);
    let stall = f.core.config.crew_stall_secs.max(quiet);
    assert!(!evaluate(&f.core, &f.worker, start + quiet + 1).await);
    let rows = requests(&f);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].episode_kind, "stuck_quiet");
    assert_eq!(goal(&f).state, "active");
    // Still pending and before stall: no pause.
    assert!(!evaluate(&f.core, &f.worker, start + quiet + 2).await);
    assert_eq!(requests(&f).len(), 1);
    // At stall_secs the same unresolved episode pauses once.
    assert!(evaluate(&f.core, &f.worker, start + stall + 1).await);
    let after = goal(&f);
    assert_eq!(after.state, "paused");
    assert_eq!(after.attempts[0].state, "cancelled");
    assert!(episode_cleared(&f));
    let summary = after.attempts[0].evidence.clone().unwrap_or_default();
    assert!(summary.contains("unacknowledged_stall"));
    assert!(summary.contains("no automatic retry"));
    assert_eq!(requests(&f).len(), 1);

    // A second fixture: a real report acknowledges the ask, so no pause occurs.
    let acked = fixture(None, false).await;
    append(
        &acked,
        AgUiEvent::ActivitySnapshot {
            message_id: "plan-2".into(),
            activity_type: "plan".into(),
            content: json!({"items": [{"title": "Fix dates", "status": "completed"}]}),
            replace: None,
        },
    );
    let start = unix_now();
    assert!(!evaluate(&acked.core, &acked.worker, start + quiet + 1).await);
    assert_eq!(requests(&acked).len(), 1);
    append(
        &acked,
        AgUiEvent::TextMessageEnd {
            message_id: "report-1".into(),
        },
    );
    assert!(!evaluate(&acked.core, &acked.worker, unix_now()).await);
    let rows = requests(&acked);
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0].acknowledged_at.is_some(),
        "real report acknowledges the ask"
    );
    assert_eq!(goal(&acked).state, "active");
    assert_eq!(goal(&acked).attempts[0].state, "running");
    assert!(pause_record(&acked).is_none());
    // A new quiet episode after the report may ask again (still under the per-attempt cap) but
    // must not pause from the old acknowledged evidence.
    assert!(!evaluate(&acked.core, &acked.worker, unix_now() + quiet + 1).await);
    assert_eq!(goal(&acked).state, "active");
}

#[tokio::test]
async fn unknown_write_pauses_with_write_outcome_unknown_and_no_retry() {
    let f = fixture(None, false).await;
    let req = SaveCheckpointRequest {
        run_id: "run-unknown".into(),
        bot_id: "builder".into(),
        thread_id: Some(f.worker.clone()),
        objective: "Reconcile interrupted work".into(),
        completed_steps: vec![],
        changed_files: vec!["src/dates.rs".into()],
        assumptions: vec![],
        remaining_tasks: vec!["Check prior effects.".into()],
        verified_evidence: vec![],
        checkpoint_ref: Some(TASK.into()),
        replay_safety: ReplaySafetyClass::Unknown,
        interruption_reason: Some("provider interrupted".into()),
        status: None,
    };
    f.core
        .store
        .save_crew_worker_checkpoint(&f.project, &req, "test")
        .unwrap();
    for n in 0..3 {
        failed_call(&f, &format!("u-{n}"), "Edit", "{\"path\":\"src/dates.rs\"}");
    }
    assert!(evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(
        requests(&f).len(),
        0,
        "unknown write pauses instead of asking/retrying"
    );
    let after = goal(&f);
    assert_eq!(after.state, "paused");
    assert_eq!(after.attempts.len(), 1);
    assert_eq!(after.attempts[0].state, "cancelled");
    assert!(episode_cleared(&f));
    let summary = after.attempts[0].evidence.clone().unwrap_or_default();
    assert!(summary.contains("write_outcome_unknown"));
    assert!(summary.contains("reconcile prior effects"));
    assert!(summary.contains("no automatic retry or replay"));
}

#[tokio::test]
async fn polling_open_calls_running_jobs_approval_and_ci_delivery_are_exempt() {
    // A successful polling wait after failures resets the failure episode and is not progress.
    let f = fixture(None, false).await;
    for n in 0..3 {
        failed_call(&f, &format!("p-{n}"), "Bash", "{\"cmd\":\"false\"}");
    }
    successful_poll(&f, "poll-1");
    let quiet = f.core.config.crew_quiet_secs.max(1);
    let stall = f.core.config.crew_stall_secs.max(quiet);
    assert!(!evaluate(&f.core, &f.worker, unix_now() + stall + quiet + 1).await);
    assert_eq!(requests(&f).len(), 0);
    assert_eq!(goal(&f).state, "active");
    assert!(pause_record(&f).is_none());

    // An open tool call is a valid long-running wait; no ask or pause while it is open.
    let open = fixture(None, false).await;
    append(
        &open,
        AgUiEvent::ToolCallStart {
            tool_call_id: "open-1".into(),
            tool_call_name: "Bash".into(),
        },
    );
    assert!(!evaluate(&open.core, &open.worker, unix_now() + stall + quiet + 1).await);
    assert_eq!(requests(&open).len(), 0);
    assert_eq!(goal(&open).state, "active");

    // Approval wait and wait_reason are exempt.
    let approval = fixture(None, false).await;
    {
        let mut reg = approval.core.crew.channel_runs.lock().unwrap();
        reg.active_by_child
            .get_mut(&approval.worker)
            .unwrap()
            .waiting_approval = true;
    }
    append(
        &approval,
        AgUiEvent::ToolCallStart {
            tool_call_id: "a-1".into(),
            tool_call_name: "Bash".into(),
        },
    );
    assert!(
        !evaluate(
            &approval.core,
            &approval.worker,
            unix_now() + stall + quiet + 1
        )
        .await
    );
    assert_eq!(requests(&approval).len(), 0);
    assert_eq!(goal(&approval).state, "active");

    // CI delivery wait is owned by delivery_wait; E1 never asks or pauses over it.
    let ci = fixture(None, true).await;
    append(
        &ci,
        AgUiEvent::ToolCallEnd {
            tool_call_id: "no-op".into(),
        },
    );
    assert!(!evaluate(&ci.core, &ci.worker, unix_now() + stall + quiet + 1).await);
    assert_eq!(requests(&ci).len(), 0);
    assert_eq!(goal(&ci).state, "active");
}

#[tokio::test]
async fn third_episode_pauses_and_restart_is_fail_open_and_human_stop_wins() {
    // Two prior episodes are the per-attempt cap; a third unresolved failure pauses immediately
    // without another checkpoint request.
    let f = fixture(None, false).await;
    {
        let mut reg = f.core.crew.channel_runs.lock().unwrap();
        let state = reg.stall_episodes.entry(TASK.to_owned()).or_default();
        state.parent_thread_id = f.parent.clone();
        state.episodes_used = 2;
    }
    for n in 0..3 {
        failed_call(
            &f,
            &format!("t-{n}"),
            "Grep",
            "{\"pattern\":\"third-episode\"}",
        );
    }
    assert!(evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(
        requests(&f).len(),
        0,
        "third unresolved episode pauses instead of asking"
    );
    assert_eq!(goal(&f).state, "paused");
    assert!(episode_cleared(&f));
    let summary = goal(&f).attempts[0].evidence.clone().unwrap_or_default();
    assert!(summary.contains("repeated_failure"));
    assert!(summary.contains("count=3"));

    // Restart fail-open: with no in-memory episode, eight old failures and no request row ask
    // once with a fresh grace window instead of pausing from pre-restart evidence.
    let restarted = fixture(None, false).await;
    for n in 0..8 {
        failed_call(
            &restarted,
            &format!("r-{n}"),
            "Bash",
            "{\"cmd\":\"cargo test\"}",
        );
    }
    assert!(!evaluate(&restarted.core, &restarted.worker, unix_now() + 5_000).await);
    assert_eq!(
        requests(&restarted).len(),
        1,
        "first new episode after restart asks once"
    );
    assert_eq!(goal(&restarted).state, "active");
    assert!(pause_record(&restarted).is_none());

    // Human stop wins: pausing/stopping the goal clears and prevents any stale stall pause.
    let human = fixture(None, false).await;
    for n in 0..3 {
        failed_call(&human, &format!("h-{n}"), "Bash", "{\"cmd\":\"false\"}");
    }
    assert!(!evaluate(&human.core, &human.worker, unix_now()).await);
    assert_eq!(requests(&human).len(), 1);
    human.core.note_crew_human_message(&human.parent);
    human
        .core
        .pause_current_goal(&human.parent, "human stopped the goal");
    assert!(!evaluate(&human.core, &human.worker, unix_now() + 10_000).await);
    assert_eq!(goal(&human).state, "paused");
    assert_eq!(
        goal(&human).attempts[0].state,
        "running",
        "human pause does not fabricate an outcome"
    );
    assert!(
        pause_record(&human).is_none(),
        "human stop clears the pending stall episode"
    );
    assert_eq!(requests(&human).len(), 1);
}

#[test]
fn quiet_stall_keys_are_attempt_and_generation_scoped() {
    assert_ne!(
        quiet_episode_key("task-a", 1),
        quiet_episode_key("task-a", 2)
    );
    assert_ne!(
        quiet_episode_key("task-a", 1),
        quiet_episode_key("task-b", 1)
    );
}
