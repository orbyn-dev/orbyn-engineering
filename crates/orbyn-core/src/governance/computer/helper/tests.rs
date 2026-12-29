use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_computer::{
    AxAction, ComputerError, DesktopDriver, FakeDesktopDriver, HelperPermissionPane as Pane,
    HelperPermissionsStatus, KeyAction, ObserveOptions, PasteOptions, PermissionStatus,
    PointerAction, PointerButton, WindowScreenshot,
};
use orbyn_computer_helper::{
    HelperSafetyController, HelperServer, HelperServerConfig, HelperServerHandle,
    PermissionBackend, SafetyBackend,
};
use orbyn_contracts::{
    ActionKind, ComputerAction, ComputerMode, ComputerUseConfig, CreatePolicyRule, PolicyEffect,
};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::client::HelperClient;
use super::driver::{pid_alive, pid_alive_from_kill, terminate_pids_gracefully};
use super::launcher::*;
use super::{HelperDesktopDriver, HelperInterrupt, HelperStatus, helper_unavailable_permissions};
use crate::CoreConfig;
use crate::app::Core;
use crate::error::CoreError;
use crate::governance::computer::{Caller, ComputerConfig, LocalBackend};
use crate::host::shell::ShellBridge;
use crate::testing::TempDir;

struct StubPermissions {
    status: HelperPermissionsStatus,
    opened: Mutex<Vec<Pane>>,
}

#[async_trait]
impl PermissionBackend for StubPermissions {
    async fn status(&self) -> HelperPermissionsStatus {
        self.status.clone()
    }
    async fn open_pane(&self, pane: Pane) -> Result<(), String> {
        self.opened.lock().unwrap().push(pane);
        Ok(())
    }
}

fn parse<T: DeserializeOwned>(raw: &str) -> T {
    serde_json::from_str(raw).unwrap()
}

fn write_bundle(app_dir: &Path, bin: &[u8], plist: &[u8]) {
    let bin_path = app_dir.join(HELPER_BINARY_REL_PATH);
    create_dir_rwx(bin_path.parent().unwrap()).unwrap();
    fs::write(&bin_path, bin).unwrap();
    fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(app_dir.join(HELPER_INFO_PLIST_REL_PATH), plist).unwrap();
}

fn click(x: f64, y: f64) -> PointerAction {
    PointerAction::Click {
        x,
        y,
        button: PointerButton::Left,
        click_count: 1,
    }
}

async fn wait_interrupt(rx: &mut tokio::sync::watch::Receiver<Option<HelperInterrupt>>) {
    tokio::time::timeout(Duration::from_secs(3), rx.wait_for(Option::is_some))
        .await
        .unwrap()
        .unwrap();
}

struct TestHarness {
    _dir: TempDir,
    server: HelperServerHandle,
    driver: Arc<HelperDesktopDriver>,
    permissions: Arc<StubPermissions>,
    safety: Arc<HelperSafetyController>,
}

fn spawn_helper() -> TestHarness {
    let dir = TempDir::new();
    let tok = "test-helper-secret-token";
    let fake = FakeDesktopDriver::new();
    fake.add_app(parse(r#"{"id":"com.example.demo","name":"Demo","pid":4242,"bundle_id":"com.example.demo","is_active":true}"#));
    fake.add_window(parse(r#"{"id":101,"app_id":"com.example.demo","pid":4242,"title":"Main Window","bounds":{"x":0,"y":0,"width":800,"height":600},"is_focused":true,"is_minimized":false}"#));
    fake.add_display(parse(r#"{"id":1,"bounds":{"x":0,"y":0,"width":1440,"height":900},"scale_factor":2.0,"is_main":true}"#));
    fake.set_window_elements(101, parse(r#"[{"element_id":"e1","role":"AXButton","title":"Submit","label":"Submit","bounds":{"x":20,"y":40,"width":100,"height":30},"enabled":true,"focused":true,"is_secure":false,"actions":["AXPress"],"depth":1,"children":[]}]"#));
    let shot = WindowScreenshot {
        png_bytes: vec![0x89, 0x50, 0x4E, 0x47, 1, 2, 3, 4],
        width: 800,
        height: 600,
        scale_factor: 2.0,
    };
    fake.set_screenshot(101, shot.clone());
    fake.set_display_screenshot(1, shot);

    let mut status: HelperPermissionsStatus = parse(
        r#"{"platform":"macos","accessibility":true,"screen_recording":true,"microphone":false,"all_granted":false,"screen_recording_requires_relaunch":false,"ad_hoc_signed":false,"bundle_id":"com.orbyn.engineering.computer-use","bundle_path":"/Users/test/Orbyn Computer Use.app","helper_pid":1}"#,
    );
    status.helper_pid = std::process::id();
    let permissions = Arc::new(StubPermissions {
        status,
        opened: Mutex::new(Vec::new()),
    });
    let safety = Arc::new(HelperSafetyController::without_native_hook());
    let server = HelperServer::new(
        HelperServerConfig::new(dir.path().join("h.sock"), tok),
        Arc::new(fake),
        permissions.clone() as Arc<dyn PermissionBackend>,
        safety.clone() as Arc<dyn SafetyBackend>,
    )
    .bind_and_spawn()
    .unwrap();
    let launcher = HelperLauncher::existing_socket(server.socket_path().to_path_buf(), tok);
    TestHarness {
        _dir: dir,
        server,
        driver: Arc::new(HelperDesktopDriver::new(launcher)),
        permissions,
        safety,
    }
}

#[test]
fn staging_skips_overwrite_when_hash_matches_and_updates_on_change() {
    let dir = TempDir::new();
    let (src, stage) = (
        dir.path().join("src").join(HELPER_APP_NAME),
        dir.path().join("stage"),
    );
    write_bundle(&src, b"bin-v1", b"<plist>v1</plist>");
    let s1 = stage_helper_app(&src, &stage).unwrap();
    let stamp = fs::read_to_string(stage.join(HELPER_SHA256_STAMP)).unwrap();
    assert!(s1.copied && stamp.trim() == s1.sha256);

    let sentinel = s1.staged_app.join("Contents/sentinel.txt");
    fs::write(&sentinel, "keep").unwrap();
    let s2 = stage_helper_app(&src, &stage).unwrap();
    assert!(!s2.copied && s2.sha256 == s1.sha256 && sentinel.is_file());

    write_bundle(&src, b"bin-v2", b"<plist>v1</plist>");
    let s3 = stage_helper_app(&src, &stage).unwrap();
    let bin = fs::read(s3.staged_app.join(HELPER_BINARY_REL_PATH)).unwrap();
    assert!(s3.copied && s3.sha256 != s1.sha256 && !sentinel.exists() && bin == b"bin-v2");

    write_bundle(&src, b"bin-v2", b"<plist>v2</plist>");
    let s4 = stage_helper_app(&src, &stage).unwrap();
    let plist = fs::read(s4.staged_app.join(HELPER_INFO_PLIST_REL_PATH)).unwrap();
    assert!(s4.copied && s4.sha256 != s3.sha256 && plist == b"<plist>v2</plist>");

    // Adding or changing _CodeSignature/CodeResources must invalidate the staged hash.
    let code_res = src.join(HELPER_CODE_RESOURCES_REL_PATH);
    create_dir_rwx(code_res.parent().unwrap()).unwrap();
    fs::write(&code_res, b"<plist>sig-v1</plist>").unwrap();
    let s5 = stage_helper_app(&src, &stage).unwrap();
    assert!(s5.copied && s5.sha256 != s4.sha256);
    fs::write(&code_res, b"<plist>sig-v2</plist>").unwrap();
    let s6 = stage_helper_app(&src, &stage).unwrap();
    assert!(s6.copied && s6.sha256 != s5.sha256);

    // Discovery priority (env > Helpers > Resources/helpers) validates bundle_intact.
    let root = dir.path().join("Orbyn.app/Contents");
    let exe = root.join("MacOS");
    create_dir_rwx(&exe).unwrap();
    let res = root.join("Resources/helpers").join(HELPER_APP_NAME);
    let helpers = root.join("Helpers").join(HELPER_APP_NAME);
    let env_app = dir.path().join("override").join(HELPER_APP_NAME);
    // An empty directory (missing binary/Info.plist) must be ignored.
    create_dir_rwx(&env_app).unwrap();
    assert_eq!(
        discover_bundled_helper_app_from(Some(&env_app), Some(&exe)),
        None
    );
    for (p, env) in [
        (&res, None),
        (&helpers, None),
        (&env_app, Some(env_app.as_path())),
    ] {
        write_bundle(p, b"bin", b"<plist/>");
        assert_eq!(
            discover_bundled_helper_app_from(env, Some(&exe)),
            Some(p.clone())
        );
    }
    let u = Some(Path::new("/u"));
    let exp = if cfg!(target_os = "macos") {
        Path::new("/Applications")
    } else {
        Path::new("/u/Library/Application Support/Orbyn Engineering/Computer Use")
    };
    assert_eq!(resolve_stage_dir_from(Some(&stage), u), Some(stage));
    assert_eq!(resolve_stage_dir_from(None, u), Some(exp.into()));

    let sess = create_runtime_session().unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        (mode(&sess.runtime_dir), mode(&sess.token_path)),
        (0o700, 0o600)
    );
    let tok_file = fs::read_to_string(&sess.token_path).unwrap();
    assert_eq!((sess.token.len(), tok_file), (64, sess.token.clone()));
    // Debug formatting must never leak bearer tokens.
    let sess_dbg = format!("{sess:?}");
    assert!(sess_dbg.contains("<redacted>") && !sess_dbg.contains(&sess.token));
    let target_dbg = format!(
        "{:?}",
        HelperConnectionTarget::existing_socket(sess.socket_path.clone(), &sess.token)
    );
    assert!(target_dbg.contains("<redacted>") && !target_dbg.contains(&sess.token));
    let rdir = sess.runtime_dir.clone();
    drop(sess);
    assert!(!rdir.exists());
}

#[tokio::test]
async fn helper_driver_end_to_end_rpc_and_error_mapping() {
    let h = spawn_helper();
    let d = &h.driver;

    assert!(
        HelperClient::connect(h.server.socket_path(), "wrong")
            .await
            .is_err()
    );
    assert_eq!(
        d.permissions().await.unwrap().accessibility,
        PermissionStatus::Granted
    );
    assert_eq!(d.list_apps().await.unwrap()[0].id, "com.example.demo");
    assert_eq!(d.list_windows("com.example.demo").await.unwrap().len(), 1);
    assert_eq!(d.resolve_window(101).await.unwrap().title, "Main Window");
    assert_eq!(d.list_displays().await.unwrap().len(), 1);
    assert_eq!(d.capture_display(Some(1)).await.unwrap().width, 800);
    assert_eq!(d.capture_window(101).await.unwrap().height, 600);

    let obs = d
        .observe_window(101, ObserveOptions::default())
        .await
        .unwrap();
    let (el, snap) = (
        &obs.snapshot.elements[0].element_id,
        &obs.snapshot.snapshot_id,
    );
    assert!(d.focused_element(Some(101)).await.unwrap().is_some());
    d.activate_window(101).await.unwrap();
    d.ax_action(101, snap, el, AxAction::Press).await.unwrap();
    d.pointer(101, click(10.0, 20.0)).await.unwrap();
    d.key(101, KeyAction::TypeText { text: "hi".into() })
        .await
        .unwrap();
    d.paste(101, "hello", PasteOptions::default())
        .await
        .unwrap();
    let app = d.launch_app("com.example.other").await.unwrap();
    d.close_app(&app.id).await.unwrap();

    // Exact ComputerError variant mapping across IPC.
    assert!(matches!(
        d.resolve_window(999).await.unwrap_err(),
        ComputerError::WindowNotFound(999)
    ));
    assert!(
        matches!(d.list_windows("no").await.unwrap_err(), ComputerError::AppNotFound(s) if s == "no")
    );
    assert!(matches!(
        d.ax_action(101, "old", el, AxAction::Press)
            .await
            .unwrap_err(),
        ComputerError::StaleSnapshot { window_id: 101, .. }
    ));
    assert!(matches!(
        d.ax_action(101, snap, "bad", AxAction::Press)
            .await
            .unwrap_err(),
        ComputerError::ElementNotFound { .. }
    ));
    assert!(matches!(
        d.launch_app("").await.unwrap_err(),
        ComputerError::InvalidInput(_)
    ));
    assert!(matches!(
        d.pointer(101, click(-5.0, 20.0)).await.unwrap_err(),
        ComputerError::InvalidCoordinates(_)
    ));
    assert!(matches!(
        d.capture_display(Some(999)).await.unwrap_err(),
        ComputerError::PlatformError(_)
    ));

    let perms = d.helper_permissions().await.unwrap();
    assert!(perms.accessibility && perms.screen_recording);
    d.open_permission_pane(Pane::ScreenRecording).await.unwrap();
    assert_eq!(
        *h.permissions.opened.lock().unwrap(),
        vec![Pane::ScreenRecording]
    );

    let s = d
        .safety_start(true, true, Some((10.0, 10.0)))
        .await
        .unwrap();
    assert!(s.active && s.pointer_pause && s.double_esc_abort);
    let s = d.safety_configure(Some(false), Some(true)).await.unwrap();
    assert!(!s.pointer_pause && s.double_esc_abort && d.safety_status().await.unwrap() == s);
    assert!(d.safety_panic_stop().await.unwrap().aborted_by_esc);
    assert!(!d.safety_stop().await.unwrap().active);

    let st = d.helper_status().await;
    assert!(st.installed && st.running && st.pid.is_some());
    assert_eq!(
        st.bundle_id.as_deref(),
        Some("com.orbyn.engineering.computer-use")
    );
    d.shutdown_helper().await.unwrap();
    h.server.shutdown().await;
}

#[tokio::test]
async fn gateway_interrupts_and_core_permissions_use_helper_as_single_owner() {
    let h = spawn_helper();
    let shell = Arc::new(ShellBridge::default());
    let (shell_tx, mut shell_rx) = tokio::sync::mpsc::unbounded_channel();
    shell.attach(shell_tx);
    let backend = Arc::new(
        LocalBackend::with_helper_driver(ComputerConfig::default(), h.driver.clone())
            .with_shell(shell),
    );
    let mut cfg = CoreConfig::new(h._dir.path().join("core-data"), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    let core = Core::open_with(cfg, backend).unwrap();

    // Contradictory shell facts must not override the helper's authoritative TCC status.
    assert!(core.shell.on_line(r#"{"type":"shell_facts","permissions":[{"id":"accessibility","granted":false},{"id":"screen_recording","granted":false},{"id":"microphone","granted":true}]}"#));
    let p = core.computer_permissions().await;
    assert!(p.accessibility && p.screen_recording && !p.microphone);
    assert_eq!(
        (p.helper_running, p.helper_installed, p.ad_hoc_signed),
        (Some(true), Some(true), Some(false))
    );
    assert_eq!(
        p.helper_bundle_id.as_deref(),
        Some("com.orbyn.engineering.computer-use")
    );
    core.open_computer_permission_pane(Pane::Accessibility)
        .await
        .unwrap();
    assert_eq!(
        *h.permissions.opened.lock().unwrap(),
        vec![Pane::Accessibility]
    );

    let enabled = ComputerUseConfig {
        enabled: true,
        mode: ComputerMode::Controlled,
        pointer_pause: true,
        double_esc_abort: true,
    };
    let allow = CreatePolicyRule {
        effect: PolicyEffect::Allow,
        kind: ActionKind::Computer,
        pattern: "*".into(),
        engine: None,
        note: None,
    };
    core.set_computer_use_config(enabled.clone()).unwrap();
    core.store.add_rule(&allow, "person").unwrap();
    core.computer.sync_safety_monitor_from_store().await;
    h.driver
        .safety_start(true, true, Some((100.0, 100.0)))
        .await
        .unwrap();

    let caller = Caller::Direct {
        thread_id: "t-helper",
        actor: "person",
    };
    let act = ComputerAction {
        action: "desktop.list-apps".into(),
        target: String::new(),
        args: Value::Null,
    };
    assert!(core.computer.act(caller, act.clone()).await.is_ok());

    let mut rx = core.computer.subscribe_interrupts();
    let _ = h.safety.inject_pointer_move(100.0, 100.0, 900);
    assert!(h.safety.inject_pointer_move(250.0, 100.0, 1_000).is_some());
    wait_interrupt(&mut rx).await;
    assert!(matches!(
        core.computer.last_interrupt(),
        Some(HelperInterrupt::PausedByHuman { .. })
    ));
    assert!(!core.computer_use_config().unwrap().enabled);
    assert!(matches!(
        core.computer.act(caller, act.clone()).await,
        Err(CoreError::PolicyDenied(_))
    ));
    let shell_msg = tokio::time::timeout(Duration::from_secs(2), shell_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(shell_msg["type"], "computer_overlay_dispatch");
    assert_eq!(shell_msg["command"]["kind"], "clear");
    assert!(
        !h.safety.status().active && !h.safety.status().paused_by_human,
        "HelperEventBridge must stop helper safety on PausedByHuman"
    );

    core.set_computer_use_config(enabled.clone()).unwrap();
    core.computer.sync_safety_monitor_from_store().await;
    let mut rx = core.computer.subscribe_interrupts();
    assert!(h.safety.inject_key_press(53, true, 2_000).is_none());
    assert!(h.safety.inject_key_press(53, true, 2_150).is_some());
    wait_interrupt(&mut rx).await;
    assert_eq!(
        core.computer.last_interrupt(),
        Some(HelperInterrupt::AbortedByEsc)
    );
    assert!(!core.computer_use_config().unwrap().enabled);
    assert!(matches!(
        core.computer.act(caller, act).await,
        Err(CoreError::PolicyDenied(_))
    ));
    let shell_msg2 = tokio::time::timeout(Duration::from_secs(2), shell_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(shell_msg2["type"], "computer_overlay_dispatch");
    assert_eq!(shell_msg2["command"]["kind"], "clear");
    assert!(
        !h.safety.status().active && !h.safety.status().aborted_by_esc,
        "HelperEventBridge must stop helper safety on AbortedByEsc"
    );

    core.computer.shutdown().await;
    h.server.shutdown().await;
}

#[tokio::test]
async fn driver_restores_safety_on_reconnect_and_client_cleans_cancelled_pending() {
    let sess = create_runtime_session().unwrap();
    let sock = sess.socket_path.clone();
    let tok = "reconnect-secret";

    let bind_server = |sock: &Path| {
        let fake = FakeDesktopDriver::new();
        let status: HelperPermissionsStatus = parse(
            r#"{"platform":"macos","accessibility":true,"screen_recording":true,"microphone":false,"all_granted":false,"bundle_id":"com.orbyn.test","helper_pid":1}"#,
        );
        let perms = Arc::new(StubPermissions {
            status,
            opened: Mutex::new(Vec::new()),
        });
        let safety = Arc::new(HelperSafetyController::without_native_hook());
        let server = HelperServer::new(
            HelperServerConfig::new(sock, tok),
            Arc::new(fake),
            perms as Arc<dyn PermissionBackend>,
            safety.clone() as Arc<dyn SafetyBackend>,
        )
        .bind_and_spawn()
        .unwrap();
        (server, safety)
    };

    let (server1, _safety1) = bind_server(&sock);
    let driver = HelperDesktopDriver::new(HelperLauncher::existing_socket(sock.clone(), tok));
    let s = driver.safety_start(true, false, None).await.unwrap();
    assert!(s.active && s.pointer_pause && !s.double_esc_abort);

    // Simulate helper crash/shutdown, then re-bind a fresh server on the same socket.
    server1.shutdown().await;
    let (server2, safety2) = bind_server(&sock);

    // Triggering a reconnect via any RPC must auto-restore `desired_safety` on the new helper.
    let _ = driver.permissions().await;
    let perms = driver.helper_permissions().await.unwrap();
    assert!(perms.accessibility);
    let restored = safety2.status();
    assert!(restored.active && restored.pointer_pause && !restored.double_esc_abort);

    // Dropping an in-flight RPC future must clean up `pending` via PendingEntryGuard.
    let client = HelperClient::connect(&sock, tok).await.unwrap();
    let _ = tokio::time::timeout(
        Duration::from_nanos(1),
        client.request(orbyn_computer::HelperRequest::Health),
    )
    .await;
    assert_eq!(client.pending_len(), 0);

    client.shutdown().await.unwrap();
    driver.shutdown_helper().await.unwrap();
    server2.shutdown().await;
}

#[tokio::test]
async fn unavailable_permissions_eperm_liveness_and_orphan_termination() {
    // 1. helper_unavailable_permissions must never claim helper_installed=true when status is None.
    let none_perms = helper_unavailable_permissions(None, "helper missing");
    assert_eq!(none_perms.helper_installed, Some(false));
    assert_eq!(none_perms.helper_running, Some(false));
    let mk_status = |installed| HelperStatus {
        installed,
        staged: installed,
        running: false,
        bundle_id: None,
        bundle_path: None,
        pid: None,
        ad_hoc_signed: None,
        error: None,
    };
    assert_eq!(
        helper_unavailable_permissions(Some(&mk_status(false)), "err").helper_installed,
        Some(false)
    );
    assert_eq!(
        helper_unavailable_permissions(Some(&mk_status(true)), "err").helper_installed,
        Some(true)
    );

    // 2. EPERM from kill(pid, 0) means the process exists and is alive (aligned with unix_socket.rs).
    assert!(pid_alive_from_kill(0, None));
    assert!(pid_alive_from_kill(-1, Some(libc::EPERM)));
    assert!(!pid_alive_from_kill(-1, Some(libc::ESRCH)));
    assert!(!pid_alive_from_kill(-1, Some(libc::EINVAL)));
    assert!(!pid_alive(0) && !pid_alive(u32::MAX) && pid_alive(std::process::id()));

    // 3. Orphan helper PID discovery matches only exact --socket arg on orbyn-computer-use.
    let target = Path::new("/tmp/orbyn-cu-99-abcdef/h.sock");
    let ps = "\
  101 /Applications/Orbyn Computer Use.app/Contents/MacOS/orbyn-computer-use --socket /tmp/orbyn-cu-99-abcdef/h.sock --token-file /tmp/t\n\
  102 /Applications/Orbyn Computer Use.app/Contents/MacOS/orbyn-computer-use --socket /tmp/orbyn-cu-99-abcdef/h.sock2\n\
  103 /usr/bin/sleep --socket /tmp/orbyn-cu-99-abcdef/h.sock\n\
  104 /Applications/Orbyn Computer Use.app/Contents/MacOS/orbyn-computer-use --socket /tmp/orbyn-cu-99-abcdef/h.sock\n";
    assert_eq!(find_pids_matching_socket(ps, target, 104), vec![101]);

    // 4. terminate_pids_gracefully terminates a real spawned child process cleanly.
    let mut child = tokio::process::Command::new("/bin/sleep")
        .arg("30")
        .spawn()
        .expect("spawn sleep");
    let pid = child.id().expect("child pid");
    assert!(pid_alive(pid));
    terminate_pids_gracefully(&[pid], Duration::from_millis(300)).await;
    let status = tokio::time::timeout(Duration::from_secs(2), child.wait())
        .await
        .expect("child must exit after terminate_pids_gracefully")
        .expect("wait child");
    assert!(!status.success());
}

mod staging;

#[tokio::test]
async fn cold_controlled_safety_restores_once_and_skips_permission_probes() {
    let h = spawn_helper();
    let backend = Arc::new(LocalBackend::with_helper_driver(
        ComputerConfig::default(),
        h.driver.clone(),
    ));
    let mut cfg = CoreConfig::new(h._dir.path().join("core-data"), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    let core = Core::open_with(cfg, backend).unwrap();
    core.store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::Controlled,
            pointer_pause: true,
            double_esc_abort: true,
        })
        .unwrap();

    let _ = core.computer_permissions().await;
    assert!(!h.safety.status().active);
    core.computer.restore_safety_for_input().await;
    assert!(h.safety.status().active);
    h.driver.safety_stop().await.unwrap();
    core.computer.restore_safety_for_input().await;
    assert!(!h.safety.status().active);
    h.server.shutdown().await;
}
