//! Adverse orderings around one run, against a scripted in-process driver.
//! Wire-format behavior is covered against the fake engine in `orbynd/tests`.

mod coauthor;
mod compact;
mod context_recovery;
mod delegated_work_context;
mod follow_ups;
mod host_trigger;
mod owner_recovery;
mod session_plan;
mod snapshot;
#[cfg(unix)]
mod update;
mod usage_ledger;

mod channel_bot;
mod isolation_and_masking;
mod lifecycle;
mod native_skill_read;
mod recovery_and_models;
mod scope_hints;
mod silence;
mod skill_inventory;

use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use orbyn_contracts::{
    ActionKind, AgUiEvent, ApprovalState, CreateThread, EngineCapabilities, EngineTier, RunState,
    SkillDelivery,
};
use serde_json::{Value, json};

use super::*;
use crate::Core;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineProbe, SteerMessage, UpdatePlan, ask,
};
use crate::app::CoreConfig;
use crate::governance::approvals::Verdict;
use crate::testing::{TempDir, poll_until};

pub(in crate::conversation::runs) type Script = Arc<
    dyn Fn(RunSpec, mpsc::Sender<EngineEvent>, CancellationToken) -> JoinHandle<()> + Send + Sync,
>;

struct ScriptDriver {
    id: String,
    family: String,
    script: Script,
    capabilities: EngineCapabilities,
    /// Starts a stand-in process ahead of the next turn, as Claude does.
    warms: bool,
    update_script: String,
    probes: std::sync::atomic::AtomicU64,
    start_failure: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
    /// What a running turn's steer input received, when a test asks for one.
    steer_log: Option<Arc<std::sync::Mutex<Vec<SteerMessage>>>>,
}

fn capabilities() -> EngineCapabilities {
    EngineCapabilities {
        streaming: true,
        approvals: true,
        resume: true,
        mcp: true,
        sandbox: false,
        managed: true,
        skill_delivery: vec![SkillDelivery::McpSkillServer],
        permission_modes: orbyn_contracts::PermissionMode::ALL.to_vec(),
        ..Default::default()
    }
}

#[async_trait]
impl EngineDriver for ScriptDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: self.id.clone(),
            name: "Script".into(),
            tier: EngineTier::Acp,
            capabilities: self.capabilities.clone(),
        }
    }

    fn family(&self) -> String {
        self.family.clone()
    }

    fn keeps_turn_overrides(&self) -> bool {
        self.family == "codex"
    }

    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: Some("/bin/echo".into()),
            version: Some(if self.update_script.contains("no change") {
                "1.0.0".into()
            } else {
                format!(
                    "1.0.{}",
                    self.probes
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                )
            }),
            ..EngineProbe::default()
        }
    }

    async fn update_plan(&self, _: &EngineProbe) -> Option<UpdatePlan> {
        Some(UpdatePlan {
            installer: orbyn_contracts::InstallerKind::SelfManaged,
            program: "/bin/sh".into(),
            args: vec!["-c".into(), self.update_script.clone()],
            lock_key: "script".into(),
        })
    }

    fn can_warm(&self) -> bool {
        self.warms
    }

    fn warm_key(&self, _spec: &RunSpec) -> Option<String> {
        self.warms.then(|| "script".to_owned())
    }

    async fn start_warm(
        &self,
        _spec: RunSpec,
    ) -> Result<Option<crate::agents::driver::WarmProcess>> {
        #[cfg(unix)]
        return crate::agents::driver::stand_in_warm("script").map(Some);
        #[cfg(not(unix))]
        Ok(None)
    }

    async fn start_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        if let Some((entered, release)) = &self.start_failure {
            entered.notify_one();
            release.notified().await;
            return Err(CoreError::Invalid(
                "startup failed after the stop was accepted: authentication required; rate limit reached".into(),
            ));
        }
        let cancel = CancellationToken::new();
        let task = (self.script)(spec, events, cancel.clone());
        let input = self.steer_log.clone().map(|log| {
            let (sender, mut receiver) = mpsc::unbounded_channel::<SteerMessage>();
            tokio::spawn(async move {
                while let Some(steer) = receiver.recv().await {
                    log.lock().unwrap().push(steer);
                }
            });
            sender
        });
        Ok(RunHandle {
            cancel,
            task,
            input,
            control: None,
        })
    }
}

pub(in crate::conversation::runs) struct Fixture {
    pub(in crate::conversation::runs) core: Core,
    pub(in crate::conversation::runs) thread: String,
    _dir: TempDir,
}

pub(in crate::conversation::runs) async fn fixture(script: Script) -> Fixture {
    fixture_with(script, "echo updated", Duration::from_secs(30)).await
}

async fn fixture_with(script: Script, update: &str, update_timeout: Duration) -> Fixture {
    fixture_with_start_failure(script, update, update_timeout, None).await
}

async fn fixture_with_start_failure(
    script: Script,
    update: &str,
    update_timeout: Duration,
    start_failure: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
) -> Fixture {
    fixture_full(
        script,
        update,
        update_timeout,
        start_failure,
        capabilities(),
        false,
    )
    .await
}

async fn fixture_full(
    script: Script,
    update: &str,
    update_timeout: Duration,
    start_failure: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
    capabilities: EngineCapabilities,
    warms: bool,
) -> Fixture {
    fixture_steering(
        script,
        update,
        update_timeout,
        start_failure,
        capabilities,
        warms,
        None,
    )
    .await
}

async fn fixture_steering(
    script: Script,
    update: &str,
    update_timeout: Duration,
    start_failure: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
    capabilities: EngineCapabilities,
    warms: bool,
    steer_log: Option<Arc<std::sync::Mutex<Vec<SteerMessage>>>>,
) -> Fixture {
    fixture_steering_for(
        "script",
        "script",
        script,
        update,
        update_timeout,
        start_failure,
        capabilities,
        warms,
        steer_log,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn fixture_steering_for(
    id: &str,
    family: &str,
    script: Script,
    update: &str,
    update_timeout: Duration,
    start_failure: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
    capabilities: EngineCapabilities,
    warms: bool,
    steer_log: Option<Arc<std::sync::Mutex<Vec<SteerMessage>>>>,
) -> Fixture {
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.update_timeout = update_timeout;
    let core = Core::open(config).unwrap();
    core.engines.register(Arc::new(ScriptDriver {
        id: id.to_owned(),
        family: family.to_owned(),
        script,
        capabilities,
        warms,
        update_script: update.to_owned(),
        probes: Default::default(),
        start_failure,
        steer_log,
    }));
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core.new_project("project", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id),
            engine: id.to_owned(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: std::collections::BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap();
    Fixture {
        _dir: dir,
        core,
        thread: thread.id,
    }
}

async fn fixture_family(id: &str, family: &str, script: Script) -> Fixture {
    fixture_steering_for(
        id,
        family,
        script,
        "echo updated",
        Duration::from_secs(30),
        None,
        capabilities(),
        false,
        None,
    )
    .await
}

struct BoundFixture {
    core: Arc<Core>,
    thread: String,
    _dir: TempDir,
}

/// Like fixture_steering_for, but keeps an Arc<Core> so the run manager can bind the
/// Crew group (needed by event-side Crew telemetry such as native skill reads).
async fn fixture_bound(script: Script, capabilities: EngineCapabilities) -> BoundFixture {
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.update_timeout = Duration::from_secs(30);
    let core = Arc::new(Core::open(config).unwrap());
    core.engines.register(Arc::new(ScriptDriver {
        id: "script".into(),
        family: "script".into(),
        script,
        capabilities,
        warms: false,
        update_script: "echo updated".into(),
        probes: Default::default(),
        start_failure: None,
        steer_log: None,
    }));
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    core.runs.ensure_crew_bound(&core);
    let project = core.new_project("project", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id),
            engine: "script".into(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: std::collections::BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap();
    BoundFixture {
        _dir: dir,
        core,
        thread: thread.id,
    }
}

fn set_supervised(f: &Fixture) {
    f.core
        .store
        .update_thread(
            &f.thread,
            &orbyn_contracts::UpdateThread {
                permission_mode: Some(orbyn_contracts::PermissionMode::Supervised),
                ..Default::default()
            },
            "t",
        )
        .unwrap();
}

/// The longest a test waits for an event before it calls the test hung. This is a hang guard,
/// not a latency budget: the scripted driver and the store always reach the state a test waits
/// for, so a busy machine only makes the wait longer. A fixed budget therefore fails correct
/// code (a 5 s budget for the auto-approve did, under load), and a wait that expires here names
/// what never arrived and how long it actually waited. Kept below nextest's 120 s terminate-after
/// so this message, not the runner's timeout, reports a real hang.
const HANG_GUARD: Duration = Duration::from_secs(90);

/// Awaits a `Notify` that a script raises once its step has happened.
async fn await_signal(what: &str, signal: &tokio::sync::Notify) {
    let waiting_since = std::time::Instant::now();
    assert!(
        tokio::time::timeout(HANG_GUARD, signal.notified())
            .await
            .is_ok(),
        "{what} did not arrive within {HANG_GUARD:?} (waited {:?}); this wait has no shorter \
         budget because it waits on an event, not on a latency limit",
        waiting_since.elapsed()
    );
}

async fn until_state(core: &Core, run: &str, wanted: RunState) {
    poll_until(HANG_GUARD, || {
        (core.store.run(run).unwrap().state == wanted).then_some(())
    })
    .await
    .unwrap_or_else(|| {
        panic!(
            "run stayed {:?}, wanted {wanted:?}",
            core.store.run(run).unwrap().state
        )
    });
}

pub(in crate::conversation::runs) async fn until_terminal(core: &Core, run: &str) -> RunState {
    poll_until(HANG_GUARD, || {
        let state = core.store.run(run).unwrap().state;
        state.is_terminal().then_some(state)
    })
    .await
    .expect("run never ended")
}

async fn until_pending(core: &Core, thread: &str) -> orbyn_contracts::Approval {
    poll_until(HANG_GUARD, || {
        core.store.pending_for_thread(thread).unwrap().pop()
    })
    .await
    .expect("no approval appeared")
}

pub(in crate::conversation::runs) async fn until_event(
    core: &Core,
    thread: &str,
    matches_event: impl Fn(&AgUiEvent) -> bool,
) {
    poll_until(HANG_GUARD, || {
        core.store
            .events_after(thread, 0, 200)
            .unwrap()
            .iter()
            .any(|row| matches_event(&row.event))
            .then_some(())
    })
    .await
    .unwrap_or_else(|| panic!("expected event never appeared on thread {thread}"));
}

fn text(delta: &str) -> EngineEvent {
    AgUiEvent::TextMessageContent {
        message_id: "m".into(),
        delta: delta.into(),
    }
    .into()
}

async fn request(events: &mpsc::Sender<EngineEvent>) -> Verdict {
    ask(
        events,
        ActionKind::Command,
        "ls".into(),
        "Run ls".into(),
        Value::Null,
    )
    .await
}

fn finished() -> Script {
    Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events.send(text("hello")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    })
}

fn a_secret() -> String {
    format!("ghp_{}", "a1B2c3D4e5".repeat(4))
}

fn recording(seen: &Arc<std::sync::Mutex<Vec<RunSpec>>>) -> Script {
    let seen = seen.clone();
    Arc::new(move |spec: RunSpec, events, _| {
        seen.lock().unwrap().push(spec);
        tokio::spawn(async move {
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    })
}

fn timeline(f: &Fixture) -> String {
    serde_json::to_string(&f.core.store.events_after(&f.thread, 0, 200).unwrap()).unwrap()
}

fn thread_custom_events(core: &Core, thread_id: &str, name: &str) -> Vec<Value> {
    core.store
        .events_after(thread_id, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|record| match record.event {
            AgUiEvent::Custom {
                name: event_name,
                value,
            } if event_name == name => Some(value),
            _ => None,
        })
        .collect()
}

/// What each attached file held at the path the engine was told, read while the run's folder
/// still exists (it is removed when the run ends).
type Read = Arc<std::sync::Mutex<Vec<(String, Vec<u8>)>>>;

fn reading(read: &Read) -> Script {
    let read = read.clone();
    Arc::new(move |spec: RunSpec, events, _| {
        for line in spec.context.lines().filter_map(|l| l.strip_prefix("- ")) {
            if let Ok(bytes) = std::fs::read(line) {
                read.lock().unwrap().push((line.to_owned(), bytes));
            }
        }
        tokio::spawn(async move {
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    })
}

/// Attaches `bytes` as `name`, runs one turn and returns what the engine read, the stored file's
/// path and the timeline.
async fn attach_and_run(
    name: &str,
    bytes: &[u8],
    switch_off: bool,
) -> (Vec<(String, Vec<u8>)>, String) {
    let read: Read = Arc::default();
    let f = fixture(reading(&read)).await;
    if switch_off {
        f.core
            .change_redaction_surfaces(
                "t",
                &orbyn_contracts::RedactionSurfaceChange {
                    terminal: None,
                    agents: Some(false),
                },
            )
            .unwrap();
    }
    let attachment = f
        .core
        .add_attachment(&f.thread, name, "application/octet-stream", bytes)
        .unwrap();
    let stored = f.core.store.list_attachments(&f.thread).unwrap()[0]
        .1
        .clone();
    let run = f
        .core
        .runs
        .admit_with(&f.thread, "look", std::slice::from_ref(&attachment.id), "t")
        .unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    // The person's stored attachment and the thread keep the original.
    assert_eq!(std::fs::read(&stored).unwrap(), bytes);
    assert!(timeline(&f).contains(&attachment.id));
    let got = read.lock().unwrap().clone();
    (got, stored)
}

async fn wait_idle(core: &Core) {
    poll_until(HANG_GUARD, || (core.runs.active_count() == 0).then_some(()))
        .await
        .expect("runs never became idle");
}

mod attachments;
