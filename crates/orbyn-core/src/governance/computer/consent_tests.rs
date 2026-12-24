use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_computer::{FakeDesktopDriver, NativeApp, NativeWindow, Rect, WindowScreenshot};
use orbyn_contracts::{
    ActionKind, AppConsentDecision, ComputerAction, ComputerMode, ComputerStatus,
    ComputerUseConfig, CreatePolicyRule, PolicyEffect,
};
use serde_json::{Value, json};

use super::super::policy::{ActionRiskTier, classify_computer_action, extract_app_id};
use super::super::{
    Caller, ComputerBackend, ComputerCommand, ComputerConfig, ComputerGateway, LocalBackend,
    ResolvedAction, ResolvedTarget,
};
use super::setup;
use crate::error::{CoreError, Result};
use crate::governance::approvals::ApprovalGate;

#[tokio::test]
async fn controlled_unconsented_app_reaches_consent_card_and_always_allow_skips_double_prompt() {
    use AppConsentDecision as D;
    // Supervised mode with NO wildcard allow policy rule — matches real user sessions.
    let h = setup(ComputerMode::Controlled, false);

    // 1. Unconsented app must NOT hard-deny before the approval gate; it must surface a
    //    pending approval so ComputerConsentCard can appear.
    let task = h.spawn(
        "desktop.pointer",
        "",
        json!({ "app_id": "com.apple.Safari", "kind": "click", "x": 100.0, "y": 100.0 }),
    );
    let pending = h.pending(1).await;
    let approval = &pending[0];
    assert_eq!(approval.detail["app_id"], "com.apple.Safari");

    // 2. Simulate ComputerConsentCard: persist AlwaysAllow grant BEFORE deciding approval
    //    with remember=false (per-app grants govern consent, never a global `=pointer` rule).
    h.grant("com.apple.Safari", "com.apple.Safari", D::AlwaysAllow);
    h.gate.decide(&approval.id, true, false, "person").unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(h.calls(), 1);

    // 3. Subsequent grounded non-sensitive action on AlwaysAllow skips second prompt
    //    even on a fresh target with no remembered rule.
    h.act(
        "desktop.pointer",
        "win-2",
        json!({ "app_id": "com.apple.Safari", "window_id": "win-2", "kind": "click", "target": "Next page" }),
    )
    .await
    .unwrap();
    assert_eq!(h.calls(), 2);
    assert!(
        h.store
            .pending_for_thread(&h.scope.thread_id)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn always_allow_respects_family_deny_rule_and_explicit_ask_rule() {
    let mut h = setup(ComputerMode::Controlled, false);
    // Use a distinct engine vs family to verify policy evaluation matches `scope.family`.
    h.scope.engine = "claude-sonnet".into();
    h.scope.family = "claude".into();
    h.grant(
        "com.apple.Safari",
        "com.apple.Safari",
        AppConsentDecision::AlwaysAllow,
    );

    // 1. Explicit user Ask rule scoped to `scope.family` must still prompt even with AlwaysAllow.
    let ask_rule = h
        .store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Ask,
                kind: ActionKind::Computer,
                pattern: "*".into(),
                engine: Some("claude".into()),
                note: None,
            },
            "person",
        )
        .unwrap();
    let task = h.spawn(
        "desktop.pointer",
        "",
        json!({ "app_id": "com.apple.Safari", "kind": "click", "target": "Next page" }),
    );
    let pending = h.pending(1).await;
    h.gate
        .decide(&pending[0].id, true, false, "person")
        .unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(h.calls(), 1);
    h.store.delete_rule(&ask_rule.id, "person").unwrap();

    // 2. Family-scoped Deny rule must deny even when AlwaysAllow is active.
    h.store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Deny,
                kind: ActionKind::Computer,
                pattern: "*".into(),
                engine: Some("claude".into()),
                note: None,
            },
            "person",
        )
        .unwrap();
    let denied = h
        .act(
            "desktop.pointer",
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "click", "x": 50.0, "y": 50.0 }),
        )
        .await;
    assert!(matches!(denied, Err(CoreError::PolicyDenied(_))));
    assert_eq!(h.calls(), 1);
}

#[tokio::test]
async fn always_allow_auto_runs_routine_actions_and_prompts_for_risky_actions() {
    let h = setup(ComputerMode::Controlled, false);
    h.grant(
        "com.apple.Safari",
        "com.apple.Safari",
        AppConsentDecision::AlwaysAllow,
    );

    // Launch and safe navigation auto-execute under AlwaysAllow with zero approval cards.
    for (action, target, args) in [
        ("desktop.launch", "com.apple.Safari", json!({})),
        (
            "desktop.key",
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "press_key", "key": "PageDown" }),
        ),
    ] {
        h.act(action, target, args)
            .await
            .unwrap_or_else(|e| panic!("expected {action} to auto-run: {e:?}"));
    }
    assert_eq!(h.calls(), 2);
    assert!(
        h.store
            .pending_for_thread(&h.scope.thread_id)
            .unwrap()
            .is_empty()
    );

    // Risky/clipboard/destructive actions and unverified text/Return inputs still prompt under AlwaysAllow.
    for (action, target, args) in [
        (
            "desktop.paste",
            "",
            json!({ "app_id": "com.apple.Safari", "text": "hello" }),
        ),
        ("desktop.close-app", "com.apple.Safari", json!({})),
        (
            "desktop.key",
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "press_key", "key": "q", "modifiers": ["cmd"] }),
        ),
        (
            "desktop.key",
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "type_text", "text": "unverified" }),
        ),
        (
            "desktop.key",
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "press_key", "key": "Return" }),
        ),
        (
            "desktop.pointer",
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "click", "x": 200.0, "y": 200.0 }),
        ),
    ] {
        let task = h.spawn(action, target, args);
        let pending = h.pending(1).await;
        if action == "desktop.pointer" {
            assert_eq!(pending[0].detail["risk_tier"], "risky");
            assert_eq!(
                pending[0].detail["risk_reason"],
                "Ungrounded raw coordinate click"
            );
        }
        h.gate
            .decide(&pending[0].id, true, false, "person")
            .unwrap();
        task.await.unwrap().unwrap();
    }
    assert_eq!(h.calls(), 8);
}

#[tokio::test]
async fn guide_only_and_controlled_read_only_tools_run_without_approval_cards() {
    // Guide-only with NO wildcard allow rule: full observe -> screenshot -> overlay flow runs cleanly.
    let guide = setup(ComputerMode::GuideOnly, false);
    for (action, target, args) in [
        ("desktop.list-apps", "", json!(null)),
        ("desktop.list-windows", "com.apple.Safari", json!(null)),
        ("desktop.list-displays", "", json!(null)),
        (
            "desktop.observe-window",
            "",
            json!({ "app_id": "com.apple.Safari" }),
        ),
        ("desktop.screenshot", "", json!({})),
        ("desktop.find", "", json!({ "target": "Search" })),
        ("desktop.wait", "", json!({ "ms": 0 })),
        ("desktop.status", "", json!(null)),
        (
            "overlay.annotate",
            "",
            json!({ "command": { "kind": "clear" } }),
        ),
        ("overlay.draw", "", json!({ "kind": "clear" })),
        ("overlay.clear", "", json!(null)),
        ("overlay.stop", "", json!(null)),
    ] {
        guide
            .act(action, target, args)
            .await
            .unwrap_or_else(|e| panic!("GuideOnly {action} should run without prompt: {e:?}"));
    }
    assert_eq!(guide.calls(), 12);
    assert!(
        guide
            .store
            .pending_for_thread(&guide.scope.thread_id)
            .unwrap()
            .is_empty()
    );

    // Explicit user Ask rule STILL prompts even for Guide-only read-only tools.
    let ask_rule = guide
        .store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Ask,
                kind: ActionKind::Computer,
                pattern: "*".into(),
                engine: None,
                note: None,
            },
            "person",
        )
        .unwrap();
    let ask_task = guide.spawn("desktop.list-apps", "", json!(null));
    let pending = guide.pending(1).await;
    guide
        .gate
        .decide(&pending[0].id, true, false, "person")
        .unwrap();
    ask_task.await.unwrap().unwrap();
    guide.store.delete_rule(&ask_rule.id, "person").unwrap();

    // Controlled mode with NO wildcard allow rule: app-less & read-only tools auto-run,
    // while denied/protected apps are blocked and unconsented mutating actions still prompt.
    let ctrl = setup(ComputerMode::Controlled, false);
    ctrl.grant("notes", "com.apple.Notes", AppConsentDecision::Deny);
    for (action, target, args) in [
        ("desktop.list-apps", "", json!(null)),
        ("desktop.list-displays", "", json!(null)),
        ("desktop.screenshot", "", json!({})),
        (
            "desktop.observe-window",
            "",
            json!({ "app_id": "com.apple.Safari" }),
        ),
        ("desktop.wait", "", json!({ "ms": 0 })),
        ("overlay.clear", "", json!(null)),
    ] {
        ctrl.act(action, target, args)
            .await
            .unwrap_or_else(|e| panic!("Controlled read-only {action} should auto-run: {e:?}"));
    }
    assert_eq!(ctrl.calls(), 6);
    assert!(
        ctrl.store
            .pending_for_thread(&ctrl.scope.thread_id)
            .unwrap()
            .is_empty()
    );

    // Denied app is still blocked even for read-only observation.
    assert!(matches!(
        ctrl.act(
            "desktop.observe-window",
            "",
            json!({ "app_id": "com.apple.Notes" })
        )
        .await,
        Err(CoreError::PolicyDenied(_))
    ));
    // Protected app is still hard-blocked.
    assert!(matches!(
        ctrl.act(
            "desktop.observe-window",
            "",
            json!({ "app_id": "com.1password.1password" })
        )
        .await,
        Err(CoreError::PolicyDenied(_))
    ));
    // Mutating action on unconsented app STILL prompts for consent.
    let launch_task = ctrl.spawn("desktop.launch", "com.apple.Safari", json!({}));
    let pending = ctrl.pending(1).await;
    assert_eq!(pending[0].detail["app_id"], "com.apple.Safari");
    ctrl.gate
        .decide(&pending[0].id, false, false, "person")
        .unwrap();
    assert!(launch_task.await.unwrap().is_err());
}

struct CountingBackend(AtomicUsize, AtomicUsize);

#[async_trait]
impl ComputerBackend for CountingBackend {
    async fn resolve(&self, a: &ComputerAction) -> Result<ResolvedAction> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(ResolvedAction {
            kind: ActionKind::Computer,
            target: a.target.clone(),
            summary: a.action.clone(),
            command: ComputerCommand::Desktop {
                command: a.action.clone(),
                args: vec![],
            },
        })
    }
    async fn resolve_target(&self, _: &ComputerAction) -> Result<Option<ResolvedTarget>> {
        self.1.fetch_add(1, Ordering::SeqCst);
        Ok(None)
    }
    async fn perform(&self, _: &ResolvedAction) -> Result<Value> {
        Ok(json!({ "ok": true }))
    }
    fn status(&self) -> ComputerStatus {
        unreachable!()
    }
}

#[tokio::test]
async fn gate_runs_before_resolve_and_screenshot_and_raw_pointer_are_hardened() {
    let base = setup(ComputerMode::Off, true);
    let backend = Arc::new(CountingBackend(0.into(), 0.into()));
    let gate = Arc::new(ApprovalGate::new(
        base.store.clone(),
        Duration::from_secs(5),
    ));
    let gw = ComputerGateway::new(base.store.clone(), gate, backend.clone());
    let call = |a: &str, t: &str, args: Value| ComputerAction {
        action: a.into(),
        target: t.into(),
        args,
    };

    for act in [
        call("desktop.observe-window", "42", Value::Null),
        call("desktop.screenshot", "", json!({})),
        call("overlay.draw", "", json!({ "kind": "clear" })),
    ] {
        assert!(matches!(
            gw.act(Caller::Run(&base.scope), act).await,
            Err(CoreError::PolicyDenied(_))
        ));
    }
    base.store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: false,
            mode: ComputerMode::Controlled,
            ..Default::default()
        })
        .unwrap();
    assert!(matches!(
        gw.act(
            Caller::Run(&base.scope),
            call("desktop.list-apps", "", Value::Null)
        )
        .await,
        Err(CoreError::PolicyDenied(_))
    ));
    assert_eq!(
        (
            backend.0.load(Ordering::SeqCst),
            backend.1.load(Ordering::SeqCst)
        ),
        (0, 0)
    );

    // desktop.screenshot enforces APP_TARGET_ACTIONS (denied/protected/mismatch) & honest MIME.
    assert_eq!(
        extract_app_id(&call("desktop.screenshot", "com.apple.Notes", Value::Null)),
        Some("com.apple.Notes".into())
    );
    let h = setup(ComputerMode::Controlled, true);
    h.grant("notes", "com.apple.Notes", AppConsentDecision::Deny);
    assert!(matches!(
        h.act("desktop.screenshot", "com.apple.Notes", Value::Null)
            .await,
        Err(CoreError::PolicyDenied(_))
    ));
    assert!(matches!(
        h.act("desktop.screenshot", "com.1password.1password", Value::Null)
            .await,
        Err(CoreError::PolicyDenied(_))
    ));
    assert!(matches!(
        h.act(
            "desktop.screenshot",
            "com.apple.Notes",
            json!({ "app_id": "com.apple.Safari" })
        )
        .await,
        Err(CoreError::Invalid(_))
    ));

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
        id: 55,
        app_id: "com.apple.Safari".into(),
        pid: 100,
        title: "Docs".into(),
        bounds: Rect::new(0.0, 0.0, 1280.0, 800.0),
        is_focused: true,
        is_minimized: false,
    });
    let ngw = ComputerGateway::new(
        h.store.clone(),
        h.gate.clone(),
        Arc::new(LocalBackend::with_driver(
            ComputerConfig::default(),
            driver.clone(),
        )),
    );
    for (bytes, expected_mime) in [
        (vec![0xFF, 0xD8, 0xFF, 0xE0], "image/jpeg"),
        (vec![0x89, 0x50, 0x4E, 0x47], "image/png"),
    ] {
        driver.set_screenshot(
            55,
            WindowScreenshot {
                png_bytes: bytes,
                width: 1280,
                height: 800,
                scale_factor: 2.0,
            },
        );
        let res = ngw
            .act(
                Caller::Run(&h.scope),
                call("desktop.screenshot", "55", Value::Null),
            )
            .await
            .unwrap();
        assert_eq!(res.data["mime_type"], expected_mime);
        assert_eq!(res.data["scale_factor"], 2.0);
    }

    // Raw coordinate pointer clicks & drags classify as Risky even with a spoofed harmless target.
    let rt = ResolvedTarget {
        app_id: "com.apple.Safari".into(),
        bundle_id: Some("com.apple.Safari".into()),
        app_name: Some("Safari".into()),
        window_title: Some("Docs".into()),
        window_id: Some(55),
    };
    for args in [
        json!({ "kind": "click", "x": 100.0, "y": 200.0 }),
        json!({ "kind": "click", "x": 100.0, "y": 200.0, "target": "Settings" }),
        json!({ "kind": "double_click", "x": 100.0, "y": 200.0 }),
        json!({ "kind": "right_click", "x": 100.0, "y": 200.0 }),
        json!({ "kind": "drag", "from_x": 1.0, "from_y": 2.0, "to_x": 3.0, "to_y": 4.0 }),
    ] {
        assert_eq!(
            classify_computer_action(&call("desktop.pointer", "55", args), Some(&rt), None),
            ActionRiskTier::Risky {
                reason: "Ungrounded raw coordinate click".into()
            }
        );
    }

    // Metadata `app` key is also recognized for app-target policy checks.
    assert_eq!(
        extract_app_id(&call(
            "desktop.screenshot",
            "",
            json!({ "app": "com.1password.1password" })
        )),
        Some("com.1password.1password".into())
    );
}

#[tokio::test]
async fn remembered_coarse_pointer_allow_rule_never_bypasses_risky_raw_coordinate_clicks() {
    use AppConsentDecision as D;
    let h = setup(ComputerMode::Controlled, false);
    h.grant("com.apple.Safari", "com.apple.Safari", D::AlwaysAllow);

    // Pre-existing legacy `=pointer` and `=pointer win-2` Allow rules from older remember=true flows.
    for pattern in ["=pointer", "=pointer win-2"] {
        h.store
            .add_rule(
                &CreatePolicyRule {
                    effect: PolicyEffect::Allow,
                    kind: ActionKind::Computer,
                    pattern: pattern.into(),
                    engine: None,
                    note: None,
                },
                "person",
            )
            .unwrap();
    }

    // 1. Raw (x, y) click STILL prompts as Risky despite AlwaysAllow + legacy `=pointer` rules.
    let task1 = h.spawn(
        "desktop.pointer",
        "",
        json!({ "app_id": "com.apple.Safari", "kind": "click", "x": 100.0, "y": 100.0 }),
    );
    let pending1 = h.pending(1).await;
    assert_eq!(pending1[0].detail["risk_tier"], "risky");
    assert_eq!(
        pending1[0].detail["risk_reason"],
        "Ungrounded raw coordinate click"
    );
    // Even if a caller passes remember=true here, it must not auto-allow future raw clicks.
    h.gate
        .decide(&pending1[0].id, true, true, "person")
        .unwrap();
    task1.await.unwrap().unwrap();

    // 2. Subsequent raw (x, y) clicks (bare and window-scoped) STILL prompt as Risky.
    for (target, args) in [
        (
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "click", "x": 100.0, "y": 100.0 }),
        ),
        (
            "win-2",
            json!({ "app_id": "com.apple.Safari", "window_id": "win-2", "kind": "click", "x": 120.0, "y": 140.0 }),
        ),
    ] {
        let task = h.spawn("desktop.pointer", target, args);
        let pending = h.pending(1).await;
        assert_eq!(pending[0].detail["risk_tier"], "risky");
        assert_eq!(
            pending[0].detail["risk_reason"],
            "Ungrounded raw coordinate click"
        );
        h.gate
            .decide(&pending[0].id, true, false, "person")
            .unwrap();
        task.await.unwrap().unwrap();
    }
    assert_eq!(h.calls(), 3);

    // 3. Explicit literal `=pointer` Deny rule still hard-denies raw pointer clicks.
    h.store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Deny,
                kind: ActionKind::Computer,
                pattern: "=pointer".into(),
                engine: None,
                note: None,
            },
            "person",
        )
        .unwrap();
    let denied = h
        .act(
            "desktop.pointer",
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "click", "x": 10.0, "y": 10.0 }),
        )
        .await;
    assert!(matches!(denied, Err(CoreError::PolicyDenied(_))));
    assert_eq!(h.calls(), 3);
}
