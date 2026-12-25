//! Security, governance, lifecycle, and scoping tests for Live Talker:
//! - Real `ComputerGateway` dispatch for `computer_act` (`try_execute_instant` + `act`) and
//!   `computer_draw` (`overlay.draw`) — never fake `ok: true`.
//! - Disable (`set_voice_config` / `toggle_plugin`) and `Core::shutdown()` live teardown.
//! - Strict session-thread scoping for stop phrases and `delegate_task` / `task_status` / `stop_task`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_computer::fake::FakeDesktopDriver;
use orbyn_computer::types::{NativeApp, NativeWindow, Rect};
use orbyn_contracts::{
    AppConsentDecision, ComputerMode, ComputerUseConfig, CreateThread, EngineCapabilities,
    EngineTier, PermissionMode, PluginToggleRequest, UpsertAppConsentGrantRequest, VoiceConfig,
    WorkspaceSetup,
};
use orbyn_voice::live::{
    FakeLiveTalkerBackend, FakeLiveTalkerHandle, LiveTalkerEvent,
    LiveTalkerProvider as VoiceLiveProvider,
};
use orbyn_voice::tts::FakeTtsEngine;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, RunHandle, RunSpec,
};
use crate::app::{Core, CoreConfig};
use crate::credentials::{Credentials, MemoryBackend};
use crate::governance::computer::{ComputerConfig, LocalBackend};
use crate::host::shell::ShellBridge;
use crate::testing::TempDir;

struct HoldingDriver {
    release_rx: watch::Receiver<bool>,
}

#[async_trait]
impl EngineDriver for HoldingDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "live-sec".into(),
            name: "LiveSec".into(),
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
        _spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> crate::error::Result<RunHandle> {
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();
        let mut rx = self.release_rx.clone();
        let task = tokio::spawn(async move {
            let released = tokio::select! {
                () = cancel_clone.cancelled() => false,
                res = rx.wait_for(|&done| done) => res.is_ok(),
            };
            let outcome = if released {
                EngineOutcome::Completed
            } else {
                EngineOutcome::Cancelled
            };
            let _ = events.send(EngineEvent::Finished(outcome)).await;
        });
        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}

async fn wait_results(handle: &FakeLiveTalkerHandle, expected: usize) {
    let mut rx = handle.subscribe_activity();
    tokio::time::timeout(Duration::from_secs(5), async {
        while handle.tool_results().len() < expected {
            rx.changed().await.expect("activity");
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {expected} tool results"));
}

async fn setup_core_with_computer(
    release_rx: watch::Receiver<bool>,
) -> (
    TempDir,
    Arc<Core>,
    Arc<FakeDesktopDriver>,
    Arc<Mutex<Vec<Value>>>,
    String,
    String,
) {
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.update_timeout = Duration::from_secs(30);

    let driver = Arc::new(FakeDesktopDriver::new());
    driver.add_app(NativeApp {
        id: "com.apple.Safari".into(),
        name: "Safari".into(),
        pid: 4100,
        bundle_id: Some("com.apple.Safari".into()),
        icon_png: None,
        is_active: true,
    });
    driver.add_window(NativeWindow {
        id: 42,
        app_id: "com.apple.Safari".into(),
        pid: 4100,
        title: "Docs".into(),
        bounds: Rect::new(0.0, 0.0, 1200.0, 800.0),
        is_focused: true,
        is_minimized: false,
    });

    let shell = Arc::new(ShellBridge::default());
    let (shell_tx, mut shell_rx) = mpsc::unbounded_channel();
    shell.attach(shell_tx);
    let overlay_cmds = Arc::new(Mutex::new(Vec::<Value>::new()));
    let overlay_sink = Arc::clone(&overlay_cmds);
    let responder = Arc::clone(&shell);
    tokio::spawn(async move {
        while let Some(msg) = shell_rx.recv().await {
            if let Some(cmd) = msg.get("command").cloned() {
                overlay_sink
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(cmd);
            }
            if let Some(id) = msg.get("request_id").and_then(Value::as_str) {
                responder.on_line(
                    &json!({"type":"computer_overlay_answer","request_id":id,"ok":true})
                        .to_string(),
                );
            }
        }
    });

    let backend = Arc::new(
        LocalBackend::with_driver(ComputerConfig::default(), driver.clone()).with_shell(shell),
    );
    let mut core = Core::open_with(config, backend).unwrap();
    core.voice = Arc::new(VoiceService::new_with_tts(
        &dir.path().join("data"),
        Arc::new(FakeTtsEngine::new()),
    ));
    bind_approval_announcements(&core.gate, &core.voice, &core.store);
    core.credentials = Credentials::new(Arc::new(MemoryBackend::default()), "test-sec");
    let core = Arc::new(core);
    core.runs.bind_crew(&core);
    core.engines
        .register(Arc::new(HoldingDriver { release_rx }));
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core.new_project("sec-proj", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let mk_thread = || CreateThread {
        project_id: Some(project.id.clone()),
        engine: "live-sec".into(),
        model: None,
        title: None,
        worktree: None,
        skill_profile: None,
        base_branch: None,
        effort: None,
        options: BTreeMap::new(),
        branch_name_seed: None,
    };
    let thread_a = core.create_thread(mk_thread()).await.unwrap();
    let thread_b = core.create_thread(mk_thread()).await.unwrap();
    core.set_voice_config(VoiceConfig {
        enabled: true,
        tts_replies: true,
        ..VoiceConfig::default()
    })
    .unwrap();
    (dir, core, driver, overlay_cmds, thread_a.id, thread_b.id)
}

#[tokio::test]
async fn computer_act_and_draw_dispatch_through_real_computer_gateway() {
    let (_release_tx, release_rx) = watch::channel(false);
    let (_dir, core, driver, overlay_cmds, thread_a, _thread_b) =
        setup_core_with_computer(release_rx).await;

    core.set_computer_use_config(ComputerUseConfig {
        enabled: true,
        mode: ComputerMode::Controlled,
        pointer_pause: true,
        double_esc_abort: true,
    })
    .unwrap();
    core.upsert_computer_grant(UpsertAppConsentGrantRequest {
        app_id: "com.apple.Safari".into(),
        bundle_or_aumid: "com.apple.Safari".into(),
        display_name: "Safari".into(),
        icon_data_url: None,
        decision: AppConsentDecision::AlwaysAllow,
    })
    .unwrap();

    // Admit an active run on thread_a so Caller::Run(&RunScope) is constructed from real run state.
    let _run = core.runs.admit(&thread_a, "assist", "user").unwrap();

    let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
    core.start_live_talker_with_backend(
        LiveTalkerStartRequest {
            thread_id: Some(thread_a.clone()),
            ..LiveTalkerStartRequest::default()
        },
        Box::new(backend),
    )
    .await
    .expect("start live");

    // 1. Instant command "scroll down" dispatches through ComputerGateway::try_execute_instant -> FakeDesktopDriver!
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "act_scroll".into(),
        name: "computer_act".into(),
        arguments: json!({ "command": "scroll down" }),
    });
    wait_results(&handle, 1).await;
    assert_eq!(
        handle.tool_results()[0].result["ok"],
        true,
        "expected instant scroll to succeed: {:?}",
        handle.tool_results()[0].result
    );
    assert!(
        !driver.recorded_actions().is_empty(),
        "expected FakeDesktopDriver to receive a real scroll event"
    );

    // 2. Unparseable instant command fails closed (never fake ok: true).
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "act_bad".into(),
        name: "computer_act".into(),
        arguments: json!({ "command": "teleport to mars" }),
    });
    wait_results(&handle, 2).await;
    assert_eq!(handle.tool_results()[1].result["ok"], false);

    // 3. Protected app (Keychain Access) is denied by real 4-layer ComputerGateway policy!
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "act_protected".into(),
        name: "computer_act".into(),
        arguments: json!({
            "action": "click",
            "app_id": "com.apple.keychainaccess",
            "x": 10,
            "y": 10
        }),
    });
    wait_results(&handle, 3).await;
    assert_eq!(handle.tool_results()[2].result["ok"], false);

    // 4. computer_draw dispatches overlay.draw through ComputerGateway::act -> ShellBridge!
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "draw_1".into(),
        name: "computer_draw".into(),
        arguments: json!({
            "app_id": "com.apple.Safari",
            "window_id": 42,
            "kind": "circle",
            "label": "Look here",
            "x": 100,
            "y": 100,
            "radius": 40
        }),
    });
    wait_results(&handle, 4).await;
    assert_eq!(
        handle.tool_results()[3].result["ok"],
        true,
        "expected real overlay.draw to succeed: {:?}",
        handle.tool_results()[3].result
    );
    assert!(
        !overlay_cmds
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty(),
        "expected ShellBridge to receive real overlay.draw command"
    );

    let _ = core.stop_live_talker().await;
}

#[tokio::test]
async fn live_talker_stops_on_voice_disable_and_core_shutdown() {
    let (_release_tx, release_rx) = watch::channel(false);
    let (_dir, core, _driver, _overlay, thread_a, _thread_b) =
        setup_core_with_computer(release_rx).await;

    // 1. Disabling via set_voice_config synchronously deactivates Live Talker and closes backend.
    let (backend1, handle1) = FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
    core.start_live_talker_with_backend(
        LiveTalkerStartRequest {
            thread_id: Some(thread_a.clone()),
            ..LiveTalkerStartRequest::default()
        },
        Box::new(backend1),
    )
    .await
    .unwrap();
    assert!(core.voice.is_live_active());

    let mut close_rx1 = handle1.subscribe_activity();
    core.set_voice_config(VoiceConfig {
        enabled: false,
        ..VoiceConfig::default()
    })
    .unwrap();
    assert!(!core.voice.is_live_active());
    tokio::time::timeout(Duration::from_secs(3), async {
        while !handle1.is_closed() {
            close_rx1.changed().await.expect("activity");
        }
    })
    .await
    .expect("backend1 should close on set_voice_config disable");

    // 2. Disabling via toggle_plugin deactivates Live Talker too.
    core.set_voice_config(VoiceConfig {
        enabled: true,
        ..VoiceConfig::default()
    })
    .unwrap();
    let (backend2, handle2) = FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
    core.start_live_talker_with_backend(
        LiveTalkerStartRequest {
            thread_id: Some(thread_a.clone()),
            ..LiveTalkerStartRequest::default()
        },
        Box::new(backend2),
    )
    .await
    .unwrap();
    let mut close_rx2 = handle2.subscribe_activity();
    core.toggle_plugin(
        "streaming_voice",
        PluginToggleRequest {
            enabled: false,
            config: None,
        },
    )
    .unwrap();
    assert!(!core.voice.is_live_active());
    tokio::time::timeout(Duration::from_secs(3), async {
        while !handle2.is_closed() {
            close_rx2.changed().await.expect("activity");
        }
    })
    .await
    .expect("backend2 should close on toggle_plugin disable");

    // 3. Core::shutdown() stops an active Live Talker cleanly.
    core.set_voice_config(VoiceConfig {
        enabled: true,
        ..VoiceConfig::default()
    })
    .unwrap();
    let (backend3, handle3) = FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
    core.start_live_talker_with_backend(
        LiveTalkerStartRequest {
            thread_id: Some(thread_a),
            ..LiveTalkerStartRequest::default()
        },
        Box::new(backend3),
    )
    .await
    .unwrap();
    assert!(core.voice.is_live_active());
    core.shutdown().await;
    assert!(!core.voice.is_live_active());
    assert!(handle3.is_closed());
}

#[tokio::test]
async fn live_talker_enforces_strict_thread_scoping_for_tools_and_stop_phrases() {
    let (_release_tx, release_rx) = watch::channel(false);
    let (_dir, core, _driver, _overlay, thread_a, thread_b) =
        setup_core_with_computer(release_rx).await;

    let run_a = core.runs.admit(&thread_a, "work A", "user").unwrap();
    let run_b = core.runs.admit(&thread_b, "work B", "user").unwrap();

    // 1. Bound session on thread_a MUST reject cross-thread tool arguments for thread_b.
    let (backend_bound, handle_bound) = FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
    core.start_live_talker_with_backend(
        LiveTalkerStartRequest {
            thread_id: Some(thread_a.clone()),
            ..LiveTalkerStartRequest::default()
        },
        Box::new(backend_bound),
    )
    .await
    .unwrap();

    handle_bound.emit(LiveTalkerEvent::ToolCall {
        call_id: "cross_status".into(),
        name: "task_status".into(),
        arguments: json!({ "thread_id": thread_b }),
    });
    handle_bound.emit(LiveTalkerEvent::ToolCall {
        call_id: "cross_stop".into(),
        name: "stop_task".into(),
        arguments: json!({ "thread_id": thread_b }),
    });
    wait_results(&handle_bound, 2).await;
    assert_eq!(handle_bound.tool_results()[0].result["ok"], false);
    assert_eq!(handle_bound.tool_results()[1].result["ok"], false);

    // Speaking "stop" cancels ONLY thread_a's run, leaving thread_b's run untouched!
    let mut act_rx = handle_bound.subscribe_activity();
    handle_bound.emit(LiveTalkerEvent::UserTranscript {
        text: "stop".into(),
        is_final: true,
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while handle_bound.interrupt_count() == 0 {
            act_rx.changed().await.expect("activity");
        }
        while core
            .store
            .active_runs()
            .unwrap()
            .iter()
            .any(|r| r.id == run_a.id)
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("thread_a run should be cancelled");

    let active_after_a = core.store.active_runs().unwrap();
    assert!(
        active_after_a.iter().any(|r| r.id == run_b.id),
        "thread_b's run must remain active when thread_a's session stops"
    );
    let _ = core.stop_live_talker().await;

    // 2. Unbound session (thread_id = None): "stop" / "hold on" interrupts playback WITHOUT
    // cancelling unrelated active runs, task_status does not leak global runs, and stop_task refuses.
    let (backend_unbound, handle_unbound) =
        FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
    core.start_live_talker_with_backend(
        LiveTalkerStartRequest::default(),
        Box::new(backend_unbound),
    )
    .await
    .unwrap();

    handle_unbound.emit(LiveTalkerEvent::ToolCall {
        call_id: "unbound_status".into(),
        name: "task_status".into(),
        arguments: json!({}),
    });
    handle_unbound.emit(LiveTalkerEvent::ToolCall {
        call_id: "unbound_stop".into(),
        name: "stop_task".into(),
        arguments: json!({}),
    });
    wait_results(&handle_unbound, 2).await;
    assert_eq!(handle_unbound.tool_results()[0].result["active_count"], 0);
    assert_eq!(
        handle_unbound.tool_results()[0].result["pending_approvals"],
        0
    );
    assert_eq!(handle_unbound.tool_results()[1].result["ok"], false);

    let mut unbound_rx = handle_unbound.subscribe_activity();
    handle_unbound.emit(LiveTalkerEvent::UserTranscript {
        text: "hold on".into(),
        is_final: true,
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while handle_unbound.interrupt_count() == 0 {
            unbound_rx.changed().await.expect("activity");
        }
    })
    .await
    .expect("unbound stop phrase should still interrupt playback");

    let still_active = core.store.active_runs().unwrap();
    assert!(
        still_active.iter().any(|r| r.id == run_b.id),
        "unbound live session stop phrase must never cancel unrelated project runs"
    );

    let _ = core.stop_live_talker().await;
    let _ = core.runs.cancel(&run_b.id);
}
