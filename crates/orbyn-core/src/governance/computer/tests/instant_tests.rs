use std::sync::Arc;
use std::time::{Duration, Instant};

use orbyn_computer::{
    FakeDesktopDriver, KeyAction, KeyModifier, NativeApp, NativeWindow, PointerAction,
    PointerButton, RecordedAction, Rect,
};
use orbyn_contracts::{
    ActionKind, AppConsentDecision, ComputerMode, ComputerUseConfig, CreatePolicyRule,
    PermissionMode, PolicyEffect, UpsertAppConsentGrantRequest,
};

use super::*;
use crate::governance::approvals::{ApprovalGate, RunScope};
use crate::governance::computer::{ComputerConfig, ComputerGateway, LocalBackend};
use crate::store::{Admission, NewProject, NewThread, Store};
use crate::testing::TempDir;

struct GatewayHarness {
    _dir: TempDir,
    store: Arc<Store>,
    driver: Arc<FakeDesktopDriver>,
    gateway: ComputerGateway,
    scope: RunScope,
}

impl GatewayHarness {
    fn new(mode: ComputerMode) -> Self {
        let dir = TempDir::new();
        let store = Arc::new(Store::open(&dir.path().join("db"), "enc").unwrap());
        let project = store
            .add_project(NewProject {
                path: "/p",
                name: "p",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        store.trust_project(&project.id, "t").unwrap();
        let thread = store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "t".into(),
                engine: "fake".into(),
                model: None,
                cwd: "/p".into(),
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
                pointer_pause: true,
                double_esc_abort: true,
            })
            .unwrap();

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

        let backend = Arc::new(LocalBackend::with_driver(
            ComputerConfig::default(),
            driver.clone(),
        ));
        let gate = Arc::new(ApprovalGate::new(store.clone(), Duration::from_secs(5)));
        let gateway = ComputerGateway::new(store.clone(), gate, backend);
        let scope = RunScope {
            run_id: run.id,
            thread_id: thread.id,
            project_id: project.id,
            engine: "fake".into(),
            family: "fake".into(),
            write_scope: None,
            mode: PermissionMode::Supervised,
        };
        Self {
            _dir: dir,
            store,
            driver,
            gateway,
            scope,
        }
    }

    fn set_mode(&self, mode: ComputerMode) {
        self.store
            .save_computer_use_config(&ComputerUseConfig {
                enabled: mode != ComputerMode::Off,
                mode,
                pointer_pause: true,
                double_esc_abort: true,
            })
            .unwrap();
    }

    fn grant(&self, app_id: &str, decision: AppConsentDecision) {
        self.store
            .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
                app_id: app_id.into(),
                bundle_or_aumid: app_id.into(),
                display_name: app_id.into(),
                icon_data_url: None,
                decision,
            })
            .unwrap();
    }
}

#[test]
fn scroll_variants_and_polite_prefixes_parse_deterministically() {
    let mem = InstantScrollMemory::new();
    let now = Instant::now();
    let mac_cases = [
        ("scroll up", 360.0),
        ("scroll down", -360.0),
        ("please scroll down 8", -960.0),
        ("hey orbyn scroll up three", 360.0),
        ("can you scroll down a little", -120.0),
        ("hey orbyn please scroll up a lot.", 1080.0),
        ("scroll down page", -720.0),
        ("scroll up half page", 360.0),
        ("scroll down 2 pages", -1440.0),
        ("scroll up 100", 4800.0),
    ];
    for (phrase, expected_delta) in mac_cases {
        let plan = match_instant_command(phrase, &mem, InstantPlatform::MacOs, now)
            .unwrap_or_else(|| panic!("expected macOS match for `{phrase}`"));
        assert_eq!(plan.kind, InstantCommandKind::Scroll, "{phrase}");
        assert_eq!(plan.actions[0].action, "desktop.pointer");
        assert_eq!(plan.actions[0].args["delta_y"], expected_delta, "{phrase}");
    }
    for (phrase, expected_delta) in [
        ("scroll down", -5.0),
        ("scroll down a little", -2.0),
        ("scroll down page", -12.0),
        ("scroll up 100", 50.0),
    ] {
        let plan = match_instant_command(phrase, &mem, InstantPlatform::Other, now)
            .unwrap_or_else(|| panic!("expected non-macOS match for `{phrase}`"));
        assert_eq!(plan.actions[0].args["delta_y"], expected_delta, "{phrase}");
    }
}

#[test]
fn scroll_repeat_memory_respects_15_second_window() {
    let t0 = Instant::now();
    let mut mem = InstantScrollMemory::new();

    for phrase in ["again", "a little more", "another page"] {
        assert!(match_instant_command(phrase, &mem, InstantPlatform::MacOs, t0).is_none());
    }

    mem.record(ScrollDirection::Down, -480.0, t0);
    let within = t0 + Duration::from_secs(14);
    let again = match_instant_command("again", &mem, InstantPlatform::MacOs, within).unwrap();
    assert_eq!(again.kind, InstantCommandKind::ScrollRepeat);
    assert_eq!(again.actions[0].args["delta_y"], -480.0);

    let little =
        match_instant_command("a little more", &mem, InstantPlatform::MacOs, within).unwrap();
    assert_eq!(little.actions[0].args["delta_y"], -120.0);
    let little_other =
        match_instant_command("a little more", &mem, InstantPlatform::Other, within).unwrap();
    assert_eq!(little_other.actions[0].args["delta_y"], -2.0);

    let page = match_instant_command("another page", &mem, InstantPlatform::MacOs, within).unwrap();
    assert_eq!(page.actions[0].args["delta_y"], -720.0);

    let at_boundary = t0 + SCROLL_REPEAT_WINDOW;
    assert!(match_instant_command("again", &mem, InstantPlatform::MacOs, at_boundary).is_some());

    let expired = t0 + SCROLL_REPEAT_WINDOW + Duration::from_secs(1);
    for phrase in ["again", "a little more", "another page"] {
        assert!(
            match_instant_command(phrase, &mem, InstantPlatform::MacOs, expired).is_none(),
            "{phrase} should expire after 15s"
        );
    }
}

#[test]
fn shortcuts_use_platform_appropriate_macos_vs_non_macos_modifiers() {
    let mem = InstantScrollMemory::new();
    let now = Instant::now();

    let cases: &[(&str, (&str, &[&str]), (&str, &[&str]))] = &[
        ("next tab", ("]", &["cmd", "shift"]), ("tab", &["ctrl"])),
        (
            "previous tab",
            ("[", &["cmd", "shift"]),
            ("tab", &["ctrl", "shift"]),
        ),
        ("new tab", ("t", &["cmd"]), ("t", &["ctrl"])),
        ("reload", ("r", &["cmd"]), ("r", &["ctrl"])),
        ("go back", ("[", &["cmd"]), ("left", &["alt"])),
        ("go forward", ("]", &["cmd"]), ("right", &["alt"])),
        ("zoom in", ("=", &["cmd"]), ("=", &["ctrl"])),
        ("zoom out", ("-", &["cmd"]), ("-", &["ctrl"])),
        ("find", ("f", &["cmd"]), ("f", &["ctrl"])),
        ("undo", ("z", &["cmd"]), ("z", &["ctrl"])),
    ];

    for &(phrase, (mac_key, mac_mods), (other_key, other_mods)) in cases {
        let mac = match_instant_command(phrase, &mem, InstantPlatform::MacOs, now)
            .unwrap_or_else(|| panic!("macOS `{phrase}`"));
        assert_eq!(mac.kind, InstantCommandKind::Shortcut);
        assert_eq!(mac.actions[0].args["key"], mac_key, "mac `{phrase}`");
        assert_eq!(
            mac.actions[0].args["modifiers"],
            json!(mac_mods),
            "mac `{phrase}`"
        );

        let other = match_instant_command(phrase, &mem, InstantPlatform::Other, now)
            .unwrap_or_else(|| panic!("other `{phrase}`"));
        assert_eq!(other.actions[0].args["key"], other_key, "other `{phrase}`");
        assert_eq!(
            other.actions[0].args["modifiers"],
            json!(other_mods),
            "other `{phrase}`"
        );
    }
}

#[test]
fn open_press_click_and_type_match_valid_inputs_and_reject_unsafe_ones() {
    let mem = InstantScrollMemory::new();
    let now = Instant::now();

    let open = match_instant_command("please open Safari", &mem, InstantPlatform::MacOs, now)
        .expect("open Safari");
    assert_eq!(open.kind, InstantCommandKind::LaunchApp);
    assert_eq!(open.actions[0].action, "desktop.launch");
    assert_eq!(open.actions[0].target, "Safari");

    let open_multi = match_instant_command("open Google Chrome", &mem, InstantPlatform::MacOs, now)
        .expect("open Google Chrome");
    assert_eq!(open_multi.actions[0].target, "Google Chrome");

    for bad_open in [
        "open -a Safari",
        "open Safari --private",
        "open /Applications/Safari.app",
        "open ../etc/passwd",
        "open C:\\Windows\\cmd.exe",
        "open the browser",
        "open my inbox",
        "open new window",
        "open a terminal",
        "open",
    ] {
        assert!(
            match_instant_command(bad_open, &mem, InstantPlatform::MacOs, now).is_none(),
            "`{bad_open}` must be rejected"
        );
    }

    let chord = match_instant_command("press cmd+t", &mem, InstantPlatform::MacOs, now).unwrap();
    assert_eq!(chord.kind, InstantCommandKind::KeyChord);
    assert_eq!(chord.actions[0].args["key"], "t");
    assert_eq!(chord.actions[0].args["modifiers"], json!(["cmd"]));

    let enter = match_instant_command("press enter", &mem, InstantPlatform::MacOs, now).unwrap();
    assert_eq!(enter.actions[0].args["key"], "enter");
    assert_eq!(enter.actions[0].args["modifiers"], json!([]));

    let esc = match_instant_command("press escape", &mem, InstantPlatform::MacOs, now).unwrap();
    assert_eq!(esc.actions[0].args["key"], "escape");
    assert!(
        match_instant_command("press the red button", &mem, InstantPlatform::MacOs, now).is_none()
    );

    for (phrase, kind) in [
        ("click", "click"),
        ("double click", "double_click"),
        ("right click", "right_click"),
    ] {
        let p = match_instant_command(phrase, &mem, InstantPlatform::MacOs, now).unwrap();
        assert_eq!(p.kind, InstantCommandKind::Click);
        assert_eq!(p.actions[0].args["kind"], kind);
    }

    let typed =
        match_instant_command("type Hello World", &mem, InstantPlatform::MacOs, now).unwrap();
    assert_eq!(typed.kind, InstantCommandKind::TypeText);
    assert_eq!(typed.actions[0].args["kind"], "type_text");
    assert_eq!(typed.actions[0].args["text"], "Hello World");

    // `type` preserves trailing `.` and `"please"` inside the typed payload.
    let typed_please = match_instant_command(
        "please type hello please",
        &mem,
        InstantPlatform::MacOs,
        now,
    )
    .unwrap();
    assert_eq!(typed_please.actions[0].args["text"], "hello please");
    let typed_dot = match_instant_command("type v1.0.", &mem, InstantPlatform::MacOs, now).unwrap();
    assert_eq!(typed_dot.actions[0].args["text"], "v1.0.");
}

#[test]
fn anti_false_positive_guard_rejects_tasky_and_punctuated_phrases() {
    let mem = InstantScrollMemory::new();
    let now = Instant::now();
    let rejected = "\
open Safari and search for Rust|open Safari or Chrome|type table of contents|\
scroll down but stop|click when ready|scroll down while reading|find where error|\
click also submit|open via terminal|find using regex|scroll down then click|\
click in Safari|type hello into search|click on Submit|go back to home|\
open Notes with draft|find for budget|scroll down from top|click at center|\
type about us|scroll down after loading|undo before saving|scroll down until bottom|\
click so it opens|click that button|open which app|reload if needed|\
zoom in on the chart|scroll down, click|open Safari; reload|type note: hello|\
click now!|can you scroll down?|scroll down. click.";
    for phrase in rejected.split('|') {
        assert!(
            match_instant_command(phrase, &mem, InstantPlatform::MacOs, now).is_none(),
            "`{phrase}` must return None and fall through to LLM"
        );
    }
}

#[tokio::test]
async fn try_execute_instant_enforces_4_layer_policy_and_audits_via_fake_driver() {
    let h = GatewayHarness::new(ComputerMode::Off);
    let t0 = Instant::now();

    // Non-matching multi-step prompt returns Ok(None) with zero driver calls.
    assert!(
        h.gateway
            .try_execute_instant_at(
                &h.scope,
                "open Safari and search for Rust",
                InstantPlatform::MacOs,
                t0,
            )
            .await
            .unwrap()
            .is_none()
    );
    assert!(h.driver.recorded_actions().is_empty());

    // Layer 1 (Off): denies instant scroll and does NOT record scroll memory.
    assert!(
        h.gateway
            .try_execute_instant_at(&h.scope, "scroll down", InstantPlatform::MacOs, t0)
            .await
            .is_err()
    );
    assert!(h.driver.recorded_actions().is_empty());

    // Layer 2 (GuideOnly): denies mutating instant commands.
    h.set_mode(ComputerMode::GuideOnly);
    assert!(
        h.gateway
            .try_execute_instant_at(&h.scope, "scroll down", InstantPlatform::MacOs, t0)
            .await
            .is_err()
    );
    assert!(h.driver.recorded_actions().is_empty());

    // Layer 4 (Controlled without consent): denies instant commands.
    h.set_mode(ComputerMode::Controlled);
    assert!(
        h.gateway
            .try_execute_instant_at(&h.scope, "scroll down", InstantPlatform::MacOs, t0)
            .await
            .is_err()
    );
    // Still no scroll memory because previous scrolls were denied.
    assert!(
        h.gateway
            .try_execute_instant_at(&h.scope, "again", InstantPlatform::MacOs, t0)
            .await
            .unwrap()
            .is_none()
    );

    // Layer 3 (Protected app): opening 1Password is hard-blocked.
    assert!(
        h.gateway
            .try_execute_instant_at(&h.scope, "open 1Password", InstantPlatform::MacOs, t0)
            .await
            .is_err()
    );

    // Explicit Deny consent blocks Safari.
    h.grant("com.apple.Safari", AppConsentDecision::Deny);
    assert!(
        h.gateway
            .try_execute_instant_at(&h.scope, "scroll down", InstantPlatform::MacOs, t0)
            .await
            .is_err()
    );

    // AlwaysAllow permits scroll, repeat within 15s, shortcut, click, and redacted type.
    h.grant("com.apple.Safari", AppConsentDecision::AlwaysAllow);
    let scrolled = h
        .gateway
        .try_execute_instant_at(&h.scope, "scroll down 4", InstantPlatform::MacOs, t0)
        .await
        .unwrap()
        .expect("scroll executed");
    assert_eq!(scrolled.results.len(), 1);
    assert!(scrolled.results[0].ok);

    let repeated = h
        .gateway
        .try_execute_instant_at(
            &h.scope,
            "a little more",
            InstantPlatform::MacOs,
            t0 + Duration::from_secs(5),
        )
        .await
        .unwrap()
        .expect("repeat scroll executed");
    assert_eq!(repeated.plan.kind, InstantCommandKind::ScrollRepeat);

    // Repeat outside 15s returns Ok(None).
    assert!(
        h.gateway
            .try_execute_instant_at(
                &h.scope,
                "again",
                InstantPlatform::MacOs,
                t0 + Duration::from_secs(21),
            )
            .await
            .unwrap()
            .is_none()
    );

    h.gateway
        .try_execute_instant_at(&h.scope, "new tab", InstantPlatform::MacOs, t0)
        .await
        .unwrap()
        .expect("new tab");

    h.gateway
        .try_execute_instant_at(&h.scope, "double click", InstantPlatform::MacOs, t0)
        .await
        .unwrap()
        .expect("double click");

    h.gateway
        .try_execute_instant_at(&h.scope, "type top-secret-val", InstantPlatform::MacOs, t0)
        .await
        .unwrap()
        .expect("type text");

    let recorded = h.driver.recorded_actions();
    assert_eq!(recorded.len(), 5, "{recorded:?}");
    assert!(matches!(
        &recorded[0],
        RecordedAction::Pointer {
            window_id: 42,
            action: PointerAction::Scroll { delta_y, .. }
        } if (*delta_y - (-480.0)).abs() < f64::EPSILON
    ));
    assert!(matches!(
        &recorded[1],
        RecordedAction::Pointer {
            window_id: 42,
            action: PointerAction::Scroll { delta_y, .. }
        } if (*delta_y - (-120.0)).abs() < f64::EPSILON
    ));
    assert!(matches!(
        &recorded[2],
        RecordedAction::Key {
            window_id: 42,
            action: KeyAction::Press { key, modifiers }
        } if key == "t" && modifiers == &[KeyModifier::Meta]
    ));
    assert!(matches!(
        &recorded[3],
        RecordedAction::Pointer {
            window_id: 42,
            action: PointerAction::Click {
                button: PointerButton::Left,
                click_count: 2,
                ..
            }
        }
    ));
    assert!(matches!(
        &recorded[4],
        RecordedAction::Key {
            window_id: 42,
            action: KeyAction::TypeText { text }
        } if text == "top-secret-val"
    ));

    // Audit log recorded actions and redacted the typed payload.
    let audit = h.store.list_audit(Some(&h.scope.thread_id), 100).unwrap();
    let serialized = serde_json::to_string(&audit).unwrap();
    assert!(audit.iter().any(|row| row.action == "computer.act"));
    assert!(
        !serialized.contains("top-secret-val"),
        "typed text leaked into audit log"
    );
}

#[tokio::test]
async fn foreground_protected_app_blocks_instant_scroll_click_and_shortcuts() {
    let h = GatewayHarness::new(ComputerMode::Controlled);
    h.grant("com.apple.Safari", AppConsentDecision::AlwaysAllow);
    // Switch foreground active window to protected password manager (1Password).
    {
        let handle = h.driver.state_handle();
        let mut st = handle.lock().unwrap();
        for app in &mut st.apps {
            app.is_active = false;
        }
        st.apps.push(NativeApp {
            id: "com.1password.1password".into(),
            name: "1Password".into(),
            pid: 9999,
            bundle_id: Some("com.1password.1password".into()),
            icon_png: None,
            is_active: true,
        });
        st.windows.push(NativeWindow {
            id: 99,
            app_id: "com.1password.1password".into(),
            pid: 9999,
            title: "1Password Vault".into(),
            bounds: Rect::new(0.0, 0.0, 800.0, 600.0),
            is_focused: true,
            is_minimized: false,
        });
    }
    let t0 = Instant::now();
    for phrase in ["scroll down", "click", "new tab"] {
        let err = h
            .gateway
            .try_execute_instant_at(&h.scope, phrase, InstantPlatform::MacOs, t0)
            .await
            .unwrap_err();
        assert!(
            matches!(err, crate::error::CoreError::PolicyDenied(_)),
            "`{phrase}` must be PolicyDenied on protected foreground app, got {err:?}"
        );
    }
    assert!(h.driver.recorded_actions().is_empty());
}
