use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_computer::{
    AxElement, AxTreeSnapshot, FakeDesktopDriver, NativeApp, NativeWindow, NormalizedRect,
    PasteResult, Rect, WindowObservation,
};
use orbyn_contracts::{
    ActionKind, AppConsentDecision, ComputerAction, ComputerMode, ComputerStatus,
    ComputerUseConfig, CreatePolicyRule, PolicyEffect, UpsertAppConsentGrantRequest,
};
use serde_json::{Value, json};

use super::*;
use crate::store::{Admission, NewThread};
use crate::testing::TempDir;

/// Records whether the audit row existed when the effect happened.
struct RecordingBackend {
    store: Arc<Store>,
    performed: AtomicUsize,
    audited_first: AtomicUsize,
}

#[async_trait]
impl ComputerBackend for RecordingBackend {
    async fn resolve(&self, action: &ComputerAction) -> Result<ResolvedAction> {
        Ok(ResolvedAction {
            kind: match action.action.as_str() {
                "desktop.list-apps" => ActionKind::Computer,
                _ => ActionKind::Browser,
            },
            target: action.target.clone(),
            summary: "x".into(),
            command: ComputerCommand::BrowserText,
        })
    }

    async fn perform(&self, _: &ResolvedAction) -> Result<Value> {
        self.performed.fetch_add(1, Ordering::SeqCst);
        let audit = self.store.list_audit(None, 5)?;
        if audit.iter().any(|row| row.action == "computer.act") {
            self.audited_first.fetch_add(1, Ordering::SeqCst);
        }
        Ok(json!("done"))
    }

    fn status(&self) -> ComputerStatus {
        unreachable!("not used")
    }
}

struct Fixture {
    store: Arc<Store>,
    backend: Arc<RecordingBackend>,
    gateway: ComputerGateway,
    gate: Arc<ApprovalGate>,
    scope: RunScope,
    _dir: TempDir,
}

fn fixture() -> Fixture {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("db"), "e").unwrap());
    let project = store
        .add_project(crate::store::NewProject {
            path: "/r",
            name: "r",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "t").unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id,
            title: "t".into(),
            engine: "fake".into(),
            model: None,
            cwd: "/r".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "p",
            actor: "t",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    let backend = Arc::new(RecordingBackend {
        store: store.clone(),
        performed: 0.into(),
        audited_first: 0.into(),
    });
    let gate = Arc::new(ApprovalGate::new(store.clone(), Duration::from_secs(5)));
    let gateway = ComputerGateway::new(store.clone(), gate.clone(), backend.clone());
    Fixture {
        _dir: dir,
        store,
        backend,
        gateway,
        gate,
        scope: RunScope {
            run_id: run.id,
            thread_id: thread.id,
            project_id: thread.project_id,
            engine: "fake".into(),
            family: "fake".into(),
            write_scope: None,
            mode: orbyn_contracts::PermissionMode::Supervised,
        },
    }
}

fn action() -> ComputerAction {
    ComputerAction {
        action: "browser.text".into(),
        target: "https://example.com".into(),
        args: Value::Null,
    }
}

fn rule(store: &Store, effect: PolicyEffect) {
    let r = CreatePolicyRule {
        effect,
        kind: ActionKind::Browser,
        pattern: "https://*".into(),
        engine: None,
        note: None,
    };
    store.add_rule(&r, "t").unwrap();
}

#[tokio::test]
async fn allowed_action_is_audited_before_its_effect() {
    let f = fixture();
    rule(&f.store, PolicyEffect::Allow);
    let result = f
        .gateway
        .act(Caller::Run(&f.scope), action())
        .await
        .unwrap();
    assert_eq!(result.data, json!("done"));
    assert_eq!(f.backend.performed.load(Ordering::SeqCst), 1);
    assert_eq!(f.backend.audited_first.load(Ordering::SeqCst), 1);
    let audit = f.store.list_audit(Some(&f.scope.thread_id), 10).unwrap();
    assert_eq!(audit[0].action, "computer.result");
    assert_eq!(audit[1].action, "computer.act");
}

#[tokio::test]
async fn denied_action_never_reaches_the_backend() {
    let f = fixture();
    rule(&f.store, PolicyEffect::Deny);
    let denied = f.gateway.act(Caller::Run(&f.scope), action()).await;
    assert!(matches!(denied, Err(CoreError::PolicyDenied(_))));
    assert_eq!(f.backend.performed.load(Ordering::SeqCst), 0);
    let audit = f.store.list_audit(Some(&f.scope.thread_id), 10).unwrap();
    assert_eq!(audit[0].action, "action.deny");
    assert!(audit.iter().all(|row| row.action != "computer.act"));
}

#[tokio::test]
async fn default_is_ask_and_a_person_decides_before_any_effect() {
    let f = fixture();
    let (gw, scope) = (Arc::new(f.gateway), f.scope.clone());
    let acting = tokio::spawn(async move { gw.act(Caller::Run(&scope), action()).await });
    let s = &f.store;
    let approval = loop {
        if let Some(found) = s.pending_for_thread(&f.scope.thread_id).unwrap().pop() {
            break found;
        }
        tokio::task::yield_now().await;
    };
    assert_eq!(f.backend.performed.load(Ordering::SeqCst), 0);
    f.gate.decide(&approval.id, false, false, "person").unwrap();
    assert!(acting.await.unwrap().is_err());
    assert_eq!(f.backend.performed.load(Ordering::SeqCst), 0);
}

#[path = "pause_test.rs"]
mod pause_test;

#[tokio::test]
async fn direct_call_cannot_wait_so_ask_refuses_and_audits() {
    let f = fixture();
    let caller = Caller::Direct {
        thread_id: &f.scope.thread_id,
        actor: "user",
    };
    let res = f.gateway.act(caller, action()).await;
    assert!(matches!(res, Err(CoreError::PolicyDenied(_))));
    assert_eq!(f.backend.performed.load(Ordering::SeqCst), 0);
    assert_eq!(
        f.store.list_audit(Some(&f.scope.thread_id), 1).unwrap()[0].action,
        "action.deny"
    );
}

#[tokio::test]
async fn local_backend_rejects_unknown_desktop_commands_and_non_web_urls() {
    let backend = LocalBackend::new(ComputerConfig::default());
    let bad_cmd = ComputerAction {
        action: "desktop.format-disk".into(),
        target: String::new(),
        args: Value::Null,
    };
    assert!(backend.resolve(&bad_cmd).await.is_err());
    let bad_url = ComputerAction {
        action: "browser.navigate".into(),
        target: "file:///etc/passwd".into(),
        args: Value::Null,
    };
    assert!(backend.resolve(&bad_url).await.is_err());
}

#[tokio::test]
async fn local_backend_dispatches_native_driver_and_validates_overlay() {
    let driver = Arc::new(FakeDesktopDriver::new());
    driver.add_app(NativeApp {
        id: "com.apple.Safari".into(),
        name: "Safari".into(),
        pid: 101,
        bundle_id: Some("com.apple.Safari".into()),
        icon_png: Some(vec![137, 80, 78, 71]),
        is_active: true,
    });
    driver.add_window(NativeWindow {
        id: 7,
        app_id: "com.apple.Safari".into(),
        pid: 101,
        title: "Home".into(),
        bounds: Rect::new(0.0, 0.0, 1280.0, 800.0),
        is_focused: true,
        is_minimized: false,
    });
    driver.set_paste_outcome(PasteResult::PasteNotConsumed {
        restored: true,
        reason: "timeout".into(),
    });

    let backend = LocalBackend::with_driver(ComputerConfig::default(), driver.clone());
    let status = backend.status();
    assert!(status.desktop_control);
    assert_eq!(status.desktop_version.as_deref(), Some("native-rust"));

    let resolved = backend
        .resolve(&ComputerAction {
            action: "desktop.list-apps".into(),
            target: String::new(),
            args: Value::Null,
        })
        .await
        .unwrap();
    let apps = backend.perform(&resolved).await.unwrap();
    assert_eq!(apps["apps"][0]["id"], "com.apple.Safari");
    assert!(
        apps["apps"][0]["icon_data_url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );

    let bad_overlay = backend
        .resolve(&ComputerAction {
            action: "overlay.annotate".into(),
            target: String::new(),
            args: json!({ "command": { "kind": "unknown_kind" } }),
        })
        .await
        .unwrap();
    assert!(matches!(
        backend.perform(&bad_overlay).await,
        Err(CoreError::Invalid(_))
    ));

    let paste_resolved = backend
        .resolve(&ComputerAction {
            action: "desktop.paste".into(),
            target: String::new(),
            args: json!({ "window_id": 7, "text": "hello" }),
        })
        .await
        .unwrap();
    let paste_out = backend.perform(&paste_resolved).await.unwrap();
    assert_eq!(paste_out["status"], "paste_not_consumed");
    assert_eq!(driver.recorded_actions().len(), 1);
}

struct NativeGatewayFixture {
    store: Arc<Store>,
    driver: Arc<FakeDesktopDriver>,
    gateway: ComputerGateway,
    scope: RunScope,
    _dir: TempDir,
}

fn add_app_win(
    driver: &FakeDesktopDriver,
    id: &str,
    name: &str,
    pid: u32,
    win_id: u64,
    title: &str,
) {
    driver.add_app(NativeApp {
        id: id.into(),
        name: name.into(),
        pid,
        bundle_id: Some(id.into()),
        icon_png: None,
        is_active: win_id == 10,
    });
    driver.add_window(NativeWindow {
        id: win_id,
        app_id: id.into(),
        pid,
        title: title.into(),
        bounds: Rect::new(0.0, 0.0, 1200.0, 800.0),
        is_focused: win_id == 10,
        is_minimized: false,
    });
}

fn native_gateway_fixture(mode: ComputerMode) -> NativeGatewayFixture {
    let base = fixture();
    let store = base.store;
    store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Allow,
                kind: ActionKind::Computer,
                pattern: "*".into(),
                engine: None,
                note: None,
            },
            "t",
        )
        .unwrap();
    store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: mode != ComputerMode::Off,
            mode,
            ..Default::default()
        })
        .unwrap();
    store
        .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
            app_id: "com.consented.app".into(),
            bundle_or_aumid: "com.consented.app".into(),
            display_name: "Consented App".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AlwaysAllow,
        })
        .unwrap();

    let driver = Arc::new(FakeDesktopDriver::new());
    add_app_win(&driver, "com.consented.app", "Consented", 1001, 10, "Ed");
    add_app_win(&driver, "com.unconsented.app", "Other", 2002, 20, "Notes");
    add_app_win(
        &driver,
        "com.1password.1password",
        "1Password",
        3003,
        30,
        "1Password",
    );
    add_app_win(
        &driver,
        "com.apple.keychainaccess",
        "Keychain Access",
        4004,
        40,
        "Keychain",
    );

    let backend = Arc::new(LocalBackend::with_driver(
        ComputerConfig::default(),
        driver.clone(),
    ));
    let gateway = ComputerGateway::new(store.clone(), base.gate, backend);
    NativeGatewayFixture {
        _dir: base._dir,
        store,
        driver,
        gateway,
        scope: base.scope,
    }
}

#[tokio::test]
async fn spoofed_app_id_with_unconsented_or_protected_window_is_rejected() {
    let f = native_gateway_fixture(ComputerMode::Controlled);
    for (window_id, expected_app_id) in [
        (20_u64, "com.unconsented.app"),
        (30_u64, "com.1password.1password"),
        (40_u64, "com.apple.keychainaccess"),
    ] {
        let cases = [
            (
                "desktop.observe-window",
                json!({ "app_id": "com.consented.app", "window_id": window_id }),
            ),
            (
                "desktop.ax-action",
                json!({
                    "app_id": "com.consented.app",
                    "window_id": window_id,
                    "snapshot_id": "s1",
                    "element_id": "e1",
                    "action": "press"
                }),
            ),
            (
                "desktop.pointer",
                json!({
                    "app_id": "com.consented.app",
                    "window_id": window_id,
                    "kind": "click",
                    "x": 100.0,
                    "y": 100.0
                }),
            ),
            (
                "desktop.paste",
                json!({
                    "app_id": "com.consented.app",
                    "window_id": window_id,
                    "text": "hello"
                }),
            ),
        ];
        for (action_name, args) in cases {
            let err = f
                .gateway
                .act(
                    Caller::Run(&f.scope),
                    ComputerAction {
                        action: action_name.into(),
                        target: String::new(),
                        args,
                    },
                )
                .await
                .unwrap_err();
            assert!(
                matches!(err, CoreError::PolicyDenied(_)),
                "expected PolicyDenied for {action_name} on window {window_id}, got {err:?}"
            );
            let latest = &f.store.list_audit(Some(&f.scope.thread_id), 1).unwrap()[0];
            assert_eq!(latest.detail["app_id"], expected_app_id);
        }
    }
    assert!(f.driver.recorded_actions().is_empty());
}

#[tokio::test]
async fn list_windows_by_protected_pid_and_guide_only_bare_protected_window_are_rejected() {
    for mode in [ComputerMode::GuideOnly, ComputerMode::Controlled] {
        let f = native_gateway_fixture(mode);
        let pid_target = f
            .gateway
            .act(
                Caller::Run(&f.scope),
                ComputerAction {
                    action: "desktop.list-windows".into(),
                    target: "pid:3003".into(),
                    args: Value::Null,
                },
            )
            .await;
        assert!(matches!(pid_target, Err(CoreError::PolicyDenied(_))));

        let pid_arg = f
            .gateway
            .act(
                Caller::Run(&f.scope),
                ComputerAction {
                    action: "desktop.list-windows".into(),
                    target: String::new(),
                    args: json!({ "app_id": "pid:4004" }),
                },
            )
            .await;
        assert!(matches!(pid_arg, Err(CoreError::PolicyDenied(_))));
    }

    let guide = native_gateway_fixture(ComputerMode::GuideOnly);
    for (target, args) in [("", json!({ "window_id": 30 })), ("40", Value::Null)] {
        let res = guide
            .gateway
            .act(
                Caller::Run(&guide.scope),
                ComputerAction {
                    action: "desktop.observe-window".into(),
                    target: target.into(),
                    args,
                },
            )
            .await;
        assert!(matches!(res, Err(CoreError::PolicyDenied(_))));
    }
}

#[test]
fn overlay_validation_and_landmark_derivation_enforce_caps() {
    let too_many: Vec<Value> = (1..=201)
        .map(|id| {
            json!({
                "id": id,
                "rect": { "x": 1.0, "y": 1.0, "width": 10.0, "height": 10.0 },
                "label": "ok"
            })
        })
        .collect();
    assert!(matches!(
        native::validate_overlay_command(&json!({
            "command": { "kind": "landmarks", "items": too_many }
        })),
        Err(CoreError::Invalid(_))
    ));

    let long_label = "a".repeat(257);
    assert!(matches!(
        native::validate_overlay_command(&json!({
            "command": {
                "kind": "mark",
                "rect": { "x": 1.0, "y": 1.0, "width": 10.0, "height": 10.0 },
                "label": long_label
            }
        })),
        Err(CoreError::Invalid(_))
    ));
    assert!(matches!(
        native::validate_overlay_command(&json!({
            "command": {
                "kind": "landmarks",
                "items": [{
                    "id": 1,
                    "rect": { "x": 1.0, "y": 1.0, "width": 10.0, "height": 10.0 },
                    "label": "b".repeat(257)
                }]
            }
        })),
        Err(CoreError::Invalid(_))
    ));

    let elements: Vec<AxElement> = (0..220)
        .map(|idx| AxElement {
            element_id: format!("el-{idx}"),
            role: "AXButton".into(),
            subrole: None,
            title: Some("é".repeat(200)),
            label: None,
            value: None,
            bounds: Some(NormalizedRect::new(10.0, 10.0, 40.0, 20.0)),
            enabled: true,
            focused: false,
            is_secure: false,
            actions: vec!["AXPress".into()],
            depth: 1,
            children: Vec::new(),
        })
        .collect();
    let obs = WindowObservation {
        window: NativeWindow {
            id: 1,
            app_id: "com.consented.app".into(),
            pid: 1001,
            title: "Editor".into(),
            bounds: Rect::new(0.0, 0.0, 800.0, 600.0),
            is_focused: true,
            is_minimized: false,
        },
        snapshot: AxTreeSnapshot {
            snapshot_id: "s1".into(),
            window_id: 1,
            elements,
            truncated: false,
            max_depth_reached: 1,
        },
        ocr: Vec::new(),
        screenshot: None,
    };
    let json_obs = native::observation_to_json(&obs);
    let landmarks = json_obs["snapshot"]["landmarks"].as_array().unwrap();
    assert_eq!(landmarks.len(), 200);
    assert!(landmarks[0]["label"].as_str().unwrap().len() <= 256);
}
