use std::sync::Arc;
use std::time::Duration;

use orbyn_computer::{
    AxElement, FakeDesktopDriver, KeyAction, KeyModifier, NativeApp, NativeWindow, NormalizedRect,
    PointerAction, RecordedAction, Rect,
};
use orbyn_contracts::{
    ActionKind, AppConsentDecision, ComputerAction, ComputerMode, ComputerUseConfig,
    CreatePolicyRule, PolicyEffect, UpsertAppConsentGrantRequest,
};
use serde_json::{Value, json};

use super::{ActionRiskTier, classify_computer_action};
use crate::error::CoreError;
use crate::governance::approvals::{ApprovalGate, RunScope};
use crate::governance::computer::{
    Caller, ComputerConfig, ComputerGateway, LocalBackend, ResolvedTarget,
};
use crate::store::{Admission, NewProject, NewThread, Store};
use crate::testing::TempDir;

fn req(action: &str, target: &str, args: Value) -> ComputerAction {
    ComputerAction {
        action: action.into(),
        target: target.into(),
        args,
    }
}

fn key_press(key: &str, modifiers: &[&str]) -> ComputerAction {
    req(
        "desktop.key",
        "42",
        json!({ "kind": "press_key", "key": key, "modifiers": modifiers }),
    )
}

fn safari_target() -> ResolvedTarget {
    ResolvedTarget {
        app_id: "com.apple.Safari".into(),
        bundle_id: Some("com.apple.Safari".into()),
        app_name: Some("Safari".into()),
        window_title: Some("GitHub".into()),
        window_id: Some(42),
    }
}

fn ax_elem(id: &str, role: &str, title: Option<&str>, y: f64, is_secure: bool) -> AxElement {
    AxElement {
        element_id: id.into(),
        role: role.into(),
        subrole: None,
        title: title.map(str::to_owned),
        label: None,
        value: None,
        bounds: Some(NormalizedRect::new(100.0, y, 140.0, 36.0)),
        enabled: true,
        focused: false,
        is_secure,
        actions: vec!["AXPress".into()],
        depth: 1,
        children: Vec::new(),
    }
}

struct GatewayHarness {
    store: Arc<Store>,
    driver: Arc<FakeDesktopDriver>,
    gateway: Arc<ComputerGateway>,
    gate: Arc<ApprovalGate>,
    scope: RunScope,
    _dir: TempDir,
}

impl GatewayHarness {
    fn new() -> Self {
        let dir = TempDir::new();
        let store = Arc::new(Store::open(&dir.path().join("db"), "e").unwrap());
        let project = store
            .add_project(NewProject {
                path: "/repo",
                name: "repo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        store.trust_project(&project.id, "t").unwrap();
        let thread = store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "risk-tests".into(),
                engine: "fake".into(),
                model: None,
                cwd: "/repo".into(),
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

        let driver = Arc::new(FakeDesktopDriver::new());
        driver.add_app(NativeApp {
            id: "com.apple.Safari".into(),
            name: "Safari".into(),
            pid: 100,
            bundle_id: Some("com.apple.Safari".into()),
            icon_png: None,
            is_active: true,
        });
        driver.add_window(NativeWindow {
            id: 42,
            app_id: "com.apple.Safari".into(),
            pid: 100,
            title: "Project Page".into(),
            bounds: Rect::new(0.0, 0.0, 1200.0, 800.0),
            is_focused: true,
            is_minimized: false,
        });
        driver.set_window_elements(
            42,
            vec![
                ax_elem("e-nav", "AXButton", Some("Sender list"), 100.0, false),
                ax_elem(
                    "e-delete",
                    "AXButton",
                    Some("Delete repository"),
                    160.0,
                    false,
                ),
                ax_elem("e-send", "AXButton", Some("Send message"), 220.0, false),
                ax_elem(
                    "e-secret",
                    "AXSecureTextField",
                    Some("Account PIN"),
                    280.0,
                    true,
                ),
            ],
        );

        let backend = Arc::new(LocalBackend::with_driver(
            ComputerConfig::default(),
            driver.clone(),
        ));
        let gate = Arc::new(ApprovalGate::new(store.clone(), Duration::from_secs(5)));
        let gateway = Arc::new(ComputerGateway::new(store.clone(), gate.clone(), backend));

        store
            .save_computer_use_config(&ComputerUseConfig {
                enabled: true,
                mode: ComputerMode::Controlled,
                ..Default::default()
            })
            .unwrap();
        store
            .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
                app_id: "com.apple.Safari".into(),
                bundle_or_aumid: "com.apple.Safari".into(),
                display_name: "Safari".into(),
                icon_data_url: None,
                decision: AppConsentDecision::AlwaysAllow,
            })
            .unwrap();

        Self {
            store,
            driver,
            gateway,
            gate,
            scope: RunScope {
                run_id: run.id,
                thread_id: thread.id,
                project_id: project.id,
                engine: "fake".into(),
                family: "fake".into(),
                write_scope: None,
                mode: orbyn_contracts::PermissionMode::Supervised,
            },
            _dir: dir,
        }
    }

    fn spawn(
        &self,
        action: ComputerAction,
    ) -> tokio::task::JoinHandle<crate::error::Result<orbyn_contracts::ComputerResult>> {
        let (gw, scope) = (self.gateway.clone(), self.scope.clone());
        tokio::spawn(async move { gw.act(Caller::Run(&scope), action).await })
    }

    async fn pending(&self, n: usize) -> Vec<orbyn_contracts::Approval> {
        loop {
            let rows = self
                .store
                .pending_for_thread(&self.scope.thread_id)
                .unwrap();
            if rows.len() >= n {
                return rows;
            }
            tokio::task::yield_now().await;
        }
    }
}

#[test]
fn safe_read_only_navigation_scroll_and_shortcuts() {
    let rt = safari_target();
    let safe_actions = [
        req("desktop.list-apps", "", Value::Null),
        req("desktop.list-windows", "com.apple.Safari", Value::Null),
        req("desktop.list-displays", "", Value::Null),
        req("desktop.observe-window", "42", Value::Null),
        req("desktop.screenshot", "42", Value::Null),
        req("desktop.find", "42", json!({ "target": "Search" })),
        req("desktop.wait", "", json!({ "ms": 100 })),
        req("desktop.status", "", Value::Null),
        req("desktop.activate-window", "42", Value::Null),
        req("desktop.focus-window", "42", Value::Null),
        req("desktop.ax-action", "42", json!({ "action": "focus" })),
        req("desktop.pointer", "42", json!({ "kind": "scroll" })),
        req("desktop.pointer", "42", json!({ "kind": "hover" })),
        req("desktop.launch", "com.apple.Safari", Value::Null),
        req("desktop.pointer", "42", json!({ "kind": "move" })),
    ];
    let verified_inputs = [
        req("desktop.type", "", json!({ "text": "hello" })),
        req("desktop.set-value", "", json!({ "value": "hello" })),
        key_press("Return", &[]),
        key_press("enter", &[]),
        req("desktop.key", "42", json!({ "kind": "type_text" })),
        req("desktop.ax-action", "42", json!({ "action": "set_value" })),
    ];
    for action in verified_inputs {
        assert_eq!(
            classify_computer_action(&action, Some(&rt), Some("Address and Search")),
            ActionRiskTier::Safe
        );
        assert!(classify_computer_action(&action, Some(&rt), None).is_risky());
    }
    for action in safe_actions {
        assert_eq!(
            classify_computer_action(&action, Some(&rt), None),
            ActionRiskTier::Safe,
            "expected Safe for {action:?}"
        );
    }

    for chord in "PageDown PageUp Tab Escape Up Down Left Right F5 \
        cmd+f cmd+r cmd+t cmd+[ cmd+] cmd+= cmd+- cmd+tab ctrl+tab ctrl+shift+tab cmd+z ctrl+z"
        .split_ascii_whitespace()
    {
        let parts: Vec<&str> = chord.split('+').collect();
        let (key, mods) = (parts[parts.len() - 1], &parts[..parts.len() - 1]);
        let action = key_press(key, mods);
        assert_eq!(
            classify_computer_action(&action, Some(&rt), None),
            ActionRiskTier::Safe,
            "expected Safe for {chord}"
        );
    }
}

#[test]
fn risky_clicks_match_whole_words_and_avoid_false_positives() {
    let rt = safari_target();
    const RISKY_CASES: &str = "Send message=send|Delete item=delete|Delete repository=delete|\
        Pay $50=pay|Merge pull request=merge|Sign out=sign out|Log out=log out|\
        Place order now=place order|Confirm payment=confirm payment|Buy Pro Plan=buy|\
        Purchase license=purchase|Checkout=checkout|Transfer funds=transfer|Wire $1000=wire|\
        Publish release=publish|Deploy to prod=deploy|Submit application=submit|\
        Post comment=post|Remove member=remove|Move to Trash=trash|Erase disk=erase|\
        Destroy cluster=destroy|Uninstall app=uninstall|Format drive=format|Reset account=reset|\
        Revoke API key=revoke|Approve PR=approve|Grant permission=grant";
    for entry in RISKY_CASES.split('|') {
        let (label, expected_verb) = entry.split_once('=').unwrap();
        let click = req(
            "desktop.pointer",
            "42",
            json!({ "kind": "click", "target": label }),
        );
        let tier = classify_computer_action(&click, Some(&rt), None);
        assert!(
            matches!(&tier, ActionRiskTier::Risky { reason } if reason.contains(expected_verb)),
            "expected Risky({expected_verb}) for click `{label}`, got {tier:?}"
        );

        let ax_press = req(
            "desktop.ax-action",
            "42",
            json!({ "action": "press", "element_id": "e1" }),
        );
        let ax_tier = classify_computer_action(&ax_press, Some(&rt), Some(label));
        assert!(
            matches!(&ax_tier, ActionRiskTier::Risky { reason } if reason.contains(expected_verb)),
            "expected Risky({expected_verb}) for ax-action hint `{label}`, got {ax_tier:?}"
        );
    }

    // Whole-word matching must NOT flag harmless words containing risky substrings.
    for harmless in [
        "Sender list",
        "Deployment docs",
        "Payroll overview",
        "Emergency contacts",
        "Postal code",
        "Settings",
        "Next page",
        "Hotspot status",
    ] {
        let click = req(
            "desktop.pointer",
            "42",
            json!({ "kind": "click", "target": harmless }),
        );
        assert_eq!(
            classify_computer_action(&click, Some(&rt), Some(harmless)),
            ActionRiskTier::Safe,
            "expected Safe for harmless label `{harmless}`"
        );
    }
}

#[test]
fn risky_shortcuts_clipboard_destructive_and_app_lifecycle() {
    let rt = safari_target();
    let risky_cases = [
        req("desktop.close-app", "com.apple.Safari", Value::Null),
        key_press("q", &["cmd"]),
        key_press("F4", &["alt"]),
        key_press("backspace", &["cmd"]),
        key_press("delete", &["cmd"]),
        key_press("delete", &["shift"]),
        key_press("enter", &["cmd"]),
        key_press("enter", &["ctrl"]),
        key_press("v", &["cmd"]),
        req(
            "desktop.key",
            "42",
            json!({ "kind": "press_key", "key": "Return", "target": "Send message" }),
        ),
        req("desktop.paste", "42", json!({ "text": "hello" })),
        req("desktop.clipboard-set", "", json!({ "text": "hello" })),
        req(
            "desktop.ax-action",
            "42",
            json!({ "snapshot_id": "s-uncached", "action": "set_value", "element_id": "e1", "text": "hello" }),
        ),
    ];
    for action in risky_cases {
        let tier = classify_computer_action(&action, Some(&rt), None);
        assert!(
            tier.is_risky(),
            "expected Risky for {action:?}, got {tier:?}"
        );
    }
    // Plain Return & text entry fail closed on risky/payment/secret labels and missing hints.
    const RISKY_FIELDS: &str = "Pay $50|CVV|CVC|Card number|Credit card|Debit card|PIN|SSN|\
        Routing number|IBAN|API key|api_key|Access token|Client secret";
    for risky_field in RISKY_FIELDS.split('|') {
        assert!(
            classify_computer_action(&key_press("Return", &[]), Some(&rt), Some(risky_field))
                .is_risky(),
            "expected Risky for `{risky_field}`"
        );
    }
}

#[test]
fn forbidden_protected_apps_secure_fields_and_otp_targets() {
    let onepassword = ResolvedTarget {
        app_id: "com.agilebits.onepassword7".into(),
        bundle_id: Some("com.agilebits.onepassword7".into()),
        app_name: Some("1Password".into()),
        window_title: Some("Vault".into()),
        window_id: Some(99),
    };
    assert!(
        classify_computer_action(
            &req("desktop.observe-window", "99", Value::Null),
            Some(&onepassword),
            None
        )
        .is_forbidden()
    );

    let rt = safari_target();
    for app in [
        "1Password",
        "com.apple.Passwords",
        "com.apple.SecurityAgent",
        "com.apple.localauthentication.uiagent",
    ] {
        let a = req("desktop.observe-window", "", json!({ "app_id": app }));
        assert!(classify_computer_action(&a, Some(&rt), None).is_forbidden());
    }
    for target in ["AXSecureTextField", "Enter OTP code", "One-time code field"] {
        let a = req(
            "desktop.pointer",
            "42",
            json!({ "kind": "click", "target": target }),
        );
        assert!(classify_computer_action(&a, Some(&rt), None).is_forbidden());
    }
    let ax = req(
        "desktop.ax-action",
        "42",
        json!({ "action": "press", "element_id": "e9" }),
    );
    assert!(classify_computer_action(&ax, Some(&rt), Some("AXSecureTextField")).is_forbidden());
}

#[tokio::test]
async fn gateway_always_allow_auto_acts_safe_prompts_risky_and_blocks_forbidden() {
    let h = GatewayHarness::new();
    let sf = |action: &str, mut args: Value| {
        if let Some(obj) = args.as_object_mut() {
            obj.insert("app_id".into(), json!("com.apple.Safari"));
            obj.insert("window_id".into(), json!(42));
        }
        req(action, "42", args)
    };

    // 1. Safe shortcuts (`PageDown`, `Cmd+F`), scroll, and harmless AX click auto-act under AlwaysAllow.
    for safe_action in [
        sf(
            "desktop.key",
            json!({ "kind": "press_key", "key": "PageDown" }),
        ),
        sf(
            "desktop.key",
            json!({ "kind": "press_key", "key": "f", "modifiers": ["cmd"] }),
        ),
        sf(
            "desktop.pointer",
            json!({ "kind": "scroll", "delta_y": -240.0 }),
        ),
        sf(
            "desktop.pointer",
            json!({ "kind": "click", "target": "Sender list" }),
        ),
    ] {
        h.gateway
            .act(Caller::Run(&h.scope), safe_action)
            .await
            .expect("Safe action must auto-act");
    }
    assert!(
        h.store
            .pending_for_thread(&h.scope.thread_id)
            .unwrap()
            .is_empty()
    );
    assert_eq!(h.driver.recorded_actions().len(), 4);
    assert!(matches!(
        &h.driver.recorded_actions()[1],
        RecordedAction::Key { window_id: 42, action: KeyAction::Press { key, modifiers } }
            if key == "f" && modifiers == &[KeyModifier::Meta]
    ));
    assert!(matches!(
        &h.driver.recorded_actions()[3],
        RecordedAction::Pointer {
            window_id: 42,
            action: PointerAction::Click { .. }
        }
    ));

    // 2. Risky semantic pointer click ("second button" -> AX "Delete repository") prompts even with AlwaysAllow.
    let delete_task = h.spawn(sf(
        "desktop.pointer",
        json!({ "kind": "click", "target": "second button" }),
    ));
    let pending = h.pending(1).await;
    assert_eq!(pending[0].detail["risk_tier"], "risky");
    assert_eq!(
        pending[0].detail["risk_reason"],
        "Risky action: target 'Delete repository' matches 'delete'"
    );
    h.gate
        .decide(&pending[0].id, true, false, "person")
        .unwrap();
    delete_task.await.unwrap().unwrap();
    assert_eq!(h.driver.recorded_actions().len(), 5);

    // 3. Observe window to obtain valid snapshot_id, then risky ax-action by element_id ("e-send" -> "Send message").
    let obs = h
        .gateway
        .act(
            Caller::Run(&h.scope),
            sf("desktop.observe-window", json!({})),
        )
        .await
        .expect("observe-window is Safe");
    let snap_id = obs.data["snapshot"]["snapshot_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let send_task = h.spawn(sf(
        "desktop.ax-action",
        json!({ "snapshot_id": snap_id, "element_id": "e-send", "action": "press" }),
    ));
    let pending = h.pending(1).await;
    assert_eq!(pending[0].detail["risk_tier"], "risky");
    assert_eq!(
        pending[0].detail["risk_reason"],
        "Risky action: target 'Send message' matches 'send'"
    );
    h.gate
        .decide(&pending[0].id, true, false, "person")
        .unwrap();
    send_task.await.unwrap().unwrap();
    assert_eq!(h.driver.recorded_actions().len(), 6);

    // 4. Risky shortcut (`Cmd+Q`) prompts even with AlwaysAllow and blocks on denial.
    let quit_task = h.spawn(sf(
        "desktop.key",
        json!({ "kind": "press_key", "key": "q", "modifiers": ["cmd"] }),
    ));
    let pending = h.pending(1).await;
    assert_eq!(pending[0].detail["risk_tier"], "risky");
    assert!(
        pending[0].detail["risk_reason"]
            .as_str()
            .unwrap()
            .contains("cmd+q")
    );
    h.gate
        .decide(&pending[0].id, false, false, "person")
        .unwrap();
    assert!(matches!(
        quit_task.await.unwrap(),
        Err(CoreError::PolicyDenied(_))
    ));
    assert_eq!(h.driver.recorded_actions().len(), 6);

    // 5. Forbidden AXSecureTextField element_id is hard-blocked BEFORE approval or dispatch.
    let forbidden_err = h
        .gateway
        .act(
            Caller::Run(&h.scope),
            sf(
                "desktop.ax-action",
                json!({ "snapshot_id": snap_id, "element_id": "e-secret", "action": "press" }),
            ),
        )
        .await
        .unwrap_err();
    assert!(matches!(forbidden_err, CoreError::PolicyDenied(_)));
    assert!(
        h.store
            .pending_for_thread(&h.scope.thread_id)
            .unwrap()
            .is_empty()
    );
    assert_eq!(h.driver.recorded_actions().len(), 6);

    // 6. Explicit user Ask rule still prompts even for a Safe shortcut under AlwaysAllow.
    h.store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Ask,
                kind: ActionKind::Computer,
                pattern: "*".into(),
                engine: Some("fake".into()),
                note: None,
            },
            "person",
        )
        .unwrap();
    let ask_task = h.spawn(sf(
        "desktop.key",
        json!({ "kind": "press_key", "key": "PageDown" }),
    ));
    let pending = h.pending(1).await;
    assert_eq!(pending[0].detail["risk_tier"], "safe");
    h.gate
        .decide(&pending[0].id, true, false, "person")
        .unwrap();
    ask_task.await.unwrap().unwrap();
    assert_eq!(h.driver.recorded_actions().len(), 7);
}
