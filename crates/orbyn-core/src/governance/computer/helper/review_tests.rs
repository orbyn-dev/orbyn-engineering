use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use orbyn_computer::{
    DesktopDriver, FakeDesktopDriver, HelperEvent, HelperPermissionPane, HelperPermissionsStatus,
    StreamConfig,
};
use orbyn_computer_helper::{
    HelperSafetyController, HelperServer, HelperServerConfig, HelperServerHandle,
    PermissionBackend, SafetyBackend,
};
use orbyn_contracts::{
    ActionKind, ComputerAction, ComputerMode, ComputerStatus, ComputerUseConfig,
};
use serde_json::{Value, json};
use tokio::sync::{Notify, broadcast};

use super::{HelperDesktopDriver, HelperEventBridge, HelperInterrupt, HelperLauncher};
use crate::error::{CoreError, Result};
use crate::governance::computer::{
    ComputerBackend, ComputerCommand, ComputerConfig, LocalBackend, ResolvedAction,
};
use crate::host::shell::ShellBridge;
use crate::store::Store;

struct StaticPermissions;

#[async_trait]
impl PermissionBackend for StaticPermissions {
    async fn status(&self) -> HelperPermissionsStatus {
        serde_json::from_str(
            r#"{"platform":"macos","accessibility":true,"screen_recording":true,"microphone":false,"all_granted":true,"bundle_id":"com.orbyn.test","helper_pid":1}"#,
        )
        .unwrap()
    }
    async fn open_pane(&self, _: HelperPermissionPane) -> std::result::Result<(), String> {
        Ok(())
    }
}

fn spawn_server(
    sock: &Path,
    tok: &str,
) -> (
    HelperServerHandle,
    Arc<FakeDesktopDriver>,
    Arc<HelperSafetyController>,
) {
    let fake = Arc::new(FakeDesktopDriver::new());
    let safety = Arc::new(HelperSafetyController::without_native_hook());
    let server = HelperServer::new(
        HelperServerConfig::new(sock, tok),
        Arc::clone(&fake) as Arc<dyn DesktopDriver>,
        Arc::new(StaticPermissions),
        Arc::clone(&safety) as Arc<dyn SafetyBackend>,
    )
    .bind_and_spawn()
    .unwrap();
    (server, fake, safety)
}

#[tokio::test]
async fn safety_panic_stop_is_noop_when_disconnected_and_local_backend_wires_running_helper() {
    let disconnected = Arc::new(HelperDesktopDriver::new(HelperLauncher::existing_socket(
        PathBuf::from("/tmp/orbyn-nonexistent-helper-panic-stop.sock"),
        "unused",
    )));
    let res = disconnected.safety_panic_stop().await.unwrap();
    assert!(!res.active && !res.aborted_by_esc && !disconnected.helper_status().await.running);

    let disconnected_backend =
        LocalBackend::with_helper_driver(ComputerConfig::default(), Arc::clone(&disconnected));
    disconnected_backend.panic_stop().await;
    assert!(!disconnected.helper_status().await.running);

    let sess = super::create_runtime_session().unwrap();
    let (server, fake, safety) = spawn_server(&sess.socket_path, "panic-tok");
    let driver = Arc::new(HelperDesktopDriver::new(HelperLauncher::existing_socket(
        sess.socket_path.clone(),
        "panic-tok",
    )));
    let shell = Arc::new(ShellBridge::default());
    let (shell_tx, mut shell_rx) = tokio::sync::mpsc::unbounded_channel();
    shell.attach(shell_tx);
    let responder = Arc::clone(&shell);
    let ack_task = tokio::spawn(async move {
        while let Some(msg) = shell_rx.recv().await {
            if let Some(id) = msg.get("request_id").and_then(Value::as_str) {
                responder.on_line(
                    &json!({"type":"computer_overlay_answer","request_id":id,"ok":true})
                        .to_string(),
                );
            }
        }
    });
    let backend = LocalBackend::with_helper_driver(ComputerConfig::default(), Arc::clone(&driver))
        .with_shell(shell);

    driver
        .stream_start(None, StreamConfig::default())
        .await
        .unwrap();
    driver.safety_start(true, true, None).await.unwrap();
    assert!(fake.is_stream_active() && safety.status().active);

    backend.panic_stop().await;
    assert!(!fake.is_stream_active() && safety.status().aborted_by_esc && !safety.status().active);

    driver
        .stream_start(None, StreamConfig::default())
        .await
        .unwrap();
    driver.safety_start(true, true, None).await.unwrap();
    let stop_action = ResolvedAction {
        kind: ActionKind::Computer,
        target: "overlay.stop".to_owned(),
        summary: "Stop overlay".to_owned(),
        command: ComputerCommand::DesktopOverlay {
            command: "overlay.stop".to_owned(),
            payload: json!({}),
        },
    };
    backend.perform(&stop_action).await.unwrap();
    assert!(!fake.is_stream_active() && safety.status().aborted_by_esc && !safety.status().active);

    ack_task.abort();
    driver.shutdown_helper().await.unwrap();
    server.shutdown().await;
}

#[tokio::test]
async fn helper_event_bridge_broadcasts_immediately_and_deduplicates_stream_stop() {
    struct SpyBackend {
        stops: AtomicUsize,
        sync_stops: AtomicUsize,
        safety_syncs: AtomicUsize,
        overlays: Mutex<Vec<(String, Value)>>,
        entered: Notify,
        release: Notify,
        cleared: Notify,
    }
    #[async_trait]
    impl ComputerBackend for SpyBackend {
        async fn resolve(&self, _: &ComputerAction) -> Result<ResolvedAction> {
            Err(CoreError::Unsupported("unused".into()))
        }
        async fn perform(&self, action: &ResolvedAction) -> Result<Value> {
            if let ComputerCommand::DesktopOverlay { command, payload } = &action.command {
                self.overlays
                    .lock()
                    .unwrap()
                    .push((command.clone(), payload.clone()));
                self.cleared.notify_one();
            }
            Ok(json!({ "ok": true }))
        }
        async fn stop_stream(&self) {
            self.stops.fetch_add(1, Ordering::SeqCst);
            self.entered.notify_one();
            self.release.notified().await;
        }
        fn stop_stream_sync(&self) {
            self.sync_stops.fetch_add(1, Ordering::SeqCst);
        }
        async fn sync_safety_monitor(&self, cfg: &ComputerUseConfig) {
            assert!(!cfg.enabled && cfg.mode == ComputerMode::Off);
            self.safety_syncs.fetch_add(1, Ordering::SeqCst);
        }
        fn status(&self) -> ComputerStatus {
            ComputerStatus {
                desktop_control: true,
                desktop_path: None,
                desktop_version: None,
                browser_control: false,
                browser_path: None,
                problem: None,
            }
        }
    }

    let tmp = super::create_runtime_session().unwrap();
    let store = Arc::new(Store::open(&tmp.runtime_dir.join("bridge.db"), "test").unwrap());
    store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::Controlled,
            pointer_pause: true,
            double_esc_abort: true,
        })
        .unwrap();

    let spy = Arc::new(SpyBackend {
        stops: AtomicUsize::new(0),
        sync_stops: AtomicUsize::new(0),
        safety_syncs: AtomicUsize::new(0),
        overlays: Mutex::new(Vec::new()),
        entered: Notify::new(),
        release: Notify::new(),
        cleared: Notify::new(),
    });
    let (ev_tx, ev_rx) = broadcast::channel(16);
    let bridge = HelperEventBridge::new(
        Some(ev_rx),
        Arc::clone(&store),
        Arc::clone(&spy) as Arc<dyn ComputerBackend>,
    );
    let mut sub = bridge.subscribe();

    let t0 = Instant::now();
    ev_tx
        .send(HelperEvent::PausedByHuman {
            reason: "Paused".to_owned(),
            delta_px: Some(42.0),
        })
        .unwrap();
    tokio::time::timeout(Duration::from_millis(200), sub.changed())
        .await
        .unwrap()
        .unwrap();
    assert!(t0.elapsed() < Duration::from_millis(200));
    assert!(matches!(
        sub.borrow().as_ref(),
        Some(HelperInterrupt::PausedByHuman { .. })
    ));
    assert!(!store.computer_use_config().unwrap().enabled);

    tokio::time::timeout(Duration::from_secs(2), spy.entered.notified())
        .await
        .unwrap();
    spy.release.notify_one();
    tokio::time::timeout(Duration::from_secs(2), spy.cleared.notified())
        .await
        .unwrap();

    assert_eq!(spy.stops.load(Ordering::SeqCst), 1);
    assert_eq!(spy.sync_stops.load(Ordering::SeqCst), 0);
    assert_eq!(spy.safety_syncs.load(Ordering::SeqCst), 1);
    assert_eq!(
        *spy.overlays.lock().unwrap(),
        vec![("overlay.clear".to_owned(), json!({}))]
    );
    bridge.abort();
}

#[tokio::test]
async fn helper_interrupt_clears_desired_safety_so_reconnect_never_rearms() {
    let sess = super::create_runtime_session().unwrap();
    let (server1, _, safety1) = spawn_server(&sess.socket_path, "no-rearm-tok");
    let driver = HelperDesktopDriver::new(HelperLauncher::existing_socket(
        sess.socket_path.clone(),
        "no-rearm-tok",
    ));
    let mut events = driver.subscribe_events();
    driver.safety_start(true, true, None).await.unwrap();

    assert!(safety1.inject_key_press(53, true, 100).is_none());
    assert!(safety1.inject_key_press(53, true, 200).is_some());
    tokio::time::timeout(Duration::from_secs(2), async {
        while !matches!(events.recv().await, Ok(HelperEvent::AbortedByEsc)) {}
    })
    .await
    .unwrap();

    server1.shutdown().await;
    let (server2, _, safety2) = spawn_server(&sess.socket_path, "no-rearm-tok");
    let _ = driver.permissions().await;
    let _ = driver.helper_permissions().await.unwrap();
    assert!(!safety2.status().active);
    driver.shutdown_helper().await.unwrap();
    server2.shutdown().await;
}
