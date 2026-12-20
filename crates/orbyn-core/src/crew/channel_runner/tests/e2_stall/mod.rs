//! E2 all-channel tests: non-goal channel workers get the same bounded stall sequence through the
//! extended checkpoint table (NULL goal/step, repeated_failure kind) and pause_bot_task/cancel path.
//! Deterministic explicit-now evaluations; exemptions and the paused-time grace timer are in more.rs.

use orbyn_contracts::{
    AgUiEvent, BotEffort, BotSessionState, CrewBotRole, DelegationOrigin, ReplaySafetyClass,
    SaveCheckpointRequest,
};
use serde_json::json;

use std::sync::Arc;

use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile};
use crate::app::Core;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::crew::channel_runner::checkpoint::checkpoint_ask_text;
use crate::crew::stall::runtime::evaluate;
use crate::store::CrewCheckpointRequest;
use crate::util::unix_now;

mod more;
mod timer;

pub(super) struct ChannelFixture {
    pub(super) core: Arc<Core>,
    _dir: TempDir,
    pub(super) parent: String,
    pub(super) worker: String,
    pub(super) project: String,
    pub(super) task: String,
    pub(super) bot_id: String,
}

pub(super) async fn channel_fixture(origin: DelegationOrigin, mode: &str) -> ChannelFixture {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let repo = dir.path().join("e2-repo");
    std::fs::create_dir(&repo).unwrap();
    let path = repo.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &path,
            name: "e2",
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
            title: "Crew @builder".into(),
            engine: "alpha".into(),
            model: None,
            cwd: path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let bot_cfg = test_bot(BotEffort::Default);
    let profile = test_profile(&project.id, bot_cfg.clone());
    let (task, queued, _) = core
        .crew
        .channels
        .dispatch_bot_delegation(&parent.id, &profile, &bot_cfg, "build work", Vec::new(), 0)
        .unwrap();
    if mode == "queued" {
        core.crew
            .channels
            .sync_bot_acquiring(&parent.id, "builder", &queued);
    } else {
        core.crew
            .bot_drain
            .try_acquire(&parent.id, "builder", 4)
            .unwrap();
        if mode == "acquiring" {
            let snap = core
                .crew
                .bot_drain
                .snapshot(&parent.id, "builder")
                .expect("acquiring snapshot");
            core.crew
                .channels
                .sync_bot_acquiring(&parent.id, "builder", &snap);
        } else {
            let snap = core
                .crew
                .bot_drain
                .grant_execution(&parent.id, "builder")
                .unwrap();
            core.crew.channels.sync_bot_executing(
                &parent.id,
                "builder",
                &snap,
                &worker.id,
                None,
                Vec::new(),
                None,
            );
        }
    }
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.active_by_child.insert(
            worker.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: parent.id.clone(),
                project_id: project.id.clone(),
                bot_id: "builder".into(),
                bot_name: "Builder".into(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: task.clone(),
                depth: 0,
                origin,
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
    ChannelFixture {
        core,
        _dir: dir,
        parent: parent.id,
        worker: worker.id,
        project: project.id,
        task,
        bot_id: "builder".into(),
    }
}

pub(super) fn append(f: &ChannelFixture, event: AgUiEvent) {
    f.core.store.append_thread_event(&f.worker, &event).unwrap();
}

pub(super) fn failed_call(f: &ChannelFixture, id: &str, tool: &str, args: &str) {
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

pub(super) fn three_failures(f: &ChannelFixture, prefix: &str, args: &str) {
    for n in 0..3 {
        failed_call(f, &format!("{prefix}-{n}"), "Bash", args);
    }
}

pub(super) fn plan_progress(f: &ChannelFixture) {
    append(
        f,
        AgUiEvent::ActivitySnapshot {
            message_id: "plan-e2".into(),
            activity_type: "plan".into(),
            content: json!({"items": [{"title": "Work", "status": "completed"}]}),
            replace: None,
        },
    );
}

pub(super) fn requests(f: &ChannelFixture) -> Vec<CrewCheckpointRequest> {
    f.core.store.crew_checkpoint_requests(&f.parent).unwrap()
}

pub(super) fn bot(f: &ChannelFixture) -> orbyn_contracts::DelegatedBotSummary {
    f.core
        .crew
        .channels
        .thread_bots(&f.parent)
        .bots
        .into_iter()
        .find(|bot| bot.bot_id == f.bot_id)
        .expect("channel bot summary")
}

pub(super) fn pause_record(f: &ChannelFixture) -> Option<(String, String, String)> {
    f.core
        .crew
        .channel_runs
        .lock()
        .unwrap()
        .stall_episodes
        .get(&f.task)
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

#[tokio::test]
async fn non_goal_repeated_failure_asks_once_and_pauses_once_without_retry() {
    let f = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    assert!(f.core.store.crew_goal(&f.parent).unwrap().is_none());
    let secret = "ghp_e2stallsecretmarker0123456789abcdef";
    let args = format!("{{\"cmd\":\"cargo test\",\"token\":\"{secret}\"}}");
    three_failures(&f, "e2", &args);
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    let rows = requests(&f);
    assert_eq!(rows.len(), 1, "one durable ask at streak 3");
    let row = &rows[0];
    assert_eq!(
        (row.goal_id.as_deref(), row.step_id.as_deref()),
        (None, None)
    );
    assert_eq!(row.episode_kind, "repeated_failure");
    assert_eq!(row.requested_by, "stall");
    assert_eq!(row.task_id, f.task);
    assert_eq!(row.bot_id, "builder");
    assert_eq!(row.worker_thread_id, f.worker);
    let ask = checkpoint_ask_text(row);
    assert!(
        ask.contains("trust=\"data\"")
            && ask.contains("service asked")
            && ask.contains("repeated-failure")
    );
    assert!(!ask.contains("goal_id=") && !ask.contains("step_id="));
    assert!(!ask.contains(secret) && !ask.contains("cargo test"));
    assert_eq!(bot(&f).state, BotSessionState::Executing);
    for n in 3..8 {
        failed_call(&f, &format!("e2-{n}"), "Bash", &args);
    }
    assert!(evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(
        requests(&f).len(),
        1,
        "no duplicate ask at 5/8, no extra at pause"
    );
    let state = bot(&f);
    assert_eq!(state.state, BotSessionState::Paused);
    assert_eq!(state.status_label, "Stopped · repeated failure");
    let error = state.last_error.unwrap_or_default();
    assert!(error.contains("repeated_failure") && error.contains("no automatic retry"));
    assert!(!error.contains(secret) && !error.contains("cargo test"));
    assert!(
        f.core.store.crew_goal(&f.parent).unwrap().is_none(),
        "no goal created"
    );
    assert!(
        !f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .active_by_child
            .contains_key(&f.worker)
    );
    assert!(
        !f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .contains_key(&f.task),
        "no-live-run fallback cleans up stall_episodes"
    );
    let summary = state.last_summary.unwrap_or_default();
    assert!(summary.contains("repeated_failure") && !summary.contains(secret));
    assert!(!evaluate(&f.core, &f.worker, unix_now() + 10_000).await);
    assert_eq!(requests(&f).len(), 1);
}

#[tokio::test]
async fn non_goal_quiet_stall_asks_then_pauses_and_ack_closes_without_pause() {
    let f = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    plan_progress(&f);
    let start = unix_now();
    let quiet = f.core.config.crew_quiet_secs.max(1);
    let stall = f.core.config.crew_stall_secs.max(quiet);
    assert!(!evaluate(&f.core, &f.worker, start + quiet + 1).await);
    let rows = requests(&f);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].episode_kind, "stuck_quiet");
    assert!(!evaluate(&f.core, &f.worker, start + quiet + 2).await);
    assert_eq!(requests(&f).len(), 1);
    assert!(evaluate(&f.core, &f.worker, start + stall + 1).await);
    assert_eq!(requests(&f).len(), 1);
    let state = bot(&f);
    assert_eq!(state.state, BotSessionState::Paused);
    assert_eq!(state.status_label, "Stopped · unacknowledged stall");
    assert!(
        state
            .last_error
            .unwrap_or_default()
            .contains("unacknowledged_stall")
    );
    assert!(f.core.store.crew_goal(&f.parent).unwrap().is_none());
    assert!(
        !f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .contains_key(&f.task)
    );

    let acked = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    plan_progress(&acked);
    let start = unix_now();
    assert!(!evaluate(&acked.core, &acked.worker, start + quiet + 1).await);
    append(
        &acked,
        AgUiEvent::TextMessageEnd {
            message_id: "report-e2".into(),
        },
    );
    assert!(!evaluate(&acked.core, &acked.worker, unix_now()).await);
    let rows = requests(&acked);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].acknowledged_at.is_some());
    assert_eq!(bot(&acked).state, BotSessionState::Executing);
    assert!(pause_record(&acked).is_none());
}

#[tokio::test]
async fn non_goal_third_episode_pauses_and_restart_is_fail_open_and_adopts_row() {
    let f = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    {
        let mut reg = f.core.crew.channel_runs.lock().unwrap();
        let state = reg.stall_episodes.entry(f.task.clone()).or_default();
        state.parent_thread_id = f.parent.clone();
        state.episodes_used = 2;
    }
    three_failures(&f, "cap", "{\"cmd\":\"false\"}");
    assert!(evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(
        requests(&f).len(),
        0,
        "third unresolved episode pauses instead of asking"
    );
    assert_eq!(bot(&f).state, BotSessionState::Paused);
    assert_eq!(bot(&f).status_label, "Stopped · repeated failure");
    assert!(
        !f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .contains_key(&f.task)
    );

    let restarted = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    for n in 0..8 {
        failed_call(
            &restarted,
            &format!("r-{n}"),
            "Bash",
            "{\"cmd\":\"cargo test\"}",
        );
    }
    assert!(!evaluate(&restarted.core, &restarted.worker, unix_now() + 10_000).await);
    assert_eq!(requests(&restarted).len(), 1);
    assert_eq!(requests(&restarted)[0].episode_kind, "repeated_failure");
    assert_eq!(bot(&restarted).state, BotSessionState::Executing);
    assert!(pause_record(&restarted).is_none());
    restarted
        .core
        .crew
        .channel_runs
        .lock()
        .unwrap()
        .stall_episodes
        .remove(&restarted.task);
    assert!(!evaluate(&restarted.core, &restarted.worker, unix_now() + 20_000).await);
    assert_eq!(requests(&restarted).len(), 1, "existing pending row reused");
    assert_eq!(bot(&restarted).state, BotSessionState::Executing);
    assert!(pause_record(&restarted).is_none());
}

#[tokio::test]
async fn non_goal_unknown_write_pauses_with_write_outcome_unknown() {
    let f = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    three_failures(&f, "u", "{\"path\":\"src/lib.rs\"}");
    let req = SaveCheckpointRequest {
        run_id: "run-nongoal-unknown".into(),
        bot_id: "builder".into(),
        thread_id: Some(f.worker.clone()),
        objective: "Reconcile interrupted work".into(),
        completed_steps: vec![],
        changed_files: vec!["src/lib.rs".into()],
        assumptions: vec![],
        remaining_tasks: vec!["Check prior effects.".into()],
        verified_evidence: vec![],
        checkpoint_ref: Some(f.task.clone()),
        replay_safety: ReplaySafetyClass::Unknown,
        interruption_reason: Some("provider interrupted".into()),
        status: None,
    };
    f.core
        .store
        .save_crew_worker_checkpoint(&f.project, &req, "test")
        .unwrap();
    assert!(evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(
        requests(&f).len(),
        0,
        "unknown write pauses instead of asking"
    );
    let state = bot(&f);
    assert_eq!(state.state, BotSessionState::Paused);
    assert_eq!(state.status_label, "Stopped · write outcome unknown");
    let error = state.last_error.unwrap_or_default();
    assert!(error.contains("write_outcome_unknown") && error.contains("reconcile prior effects"));
    assert!(error.contains("no automatic retry or replay"));
    assert!(f.core.store.crew_goal(&f.parent).unwrap().is_none());
}
