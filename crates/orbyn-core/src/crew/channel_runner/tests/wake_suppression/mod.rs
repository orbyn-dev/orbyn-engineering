//! Order 4 Slice F1 acceptance fixtures: opt-in CI-recheck wake suppression, live guards,
//! cadence/budget non-consumption, durable skip event and rollback identity. Deterministic; all
//! timer tests use Tokio paused time and explicit advances (no real sleeps).
mod defensive;
mod guards;
mod matrix;
mod runtime;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, CrewGoal, EngineCapabilities, EngineTier, PermissionMode,
    RunState,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{NewProject, NewThread, TempDir, test_bot, test_profile, wait_until};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::channel_runner::wake_observation::{WakeEdge, WakeObservationSnapshot};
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
/// Counts starts; completes immediately so a queued wake run settles without a model call.
struct TestDriver {
    starts: Arc<AtomicUsize>,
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
        let task = tokio::spawn(async move {
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        });
        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}
fn core_with(dir: &TempDir, starts: Arc<AtomicUsize>) -> Arc<Core> {
    let core = Arc::new(Core::open(test_config(dir.path().join("data"))).unwrap());
    core.engines.register(Arc::new(TestDriver { starts }));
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
fn work_succeeded() -> Value {
    json!({
        "task_id": "work-1", "step_id": "work-1", "bot_id": "builder", "bot_name": "Builder",
        "reason": "work", "state": "succeeded", "queued_at": "2026-12-18T00:00:00Z",
        "started_at": "2026-12-18T00:00:01Z", "ended_at": "2026-12-18T00:00:02Z"
    })
}
fn check_succeeded() -> Value {
    json!({
        "task_id": "check-1", "step_id": "check-1", "bot_id": "builder", "bot_name": "Builder",
        "reason": "check", "state": "succeeded", "queued_at": "2026-12-18T00:00:00Z",
        "started_at": "2026-12-18T00:00:01Z", "ended_at": "2026-12-18T00:00:02Z"
    })
}
fn review_succeeded() -> Value {
    json!({
        "task_id": "review-1", "step_id": "review-1", "bot_id": "builder", "bot_name": "Builder",
        "reason": "review", "state": "succeeded", "queued_at": "2026-12-18T00:00:00Z",
        "started_at": "2026-12-18T00:00:01Z", "ended_at": "2026-12-18T00:00:02Z"
    })
}
fn work_running() -> Value {
    json!({
        "task_id": "work-2", "step_id": "work-1", "bot_id": "builder", "bot_name": "Builder",
        "reason": "work", "state": "running", "queued_at": "2026-12-18T00:00:00Z",
        "started_at": "2026-12-18T00:00:01Z"
    })
}
/// Attempts for every non-delivery step succeeding: a CI-only wait (only `deliver` running).
fn done_steps() -> Vec<Value> {
    vec![work_succeeded(), check_succeeded(), review_succeeded()]
}
/// Reachable B-valid goal: work + check + review + delivery, with the delivery step waiting on CI.
/// B's plan validator requires check and review to depend on work and delivery to depend on all of
/// them; a two-step merge plan would fail `invalid_plan_code` if idle::check ever ran on it. A
/// `patch` delivery cannot carry the CI delivery attempt, so `merge` (one delivery step) is used.
fn goal(attempts: Vec<Value>, checks: Vec<&str>) -> CrewGoal {
    let goal: CrewGoal = serde_json::from_value(json!({
        "id": "goal-f1",
        "state": "active",
        "baseline_head": "a".repeat(40),
        "checks": checks,
        "created_at": "2026-12-18T00:00:00Z",
        "updated_at": "2026-12-18T00:00:01Z",
        "plan": {
            "objective": "wake only on meaningful change",
            "acceptance": "checks pass",
            "delivery": "merge",
            "steps": [
                {"id": "work-1", "title": "Work", "kind": "work", "depends_on": []},
                {"id": "check-1", "title": "Check", "kind": "check", "depends_on": ["work-1"]},
                {"id": "review-1", "title": "Review", "kind": "review", "depends_on": ["work-1"]},
                {"id": "deliver", "title": "Deliver", "kind": "delivery", "depends_on": ["work-1", "check-1", "review-1"]}
            ]
        },
        "attempts": attempts
    }))
    .unwrap();
    assert!(
        crate::crew::goal::plan::validate(&goal.plan).is_ok(),
        "wake_suppression fixtures must use a B-valid plan"
    );
    goal
}
/// Yields enough times for synchronous store writes, spawned timer callbacks and silent run
/// settlement to finish without advancing paused time.
async fn settle(times: usize) {
    for _ in 0..times {
        tokio::task::yield_now().await;
    }
}
/// Advances Tokio paused time and lets the timer callback finish its synchronous work.
async fn tick(seconds: u64) {
    tokio::time::advance(Duration::from_secs(seconds)).await;
    settle(8).await;
    // A second tiny paused-time advance lets Tokio process the now-due timer without a real
    // sleep; 1 ms is far before the next 60/120 s recheck timer, so no cadence step is skipped.
    tokio::time::advance(Duration::from_millis(1)).await;
    settle(60).await;
}
/// Establishes the Slice A baseline with an actual CI-recheck wake at the current plan state.
/// The test seam records one enqueued observation exactly like a prior real CI wake; no engine
/// run is started here. Counters are asserted as deltas from this seed.
async fn seed_ci_baseline(core: &Core, thread: &str) {
    let pending = core.observe_wake_before(thread, WakeEdge::CiRecheck);
    core.commit_wake_observation(pending, true);
    settle(8).await;
}
async fn wait_wake(core: &Core, starts: &AtomicUsize, expected: usize, parent: &str) {
    let settled = wait_until(2000, Duration::from_millis(10), || {
        let thread = core.store.thread(parent).ok()?;
        (starts.load(Ordering::SeqCst) >= expected
            && thread.active_run.is_none()
            && core.store.list_queue(parent).ok()?.is_empty())
        .then_some(())
    })
    .await;
    assert!(settled.is_some(), "wake run did not settle");
    settle(8).await;
}
fn ci_count(core: &Core, thread: &str) -> Option<usize> {
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .goal_ci_rechecks
        .get(thread)
        .map(|(_, count)| *count)
}
fn consecutive(core: &Core, thread: &str) -> u32 {
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .wake
        .consecutive_wakes_for(thread)
}
fn snapshot(core: &Core, project: &str) -> WakeObservationSnapshot {
    core.wake_observation_snapshot(project)
}
fn skip_events(core: &Core, thread: &str) -> Vec<Value> {
    core.store
        .thread_event_tail(thread, 50)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom { name, value } if name == "crew.wake_suppressed" => Some(value),
            _ => None,
        })
        .collect()
}
fn goal_state(core: &Core, thread: &str) -> String {
    core.store
        .crew_goal(thread)
        .unwrap()
        .expect("goal record")
        .state
}
fn record(
    core: &Core,
    project: &str,
) -> crate::crew::channel_runner::wake_observation::RecordedWakeObservation {
    snapshot(core, project)
        .records
        .last()
        .cloned()
        .expect("observation record")
}
