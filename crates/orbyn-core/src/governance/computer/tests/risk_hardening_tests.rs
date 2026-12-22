use std::sync::Arc;
use std::time::Duration;

use orbyn_computer::{
    AxElement, AxTreeSnapshot, FakeDesktopDriver, NativeApp, NativeWindow, NormalizedRect, Rect,
};
use orbyn_contracts::{
    AppConsentDecision, ComputerAction, ComputerMode, ComputerUseConfig,
    UpsertAppConsentGrantRequest,
};
use serde_json::{Value, json};

use super::hint::{MAX_CACHED_WINDOWS, SnapshotCache, resolve_element_label_hint};
use super::{ActionRiskTier, classify_computer_action};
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

fn safari_target() -> ResolvedTarget {
    ResolvedTarget {
        app_id: "com.apple.Safari".into(),
        bundle_id: Some("com.apple.Safari".into()),
        app_name: Some("Safari".into()),
        window_title: Some("GitHub".into()),
        window_id: Some(42),
    }
}

fn ax_elem(id: &str, role: &str, title: Option<&str>, y: f64) -> AxElement {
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
        is_secure: false,
        actions: vec!["AXPress".into()],
        depth: 1,
        children: Vec::new(),
    }
}

struct HardeningHarness {
    store: Arc<Store>,
    driver: Arc<FakeDesktopDriver>,
    gateway: Arc<ComputerGateway>,
    gate: Arc<ApprovalGate>,
    scope: RunScope,
    _dir: TempDir,
}

impl HardeningHarness {
    fn new(always_allow_safari: bool) -> Self {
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
                title: "risk-hardening".into(),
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
                ax_elem("e-nav", "AXButton", Some("Sender list"), 100.0),
                ax_elem("e-delete", "AXButton", Some("Delete repository"), 160.0),
                ax_elem("e-send", "AXButton", Some("Send message"), 220.0),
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
        if always_allow_safari {
            store
                .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
                    app_id: "com.apple.Safari".into(),
                    bundle_or_aumid: "com.apple.Safari".into(),
                    display_name: "Safari".into(),
                    icon_data_url: None,
                    decision: AppConsentDecision::AlwaysAllow,
                })
                .unwrap();
        }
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
fn space_and_multi_token_press_fail_closed_to_risky() {
    let rt = safari_target();
    for action in [
        req(
            "desktop.key",
            "42",
            json!({ "kind": "press_key", "key": "space" }),
        ),
        req(
            "desktop.key",
            "42",
            json!({ "kind": "press_key", "key": "space", "modifiers": ["shift"] }),
        ),
        req(
            "desktop.key",
            "42",
            json!({ "kind": "press_key", "key": "tab enter" }),
        ),
        req("desktop.press", "tab", json!(["enter"])),
        req("desktop.press", "", json!(["tab", "enter"])),
        req(
            "desktop.press",
            "",
            json!({ "key": "tab", "argv": ["enter"] }),
        ),
        req("desktop.press", "tab enter", Value::Null),
    ] {
        let tier = classify_computer_action(&action, Some(&rt), None);
        assert!(
            tier.is_risky(),
            "expected Risky for {action:?}, got {tier:?}"
        );
    }
}

#[test]
fn camel_case_identifiers_match_risky_while_harmless_stay_safe() {
    let rt = safari_target();
    for (label, verb) in [
        ("sendMessage", "send"),
        ("deleteItem", "delete"),
        ("SignOutButton", "sign out"),
        ("placeOrderBtn", "place order"),
        ("confirmPaymentNow", "confirm payment"),
    ] {
        let click = req(
            "desktop.pointer",
            "42",
            json!({ "kind": "click", "target": label }),
        );
        let tier = classify_computer_action(&click, Some(&rt), None);
        assert!(
            matches!(&tier, ActionRiskTier::Risky { reason } if reason.contains(verb)),
            "expected Risky({verb}) for `{label}`, got {tier:?}"
        );
    }
    for harmless in ["SenderList", "DeploymentDocs", "SettingsTab"] {
        let click = req(
            "desktop.pointer",
            "42",
            json!({ "kind": "click", "target": harmless }),
        );
        assert_eq!(
            classify_computer_action(&click, Some(&rt), None),
            ActionRiskTier::Safe,
            "expected Safe for `{harmless}`"
        );
    }
}

#[test]
fn ax_action_with_snapshot_ref_and_missing_label_fails_closed_to_risky() {
    let rt = safari_target();
    let ax = req(
        "desktop.ax-action",
        "42",
        json!({ "snapshot_id": "snap-uncached", "element_id": "e-unknown", "action": "press" }),
    );
    let tier = classify_computer_action(&ax, Some(&rt), None);
    assert!(
        tier.is_risky(),
        "uncached ax-action must fail closed: {tier:?}"
    );
}

#[test]
fn snapshot_cache_caps_at_16_windows_and_evicts_oldest() {
    let cache = SnapshotCache::default();
    for wid in 1..=(MAX_CACHED_WINDOWS as u64 + 3) {
        cache.insert(AxTreeSnapshot {
            snapshot_id: format!("s-{wid}"),
            window_id: wid,
            elements: vec![ax_elem("e1", "AXButton", Some("Next"), 10.0)],
            truncated: false,
            max_depth_reached: 1,
        });
    }
    assert_eq!(cache.len(), MAX_CACHED_WINDOWS);
    assert!(!cache.contains_window(1));
    assert!(!cache.contains_window(2));
    assert!(!cache.contains_window(3));
    assert!(cache.contains_window(4));
    assert!(cache.contains_window(MAX_CACHED_WINDOWS as u64 + 3));
}

#[tokio::test]
async fn find_populates_cache_and_cache_miss_plus_bogus_element_id_fail_closed() {
    let h = HardeningHarness::new(true);
    let sf = |action: &str, mut args: Value| {
        args["app_id"] = json!("com.apple.Safari");
        args["window_id"] = json!(42);
        req(action, "42", args)
    };

    // 1. `desktop.find` populates SnapshotCache so follow-up `ax-action` catches risky label.
    let found = h
        .gateway
        .act(
            Caller::Run(&h.scope),
            sf("desktop.find", json!({ "target": "Send message" })),
        )
        .await
        .expect("find is Safe");
    let snap_id = found.data["snapshot_id"].as_str().unwrap().to_owned();
    let elem_id = found.data["element_id"].as_str().unwrap().to_owned();

    let send_task = h.spawn(sf(
        "desktop.ax-action",
        json!({ "snapshot_id": snap_id, "element_id": elem_id, "action": "press" }),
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
    assert_eq!(h.driver.recorded_actions().len(), 1);

    // 2. Cache miss (`snapshot_id` not in SnapshotCache) fails closed to Risky under AlwaysAllow.
    let miss_task = h.spawn(sf(
        "desktop.ax-action",
        json!({ "snapshot_id": "stale-or-uncached", "element_id": "e-nav", "action": "press" }),
    ));
    let pending = h.pending(1).await;
    assert_eq!(pending[0].detail["risk_tier"], "risky");
    h.gate
        .decide(&pending[0].id, false, false, "person")
        .unwrap();
    assert!(miss_task.await.unwrap().is_err());

    // 3. Unpaired bogus `element_id` (no `snapshot_id`) + semantic `target: "second button"`
    //    must ignore `element_id: "e-nav"` and resolve `"second button"` -> `"Delete repository"`.
    let bogus_task = h.spawn(sf(
        "desktop.ax-action",
        json!({ "element_id": "e-nav", "target": "second button", "action": "press" }),
    ));
    let pending = h.pending(1).await;
    assert_eq!(pending[0].detail["risk_tier"], "risky");
    assert_eq!(
        pending[0].detail["risk_reason"],
        "Risky action: target 'Delete repository' matches 'delete'"
    );
    h.gate
        .decide(&pending[0].id, false, false, "person")
        .unwrap();
    assert!(bogus_task.await.unwrap().is_err());
}

#[tokio::test]
async fn element_value_is_redacted_and_pointer_coords_skip_observe() {
    let driver = FakeDesktopDriver::new();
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
        title: "Editor".into(),
        bounds: Rect::new(0.0, 0.0, 1200.0, 800.0),
        is_focused: true,
        is_minimized: false,
    });
    let mut val_el = ax_elem("e-val", "AXTextField", None, 100.0);
    val_el.value = Some("private-user-draft delete-me".into());
    driver.set_window_elements(42, vec![val_el]);

    let cache = SnapshotCache::default();
    let rt = safari_target();

    // Pointer with explicit x & y must NOT call observe_window or populate cache.
    let coord_ptr = req(
        "desktop.pointer",
        "42",
        json!({ "kind": "click", "x": 100.0, "y": 100.0, "element_id": "e-val", "target": "Editor" }),
    );
    assert_eq!(
        resolve_element_label_hint(&driver, &cache, &coord_ptr, Some(&rt), false).await,
        None
    );
    assert_eq!(cache.len(), 0);

    // Element with risky word only in `el.value` returns redacted marker, never raw value.
    cache.insert(AxTreeSnapshot {
        snapshot_id: "s-val".into(),
        window_id: 42,
        elements: vec![AxElement {
            value: Some("private-user-draft delete-me".into()),
            ..ax_elem("e-val", "AXTextField", None, 100.0)
        }],
        truncated: false,
        max_depth_reached: 1,
    });
    let ax = req(
        "desktop.ax-action",
        "42",
        json!({ "snapshot_id": "s-val", "element_id": "e-val", "action": "press" }),
    );
    let hint = resolve_element_label_hint(&driver, &cache, &ax, Some(&rt), false)
        .await
        .expect("redacted hint");
    assert!(
        !hint.contains("private-user-draft"),
        "raw el.value leaked: {hint}"
    );
    let tier = classify_computer_action(&ax, Some(&rt), Some(&hint));
    assert!(
        matches!(&tier, ActionRiskTier::Risky { reason } if reason.contains("delete") && !reason.contains("private-user-draft")),
        "expected redacted Risky reason, got {tier:?}"
    );
}

#[tokio::test]
async fn unconsented_app_skips_ax_scrape_and_protected_window_blocks_before_observe() {
    // 1. Unconsented app (`app_consent == Some("ask")`): surfaces approval without scraping AX.
    let h = HardeningHarness::new(false);
    let task = h.spawn(req(
        "desktop.pointer",
        "42",
        json!({ "app_id": "com.apple.Safari", "window_id": 42, "kind": "click", "target": "second button" }),
    ));
    let pending = h.pending(1).await;
    // Because AX was not scraped for an unconsented app, `"second button"` did not resolve to `"Delete repository"`.
    assert_eq!(pending[0].detail["risk_tier"], "safe");
    h.gate
        .decide(&pending[0].id, false, false, "person")
        .unwrap();
    assert!(task.await.unwrap().is_err());

    // 2. When `resolved_target.window_id` is None and the app's focused window has a protected title,
    //    `resolve_element_label_hint` returns a protected marker without calling `observe_window`.
    let driver = FakeDesktopDriver::new();
    driver.add_app(NativeApp {
        id: "com.apple.Safari".into(),
        name: "Safari".into(),
        pid: 100,
        bundle_id: Some("com.apple.Safari".into()),
        icon_png: None,
        is_active: true,
    });
    driver.add_window(NativeWindow {
        id: 77,
        app_id: "com.apple.Safari".into(),
        pid: 100,
        title: "1Password — Edit Password".into(),
        bounds: Rect::new(0.0, 0.0, 1200.0, 800.0),
        is_focused: true,
        is_minimized: false,
    });
    let cache = SnapshotCache::default();
    let app_only_rt = ResolvedTarget {
        app_id: "com.apple.Safari".into(),
        bundle_id: Some("com.apple.Safari".into()),
        app_name: Some("Safari".into()),
        window_title: None,
        window_id: None,
    };
    let click = req(
        "desktop.pointer",
        "",
        json!({ "app_id": "com.apple.Safari", "kind": "click", "target": "Continue" }),
    );
    let hint = resolve_element_label_hint(&driver, &cache, &click, Some(&app_only_rt), false).await;
    assert_eq!(cache.len(), 0, "must not observe protected window");
    assert!(
        classify_computer_action(&click, Some(&app_only_rt), hint.as_deref()).is_forbidden(),
        "protected window title must classify as Forbidden, got hint={hint:?}"
    );
}

#[tokio::test]
async fn focused_element_verification_governs_type_return_and_set_value_fail_closed() {
    let h = HardeningHarness::new(true);
    let sf = |action: &str, mut args: Value| {
        args["app_id"] = json!("com.apple.Safari");
        args["window_id"] = json!(42);
        req(action, "42", args)
    };
    let mk_focus = |id: &str, role: &str, title: Option<&str>, is_secure: bool| {
        let mut el = ax_elem(id, role, title, 80.0);
        el.focused = true;
        el.is_secure = is_secure;
        el
    };
    let key_pair = |spoof: Option<(&str, &str)>| {
        let mk = |mut args: Value| {
            if let Some((sid, eid)) = spoof {
                args["snapshot_id"] = json!(sid);
                args["element_id"] = json!(eid);
            }
            sf("desktop.key", args)
        };
        [
            mk(json!({ "kind": "type_text", "text": "hi" })),
            mk(json!({ "kind": "press_key", "key": "Return" })),
        ]
    };
    let no_pending = || h.store.pending_for_thread(&h.scope.thread_id).unwrap();
    let assert_risky = |act: ComputerAction, case: &'static str| {
        let h = &h;
        async move {
            let task = h.spawn(act);
            let pending = h.pending(1).await;
            assert_eq!(pending[0].detail["risk_tier"], "risky", "case {case}");
            h.gate
                .decide(&pending[0].id, false, false, "person")
                .unwrap();
            assert!(task.await.unwrap().is_err(), "case {case}");
        }
    };

    // (a) Verified non-sensitive focused field ("Address and Search") auto-runs type & Return.
    let url_focused = mk_focus("e-url", "AXTextField", Some("Address and Search"), false);
    h.driver.set_window_elements(42, vec![url_focused]);
    for act in key_pair(None) {
        h.gateway.act(Caller::Run(&h.scope), act).await.unwrap();
    }
    assert!(no_pending().is_empty());
    assert_eq!(h.driver.recorded_actions().len(), 2);

    // Cache harmless `(cached_sid, "e-url")` in SnapshotCache to test spoof-resistance below.
    let find = sf("desktop.find", json!({ "target": "Address and Search" }));
    let found = h.gateway.act(Caller::Run(&h.scope), find).await.unwrap();
    let cached_sid = found.data["snapshot_id"].as_str().unwrap().to_owned();
    assert_eq!(found.data["element_id"].as_str(), Some("e-url"));
    let spoof = Some((cached_sid.as_str(), "e-url"));
    let url_unfocused = || ax_elem("e-url", "AXTextField", Some("Address and Search"), 80.0);

    // (b) Focused AXSecureTextField hard-blocks as Forbidden even with spoofed harmless snapshot ref.
    let pw = mk_focus("e-pw", "AXSecureTextField", None, true);
    h.driver.set_window_elements(42, vec![url_unfocused(), pw]);
    for act in key_pair(None).into_iter().chain(key_pair(spoof)) {
        let err = h.gateway.act(Caller::Run(&h.scope), act).await.unwrap_err();
        assert!(matches!(err, crate::error::CoreError::PolicyDenied(_)));
    }
    assert!(no_pending().is_empty());

    // (c) Focused "Pay $50" (plain + spoofed snapshot ref), "CVV", unlabeled, and none -> Risky.
    let pay = mk_focus("e1", "AXButton", Some("Pay $50"), false);
    h.driver.set_window_elements(42, vec![url_unfocused(), pay]);
    for act in key_pair(None).into_iter().chain(key_pair(spoof)) {
        assert_risky(act, "Pay $50").await;
    }
    let cvv = mk_focus("e2", "AXTextField", Some("CVV"), false);
    let blank = mk_focus("e3", "AXTextField", None, false);
    for (case, elems) in [
        ("CVV", vec![cvv]),
        ("unlabeled", vec![blank]),
        ("none", vec![]),
    ] {
        h.driver.set_window_elements(42, elems);
        for act in key_pair(None) {
            assert_risky(act, case).await;
        }
    }

    // (d) Semantic `set_value` whose target cannot be resolved fails closed to Risky.
    h.driver.set_window_elements(42, Vec::new());
    let set_val = sf(
        "desktop.ax-action",
        json!({ "action": "set_value", "target": "Missing input", "text": "abc" }),
    );
    assert_risky(set_val, "unresolved set_value").await;
}
