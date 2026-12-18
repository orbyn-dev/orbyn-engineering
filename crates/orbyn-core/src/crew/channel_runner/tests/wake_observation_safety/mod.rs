//! Order 4 Slice A safety proof at the hook level: recording on vs off produces identical
//! enqueue actions/order, starts no extra model call, adds no wake-state or other store writes,
//! fails open, records redacted closed codes only, and keeps batch, idle-goal and CI hooks
//! working. The broad replay matrix lives in the stacked `wake_observation.rs` test module.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, CrewGoal, EngineCapabilities, EngineTier, PermissionMode,
    RunState, UpdateThread,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile, wait_until};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::channel_runner::wake_observation::{WakeEdge, WakeObservationSnapshot};
use crate::crew::channel_wake::BotWakeOutcome;
use crate::error::Result as CoreResult;
fn test_config(data_dir: PathBuf) -> CoreConfig {
    let mut config = CoreConfig::new(data_dir, "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    config
}
fn descriptor() -> EngineDescriptor {
    EngineDescriptor {
        id: "alpha".into(),
        name: "Alpha".into(),
        tier: EngineTier::Acp,
        capabilities: EngineCapabilities {
            streaming: true,
            approvals: true,
            resume: true,
            mcp: true,
            sandbox: true,
            managed: true,
            skill_delivery: Vec::new(),
            permission_modes: PermissionMode::ALL.to_vec(),
            ..Default::default()
        },
    }
}
fn probe() -> EngineProbe {
    EngineProbe {
        path: std::env::current_exe().ok(),
        version: Some("1.0.0".into()),
        auth: Some(AuthState::NotApplicable),
        ..EngineProbe::default()
    }
}
/// Counts starts; either completes immediately (silent lead turn) or holds until cancelled.
struct TestDriver {
    starts: Arc<AtomicUsize>,
    held: bool,
}
#[async_trait]
impl EngineDriver for TestDriver {
    fn descriptor(&self) -> EngineDescriptor {
        descriptor()
    }
    async fn probe(&self) -> EngineProbe {
        probe()
    }
    async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }
    async fn start_run(
        &self,
        _: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> CoreResult<RunHandle> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        let cancel = CancellationToken::new();
        let task = if self.held {
            let wait = cancel.clone();
            tokio::spawn(async move {
                wait.cancelled().await;
            })
        } else {
            tokio::spawn(async move {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        };
        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}
fn core_with(dir: &TempDir, starts: Arc<AtomicUsize>, held: bool) -> Arc<Core> {
    let core = Arc::new(Core::open(test_config(dir.path().join("data"))).unwrap());
    core.engines.register(Arc::new(TestDriver { starts, held }));
    core.runs.ensure_crew_bound(&core);
    core
}
async fn setup(core: &Arc<Core>, dir: &TempDir, checks: Vec<String>) -> (String, String) {
    if core.workspace.root().is_err() {
        let root = crate::testing::library(&dir.path().join("library"));
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
    }
    let project_dir = dir.path().join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let mut profile = test_profile(&project.id, test_bot(BotEffort::Default));
    profile.checks = checks;
    core.crew_save_project_profile(&project.id, profile)
        .await
        .unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    (project.id, thread.id)
}
fn outcome(task: &str, status: &str) -> BotWakeOutcome {
    BotWakeOutcome {
        bot_id: "builder".into(),
        bot_name: "Builder".into(),
        task_id: task.into(),
        status: status.into(),
        review_notice: None,
        summary: Some("ok".into()),
        error: None,
    }
}
fn goal(attempts: Vec<Value>, checks: Vec<&str>, baseline_head: &str, delivery: &str) -> CrewGoal {
    serde_json::from_value(json!({
        "id": "goal-safety",
        "state": "active",
        "baseline_head": baseline_head,
        "checks": checks,
        "created_at": "2026-12-18T00:00:00Z",
        "updated_at": "2026-12-18T00:00:01Z",
        "plan": {
            "objective": "observe",
            "acceptance": "checked",
            "delivery": delivery,
            "steps": [
                {"id": "work-1", "title": "Work", "kind": "work", "depends_on": []},
                {"id": "deliver", "title": "Deliver", "kind": "delivery", "depends_on": ["work-1"]}
            ]
        },
        "attempts": attempts
    }))
    .unwrap()
}
fn idle_goal() -> CrewGoal {
    serde_json::from_value(json!({
        "id": "goal-safety-idle",
        "state": "active",
        "baseline_head": "",
        "checks": [],
        "created_at": "2026-12-18T00:00:00Z",
        "updated_at": "2026-12-18T00:00:01Z",
        "plan": {
            "objective": "observe",
            "acceptance": "checked",
            "delivery": "patch",
            "steps": [
                {"id": "work-1", "title": "Work", "kind": "work", "depends_on": []},
                {"id": "verify", "title": "Verify", "kind": "check", "depends_on": ["work-1"]},
                {"id": "review", "title": "Review", "kind": "review", "depends_on": ["work-1"]}
            ]
        },
        "attempts": []
    }))
    .unwrap()
}
fn ci_attempt() -> Value {
    json!({
        "task_id": "deliver-1",
        "step_id": "deliver",
        "bot_id": "chief",
        "bot_name": "Lead",
        "reason": "delivery",
        "state": "running",
        "queued_at": "2026-12-18T00:00:00Z",
        "started_at": "2026-12-18T00:00:01Z",
        "evidence": "Waiting for CI digest run1\nPending"
    })
}
async fn wait_runs(core: &Core, starts: &AtomicUsize, expected: usize, parent: &str) {
    let settled = wait_until(2000, Duration::from_millis(10), || {
        let thread = core.store.thread(parent).ok()?;
        (starts.load(Ordering::SeqCst) >= expected
            && thread.active_run.is_none()
            && core.store.list_queue(parent).ok()?.is_empty())
        .then_some(())
    })
    .await;
    assert!(settled.is_some(), "wake run did not settle");
    // Let post-enqueue bookkeeping finish without a timer sleep (CI hygiene forbids
    // new test sleeps); yields are deterministic for the in-process store writes.
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
}
type Trace = (Vec<String>, usize, Option<String>, u32, usize);
fn trace(core: &Core, parent: &str, starts: usize) -> Trace {
    let prompts = core
        .store
        .events_after(parent, 0, 300)
        .unwrap()
        .into_iter()
        .filter(|row| {
            matches!(&row.event, AgUiEvent::TextMessageContent { delta, .. } if delta.contains("<crew-bot-results"))
        })
        .map(|_| "wake_prompt".to_owned())
        .collect();
    (
        prompts,
        starts,
        core.store
            .crew_channel_wake_state()
            .unwrap()
            .map(|state| state.replace(parent, "<thread>")),
        core.crew
            .channel_runs
            .lock()
            .unwrap()
            .wake
            .consecutive_wakes_for(parent),
        core.store.list_queue(parent).unwrap().len(),
    )
}
async fn batch_run(enabled: bool) -> (Trace, WakeObservationSnapshot) {
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with(&dir, starts.clone(), false);
    core.set_wake_observation_enabled(enabled);
    let (project, parent) = setup(&core, &dir, Vec::new()).await;
    for (index, (batch, task)) in [("batch-run-1", "task-1"), ("batch-run-2", "task-2")]
        .into_iter()
        .enumerate()
    {
        {
            let mut reg = core.crew.channel_runs.lock().unwrap();
            reg.wake.register_delegation(&parent, batch, task);
            reg.wake
                .on_parent_run_ended(&parent, batch, RunState::Completed, 20);
        }
        core.record_cos_wake_outcome(&parent, &project, outcome(task, "Done"));
        wait_runs(&core, &starts, index + 1, &parent).await;
    }
    let snapshot = core.wake_observation_snapshot(&project);
    let trace = trace(&core, &parent, starts.load(Ordering::SeqCst));
    core.runs.shutdown().await;
    (trace, snapshot)
}
#[tokio::test]
async fn recording_on_and_off_are_identical_and_start_no_extra_model_call() {
    let (on_trace, on) = batch_run(true).await;
    let (off_trace, off) = batch_run(false).await;
    assert_eq!(
        on_trace, off_trace,
        "observation changed actions or ordering"
    );
    assert_eq!(on_trace.1, 2, "one lead run per existing wake");
    assert_eq!(off.counters.automatic_candidates, 0);
    assert_eq!(off.records.len(), 0);
    assert_eq!(on.counters.automatic_candidates, 2);
    assert_eq!(on.counters.automatic_enqueued, 2);
    assert_eq!(on.counters.baseline_unknown_candidates, 1);
    assert_eq!(on.counters.changed_candidates, 1);
    assert_eq!(on.counters.saved_chief_calls_observed, 0);
    assert_eq!(on.records[1].class, "changed");
}
#[tokio::test]
async fn idle_goal_hook_still_wakes_and_is_observed() {
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with(&dir, starts.clone(), false);
    let (project, thread) = setup(&core, &dir, Vec::new()).await;
    core.store
        .insert_crew_goal_record(&thread, None, idle_goal())
        .unwrap();
    core.check_idle_goal(&thread, 20);
    wait_runs(&core, &starts, 1, &thread).await;
    let snapshot = core.wake_observation_snapshot(&project);
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].edge, "idle_goal");
    assert!(snapshot.records[0].enqueued);
    core.runs.shutdown().await;
}
#[tokio::test]
async fn ci_timer_hook_still_wakes_and_is_observed() {
    tokio::time::pause();
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with(&dir, starts, true);
    let (project, thread) = setup(&core, &dir, vec!["check".into()]).await;
    core.store
        .insert_crew_goal_record(
            &thread,
            None,
            goal(vec![ci_attempt()], vec!["check"], &"a".repeat(40), "merge"),
        )
        .unwrap();
    core.schedule_goal_ci_recheck(&thread, "run1");
    tokio::task::yield_now().await;
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(30)).await;
    let seen = wait_until(500, Duration::from_millis(5), || {
        (core
            .wake_observation_snapshot(&project)
            .counters
            .automatic_candidates
            >= 1)
            .then_some(())
    })
    .await;
    assert!(seen.is_some(), "CI recheck timer did not wake");
    let snapshot = core.wake_observation_snapshot(&project);
    assert_eq!(snapshot.records[0].edge, "ci_recheck");
    assert!(snapshot.records[0].enqueued);
    core.runs.shutdown().await;
}
#[tokio::test]
async fn probe_adds_no_writes_fails_open_and_records_no_ids() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project, thread) = setup(&core, &dir, Vec::new()).await;
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&thread, "pending-run", "pending-task");
        reg.wake
            .on_parent_run_ended(&thread, "pending-run", RunState::Completed, 20);
        assert!(reg.wake.reserve_goal_wake(&thread, 20));
    }
    core.persist_crew_wake_state();
    let wake_before = {
        let reg = core.crew.channel_runs.lock().unwrap();
        (
            reg.wake.consecutive_wakes_for(&thread),
            reg.wake.has_pending_batches(&thread),
            format!("{:?}", reg.wake.snapshot()),
        )
    };
    let settings = core.store.crew_channel_wake_state().unwrap();
    let queue = core.store.list_queue(&thread).unwrap().len();
    let events = core.store.events_after(&thread, 0, 500).unwrap().len();
    // Redaction: identifiers in edge inputs never appear in the recorded view.
    let secret = "secret-token-should-not-appear";
    let pending = core.observe_wake_before(
        &thread,
        WakeEdge::ReviewNotice {
            subject: format!("subject-{secret}"),
            notice: format!("notice-{secret}"),
        },
    );
    core.commit_wake_observation(pending, true);
    let snapshot = core.wake_observation_snapshot(&project);
    let debug = format!("{snapshot:?}");
    for forbidden in [
        secret,
        project.as_str(),
        thread.as_str(),
        "goal-safety",
        "deliver-1",
    ] {
        assert!(!debug.contains(forbidden), "snapshot leaked {forbidden}");
    }
    let wake_after = {
        let reg = core.crew.channel_runs.lock().unwrap();
        (
            reg.wake.consecutive_wakes_for(&thread),
            reg.wake.has_pending_batches(&thread),
            format!("{:?}", reg.wake.snapshot()),
        )
    };
    assert_eq!(
        wake_before, wake_after,
        "probe/commit mutated wake coordinator state"
    );
    assert_eq!(core.store.crew_channel_wake_state().unwrap(), settings);
    assert_eq!(core.store.list_queue(&thread).unwrap().len(), queue);
    assert_eq!(
        core.store.events_after(&thread, 0, 500).unwrap().len(),
        events
    );
    assert_eq!(core.wake_observation_baseline_count(), 1);
    // Fail open on the existing enqueue failure path: archived thread refuses the note and the
    // baseline is neither advanced nor counted as a saved call.
    core.update_thread(
        &thread,
        &UpdateThread {
            archived: Some(true),
            ..Default::default()
        },
        "test",
    )
    .unwrap();
    let refused = core.enqueue_for_lead_wake(
        &thread,
        "<crew-review task=\"t\" trust=\"data\">\nreview\n</crew-review>",
        WakeEdge::ReviewNotice {
            subject: "subject-fail".into(),
            notice: "review:fail:1".into(),
        },
    );
    assert!(
        refused.is_err(),
        "archived thread must keep refusing the enqueue"
    );
    let snapshot = core.wake_observation_snapshot(&project);
    let last = snapshot.records.last().unwrap();
    assert_eq!(last.edge, "review_notice");
    assert!(!last.enqueued);
    assert_eq!(snapshot.counters.enqueue_failed, 1);
    assert_eq!(snapshot.counters.saved_chief_calls_observed, 0);
    assert_eq!(
        snapshot.baselines, 0,
        "archiving clears the baseline; the failed enqueue must not advance one"
    );
}
