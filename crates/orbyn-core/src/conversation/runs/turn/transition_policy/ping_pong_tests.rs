use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, ContextHandoffStrategy, CreateThread, EngineCapabilities, EngineTier, HandoffStatus,
    RunState, SkillDelivery,
};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::Core;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, RunHandle, RunSpec,
};
use crate::app::CoreConfig;
use crate::testing::{TempDir, poll_until};

struct MultiDriver {
    id: String,
    family: String,
    seen: Arc<Mutex<Vec<(String, RunSpec)>>>,
    session_prefix: String,
    emit_session: bool,
    fail_first_resume_once: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait]
impl EngineDriver for MultiDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: self.id.clone(),
            name: self.id.clone(),
            tier: EngineTier::Acp,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: true,
                managed: true,
                skill_delivery: vec![SkillDelivery::McpSkillServer],
                ..Default::default()
            },
        }
    }

    fn family(&self) -> String {
        self.family.clone()
    }

    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: Some("/bin/echo".into()),
            version: Some("1.0.0".into()),
            ..EngineProbe::default()
        }
    }

    async fn start_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> crate::error::Result<RunHandle> {
        let count = {
            let mut guard = self.seen.lock().unwrap();
            guard.push((self.id.clone(), spec.clone()));
            guard.len()
        };
        let cancel = CancellationToken::new();
        let emit_session = self.emit_session;
        let fail_session_lost = spec.resume.is_some()
            && self
                .fail_first_resume_once
                .swap(false, std::sync::atomic::Ordering::SeqCst);
        let sess = format!("{}-sess-{count}", self.session_prefix);
        let msg_id = format!("reply-{count}");
        let reply_text = format!("{}-reply-{count}: {}", self.id, spec.user_prompt);
        let task: JoinHandle<()> = tokio::spawn(async move {
            if fail_session_lost {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::SessionLost))
                    .await;
                return;
            }
            if emit_session {
                let _ = events.send(EngineEvent::Session(sess)).await;
            }
            let _ = events
                .send(
                    AgUiEvent::TextMessageStart {
                        message_id: msg_id.clone(),
                        role: "assistant".into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::TextMessageContent {
                        message_id: msg_id.clone(),
                        delta: reply_text,
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(AgUiEvent::TextMessageEnd { message_id: msg_id }.into())
                .await;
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

async fn wait_run(core: &Core, run_id: &str) -> RunState {
    poll_until(std::time::Duration::from_secs(5), || {
        let state = core.store.run(run_id).unwrap().state;
        matches!(
            state,
            RunState::Completed | RunState::Failed | RunState::Cancelled
        )
        .then_some(state)
    })
    .await
    .expect("run should finish")
}

async fn wait_thread_idle(core: &Core, thread_id: &str) {
    poll_until(std::time::Duration::from_secs(5), || {
        core.store
            .thread(thread_id)
            .unwrap()
            .active_run
            .is_none()
            .then_some(())
    })
    .await
    .expect("thread should become idle");
}

#[tokio::test]
async fn ping_pong_codex_to_deepseek_to_codex_sends_delta_only_and_native_replay() {
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();

    let seen: Arc<Mutex<Vec<(String, RunSpec)>>> = Arc::default();
    for id in ["codex", "deepseek", "claude"] {
        core.engines.register(Arc::new(MultiDriver {
            id: id.into(),
            family: id.into(),
            seen: seen.clone(),
            session_prefix: id.into(),
            emit_session: true,
            fail_first_resume_once: Arc::default(),
        }));
    }
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core.new_project("proj", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id),
            engine: "codex".into(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap();

    // Turn 1 on codex.
    let r1 = core.runs.admit(&thread.id, "codex turn one", "t").unwrap();
    assert_eq!(wait_run(&core, &r1.id).await, RunState::Completed);
    wait_thread_idle(&core, &thread.id).await;

    let wm_codex_1 = core
        .store
        .provider_session_watermark(&thread.id, "codex")
        .unwrap()
        .expect("codex watermark recorded after turn 1");
    assert_eq!(wm_codex_1.engine_session.as_deref(), Some("codex-sess-1"));
    assert!(wm_codex_1.last_seen_seq > 0);
    assert_eq!(wm_codex_1.last_seen_run_ordinal, 1);

    // Switch to deepseek for Turn 2: gets full attributed [Historical ...] blocks for Turn 1.
    core.switch_engine(
        &thread.id,
        &orbyn_contracts::SwitchEngine {
            engine: "deepseek".into(),
            model: None,
            effort: None,
            options: BTreeMap::new(),
        },
        "t",
    )
    .unwrap();
    let r2 = core
        .runs
        .admit(&thread.id, "deepseek turn two", "t")
        .unwrap();
    assert_eq!(wait_run(&core, &r2.id).await, RunState::Completed);
    wait_thread_idle(&core, &thread.id).await;

    let wm_deepseek = core
        .store
        .provider_session_watermark(&thread.id, "deepseek")
        .unwrap()
        .expect("deepseek watermark recorded after turn 2");
    assert!(wm_deepseek.last_seen_seq > wm_codex_1.last_seen_seq);

    // Switch back to codex for Turn 3: must resume codex-sess-1 AND send ONLY delta (Turn 2) via native replay.
    core.switch_engine(
        &thread.id,
        &orbyn_contracts::SwitchEngine {
            engine: "codex".into(),
            model: None,
            effort: None,
            options: BTreeMap::new(),
        },
        "t",
    )
    .unwrap();
    let r3 = core
        .runs
        .admit(&thread.id, "codex turn three", "t")
        .unwrap();
    assert_eq!(wait_run(&core, &r3.id).await, RunState::Completed);
    wait_thread_idle(&core, &thread.id).await;

    let recorded = seen.lock().unwrap().clone();
    assert_eq!(recorded.len(), 3);

    // Turn 2 (deepseek) got attributed [Historical ...] blocks for Turn 1, no native replay.
    assert_eq!(recorded[1].0, "deepseek");
    assert!(recorded[1].1.native_handoff_messages().is_empty());
    assert!(
        recorded[1]
            .1
            .context
            .contains("[Historical user; user_message;"),
        "{}",
        recorded[1].1.context
    );
    assert!(recorded[1].1.context.contains("codex turn one"));

    // Turn 3 (codex) resumed codex-sess-1 and ONLY got Turn 2 (deepseek) in both native replay and context.
    assert_eq!(recorded[2].0, "codex");
    assert_eq!(recorded[2].1.resume.as_deref(), Some("codex-sess-1"));
    let native = recorded[2].1.native_handoff_messages();
    assert!(
        !native.is_empty(),
        "expected native replay messages on codex"
    );
    assert!(
        native
            .iter()
            .any(|m| m.content.contains("deepseek turn two")),
        "expected deepseek turn two in delta replay: {native:?}"
    );
    assert!(
        native.iter().all(|m| !m.content.contains("codex turn one")),
        "codex turn one must NOT be re-sent in delta replay: {native:?}"
    );
    assert!(
        !recorded[2].1.context.contains("codex turn one"),
        "codex turn one must NOT appear in delta context: {}",
        recorded[2].1.context
    );
    assert!(recorded[2].1.context.contains("deepseek turn two"));

    let handoffs = core.store.list_context_handoffs(&thread.id).unwrap();
    let delta_handoff = handoffs
        .iter()
        .find(|h| h.strategy == ContextHandoffStrategy::DeltaSinceTargetLastSeen)
        .expect("persisted DeltaSinceTargetLastSeen handoff");
    assert_eq!(delta_handoff.status, HandoffStatus::Consumed);
    assert_eq!(
        delta_handoff.consumed_by_run_id.as_deref(),
        Some(r3.id.as_str())
    );
}

#[tokio::test]
async fn session_loss_retry_after_engine_switch_recovers_with_full_summary() {
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();

    let seen: Arc<Mutex<Vec<(String, RunSpec)>>> = Arc::default();
    let fail_once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    core.engines.register(Arc::new(MultiDriver {
        id: "codex".into(),
        family: "codex".into(),
        seen: seen.clone(),
        session_prefix: "codex".into(),
        emit_session: true,
        fail_first_resume_once: fail_once,
    }));
    core.engines.register(Arc::new(MultiDriver {
        id: "deepseek".into(),
        family: "deepseek".into(),
        seen: seen.clone(),
        session_prefix: "deepseek".into(),
        emit_session: true,
        fail_first_resume_once: Arc::default(),
    }));
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core.new_project("proj", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id),
            engine: "codex".into(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap();

    let r1 = core.runs.admit(&thread.id, "codex turn one", "t").unwrap();
    assert_eq!(wait_run(&core, &r1.id).await, RunState::Completed);
    wait_thread_idle(&core, &thread.id).await;

    core.switch_engine(
        &thread.id,
        &orbyn_contracts::SwitchEngine {
            engine: "deepseek".into(),
            model: None,
            effort: None,
            options: BTreeMap::new(),
        },
        "t",
    )
    .unwrap();
    let r2 = core
        .runs
        .admit(&thread.id, "deepseek turn two", "t")
        .unwrap();
    assert_eq!(wait_run(&core, &r2.id).await, RunState::Completed);
    wait_thread_idle(&core, &thread.id).await;

    core.switch_engine(
        &thread.id,
        &orbyn_contracts::SwitchEngine {
            engine: "codex".into(),
            model: None,
            effort: None,
            options: BTreeMap::new(),
        },
        "t",
    )
    .unwrap();
    let r3 = core
        .runs
        .admit(&thread.id, "codex turn three", "t")
        .unwrap();
    assert_eq!(wait_run(&core, &r3.id).await, RunState::Completed);
    wait_thread_idle(&core, &thread.id).await;

    let recorded = seen.lock().unwrap().clone();
    assert_eq!(recorded.len(), 4);
    assert_eq!(recorded[2].1.resume.as_deref(), Some("codex-sess-1"));
    assert_eq!(recorded[3].1.resume, None);
    assert!(recorded[3].1.context.contains("codex turn one"));
    assert!(recorded[3].1.context.contains("deepseek turn two"));
}

#[tokio::test]
async fn ping_pong_without_prior_session_uses_full_summary_never_delta() {
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();

    let seen: Arc<Mutex<Vec<(String, RunSpec)>>> = Arc::default();
    for id in ["codex", "deepseek"] {
        core.engines.register(Arc::new(MultiDriver {
            id: id.into(),
            family: id.into(),
            seen: seen.clone(),
            session_prefix: id.into(),
            emit_session: id != "codex",
            fail_first_resume_once: Arc::default(),
        }));
    }
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core.new_project("proj", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id),
            engine: "codex".into(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap();

    let r1 = core.runs.admit(&thread.id, "codex turn one", "t").unwrap();
    assert_eq!(wait_run(&core, &r1.id).await, RunState::Completed);
    wait_thread_idle(&core, &thread.id).await;

    core.switch_engine(
        &thread.id,
        &orbyn_contracts::SwitchEngine {
            engine: "deepseek".into(),
            model: None,
            effort: None,
            options: BTreeMap::new(),
        },
        "t",
    )
    .unwrap();
    let r2 = core
        .runs
        .admit(&thread.id, "deepseek turn two", "t")
        .unwrap();
    assert_eq!(wait_run(&core, &r2.id).await, RunState::Completed);
    wait_thread_idle(&core, &thread.id).await;

    core.switch_engine(
        &thread.id,
        &orbyn_contracts::SwitchEngine {
            engine: "codex".into(),
            model: None,
            effort: None,
            options: BTreeMap::new(),
        },
        "t",
    )
    .unwrap();
    let r3 = core
        .runs
        .admit(&thread.id, "codex turn three", "t")
        .unwrap();
    assert_eq!(wait_run(&core, &r3.id).await, RunState::Completed);
    wait_thread_idle(&core, &thread.id).await;

    let recorded = seen.lock().unwrap().clone();
    assert_eq!(recorded.len(), 3);
    assert_eq!(recorded[2].1.resume, None);
    let native = recorded[2].1.native_handoff_messages();
    assert!(native.iter().any(|m| m.content.contains("codex turn one")));
    assert!(
        native
            .iter()
            .any(|m| m.content.contains("deepseek turn two"))
    );

    let latest_handoff = core
        .store
        .list_context_handoffs(&thread.id)
        .unwrap()
        .into_iter()
        .find(|h| h.consumed_by_run_id.as_deref() == Some(r3.id.as_str()))
        .unwrap();
    assert_eq!(
        latest_handoff.strategy,
        ContextHandoffStrategy::FullThreadSummary
    );
}
