//! Integration tests for full-duplex Live Talker controller, Chief of Staff async delegation,
//! barge-in, stop-phrase cancellation, proactive announcements, Computer Use decoupling, and
//! Keychain-only API key isolation.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    ActionKind, AgUiEvent, ComputerMode, ComputerUseConfig, CreateThread, EngineCapabilities,
    EngineTier, LiveTalkerProvider, PermissionMode, VoiceConfig, WorkspaceSetup,
};
use orbyn_voice::live::{
    FakeLiveTalkerBackend, FakeLiveTalkerHandle, LiveTalkerEvent,
    LiveTalkerProvider as VoiceLiveProvider,
};
use orbyn_voice::tts::FakeTtsEngine;
use serde_json::json;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, RunHandle, RunSpec,
};
use crate::app::{Core, CoreConfig};
use crate::credentials::{Credentials, MemoryBackend};
use crate::governance::approvals::{ActionAsk, RunScope};
use crate::testing::TempDir;

struct BlockingDriver {
    prompts: Arc<Mutex<Vec<String>>>,
    release_rx: watch::Receiver<bool>,
    reply: Option<String>,
    fail_error: Option<String>,
}

#[async_trait]
impl EngineDriver for BlockingDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "live-test".into(),
            name: "LiveTest".into(),
            tier: EngineTier::Terminal,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: false,
                sandbox: false,
                managed: true,
                skill_delivery: Vec::new(),
                permission_modes: PermissionMode::ALL.to_vec(),
                ..Default::default()
            },
        }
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
        self.prompts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(spec.prompt);
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();
        let mut release_rx = self.release_rx.clone();
        let reply = self.reply.clone();
        let fail_error = self.fail_error.clone();
        let task = tokio::spawn(async move {
            let released = tokio::select! {
                () = cancel_clone.cancelled() => false,
                res = release_rx.wait_for(|&released| released) => res.is_ok(),
            };
            if !released {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                    .await;
                return;
            }
            if let Some(text) = reply {
                let _ = events
                    .send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
                        message_id: "m-live".into(),
                        role: "assistant".into(),
                    }))
                    .await;
                let _ = events
                    .send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
                        message_id: "m-live".into(),
                        delta: text,
                    }))
                    .await;
                let _ = events
                    .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                        message_id: "m-live".into(),
                    }))
                    .await;
            }
            if let Some(err) = fail_error {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Failed(err)))
                    .await;
            } else {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            }
        });
        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}

pub(super) async fn live_test_core(
    driver: Arc<dyn EngineDriver>,
) -> (TempDir, Arc<Core>, Arc<FakeTtsEngine>, String) {
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.update_timeout = Duration::from_secs(30);
    let mut core = Core::open(config).unwrap();
    let fake_tts = Arc::new(FakeTtsEngine::new());
    core.voice = Arc::new(VoiceService::new_with_tts(
        &dir.path().join("data"),
        fake_tts.clone(),
    ));
    bind_approval_announcements(&core.gate, &core.voice, &core.store);
    core.credentials = Credentials::new(Arc::new(MemoryBackend::default()), "test-live");
    let core = Arc::new(core);
    core.runs.bind_crew(&core);
    core.engines.register(driver);
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    // Run the real voice queue in a plain folder so Git checkpoints do not consume
    // the arbitration window. Stop discovery at its private parent even when the
    // system temp directory is inside a checkout.
    let parent = dir.path().join("plain");
    let folder = parent.join("live-proj");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(parent.join(".git"), "gitdir: ./missing\n").unwrap();
    let project = core.add_project(folder.to_str().unwrap()).await.unwrap();
    assert!(!project.is_git, "voice fixture inherited a Git checkout");
    core.store.trust_project(&project.id, "t").unwrap();
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id),
            engine: "live-test".into(),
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
    core.set_voice_config(VoiceConfig {
        enabled: true,
        tts_replies: true,
        ..VoiceConfig::default()
    })
    .unwrap();
    (dir, core, fake_tts, thread.id)
}

async fn wait_for_tool_results(handle: &FakeLiveTalkerHandle, expected: usize) {
    let mut rx = handle.subscribe_activity();
    tokio::time::timeout(Duration::from_secs(5), async {
        while handle.tool_results().len() < expected {
            rx.changed().await.expect("activity channel open");
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "timed out waiting for {expected} tool results, got {}",
            handle.tool_results().len()
        )
    });
}

async fn wait_for_sent_text(handle: &FakeLiveTalkerHandle, needle: &str) {
    let mut rx = handle.subscribe_activity();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !handle.sent_texts().iter().any(|text| text.contains(needle)) {
            rx.changed().await.expect("activity channel open");
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "timed out waiting for announcement containing '{needle}', got {:?}",
            handle.sent_texts()
        )
    });
}

#[tokio::test]
async fn live_start_rejects_changed_chief_route_before_capture() {
    let (_tx, release_rx) = watch::channel(false);
    let driver = Arc::new(BlockingDriver {
        prompts: Arc::default(),
        release_rx,
        reply: None,
        fail_error: None,
    });
    let (_dir, core, _tts, thread_id) = live_test_core(driver).await;
    let result = core
        .start_live_talker(LiveTalkerStartRequest {
            expected_routing_mode: Some(orbyn_contracts::VoiceRoutingMode::ChiefChat),
            thread_id: Some(thread_id),
            ..Default::default()
        })
        .await;
    assert!(
        matches!(result, Err(crate::CoreError::Invalid(message)) if message.contains("Voice routing changed"))
    );
    assert!(!core.live_talker_status().unwrap().active);
}

#[tokio::test]
async fn live_talker_delegates_queries_status_stops_and_handles_barge_in_and_stop_phrase() {
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let (_release_tx, release_rx) = watch::channel(false);
    let driver = Arc::new(BlockingDriver {
        prompts: Arc::clone(&prompts),
        release_rx,
        reply: Some("Checks passed on PR #4554".to_owned()),
        fail_error: None,
    });
    let (_dir, core, fake_tts, thread_id) = live_test_core(driver).await;

    let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
    let status = core
        .start_live_talker_with_backend(
            LiveTalkerStartRequest {
                thread_id: Some(thread_id.clone()),
                ..LiveTalkerStartRequest::default()
            },
            Box::new(backend),
        )
        .await
        .expect("start live talker");
    assert!(status.active);
    assert_eq!(status.provider, LiveTalkerProvider::LocalHybrid);

    // 1. delegate_task admits a real Chief of Staff run asynchronously without blocking Talker.
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "c_delegate".to_owned(),
        name: "delegate_task".to_owned(),
        arguments: json!({ "prompt": "run cargo test on orbyn-voice" }),
    });
    wait_for_tool_results(&handle, 1).await;
    let delegate_res = &handle.tool_results()[0];
    assert_eq!(delegate_res.call_id, "c_delegate");
    assert_eq!(delegate_res.result["ok"], true);
    assert_eq!(delegate_res.result["admitted"], true);
    let run_id = delegate_res.result["run_id"]
        .as_str()
        .expect("run_id")
        .to_owned();
    assert!(!run_id.is_empty());

    // 2. task_status reads live active run state while the run is still executing.
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "c_status".to_owned(),
        name: "task_status".to_owned(),
        arguments: json!({ "thread_id": thread_id }),
    });
    wait_for_tool_results(&handle, 2).await;
    let status_res = &handle.tool_results()[1];
    assert_eq!(status_res.result["ok"], true);
    assert!(status_res.result["active_count"].as_u64().unwrap_or(0) >= 1);

    // 3. BargedIn event halts TTS playback immediately.
    let stops_before = fake_tts.stop_count();
    let mut live_rx = core.voice.subscribe_live();
    handle.emit(LiveTalkerEvent::BargedIn);
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if fake_tts.stop_count() > stops_before {
                break;
            }
            let _ = live_rx.recv().await;
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("barge-in should stop TTS");
    assert!(fake_tts.stop_count() > stops_before);

    // 4. stop_task cancels active run immediately.
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "c_stop".to_owned(),
        name: "stop_task".to_owned(),
        arguments: json!({ "thread_id": thread_id }),
    });
    wait_for_tool_results(&handle, 3).await;
    let stop_res = &handle.tool_results()[2];
    assert_eq!(stop_res.result["ok"], true);
    assert_eq!(stop_res.result["count"], 1);

    // 5. Start another run, then speak "stop everything" -> interrupts playback + cancels active run.
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "c_delegate_2".to_owned(),
        name: "delegate_task".to_owned(),
        arguments: json!({ "prompt": "deploy staging preview" }),
    });
    wait_for_tool_results(&handle, 4).await;
    let interrupts_before = handle.interrupt_count();
    let mut activity_rx = handle.subscribe_activity();
    handle.emit(LiveTalkerEvent::UserTranscript {
        text: "stop everything".to_owned(),
        is_final: true,
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while handle.interrupt_count() <= interrupts_before {
            activity_rx.changed().await.expect("activity channel open");
        }
        while !core.store.active_runs().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("stop phrase should interrupt playback and cancel active runs");
    assert!(handle.interrupt_count() > interrupts_before);
    assert!(core.store.active_runs().unwrap().is_empty());

    let stopped = core.stop_live_talker().await;
    assert!(stopped.stopped);
    assert!(handle.is_closed());
}

#[tokio::test]
async fn live_talker_announces_completed_runs_and_pending_approvals() {
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let (release_tx, release_rx) = watch::channel(false);
    let driver = Arc::new(BlockingDriver {
        prompts,
        release_rx,
        reply: Some("Checks passed on PR #4554".to_owned()),
        fail_error: None,
    });
    let (_dir, core, _fake_tts, thread_id) = live_test_core(driver).await;

    let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::GeminiLive);
    core.start_live_talker_with_backend(
        LiveTalkerStartRequest {
            thread_id: Some(thread_id.clone()),
            ..LiveTalkerStartRequest::default()
        },
        Box::new(backend),
    )
    .await
    .expect("start live talker");

    // 1. Admit an active run, then trigger a pending approval on it via ApprovalGate.
    let run = core.runs.admit(&thread_id, "check pr", "user").unwrap();
    let gate = Arc::clone(&core.gate);
    let scope = RunScope {
        run_id: run.id.clone(),
        thread_id: thread_id.clone(),
        engine: "Builder".to_owned(),
        family: "codex".to_owned(),
        mode: PermissionMode::Supervised,
        write_scope: None,
        project_id: String::new(),
    };
    let cancel = CancellationToken::new();
    let cancel_req = cancel.clone();
    let ask_task = tokio::spawn(async move {
        gate.request_with_wait(
            &scope,
            ActionAsk {
                kind: ActionKind::Command,
                target: "npm test".to_owned(),
                summary: "run npm test".to_owned(),
                detail: json!({}),
                paths: Vec::new(),
            },
            Some(&cancel_req),
            |_| {},
        )
        .await
    });

    wait_for_sent_text(&handle, "Builder wants approval to run npm test").await;
    cancel.cancel();
    let _ = ask_task.await;

    // 2. Release the active run so Core::close_run announces completion to the Live Talker.
    let _ = release_tx.send(true);
    wait_for_sent_text(&handle, "Checks passed on PR #4554").await;
    let _ = core.stop_live_talker().await;
}

#[tokio::test]
async fn live_talker_enforces_voice_computer_use_decoupling_and_keychain_only_keys() {
    let (_release_tx, release_rx) = watch::channel(false);
    let driver = Arc::new(BlockingDriver {
        prompts: Arc::new(Mutex::new(Vec::new())),
        release_rx,
        reply: None,
        fail_error: None,
    });
    let (_dir, core, _fake_tts, thread_id) = live_test_core(driver).await;

    // Computer Use is OFF by default: computer_act / computer_draw MUST be omitted and screen frames forced false.
    let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
    let status = core
        .start_live_talker_with_backend(
            LiveTalkerStartRequest {
                thread_id: Some(thread_id.clone()),
                enable_screen_frames: Some(true),
                ..LiveTalkerStartRequest::default()
            },
            Box::new(backend),
        )
        .await
        .expect("start");
    assert!(!status.screen_frames_enabled);
    assert!(!status.tools.contains(&"computer_act".to_owned()));
    assert!(!status.tools.contains(&"computer_draw".to_owned()));
    assert_eq!(
        status.tools,
        vec!["delegate_task", "steer_task", "task_status", "stop_task"]
    );
    assert!(!handle.connected_configs()[0].enable_screen_frames);

    // Calling computer_act while Computer Use is off fails closed.
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "c_cu_blocked".to_owned(),
        name: "computer_act".to_owned(),
        arguments: json!({ "app_id": "com.apple.Safari", "action": "click" }),
    });
    wait_for_tool_results(&handle, 1).await;
    assert_eq!(handle.tool_results()[0].result["ok"], false);
    let _ = core.stop_live_talker().await;

    // Turning Computer Use ON explicitly enables opt-in desktop tools & screen frames.
    core.set_computer_use_config(ComputerUseConfig {
        enabled: true,
        mode: ComputerMode::GuideOnly,
        pointer_pause: true,
        double_esc_abort: true,
    })
    .unwrap();
    let (backend2, handle2) = FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
    let status_cu = core
        .start_live_talker_with_backend(
            LiveTalkerStartRequest {
                thread_id: Some(thread_id),
                enable_screen_frames: Some(true),
                ..LiveTalkerStartRequest::default()
            },
            Box::new(backend2),
        )
        .await
        .expect("start with cu");
    assert!(status_cu.screen_frames_enabled);
    assert!(status_cu.tools.contains(&"computer_act".to_owned()));
    assert!(status_cu.tools.contains(&"computer_draw".to_owned()));
    assert!(handle2.connected_configs()[0].enable_screen_frames);
    let _ = core.stop_live_talker().await;

    // Keychain-only enforcement: GeminiLive & OpenAiRealtime fail cleanly without Keychain key.
    let err_gemini = core
        .start_live_talker(LiveTalkerStartRequest {
            provider: Some(LiveTalkerProvider::GeminiLive),
            ..LiveTalkerStartRequest::default()
        })
        .await
        .expect_err("gemini without key must fail");
    assert!(err_gemini.to_string().contains("OS Keychain"));

    let err_openai = core
        .start_live_talker(LiveTalkerStartRequest {
            provider: Some(LiveTalkerProvider::OpenAiRealtime),
            ..LiveTalkerStartRequest::default()
        })
        .await
        .expect_err("openai without key must fail");
    assert!(err_openai.to_string().contains("OS Keychain"));

    // Saving a key in Keychain marks key_configured = true and NEVER leaks the secret anywhere.
    let secret = "AIzaSy-very-secret-live-token-xyz";
    core.credentials
        .voice_live_key_save("gemini_live", secret)
        .unwrap();
    core.set_voice_config(VoiceConfig {
        enabled: true,
        live_provider: LiveTalkerProvider::GeminiLive,
        ..VoiceConfig::default()
    })
    .unwrap();
    let live_status = core.live_talker_status().unwrap();
    assert!(live_status.key_configured);
    let status_json = serde_json::to_string(&live_status).unwrap();
    let config_json = serde_json::to_string(&core.voice_config().unwrap()).unwrap();
    assert!(!status_json.contains(secret));
    assert!(!config_json.contains(secret));
}
