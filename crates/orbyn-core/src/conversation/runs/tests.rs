//! Adverse orderings around one run, against a scripted in-process driver.
//! Wire-format behavior is covered against the fake engine in `orbynd/tests`.

mod coauthor;
mod compact;
mod follow_ups;
mod session_plan;
mod snapshot;
#[cfg(unix)]
mod update;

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

type Script = Arc<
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

struct Fixture {
    core: Core,
    thread: String,
    _dir: TempDir,
}

async fn fixture(script: Script) -> Fixture {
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

async fn until_state(core: &Core, run: &str, wanted: RunState) {
    poll_until(Duration::from_secs(5), || {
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

async fn until_terminal(core: &Core, run: &str) -> RunState {
    poll_until(Duration::from_secs(15), || {
        let state = core.store.run(run).unwrap().state;
        state.is_terminal().then_some(state)
    })
    .await
    .expect("run never ended")
}

async fn until_pending(core: &Core, thread: &str) -> orbyn_contracts::Approval {
    poll_until(Duration::from_secs(5), || {
        core.store.pending_for_thread(thread).unwrap().pop()
    })
    .await
    .expect("no approval appeared")
}

async fn until_event(core: &Core, thread: &str, matches_event: impl Fn(&AgUiEvent) -> bool) {
    poll_until(Duration::from_secs(5), || {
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

#[tokio::test]
async fn a_saved_mode_the_engine_lacks_runs_supervised() {
    use orbyn_contracts::PermissionMode::{Auto, FullAccess, Supervised};
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let record = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        record.lock().unwrap().push(spec.mode);
        tokio::spawn(async move {
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let mut caps = capabilities();
    caps.permission_modes = crate::agents::permission_modes::offered("pi");
    let f = fixture_full(
        script,
        "echo updated",
        Duration::from_secs(30),
        None,
        caps,
        false,
    )
    .await;
    for (saved, ran) in [(Auto, Supervised), (FullAccess, FullAccess)] {
        let patch = orbyn_contracts::UpdateThread {
            permission_mode: Some(saved),
            ..Default::default()
        };
        f.core.store.update_thread(&f.thread, &patch, "t").unwrap();
        let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
        assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
        assert_eq!(seen.lock().unwrap().last(), Some(&ran));
        // The thread keeps what was chosen; only the run is narrowed.
        let thread = f.core.store.thread(&f.thread).unwrap();
        assert_eq!(thread.lifecycle.unwrap().permission_mode, saved);
    }
}

#[tokio::test]
async fn provider_cannot_attest_a_skill_load() {
    let f = fixture(Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::Custom {
                        name: "skill.loaded".into(),
                        value: serde_json::json!({"skill_id":"how"}),
                    }
                    .into(),
                )
                .await;
            // An empty response independently fails the run. Supply a real reply
            // so this test isolates rejection of the provider's skill claim.
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    }))
    .await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    assert!(!events.iter().any(|row| matches!(&row.event,
        AgUiEvent::Custom {name, ..} if name == "skill.loaded")));
}

#[tokio::test]
async fn completed_run_logs_in_order_and_leaves_no_residue() {
    let f = fixture(finished()).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    assert!(matches!(events[0].event, AgUiEvent::RunStarted { .. }));
    assert!(matches!(
        events.last().unwrap().event,
        AgUiEvent::RunFinished { .. }
    ));
    wait_idle(&f.core).await;
    assert_eq!(f.core.runs.active_count(), 0);
    assert!(!f.core.config.data_dir.join("runs").join(&run.id).exists());
}

#[tokio::test]
async fn a_run_records_the_attachments_its_message_carried() {
    let f = fixture(finished()).await;
    let attachment = f
        .core
        .add_attachment(&f.thread, "notes.txt", "text/plain", b"hello")
        .unwrap();
    let run = f
        .core
        .runs
        .admit_with(&f.thread, "go", std::slice::from_ref(&attachment.id), "t")
        .unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    let event = events
        .iter()
        .find(
            |event| matches!(&event.event, AgUiEvent::Custom { name, .. } if name == "user.attachments"),
        )
        .expect("a user.attachments event");
    assert_eq!(event.run_id.as_deref(), Some(run.id.as_str()));
    let AgUiEvent::Custom { value, .. } = &event.event else {
        unreachable!()
    };
    let sent = value
        .get("attachments")
        .and_then(Value::as_array)
        .expect("an attachments array");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["id"], json!(attachment.id));
    assert_eq!(sent[0]["name"], json!("notes.txt"));
    assert_eq!(sent[0]["mime"], json!("text/plain"));
    assert_eq!(sent[0]["size"], json!(5));
}

#[tokio::test]
async fn a_run_without_attachments_records_none() {
    let f = fixture(finished()).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    assert!(!events.iter().any(|event| matches!(
        &event.event,
        AgUiEvent::Custom { name, .. } if name == "user.attachments"
    )));
}

#[tokio::test]
async fn admission_is_durable_before_the_engine_starts() {
    let seen: Arc<Mutex<Option<RunState>>> = Arc::default();
    let store_slot: Arc<Mutex<Option<Arc<Store>>>> = Arc::default();
    let script: Script = {
        let seen = seen.clone();
        let store_slot = store_slot.clone();
        Arc::new(move |spec, events, _| {
            let store = store_slot.lock().unwrap().clone().unwrap();
            *seen.lock().unwrap() = Some(store.run(&spec.run_id).unwrap().state);
            tokio::spawn(async move {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    *store_slot.lock().unwrap() = Some(f.core.store.clone());
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_terminal(&f.core, &run.id).await;
    assert_eq!(*seen.lock().unwrap(), Some(RunState::Starting));
    drop(store_slot);
}

#[tokio::test]
async fn second_admission_is_thread_busy() {
    let script: Script = Arc::new(|_, events, cancel| {
        tokio::spawn(async move {
            cancel.cancelled().await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                .await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    assert!(matches!(
        f.core.runs.admit(&f.thread, "again", "t"),
        Err(CoreError::ThreadBusy)
    ));
    f.core.runs.cancel(&run.id).unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Cancelled);
}

#[tokio::test]
async fn stopping_an_engine_family_cancels_only_its_running_runs_and_counts_them() {
    let script: Script = Arc::new(|_, events, cancel| {
        tokio::spawn(async move {
            cancel.cancelled().await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                .await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    assert_eq!(f.core.stop_engine_runs("cursor"), 0, "another family");
    assert_eq!(f.core.store.run(&run.id).unwrap().state, RunState::Running);
    assert_eq!(f.core.stop_engine_runs("script"), 1);
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Cancelled);
    assert_eq!(f.core.stop_engine_runs("script"), 0, "nothing left to stop");
}

#[tokio::test]
async fn accepted_cancel_before_driver_start_finishes_wins_over_its_failure() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let f = fixture_with_start_failure(
        finished(),
        "echo updated",
        Duration::from_secs(30),
        Some((entered.clone(), release.clone())),
    )
    .await;
    f.core
        .set_preferences(
            None,
            &std::collections::BTreeMap::from([
                ("auto_resume_limited_threads".into(), json!(true)),
                ("snooze_limited_threads".into(), json!(true)),
            ]),
        )
        .unwrap();
    let run = f.core.runs.admit(&f.thread, "go", "tester").unwrap();
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    assert_eq!(f.core.store.run(&run.id).unwrap().state, RunState::Starting);
    f.core.runs.cancel(&run.id).unwrap();
    release.notify_one();
    assert_eq!(
        until_terminal(&f.core, &run.id).await,
        RunState::Cancelled,
        "accepted stop lost to startup failure: {:?}",
        f.core.store.run(&run.id).unwrap()
    );
    assert!(f.core.store.run(&run.id).unwrap().error.is_none());
    wait_idle(&f.core).await;
    assert_eq!(f.core.runs.active_count(), 0);
    assert!(
        f.core
            .store
            .thread(&f.thread)
            .unwrap()
            .lifecycle
            .unwrap()
            .limit
            .is_none()
    );
    assert!(f.core.store.due_resumes(i64::MAX).unwrap().is_empty());
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    assert!(!events.iter().any(|event| matches!(&event.event, AgUiEvent::Custom { name, .. } if name == "engine.sign_in_required")));
}

#[tokio::test]
async fn late_rejected_steer_after_cancel_remains_held_without_starting_work() {
    let f = fixture(finished()).await;
    let run = f.core.runs.admit(&f.thread, "original", "tester").unwrap();
    f.core.store.request_stop(&run.id).unwrap();
    f.core
        .store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    let scope = RunScope {
        run_id: run.id.clone(),
        thread_id: f.thread.clone(),
        project_id: f
            .core
            .store
            .thread(&f.thread)
            .expect("the fixture thread exists")
            .project_id,
        engine: "script".into(),
        family: "script".into(),
        write_scope: None,
        mode: PermissionMode::Supervised,
    };
    f.core.runs.requeue_steer(
        &scope,
        &SteerMessage {
            message_id: "late-steer".into(),
            prompt: "keep rejected prompt".into(),
        },
    );
    let queued = f.core.store.list_queue(&f.thread).unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].prompt, "keep rejected prompt");
    assert!(
        queued[0].held,
        "a rejected steer after cancelled commit must not start a new run"
    );
    wait_idle(&f.core).await;
    assert_eq!(f.core.runs.active_count(), 0);
    assert!(f.core.store.thread(&f.thread).unwrap().active_run.is_none());
    assert_eq!(f.core.store.list_queue(&f.thread).unwrap().len(), 1);
}

#[tokio::test]
async fn cancel_during_approval_denies_the_engine_and_expires_it() {
    let heard: Arc<Mutex<Option<Verdict>>> = Arc::default();
    let script: Script = {
        let heard = heard.clone();
        Arc::new(move |_, events, cancel| {
            let heard = heard.clone();
            tokio::spawn(async move {
                let verdict = request(&events).await;
                *heard.lock().unwrap() = Some(verdict);
                cancel.cancelled().await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    set_supervised(&f);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    let approval = until_pending(&f.core, &f.thread).await;
    assert_eq!(
        f.core.store.run(&run.id).unwrap().state,
        RunState::AwaitingApproval
    );
    f.core.runs.cancel(&run.id).unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Cancelled);
    assert!(!heard.lock().unwrap().clone().unwrap().is_allowed());
    assert_eq!(
        f.core.store.approval(&approval.id).unwrap().state,
        ApprovalState::Expired
    );
}

#[tokio::test]
async fn engine_exit_during_approval_fails_the_run_and_expires() {
    let drop_events = Arc::new(tokio::sync::Notify::new());
    let wait_drop = drop_events.clone();
    let script: Script = Arc::new(move |_, events, _| {
        let wait_drop = wait_drop.clone();
        tokio::spawn(async move {
            let (reply, _verdict) = tokio::sync::oneshot::channel();
            let _ = events
                .send(EngineEvent::Permission(PermissionRequest {
                    kind: ActionKind::Command,
                    target: "ls".into(),
                    summary: "ls".into(),
                    detail: Value::Null,
                    paths: Vec::new(),
                    reply,
                }))
                .await;
            wait_drop.notified().await;
            // Dropping `events` is the engine disappearing without a word.
        })
    });
    let f = fixture(script).await;
    set_supervised(&f);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    let approval = until_pending(&f.core, &f.thread).await;
    drop_events.notify_one();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    assert_eq!(
        f.core.store.approval(&approval.id).unwrap().state,
        ApprovalState::Expired
    );
}

#[tokio::test]
async fn a_stopped_host_fails_the_run_with_its_stable_code() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(EngineEvent::Finished(
                    crate::agents::driver::host::host_stopped(),
                ))
                .await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let stored = f.core.store.run(&run.id).unwrap();
    assert_eq!(
        stored.error.as_deref(),
        Some(crate::agents::driver::host::HOST_STOPPED)
    );
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    let (message, code) = events
        .iter()
        .find_map(|event| match &event.event {
            AgUiEvent::RunError { message, code } => Some((message, code)),
            _ => None,
        })
        .expect("a run error event");
    assert_eq!(message, crate::agents::driver::host::HOST_STOPPED);
    assert_eq!(code.as_deref(), Some("engine_host_stopped"));
    assert!(!events.iter().any(
        |event| matches!(&event.event, AgUiEvent::Custom { name, .. } if name == "engine.sign_in_required")
    ));
}

#[tokio::test]
async fn a_plain_failure_keeps_the_plain_code() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            // A plain failure that happens to use the host-stopped sentence is still
            // not a host stop: the code comes from the outcome, never the words.
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Failed(
                    crate::agents::driver::host::HOST_STOPPED.into(),
                )))
                .await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    let (message, code) = events
        .iter()
        .find_map(|event| match &event.event {
            AgUiEvent::RunError { message, code } => Some((message, code)),
            _ => None,
        })
        .expect("a run error event");
    assert_eq!(message, crate::agents::driver::host::HOST_STOPPED);
    assert_eq!(code.as_deref(), Some("engine_failed"));
}

#[tokio::test]
async fn decision_racing_run_end_cannot_land_on_a_finished_run() {
    let release = Arc::new(tokio::sync::Notify::new());
    let wait_release = release.clone();
    let script: Script = Arc::new(move |_, events, _| {
        let wait_release = wait_release.clone();
        tokio::spawn(async move {
            let asker = events.clone();
            tokio::spawn(async move { request(&asker).await });
            wait_release.notified().await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;
    set_supervised(&f);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    let approval = until_pending(&f.core, &f.thread).await;
    release.notify_one();
    until_terminal(&f.core, &run.id).await;
    assert!(matches!(
        f.core.gate.decide(&approval.id, true, true, "late"),
        Err(CoreError::AlreadyDecided(_))
    ));
    assert!(f.core.store.list_rules().unwrap().is_empty());
}

#[tokio::test]
async fn late_events_after_finish_change_nothing() {
    let sent_late = Arc::new(AtomicBool::new(false));
    let script: Script = {
        let sent_late = sent_late.clone();
        Arc::new(move |_, events, cancel| {
            let sent_late = sent_late.clone();
            tokio::spawn(async move {
                let _ = events.send(text("done")).await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
                cancel.cancelled().await;
                // The receiver is gone or the run is closed; either way nothing lands.
                let _ = events.send(text("too late")).await;
                sent_late.store(true, Ordering::SeqCst);
            })
        })
    };
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    assert!(sent_late.load(Ordering::SeqCst));
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    assert!(matches!(
        events.last().unwrap().event,
        AgUiEvent::RunFinished { .. }
    ));
    assert_eq!(
        f.core.store.run(&run.id).unwrap().state,
        RunState::Completed
    );
}

#[tokio::test]
async fn driver_that_ignores_cancel_is_still_torn_down() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    tokio::time::pause();
    f.core.runs.cancel(&run.id).unwrap();
    tokio::task::yield_now().await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::resume();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Cancelled);
}

#[tokio::test]
async fn a_forced_stop_does_not_wait_for_an_engine_that_ignores_it() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    let started = std::time::Instant::now();
    let stopped = f.core.runs.force_stop(&f.thread, "t").await.unwrap();
    assert!(started.elapsed() < STOP_TIMEOUT, "{:?}", started.elapsed());
    assert_eq!(stopped.run_id.as_deref(), Some(run.id.as_str()));
    assert_eq!(stopped.state, Some(RunState::Cancelled));
    let again = f.core.runs.force_stop(&f.thread, "t").await.unwrap();
    assert_eq!(again.run_id, None, "a second click changes nothing");
}

#[tokio::test]
async fn a_forced_stop_closes_a_run_nothing_owns() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    let owner = f.core.runs.lock().remove(&run.id).unwrap();
    let stopped = f.core.runs.force_stop(&f.thread, "t").await.unwrap();
    assert_eq!(stopped.state, Some(RunState::Cancelled));
    owner.stops.force.cancel();
    let _ = owner.task.unwrap().await;
}

fn silent_engine() -> Script {
    Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    })
}

#[tokio::test]
async fn a_delegated_run_that_goes_silent_is_ended_and_says_why() {
    let f = fixture(silent_engine()).await;
    let task = orbyn_contracts::DelegateTask {
        prompt: "work".into(),
        title: None,
        engine: None,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
    };
    let child = f.core.delegate(&f.thread, &task, "t").unwrap();
    let run = f.core.store.thread(&child.id).unwrap().active_run.unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    tokio::time::pause();
    tokio::time::advance(SILENCE_LIMIT * 2).await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::resume();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let error = f.core.store.run(&run.id).unwrap().error.unwrap();
    assert!(error.contains("stopped responding"), "{error}");
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_run_someone_watches_is_never_ended_for_silence() {
    let f = fixture(silent_engine()).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    tokio::time::pause();
    tokio::time::advance(SILENCE_LIMIT * 2).await;
    tokio::time::resume();
    tokio::task::yield_now().await;
    let state = f.core.store.run(&run.id).unwrap().state;
    assert_eq!(state, RunState::Running);
    f.core.runs.force_stop(&f.thread, "t").await.unwrap();
}

#[tokio::test]
async fn a_delegated_run_with_an_in_flight_tool_survives_silence_limit_emits_heartbeats_and_completes()
 {
    let finish_tool = Arc::new(tokio::sync::Notify::new());
    let finish_for_script = finish_tool.clone();
    let script: Script = Arc::new(move |_, events, _| {
        let finish = finish_for_script.clone();
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::ToolCallStart {
                        tool_call_id: "call-1".into(),
                        tool_call_name: "bash".into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallArgs {
                        tool_call_id: "call-1".into(),
                        delta: r#"{"command":"cargo test"}"#.into(),
                    }
                    .into(),
                )
                .await;
            // Claude emits ToolCallEnd once arguments finish streaming, before execution.
            let _ = events
                .send(
                    AgUiEvent::ToolCallEnd {
                        tool_call_id: "call-1".into(),
                    }
                    .into(),
                )
                .await;
            finish.notified().await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallResult {
                        message_id: "res-1".into(),
                        tool_call_id: "call-1".into(),
                        content: "ok".into(),
                        role: Some("tool".into()),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;
    let task = orbyn_contracts::DelegateTask {
        prompt: "run tests".into(),
        title: None,
        engine: None,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
    };
    let child = f.core.delegate(&f.thread, &task, "t").unwrap();
    let run = f.core.store.thread(&child.id).unwrap().active_run.unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    until_event(
        &f.core,
        &child.id,
        |event| matches!(event, AgUiEvent::ToolCallEnd { tool_call_id } if tool_call_id == "call-1"),
    )
    .await;

    tokio::time::pause();
    tokio::time::advance(TOOL_HEARTBEAT_INTERVAL + Duration::from_millis(50)).await;
    tokio::time::advance(SILENCE_LIMIT + Duration::from_secs(60)).await;
    tokio::time::resume();

    assert_eq!(
        f.core.store.run(&run.id).unwrap().state,
        RunState::Running,
        "an in-flight tool call past SILENCE_LIMIT must not be mistaken for a stalled run"
    );
    let heartbeats: Vec<Value> = f
        .core
        .store
        .events_after(&child.id, 0, 200)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom { name, value } if name == "tool.heartbeat" => Some(value),
            _ => None,
        })
        .collect();
    assert!(
        !heartbeats.is_empty(),
        "expected at least one tool.heartbeat event while the tool was running"
    );
    let last = heartbeats.last().unwrap();
    assert_eq!(last["in_flight"], json!(1));
    assert_eq!(last["tools"], json!(["bash"]));
    assert!(
        last["elapsed_secs"].as_u64().unwrap_or(0) >= TOOL_HEARTBEAT_INTERVAL.as_secs(),
        "unexpected heartbeat payload: {last}"
    );

    finish_tool.notify_one();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_delegated_run_with_a_hung_tool_past_tool_silence_limit_is_ended() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::ToolCallStart {
                        tool_call_id: "call-hung".into(),
                        tool_call_name: "cargo_test".into(),
                    }
                    .into(),
                )
                .await;
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    });
    let f = fixture(script).await;
    let task = orbyn_contracts::DelegateTask {
        prompt: "hung tool".into(),
        title: None,
        engine: None,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
    };
    let child = f.core.delegate(&f.thread, &task, "t").unwrap();
    let run = f.core.store.thread(&child.id).unwrap().active_run.unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    until_event(
        &f.core,
        &child.id,
        |event| matches!(event, AgUiEvent::ToolCallStart { tool_call_id, .. } if tool_call_id == "call-hung"),
    )
    .await;

    tokio::time::pause();
    tokio::time::advance(TOOL_HEARTBEAT_INTERVAL + Duration::from_millis(50)).await;
    tokio::time::advance(TOOL_SILENCE_LIMIT + Duration::from_secs(120)).await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::resume();

    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let error = f.core.store.run(&run.id).unwrap().error.unwrap();
    assert!(error.contains("stopped responding"), "{error}");
    assert!(error.contains("cargo_test"), "{error}");
    let saw_heartbeat = f
        .core
        .store
        .events_after(&child.id, 0, 200)
        .unwrap()
        .iter()
        .any(
            |row| matches!(&row.event, AgUiEvent::Custom { name, .. } if name == "tool.heartbeat"),
        );
    assert!(saw_heartbeat, "expected tool.heartbeat before deadline");
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_delegated_run_that_goes_silent_after_tool_result_is_ended_at_silence_limit() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::ToolCallStart {
                        tool_call_id: "call-done".into(),
                        tool_call_name: "bash".into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallEnd {
                        tool_call_id: "call-done".into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallResult {
                        message_id: "res-done".into(),
                        tool_call_id: "call-done".into(),
                        content: "done".into(),
                        role: Some("tool".into()),
                    }
                    .into(),
                )
                .await;
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    });
    let f = fixture(script).await;
    let task = orbyn_contracts::DelegateTask {
        prompt: "silent after tool".into(),
        title: None,
        engine: None,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
    };
    let child = f.core.delegate(&f.thread, &task, "t").unwrap();
    let run = f.core.store.thread(&child.id).unwrap().active_run.unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    until_event(
        &f.core,
        &child.id,
        |event| matches!(event, AgUiEvent::ToolCallResult { tool_call_id, .. } if tool_call_id == "call-done"),
    )
    .await;

    tokio::time::pause();
    tokio::time::advance(SILENCE_LIMIT + Duration::from_secs(60)).await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::resume();

    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let error = f.core.store.run(&run.id).unwrap().error.unwrap();
    assert!(error.contains("stopped responding"), "{error}");
    assert!(!error.contains("while running `bash`"), "{error}");
    assert!(error.contains("Last step: bash"), "{error}");
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_stalled_delegated_run_in_a_bot_worktree_reports_work_redacts_secrets_and_checkpoints() {
    let secret = "sk-secret12345678901234567890";
    let script: Script = Arc::new(move |_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::ToolCallStart {
                        tool_call_id: "call-stall".into(),
                        tool_call_name: "cargo_test".into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallArgs {
                        tool_call_id: "call-stall".into(),
                        delta: r#"{"command":"cargo test --workspace"}"#.into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallEnd {
                        tool_call_id: "call-stall".into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallResult {
                        message_id: "res-stall".into(),
                        tool_call_id: "call-stall".into(),
                        content: format!("test failed with token {secret} in stderr"),
                        role: Some("tool".into()),
                    }
                    .into(),
                )
                .await;
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    });
    let f = fixture(script).await;
    let parent = f.core.store.thread(&f.thread).unwrap();
    let repo = std::path::PathBuf::from(&parent.cwd);
    std::fs::write(repo.join("tracked.txt"), "initial\n").unwrap();
    crate::source_control::git::git(&repo, &["add", "tracked.txt"])
        .await
        .unwrap();
    crate::source_control::git::git(
        &repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@localhost",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "initial commit",
        ],
    )
    .await
    .unwrap();

    let worktree = crate::source_control::git::create_worktree(
        &repo,
        "bot-stall-test",
        &crate::source_control::git::WorktreeOptions::default(),
    )
    .await
    .unwrap();
    let wt_path = std::path::PathBuf::from(&worktree.path);
    assert!(
        wt_path.join(".git").is_file(),
        "linked bot worktree must have a .git file"
    );
    std::fs::write(wt_path.join("tracked.txt"), "edited by stalled bot\n").unwrap();
    std::fs::write(wt_path.join("new_file.txt"), "brand new work\n").unwrap();

    let task = orbyn_contracts::DelegateTask {
        prompt: "work in bot worktree".into(),
        title: None,
        engine: None,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
    };
    let child = f
        .core
        .delegate_then_in_worktree(&f.thread, &task, "t", &worktree, |_| Ok(()))
        .unwrap();
    assert!(child.worktree.is_some());
    let run = f.core.store.thread(&child.id).unwrap().active_run.unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    until_event(
        &f.core,
        &child.id,
        |event| matches!(event, AgUiEvent::ToolCallResult { tool_call_id, .. } if tool_call_id == "call-stall"),
    )
    .await;

    tokio::time::pause();
    tokio::time::advance(SILENCE_LIMIT + Duration::from_millis(50)).await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::resume();

    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let error = f.core.store.run(&run.id).unwrap().error.unwrap();
    assert!(error.contains("stopped responding"), "{error}");
    assert!(error.contains(&worktree.path), "{error}");
    assert!(error.contains("tracked.txt"), "{error}");
    assert!(error.contains("new_file.txt"), "{error}");
    assert!(error.contains("Checkpoint:"), "{error}");
    assert!(error.contains("cargo_test"), "{error}");
    assert!(error.contains("test failed with token"), "{error}");
    assert!(
        !error.contains(secret),
        "secret token must be redacted from stall failure message: {error}"
    );

    let head_sha = String::from_utf8_lossy(
        &crate::source_control::git::git(&wt_path, &["rev-parse", "--short", "HEAD"])
            .await
            .unwrap(),
    )
    .trim()
    .to_owned();
    assert!(
        error.contains(&format!("Checkpoint: {head_sha}")),
        "expected checkpoint SHA {head_sha} in error: {error}"
    );
    let subject = String::from_utf8_lossy(
        &crate::source_control::git::git(&wt_path, &["log", "-1", "--pretty=%s"])
            .await
            .unwrap(),
    )
    .trim()
    .to_owned();
    assert!(
        subject.starts_with("wip: checkpoint"),
        "expected wip checkpoint commit, got: {subject}"
    );
    let status = String::from_utf8_lossy(
        &crate::source_control::git::git(&wt_path, &["status", "--short"])
            .await
            .unwrap(),
    )
    .trim()
    .to_owned();
    assert!(
        status.is_empty(),
        "expected clean worktree after wip checkpoint, got: {status}"
    );
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_stalled_delegated_run_in_a_primary_checkout_reports_dirty_files_without_checkpointing() {
    let f = fixture(silent_engine()).await;
    let parent = f.core.store.thread(&f.thread).unwrap();
    let repo = std::path::PathBuf::from(&parent.cwd);
    assert!(
        repo.join(".git").is_dir(),
        "primary checkout must have a .git directory"
    );
    std::fs::write(repo.join("tracked.txt"), "initial\n").unwrap();
    crate::source_control::git::git(&repo, &["add", "tracked.txt"])
        .await
        .unwrap();
    crate::source_control::git::git(
        &repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@localhost",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "initial commit",
        ],
    )
    .await
    .unwrap();
    std::fs::write(repo.join("tracked.txt"), "primary dirty edit\n").unwrap();
    std::fs::write(repo.join("untracked.txt"), "primary new file\n").unwrap();

    let task = orbyn_contracts::DelegateTask {
        prompt: "work in primary checkout".into(),
        title: None,
        engine: None,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
    };
    let child = f.core.delegate(&f.thread, &task, "t").unwrap();
    assert!(child.worktree.is_none());
    let run = f.core.store.thread(&child.id).unwrap().active_run.unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;

    tokio::time::pause();
    tokio::time::advance(SILENCE_LIMIT + Duration::from_millis(50)).await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::resume();

    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let error = f.core.store.run(&run.id).unwrap().error.unwrap();
    assert!(error.contains("stopped responding"), "{error}");
    assert!(error.contains(&parent.cwd), "{error}");
    assert!(error.contains("tracked.txt"), "{error}");
    assert!(error.contains("untracked.txt"), "{error}");
    assert!(
        !error.contains("Checkpoint:"),
        "primary checkout must never auto-checkpoint: {error}"
    );
    let subject = String::from_utf8_lossy(
        &crate::source_control::git::git(&repo, &["log", "-1", "--pretty=%s"])
            .await
            .unwrap(),
    )
    .trim()
    .to_owned();
    assert_eq!(
        subject, "initial commit",
        "primary checkout must not receive a wip commit"
    );
    let status = String::from_utf8_lossy(
        &crate::source_control::git::git(&repo, &["status", "--short"])
            .await
            .unwrap(),
    )
    .trim()
    .to_owned();
    assert!(
        !status.is_empty(),
        "primary checkout dirty files must remain untouched"
    );
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn the_gate_keeps_a_files_old_bytes_before_a_write_it_allows() {
    let script: Script = Arc::new(|spec, events, _| {
        tokio::spawn(async move {
            let path = spec.checkout.join("a.txt").to_string_lossy().into_owned();
            let verdict = crate::agents::driver::ask_paths(
                &events,
                ActionKind::FileChange,
                path.clone(),
                "Edit".into(),
                Value::Null,
                Vec::new(),
            )
            .await;
            if verdict.is_allowed() {
                std::fs::write(&path, "new").unwrap();
                let _ = events.send(EngineEvent::Files(vec![path])).await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;
    set_supervised(&f);
    let cwd = f.core.store.thread(&f.thread).unwrap().cwd;
    std::fs::write(Path::new(&cwd).join("a.txt"), "old").unwrap();
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    let approval = until_pending(&f.core, &f.thread).await;
    f.core.gate.decide(&approval.id, true, false, "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let kept = f.core.changed_file(&f.thread, &run.id, "a.txt").unwrap();
    assert_eq!(kept.before.as_deref(), Some("old"));
    assert_eq!(kept.after.as_deref(), Some("new"));
    assert_eq!(kept.status, orbyn_contracts::ChangeStatus::Modified);
}

#[tokio::test]
async fn panicking_engine_task_fails_the_run() {
    let script: Script = Arc::new(|_, _events, _| {
        tokio::spawn(async move {
            panic!("driver bug");
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
}

#[tokio::test]
async fn mcp_token_lives_exactly_as_long_as_the_run() {
    let url: Arc<Mutex<Option<String>>> = Arc::default();
    let script: Script = {
        let url = url.clone();
        Arc::new(move |spec, events, cancel| {
            *url.lock().unwrap() = spec.mcp_url.clone();
            tokio::spawn(async move {
                cancel.cancelled().await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    let url = url.lock().unwrap().clone().unwrap();
    let token = url.rsplit('/').next().unwrap().to_owned();
    assert!(f.core.mcp.is_valid(&token));
    f.core.runs.cancel(&run.id).unwrap();
    until_terminal(&f.core, &run.id).await;
    assert!(!f.core.mcp.is_valid(&token));
    let reply = f
        .core
        .mcp
        .handle(
            &token,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        )
        .await;
    assert!(reply.is_err());
}

#[tokio::test]
async fn run_context_names_the_checkout_and_the_prompt_stays_clean_in_the_log() {
    let seen: Arc<Mutex<Option<RunSpec>>> = Arc::default();
    let script: Script = {
        let seen = seen.clone();
        Arc::new(move |spec, events, _| {
            *seen.lock().unwrap() = Some(spec);
            tokio::spawn(async move {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "do the thing", "t").unwrap();
    until_terminal(&f.core, &run.id).await;
    let spec = seen.lock().unwrap().clone().unwrap();
    let root = f.core.workspace.root().unwrap();
    assert_eq!(spec.checkout, root.join("repo/project"));
    assert_eq!(
        spec.cwd, spec.checkout,
        "a non-native engine works in the checkout"
    );
    assert!(spec.prompt.ends_with("do the thing"));
    assert_eq!(spec.user_prompt, "do the thing");
    for needle in [
        root.to_str().unwrap(),
        spec.checkout.to_str().unwrap(),
        "open its files directly",
        "They specialize shared methods",
        "skill_search",
    ] {
        assert!(spec.prompt.contains(needle), "{needle}");
    }
    for limit in ["read-only", "not guaranteed", "Selected checkout"] {
        assert!(!spec.prompt.contains(limit), "{limit}");
    }
    assert_eq!(
        f.core.store.transcript(&f.thread, 1000).unwrap().trim(),
        "do the thing"
    );
}

#[tokio::test]
async fn a_moved_checkout_fails_the_run_instead_of_escaping() {
    let f = fixture(finished()).await;
    let thread = f.core.store.thread(&f.thread).unwrap();
    std::fs::remove_dir_all(&thread.cwd).unwrap();
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
}

#[tokio::test]
async fn second_owner_of_a_data_dir_is_refused() {
    let f = fixture(finished()).await;
    let config = f.core.config.clone();
    assert!(matches!(Core::open(config), Err(CoreError::DataDirLocked)));
}

#[tokio::test]
async fn shutdown_ends_runs_as_cancelled() {
    let script: Script = Arc::new(|_, events, cancel| {
        tokio::spawn(async move {
            cancel.cancelled().await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                .await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    f.core.shutdown().await;
    assert_eq!(
        f.core.store.run(&run.id).unwrap().state,
        RunState::Cancelled
    );
}

#[tokio::test]
async fn empty_prompt_is_rejected_before_admission() {
    let f = fixture(finished()).await;
    assert!(matches!(
        f.core.runs.admit(&f.thread, "  ", "t"),
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(f.core.store.latest_seq(&f.thread).unwrap(), 0);
}

#[tokio::test]
async fn resume_passes_the_stored_session() {
    let resumes: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
    let script: Script = {
        let resumes = resumes.clone();
        Arc::new(move |spec, events, _| {
            resumes.lock().unwrap().push(spec.resume.clone());
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("session-1".into())).await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    for _ in 0..2 {
        let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
        until_terminal(&f.core, &run.id).await;
        wait_idle(&f.core).await;
    }
    assert_eq!(
        *resumes.lock().unwrap(),
        [None, Some("session-1".to_owned())]
    );
}

#[tokio::test]
async fn no_run_starts_while_its_thread_is_rewound() {
    let f = fixture(finished()).await;
    let hold = f.core.runs.hold_for_rewind(&f.thread).unwrap();
    assert!(matches!(
        f.core.runs.admit(&f.thread, "go", "t"),
        Err(CoreError::ThreadBusy)
    ));
    assert!(matches!(
        f.core.runs.hold_for_rewind(&f.thread),
        Err(CoreError::ThreadBusy)
    ));
    drop(hold);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_terminal(&f.core, &run.id).await;
}

#[tokio::test]
async fn no_run_starts_in_a_worktree_cleanup_is_removing() {
    let f = fixture(finished()).await;
    let cwd = f.core.store.thread(&f.thread).unwrap().cwd;
    let root = crate::util::canonicalize(std::path::Path::new(&cwd)).unwrap();
    let fence = f.core.workspace.fence_removal(&root);
    assert!(matches!(
        f.core.runs.admit(&f.thread, "go", "t"),
        Err(CoreError::Invalid(_))
    ));
    assert!(
        f.core.store.thread(&f.thread).unwrap().active_run.is_none(),
        "a refused admission leaves no run behind"
    );
    drop(fence);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_terminal(&f.core, &run.id).await;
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

#[tokio::test]
async fn a_secret_in_a_message_reaches_the_engine_masked_and_stays_in_the_thread() {
    let secret = a_secret();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let f = fixture(recording(&seen)).await;
    let run = f
        .core
        .runs
        .admit(&f.thread, &format!("deploy with {secret} now"), "t")
        .unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let spec = seen.lock().unwrap().remove(0);
    for sent in [&spec.prompt, &spec.user_prompt] {
        assert!(
            !sent.contains(&secret),
            "the engine read the secret: {sent}"
        );
        assert!(
            sent.contains("deploy with [hidden: GitHub token] now"),
            "{sent}"
        );
    }
    assert!(!spec.context.contains(&secret));
    assert!(
        timeline(&f).contains(&secret),
        "the person's thread keeps what they typed"
    );
}

#[tokio::test]
async fn a_queued_follow_up_reaches_the_engine_masked_and_stays_queued_as_typed() {
    let secret = a_secret();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let release = Arc::new(tokio::sync::Notify::new());
    let gate = release.clone();
    let record = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        record.lock().unwrap().push(spec);
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.notified().await;
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;
    let first = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &first.id, RunState::Running).await;
    let queued = f
        .core
        .runs
        .enqueue(&f.thread, &format!("then use {secret}"), &[])
        .unwrap();
    assert_eq!(
        f.core.store.list_queue(&f.thread).unwrap()[0].prompt,
        format!("then use {secret}"),
        "the queue keeps the typed text ({})",
        queued.id
    );
    release.notify_one();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    poll_until(Duration::from_secs(5), || {
        (seen.lock().unwrap().len() == 2).then_some(())
    })
    .await
    .expect("queued follow-up never ran");
    release.notify_one();
    let specs = seen.lock().unwrap().clone();
    assert_eq!(specs.len(), 2);
    assert!(!specs[1].prompt.contains(&secret));
    assert!(
        specs[1]
            .user_prompt
            .contains("then use [hidden: GitHub token]")
    );
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_steer_reaches_the_engine_masked_and_the_timeline_keeps_it_as_typed() {
    let secret = a_secret();
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let release = Arc::new(tokio::sync::Notify::new());
    let gate = release.clone();
    let script: Script = Arc::new(move |_, events, _| {
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.notified().await;
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_steering(
        script,
        "echo updated",
        Duration::from_secs(30),
        None,
        capabilities(),
        false,
        Some(log.clone()),
    )
    .await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    f.core
        .runs
        .steer(&f.thread, Some("s1"), &format!("also {secret}"))
        .unwrap();
    poll_until(Duration::from_secs(5), || {
        (!log.lock().unwrap().is_empty()).then_some(())
    })
    .await
    .expect("steer never reached engine");
    let got = log.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].prompt, "also [hidden: GitHub token]");
    assert!(
        timeline(&f).contains(&secret),
        "the timeline keeps the typed steer"
    );
    // A refused steer goes back to the queue as the person typed it.
    let scope = RunScope {
        run_id: run.id.clone(),
        thread_id: f.thread.clone(),
        project_id: f
            .core
            .store
            .thread(&f.thread)
            .expect("the fixture thread exists")
            .project_id,
        engine: "script".into(),
        family: "script".into(),
        write_scope: None,
        mode: PermissionMode::Supervised,
    };
    f.core.runs.requeue_steer(&scope, &got[0]);
    let queued = f.core.store.list_queue(&f.thread).unwrap();
    assert_eq!(queued[0].prompt, format!("also {secret}"));
    release.notify_one();
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn the_agents_switch_and_a_person_pattern_decide_what_the_engine_reads() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let f = fixture(recording(&seen)).await;
    f.core
        .change_redaction_surfaces(
            "t",
            &orbyn_contracts::RedactionSurfaceChange {
                terminal: None,
                agents: Some(false),
            },
        )
        .unwrap();
    let secret = a_secret();
    let run = f
        .core
        .runs
        .admit(&f.thread, &format!("use {secret}"), "t")
        .unwrap();
    until_terminal(&f.core, &run.id).await;
    assert!(
        seen.lock().unwrap()[0].user_prompt.contains(&secret),
        "with the switch off nothing is hidden"
    );
}

#[tokio::test]
async fn a_person_pattern_is_masked_for_the_engine_before_any_cut() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let f = fixture(recording(&seen)).await;
    f.core
        .save_redaction_pattern(
            "t",
            None,
            &orbyn_contracts::RedactionPatternInput {
                name: "Project code".into(),
                pattern: "corp_[a-z]{6}".into(),
                kind: orbyn_contracts::PatternKind::Regex,
                applies_to: orbyn_contracts::PatternScope::Anywhere,
                accept_broad: None,
            },
        )
        .unwrap();
    let run = f
        .core
        .runs
        .admit(&f.thread, "the code is corp_abcdef ok", "t")
        .unwrap();
    until_terminal(&f.core, &run.id).await;
    let sent = seen.lock().unwrap()[0].user_prompt.clone();
    assert_eq!(sent, "the code is [hidden: Project code] ok");
    assert!(timeline(&f).contains("corp_abcdef"));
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

const RAW_INVALID_ENCRYPTED_CONTENT: &str = r#"{ "error": { "code": "invalid_encrypted_content", "message": "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed.", "param": null, "type": "invalid_request_error" } }"#;

async fn wait_idle(core: &Core) {
    poll_until(Duration::from_secs(5), || {
        (core.runs.active_count() == 0).then_some(())
    })
    .await
    .expect("runs never became idle");
}

#[tokio::test]
async fn codex_invalid_encrypted_content_recovers_session_and_retries_once() {
    let seen: Arc<Mutex<Vec<RunSpec>>> = Arc::default();
    let seen_cb = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        let attempt = {
            let mut guard = seen_cb.lock().unwrap();
            guard.push(spec.clone());
            guard.len()
        };
        tokio::spawn(async move {
            match attempt {
                1 => {
                    let _ = events
                        .send(EngineEvent::Session("codex-sess-1".into()))
                        .await;
                    let _ = events.send(text("prior answer")).await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                }
                2 => {
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Failed(
                            RAW_INVALID_ENCRYPTED_CONTENT.into(),
                        )))
                        .await;
                }
                _ => {
                    let _ = events
                        .send(EngineEvent::Session("codex-sess-2".into()))
                        .await;
                    let _ = events.send(text("recovered answer")).await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                }
            }
        })
    });
    let f = fixture_family("codex-script", "codex", script).await;
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    wait_idle(&f.core).await;

    let second = f.core.runs.admit(&f.thread, "follow up", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &second.id).await,
        RunState::Completed
    );
    wait_idle(&f.core).await;

    let specs = seen.lock().unwrap().clone();
    assert_eq!(specs.len(), 3);
    assert_eq!(specs[0].resume, None);
    assert_eq!(specs[1].resume.as_deref(), Some("codex-sess-1"));
    assert_eq!(specs[2].resume, None);
    assert!(
        specs[2].context.contains("prior answer"),
        "expected recovery_handoff transcript in retry context: {}",
        specs[2].context
    );
    assert_eq!(
        f.core.store.engine_session(&f.thread).unwrap().as_deref(),
        Some("codex-sess-2")
    );
    let lost_events: Vec<_> = f
        .core
        .store
        .events_after(&f.thread, 0, 200)
        .unwrap()
        .into_iter()
        .filter(
            |e| matches!(&e.event, AgUiEvent::Custom { name, .. } if name == "engine.session_lost"),
        )
        .collect();
    assert_eq!(lost_events.len(), 1);
}

#[tokio::test]
async fn codex_invalid_encrypted_content_stops_after_one_retry_and_cleans_error() {
    let seen: Arc<Mutex<Vec<RunSpec>>> = Arc::default();
    let seen_cb = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        let attempt = {
            let mut guard = seen_cb.lock().unwrap();
            guard.push(spec.clone());
            guard.len()
        };
        tokio::spawn(async move {
            if attempt == 1 {
                let _ = events
                    .send(EngineEvent::Session("codex-sess-1".into()))
                    .await;
                let _ = events.send(text("prior answer")).await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            } else {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Failed(
                        RAW_INVALID_ENCRYPTED_CONTENT.into(),
                    )))
                    .await;
            }
        })
    });
    let f = fixture_family("codex-script", "codex", script).await;
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    wait_idle(&f.core).await;

    let second = f.core.runs.admit(&f.thread, "follow up", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &second.id).await, RunState::Failed);
    wait_idle(&f.core).await;

    let specs = seen.lock().unwrap().clone();
    assert_eq!(
        specs.len(),
        3,
        "must stop after 2 attempts for the failing run"
    );
    assert_eq!(specs[1].resume.as_deref(), Some("codex-sess-1"));
    assert_eq!(specs[2].resume, None);

    let failed_run = f.core.store.run(&second.id).unwrap();
    assert_eq!(failed_run.state, RunState::Failed);
    assert_eq!(
        failed_run.error.as_deref(),
        Some(
            "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed."
        )
    );
}

#[tokio::test]
async fn codex_model_switch_rotates_session_proactively_while_same_model_resumes() {
    let seen: Arc<Mutex<Vec<RunSpec>>> = Arc::default();
    let seen_cb = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        let turn = {
            let mut guard = seen_cb.lock().unwrap();
            guard.push(spec.clone());
            guard.len()
        };
        tokio::spawn(async move {
            let session = if turn <= 2 {
                "codex-sess-1"
            } else {
                "codex-sess-2"
            };
            let _ = events.send(EngineEvent::Session(session.into())).await;
            let _ = events.send(text(&format!("reply-{turn}"))).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("codex-script", "codex", script).await;
    f.core
        .store
        .update_thread(
            &f.thread,
            &orbyn_contracts::UpdateThread {
                model: Some("qwen3:0.6b".into()),
                ..Default::default()
            },
            "t",
        )
        .unwrap();

    let r1 = f.core.runs.admit(&f.thread, "turn 1", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r1.id).await, RunState::Completed);
    wait_idle(&f.core).await;

    let r2 = f.core.runs.admit(&f.thread, "turn 2", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r2.id).await, RunState::Completed);
    wait_idle(&f.core).await;

    f.core
        .store
        .update_thread(
            &f.thread,
            &orbyn_contracts::UpdateThread {
                model: Some("gpt-6-luna".into()),
                ..Default::default()
            },
            "t",
        )
        .unwrap();

    let r3 = f.core.runs.admit(&f.thread, "turn 3", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r3.id).await, RunState::Completed);
    wait_idle(&f.core).await;

    let specs = seen.lock().unwrap().clone();
    assert_eq!(specs.len(), 3);
    assert_eq!(specs[0].resume, None);
    assert_eq!(specs[1].resume.as_deref(), Some("codex-sess-1"));
    assert_eq!(specs[2].resume, None);
    assert!(
        specs[2].context.contains("reply-1") && specs[2].context.contains("reply-2"),
        "expected prior transcript in rotated context: {}",
        specs[2].context
    );
    assert_eq!(
        f.core.store.engine_session(&f.thread).unwrap().as_deref(),
        Some("codex-sess-2")
    );
    let rotated: Vec<_> = f
        .core
        .store
        .events_after(&f.thread, 0, 200)
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.event {
            AgUiEvent::Custom { name, value } if name == "engine.session_rotated" => Some(value),
            _ => None,
        })
        .collect();
    assert_eq!(rotated.len(), 1);
    assert_eq!(rotated[0]["reason"], "model_changed");
    assert_eq!(rotated[0]["from"], "qwen3:0.6b");
    assert_eq!(rotated[0]["to"], "gpt-6-luna");
}

#[tokio::test]
async fn non_codex_model_switch_preserves_session_resume() {
    let seen: Arc<Mutex<Vec<RunSpec>>> = Arc::default();
    let seen_cb = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        seen_cb.lock().unwrap().push(spec.clone());
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("sess-1".into())).await;
            let _ = events.send(text("ok")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("script", "script", script).await;
    f.core
        .store
        .update_thread(
            &f.thread,
            &orbyn_contracts::UpdateThread {
                model: Some("model-a".into()),
                ..Default::default()
            },
            "t",
        )
        .unwrap();

    let r1 = f.core.runs.admit(&f.thread, "turn 1", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r1.id).await, RunState::Completed);
    wait_idle(&f.core).await;

    f.core
        .store
        .update_thread(
            &f.thread,
            &orbyn_contracts::UpdateThread {
                model: Some("model-b".into()),
                ..Default::default()
            },
            "t",
        )
        .unwrap();

    let r2 = f.core.runs.admit(&f.thread, "turn 2", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r2.id).await, RunState::Completed);
    wait_idle(&f.core).await;

    let specs = seen.lock().unwrap().clone();
    assert_eq!(specs.len(), 2);
    assert_eq!(specs[1].resume.as_deref(), Some("sess-1"));
    let rotated = f
        .core
        .store
        .events_after(&f.thread, 0, 200)
        .unwrap()
        .into_iter()
        .any(|e| matches!(&e.event, AgUiEvent::Custom { name, .. } if name == "engine.session_rotated"));
    assert!(!rotated);
}

#[tokio::test]
async fn goal_clear_short_circuits_without_launching_non_goal_control_engines() {
    let seen: Arc<Mutex<Vec<RunSpec>>> = Arc::default();
    let seen_cb = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        seen_cb.lock().unwrap().push(spec);
        tokio::spawn(async move {
            let _ = events.send(text("working")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;

    let set_run = f
        .core
        .runs
        .admit(&f.thread, "/goal keep tests green", "t")
        .unwrap();
    assert_eq!(
        until_terminal(&f.core, &set_run.id).await,
        RunState::Completed
    );
    wait_idle(&f.core).await;
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert_eq!(
        f.core
            .store
            .thread(&f.thread)
            .unwrap()
            .goal
            .as_ref()
            .map(|g| g.objective.as_str()),
        Some("keep tests green")
    );

    let clear_run = f.core.runs.admit(&f.thread, "/goal clear", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &clear_run.id).await,
        RunState::Completed
    );
    wait_idle(&f.core).await;

    // Driver must NOT have been launched a second time for `/goal clear`.
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "/goal clear on non-goal_control engines must short-circuit before driver.start_run"
    );
    assert!(
        f.core.store.thread(&f.thread).unwrap().goal.is_none(),
        "stored thread goal must be cleared"
    );
    let goal_updates: Vec<Value> = f
        .core
        .store
        .events_after(&f.thread, 0, 200)
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.event {
            AgUiEvent::Custom { name, value } if name == "goal.updated" => Some(value),
            _ => None,
        })
        .collect();
    assert_eq!(goal_updates.last(), Some(&Value::Null));
}

#[tokio::test]
async fn goal_clear_still_reaches_engines_with_native_goal_control() {
    let seen: Arc<Mutex<Vec<RunSpec>>> = Arc::default();
    let seen_cb = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        seen_cb.lock().unwrap().push(spec);
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Goal(None)).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let mut caps = capabilities();
    caps.goal_control = true;
    let f = fixture_steering_for(
        "codex-goal",
        "codex",
        script,
        "echo updated",
        Duration::from_secs(30),
        None,
        caps,
        false,
        None,
    )
    .await;

    let clear_run = f.core.runs.admit(&f.thread, "/goal clear", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &clear_run.id).await,
        RunState::Completed
    );
    wait_idle(&f.core).await;
    let specs = seen.lock().unwrap().clone();
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].kind, RunKind::Goal(GoalAction::Clear));
}

#[tokio::test]
async fn channel_bot_auto_approved_permissions_never_enter_waiting_approval() {
    use crate::crew::channel_runner::ActiveChannelBotRun;
    use orbyn_contracts::{
        BotQueueItem, BotSessionState, CrewBotRole, DelegatedTaskState, DelegationOrigin,
    };

    let saw_permission_reply = Arc::new(AtomicBool::new(false));
    let saw_cb = saw_permission_reply.clone();
    let hold_open = Arc::new(tokio::sync::Notify::new());
    let hold_cb = hold_open.clone();
    let allowed_gate = Arc::new(tokio::sync::Notify::new());
    let allowed_cb = allowed_gate.clone();

    let script: Script = Arc::new(move |_spec: RunSpec, events, _| {
        let saw_cb = saw_cb.clone();
        let hold_cb = hold_cb.clone();
        let allowed_cb = allowed_cb.clone();
        tokio::spawn(async move {
            let verdict = ask(
                &events,
                ActionKind::Command,
                "pwd && ls -la".into(),
                "Run pwd && ls -la".into(),
                json!({ "command": "pwd && ls -la" }),
            )
            .await;
            assert!(verdict.is_allowed(), "expected auto-allow, got {verdict:?}");
            saw_cb.store(true, Ordering::SeqCst);
            allowed_cb.notify_one();
            // Stay running for a moment with no ToolCallStart/TextMessageContent so any bogus
            // WaitingApproval transition would remain observable.
            hold_cb.notified().await;
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });

    for (label, mode) in [
        ("full_access", PermissionMode::FullAccess),
        ("supervised_autopilot", PermissionMode::Supervised),
    ] {
        saw_permission_reply.store(false, Ordering::SeqCst);
        let dir = TempDir::new();
        let root = crate::testing::library(&dir.path().join("library"));
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.crew_preview = true;
        let core = Arc::new(Core::open(config).unwrap());
        core.runs.ensure_crew_bound(&core);
        core.gate
            .bind_review(Arc::new(crate::crew::GateReview(Arc::downgrade(&core))));
        core.engines.register(Arc::new(ScriptDriver {
            id: "script".into(),
            family: "script".into(),
            script: script.clone(),
            capabilities: capabilities(),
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
        let project = core.new_project("project", false, None).await.unwrap();
        core.store.trust_project(&project.id, "t").unwrap();
        let bot_thread = core
            .create_thread(CreateThread {
                project_id: Some(project.id.clone()),
                engine: "script".into(),
                model: None,
                title: Some("Crew @review".into()),
                worktree: None,
                skill_profile: None,
                base_branch: None,
                effort: None,
                options: std::collections::BTreeMap::new(),
                branch_name_seed: None,
            })
            .await
            .unwrap();
        core.store
            .update_thread(
                &bot_thread.id,
                &orbyn_contracts::UpdateThread {
                    permission_mode: Some(mode),
                    ..Default::default()
                },
                "t",
            )
            .unwrap();

        let parent_id = "parent-1".to_owned();
        let bot_id = "review".to_owned();
        core.crew_bot_drain
            .enqueue(BotQueueItem {
                task_id: "task-1".into(),
                thread_id: parent_id.clone(),
                project_id: project.id.clone(),
                bot_id: bot_id.clone(),
                prompt: "review".into(),
                cursor: 1,
                owned_paths: Vec::new(),
                worktree_path: None,
                is_writer: false,
                depth: 0,
                origin: DelegationOrigin::Human,
                batch_run_id: None,
                provider: None,
                model: None,
                effort: None,
                enqueued_at: "2026-12-11T00:00:00Z".into(),
            })
            .unwrap();
        core.crew_bot_drain
            .try_acquire(&parent_id, &bot_id, 2)
            .unwrap();
        let exec = core
            .crew_bot_drain
            .grant_execution(&parent_id, &bot_id)
            .unwrap();
        {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.persistent_child
                .insert((parent_id.clone(), bot_id.clone()), bot_thread.id.clone());
            reg.active_by_child.insert(
                bot_thread.id.clone(),
                ActiveChannelBotRun {
                    parent_thread_id: parent_id.clone(),
                    project_id: project.id.clone(),
                    bot_id: bot_id.clone(),
                    bot_name: "Reviewer".into(),
                    role: CrewBotRole::Reviewer,
                    worktree_isolated: false,
                    task_id: "task-1".into(),
                    depth: 0,
                    origin: DelegationOrigin::Human,
                    batch_run_id: None,
                    caller_thread_id: None,
                    worktree: None,
                    owned_paths: Vec::new(),
                    engine: "claude".into(),
                    reports_subagents: true,
                    native_subagents: Default::default(),
                    waiting_approval: false,
                    turn_budget: 20,
                    turns_used: 0,
                    step_count: 0,
                    turn_budget_hit: false,
                },
            );
        }
        core.crew_channels.sync_bot_executing(
            &parent_id,
            &bot_id,
            &exec,
            &bot_thread.id,
            None,
            Vec::new(),
            None,
        );
        let mut channel_rx = core.crew_channels.subscribe();

        let run = core.runs.admit(&bot_thread.id, "inspect", "t").unwrap();
        tokio::time::timeout(Duration::from_secs(5), allowed_gate.notified())
            .await
            .unwrap_or_else(|_| panic!("{label}: permission should auto-approve quickly"));

        let drain_snap = core.crew_bot_drain.snapshot(&parent_id, &bot_id).unwrap();
        assert_eq!(
            drain_snap.state,
            BotSessionState::Executing,
            "{label}: bot must remain Executing"
        );
        assert_eq!(
            drain_snap.active_task_state,
            Some(DelegatedTaskState::Running),
            "{label}: auto-approved permission must never enter WaitingApproval"
        );
        assert!(
            !core
                .crew_channel_runs
                .lock()
                .unwrap()
                .active_by_child
                .get(&bot_thread.id)
                .unwrap()
                .waiting_approval,
            "{label}: waiting_approval flag must stay false"
        );
        while let Ok(evt) = channel_rx.try_recv() {
            for bot in evt.bots {
                assert_ne!(
                    bot.status_label, "Waiting on approval",
                    "{label}: SSE must never pulse Waiting on approval for auto-approved actions"
                );
            }
        }

        hold_open.notify_one();
        assert_eq!(until_terminal(&core, &run.id).await, RunState::Completed);
        assert!(saw_permission_reply.load(Ordering::SeqCst));
        core.runs.shutdown().await;
    }
}

#[tokio::test]
async fn channel_bot_held_human_approval_and_question_enter_and_exit_waiting_approval() {
    use crate::crew::channel_runner::ActiveChannelBotRun;
    use orbyn_contracts::{
        BotQueueItem, BotSessionState, CrewBotRole, DelegatedTaskState, DelegationOrigin, Question,
    };
    use std::collections::BTreeMap;

    let hold_after_approval = Arc::new(tokio::sync::Notify::new());
    let hold_approval_cb = hold_after_approval.clone();
    let approval_resolved = Arc::new(tokio::sync::Notify::new());
    let approval_resolved_cb = approval_resolved.clone();
    let hold_after_question = Arc::new(tokio::sync::Notify::new());
    let hold_question_cb = hold_after_question.clone();
    let question_resolved = Arc::new(tokio::sync::Notify::new());
    let question_resolved_cb = question_resolved.clone();

    let script: Script = Arc::new(move |_spec: RunSpec, events, _| {
        let hold_approval_cb = hold_approval_cb.clone();
        let approval_resolved_cb = approval_resolved_cb.clone();
        let hold_question_cb = hold_question_cb.clone();
        let question_resolved_cb = question_resolved_cb.clone();
        tokio::spawn(async move {
            // 1. Unsafe command in Supervised mode queues a real human approval.
            let verdict = ask(
                &events,
                ActionKind::Command,
                "rm -rf tmp".into(),
                "Run rm -rf tmp".into(),
                json!({ "command": "rm -rf tmp" }),
            )
            .await;
            assert!(verdict.is_allowed());
            approval_resolved_cb.notify_one();
            hold_approval_cb.notified().await;

            // 2. EngineEvent::Question opens a real pending human question.
            let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
            let _ = events
                .send(EngineEvent::Question(crate::agents::driver::QuestionAsk {
                    questions: vec![Question {
                        id: "q1".into(),
                        header: "Confirm".into(),
                        question: "Proceed?".into(),
                        options: Vec::new(),
                        multi_select: false,
                        allow_other: false,
                        secret: false,
                    }],
                    reply: reply_tx,
                }))
                .await;
            let answers = reply_rx.await.unwrap();
            assert!(answers.is_some());
            question_resolved_cb.notify_one();
            hold_question_cb.notified().await;

            let _ = events.send(text("all done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });

    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.crew_preview = true;
    let core = Arc::new(Core::open(config).unwrap());
    core.runs.ensure_crew_bound(&core);
    core.gate
        .bind_review(Arc::new(crate::crew::GateReview(Arc::downgrade(&core))));
    core.engines.register(Arc::new(ScriptDriver {
        id: "script".into(),
        family: "script".into(),
        script,
        capabilities: capabilities(),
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
    let project = core.new_project("project", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let bot_thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id.clone()),
            engine: "script".into(),
            model: None,
            title: Some("Crew @build".into()),
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: std::collections::BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap();
    core.store
        .update_thread(
            &bot_thread.id,
            &orbyn_contracts::UpdateThread {
                permission_mode: Some(PermissionMode::Supervised),
                ..Default::default()
            },
            "t",
        )
        .unwrap();

    let parent_id = "parent-human-wait".to_owned();
    let bot_id = "build".to_owned();
    core.crew_bot_drain
        .enqueue(BotQueueItem {
            task_id: "task-1".into(),
            thread_id: parent_id.clone(),
            project_id: project.id.clone(),
            bot_id: bot_id.clone(),
            prompt: "work".into(),
            cursor: 1,
            owned_paths: Vec::new(),
            worktree_path: None,
            is_writer: true,
            depth: 0,
            origin: DelegationOrigin::Human,
            batch_run_id: None,
            provider: None,
            model: None,
            effort: None,
            enqueued_at: "2026-12-11T00:00:00Z".into(),
        })
        .unwrap();
    core.crew_bot_drain
        .try_acquire(&parent_id, &bot_id, 2)
        .unwrap();
    let exec = core
        .crew_bot_drain
        .grant_execution(&parent_id, &bot_id)
        .unwrap();
    {
        let mut reg = core.crew_channel_runs.lock().unwrap();
        reg.persistent_child
            .insert((parent_id.clone(), bot_id.clone()), bot_thread.id.clone());
        reg.active_by_child.insert(
            bot_thread.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: parent_id.clone(),
                project_id: project.id.clone(),
                bot_id: bot_id.clone(),
                bot_name: "Builder".into(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: "task-1".into(),
                depth: 0,
                origin: DelegationOrigin::Human,
                batch_run_id: None,
                caller_thread_id: None,
                worktree: None,
                owned_paths: Vec::new(),
                engine: "claude".into(),
                reports_subagents: true,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 20,
                turns_used: 0,
                step_count: 0,
                turn_budget_hit: false,
            },
        );
    }
    core.crew_channels.sync_bot_executing(
        &parent_id,
        &bot_id,
        &exec,
        &bot_thread.id,
        None,
        Vec::new(),
        None,
    );

    let run = core.runs.admit(&bot_thread.id, "run work", "t").unwrap();

    // 1. Wait until the human approval row exists and observe WaitingApproval.
    let approval_id = poll_until(Duration::from_secs(5), || {
        core.store
            .pending_for_thread(&bot_thread.id)
            .unwrap()
            .pop()
            .map(|pending| pending.id)
    })
    .await
    .expect("approval row never appeared");
    poll_until(Duration::from_secs(5), || {
        (core
            .crew_bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .active_task_state
            == Some(DelegatedTaskState::WaitingApproval))
        .then_some(())
    })
    .await;
    assert_eq!(
        core.crew_bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .active_task_state,
        Some(DelegatedTaskState::WaitingApproval)
    );

    // Decide the approval -> bot immediately exits WaitingApproval without needing any new AG-UI event.
    core.gate
        .decide(&approval_id, true, false, "person")
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), approval_resolved.notified())
        .await
        .unwrap();
    assert_eq!(
        core.crew_bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .active_task_state,
        Some(DelegatedTaskState::Running)
    );
    assert_eq!(
        core.crew_bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .state,
        BotSessionState::Executing
    );

    // 2. Release script to ask a human question -> enters WaitingApproval, then exits on answer.
    hold_after_approval.notify_one();
    let question_id = poll_until(Duration::from_secs(5), || {
        core.store
            .list_questions(
                Some(&bot_thread.id),
                Some(orbyn_contracts::QuestionState::Pending),
            )
            .unwrap()
            .pop()
            .map(|pending| pending.id)
    })
    .await
    .expect("question never appeared");
    poll_until(Duration::from_secs(5), || {
        (core
            .crew_bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .active_task_state
            == Some(DelegatedTaskState::WaitingApproval))
        .then_some(())
    })
    .await;
    assert_eq!(
        core.crew_bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .active_task_state,
        Some(DelegatedTaskState::WaitingApproval)
    );

    let mut answers = BTreeMap::new();
    answers.insert("q1".to_owned(), vec!["yes".to_owned()]);
    core.questions
        .answer(&question_id, answers, BTreeMap::new(), "person")
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), question_resolved.notified())
        .await
        .unwrap();
    assert_eq!(
        core.crew_bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .active_task_state,
        Some(DelegatedTaskState::Running)
    );

    hold_after_question.notify_one();
    assert_eq!(until_terminal(&core, &run.id).await, RunState::Completed);
    core.runs.shutdown().await;
}

mod attachments;
