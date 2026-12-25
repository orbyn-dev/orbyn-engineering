use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use orbyn_computer::{
    AxElement, AxTreeSnapshot, FakeDesktopDriver, NativeApp, NativeWindow, NormalizedRect, Rect,
    WindowScreenshot,
};

use super::*;

fn elem(
    id: &str,
    role: &str,
    title: Option<&str>,
    label: Option<&str>,
    bounds: NormalizedRect,
) -> AxElement {
    AxElement {
        element_id: id.into(),
        role: role.into(),
        subrole: None,
        title: title.map(str::to_owned),
        label: label.map(str::to_owned),
        value: None,
        bounds: Some(bounds),
        enabled: true,
        focused: false,
        is_secure: false,
        actions: vec!["AXPress".into()],
        depth: 1,
        children: Vec::new(),
    }
}

fn snapshot(elements: Vec<AxElement>) -> AxTreeSnapshot {
    AxTreeSnapshot {
        snapshot_id: "snap-1".into(),
        window_id: 42,
        elements,
        truncated: false,
        max_depth_reached: 2,
    }
}

struct FakeVisionGrounder {
    response: Option<(u16, u16)>,
    calls: AtomicUsize,
}

impl FakeVisionGrounder {
    fn new(response: Option<(u16, u16)>) -> Self {
        Self {
            response,
            calls: AtomicUsize::new(0),
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl VisionGrounder for FakeVisionGrounder {
    async fn ground(
        &self,
        frame_jpeg: &[u8],
        target: &str,
    ) -> std::result::Result<Option<(u16, u16)>, CoreError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(!frame_jpeg.is_empty(), "vision grounder needs image bytes");
        assert!(!target.is_empty(), "vision grounder needs target");
        Ok(self.response)
    }
}

#[test]
fn parses_semantic_target_wrappers_ordinals_and_roles() {
    let p1 = parse_semantic_target(r#"@"Search button""#).unwrap();
    assert_eq!(p1.cleaned, "Search button");
    assert_eq!(p1.ordinal, None);
    assert_eq!(p1.role, Some(TargetRole::Button));
    assert_eq!(p1.label_tokens, vec!["search"]);

    let p2 = parse_semantic_target("second result").unwrap();
    assert_eq!(p2.ordinal, Some(Ordinal::Index(1)));
    assert_eq!(p2.role, Some(TargetRole::Item));
    assert!(p2.label_tokens.is_empty());
    assert_eq!(p2.raw_label_tokens, vec!["result"]);

    let p3 = parse_semantic_target("email field").unwrap();
    assert_eq!(p3.role, Some(TargetRole::Field));
    assert_eq!(p3.label_tokens, vec!["email"]);

    let p4 = parse_semantic_target("Settings tab").unwrap();
    assert_eq!(p4.role, Some(TargetRole::Tab));
    assert_eq!(p4.label_tokens, vec!["settings"]);

    let p5 = parse_semantic_target("the last link").unwrap();
    assert_eq!(p5.ordinal, Some(Ordinal::Last));
    assert_eq!(p5.role, Some(TargetRole::Link));

    assert!(parse_semantic_target("   ").is_none());
    assert!(parse_semantic_target(r#"@"""#).is_none());
}

#[test]
fn resolves_role_synonyms_and_disambiguates_same_label_elements() {
    let mut settings_tab = elem(
        "tab-settings",
        "AXRadioButton",
        Some("Settings"),
        None,
        NormalizedRect::new(400.0, 20.0, 100.0, 30.0),
    );
    settings_tab.subrole = Some("AXTabButton".into());

    let snap = snapshot(vec![
        elem(
            "field-search",
            "AXTextField",
            None,
            Some("Search"),
            NormalizedRect::new(100.0, 50.0, 300.0, 40.0),
        ),
        elem(
            "btn-search",
            "AXButton",
            Some("Search"),
            None,
            NormalizedRect::new(420.0, 50.0, 80.0, 40.0),
        ),
        elem(
            "field-email",
            "Edit",
            Some("Email"),
            None,
            NormalizedRect::new(100.0, 120.0, 240.0, 36.0),
        ),
        settings_tab,
        elem(
            "chk-dark",
            "AXCheckBox",
            Some("Dark Mode"),
            None,
            NormalizedRect::new(100.0, 200.0, 30.0, 30.0),
        ),
        elem(
            "menu-file",
            "AXMenuItem",
            Some("File"),
            None,
            NormalizedRect::new(10.0, 10.0, 50.0, 20.0),
        ),
    ]);

    let btn = resolve_in_ax_tree(&snap, r#"@"Search button""#).expect("Search button");
    assert_eq!(btn.element_id.as_deref(), Some("btn-search"));
    assert_eq!(btn.center_x, 460.0);
    assert_eq!(btn.center_y, 70.0);
    assert_eq!(btn.source, GroundingSource::AxTree);

    for synonym in ["Search field", "Search box", "Search input"] {
        let field = resolve_in_ax_tree(&snap, synonym).expect(synonym);
        assert_eq!(
            field.element_id.as_deref(),
            Some("field-search"),
            "{synonym}"
        );
        assert_eq!(field.center_x, 250.0);
    }

    let email = resolve_in_ax_tree(&snap, "email field").expect("email field");
    assert_eq!(email.element_id.as_deref(), Some("field-email"));

    let tab = resolve_in_ax_tree(&snap, "Settings tab").expect("Settings tab");
    assert_eq!(tab.element_id.as_deref(), Some("tab-settings"));

    let checkbox = resolve_in_ax_tree(&snap, "Dark Mode checkbox").expect("checkbox");
    assert_eq!(checkbox.element_id.as_deref(), Some("chk-dark"));

    let menu = resolve_in_ax_tree(&snap, "File menu").expect("File menu");
    assert_eq!(menu.element_id.as_deref(), Some("menu-file"));
}

#[test]
fn resolves_ordinals_in_visual_reading_order_and_handles_out_of_range() {
    // Deliberately insert elements out of visual order to verify sorting by (row, x).
    let snap = snapshot(vec![
        elem(
            "res-3",
            "AXLink",
            Some("Rust Reference"),
            None,
            NormalizedRect::new(100.0, 300.0, 300.0, 30.0),
        ),
        elem(
            "res-1",
            "AXLink",
            Some("Rust Programming Language"),
            None,
            NormalizedRect::new(100.0, 100.0, 300.0, 30.0),
        ),
        elem(
            "res-2",
            "AXLink",
            Some("The Rust Book"),
            None,
            NormalizedRect::new(100.0, 200.0, 300.0, 30.0),
        ),
        elem(
            "tab-b",
            "AXTab",
            Some("Profile"),
            None,
            NormalizedRect::new(220.0, 10.0, 80.0, 24.0),
        ),
        elem(
            "tab-a",
            "AXTab",
            Some("Home"),
            None,
            NormalizedRect::new(100.0, 10.0, 80.0, 24.0),
        ),
        elem(
            "tab-c",
            "AXTab",
            Some("Billing"),
            None,
            NormalizedRect::new(340.0, 10.0, 80.0, 24.0),
        ),
    ]);

    let second = resolve_in_ax_tree(&snap, "second result").expect("second result");
    assert_eq!(second.element_id.as_deref(), Some("res-2"));
    assert_eq!(second.center_y, 215.0);

    let last_link = resolve_in_ax_tree(&snap, "last link").expect("last link");
    assert_eq!(last_link.element_id.as_deref(), Some("res-3"));

    let last_tab = resolve_in_ax_tree(&snap, "last tab").expect("last tab");
    assert_eq!(last_tab.element_id.as_deref(), Some("tab-c"));

    let first_tab = resolve_in_ax_tree(&snap, "first tab").expect("first tab");
    assert_eq!(first_tab.element_id.as_deref(), Some("tab-a"));

    assert!(resolve_in_ax_tree(&snap, "fifth result").is_none());
}

#[test]
fn resolves_fuzzy_labels_and_never_matches_secure_values() {
    let mut secret = elem(
        "pw-field",
        "AXSecureTextField",
        Some("Passphrase"),
        None,
        NormalizedRect::new(100.0, 200.0, 200.0, 36.0),
    );
    secret.is_secure = true;
    secret.value = Some("hunter2-secret".into());

    let snap = snapshot(vec![
        elem(
            "btn-settings",
            "AXButton",
            Some("Settings"),
            None,
            NormalizedRect::new(50.0, 50.0, 100.0, 30.0),
        ),
        elem(
            "btn-search",
            "AXButton",
            Some("Search Projects"),
            None,
            NormalizedRect::new(200.0, 50.0, 140.0, 30.0),
        ),
        secret,
    ]);

    let fuzzy = resolve_in_ax_tree(&snap, "Seting button").expect("fuzzy Settings");
    assert_eq!(fuzzy.element_id.as_deref(), Some("btn-settings"));

    let partial = resolve_in_ax_tree(&snap, "Serch button").expect("fuzzy Search");
    assert_eq!(partial.element_id.as_deref(), Some("btn-search"));

    // Secure fields must be completely excluded even when `is_secure` flag is false or queried by role/title.
    assert!(resolve_in_ax_tree(&snap, "hunter2-secret").is_none());
    assert!(resolve_in_ax_tree(&snap, "Passphrase field").is_none());

    let unflagged_secure = elem(
        "pw-unflagged",
        "AXSecureTextField",
        Some("Passphrase"),
        None,
        NormalizedRect::new(100.0, 100.0, 200.0, 36.0),
    );
    let snap_fields = snapshot(vec![
        elem(
            "field-1",
            "AXTextField",
            Some("Email"),
            None,
            NormalizedRect::new(100.0, 50.0, 200.0, 36.0),
        ),
        unflagged_secure,
        elem(
            "field-2",
            "AXTextField",
            Some("Username"),
            None,
            NormalizedRect::new(100.0, 200.0, 200.0, 36.0),
        ),
    ]);
    assert!(resolve_in_ax_tree(&snap_fields, "Passphrase field").is_none());
    let second_field =
        resolve_in_ax_tree(&snap_fields, "second field").expect("second non-secure field");
    assert_eq!(second_field.element_id.as_deref(), Some("field-2"));
}

#[test]
fn rejects_non_finite_offscreen_bounds_and_single_char_false_matches() {
    let snap = snapshot(vec![
        elem(
            "btn-nan",
            "AXButton",
            Some("Save"),
            None,
            NormalizedRect::new(f64::NAN, 100.0, 80.0, 30.0),
        ),
        elem(
            "btn-inf",
            "AXButton",
            Some("Save"),
            None,
            NormalizedRect::new(100.0, 100.0, f64::INFINITY, 30.0),
        ),
        elem(
            "btn-offscreen-left",
            "AXButton",
            Some("Save"),
            None,
            NormalizedRect::new(-200.0, 100.0, 50.0, 30.0),
        ),
        elem(
            "btn-offscreen-right",
            "AXButton",
            Some("Save"),
            None,
            NormalizedRect::new(1200.0, 100.0, 50.0, 30.0),
        ),
        elem(
            "btn-single-s",
            "AXButton",
            Some("S"),
            None,
            NormalizedRect::new(100.0, 100.0, 40.0, 40.0),
        ),
    ]);

    assert!(resolve_in_ax_tree(&snap, "Save button").is_none());
    assert!(resolve_in_ax_tree(&snap, "Settings button").is_none());
    let exact_s = resolve_in_ax_tree(&snap, "S button").expect("exact S still matches");
    assert_eq!(exact_s.element_id.as_deref(), Some("btn-single-s"));
}

#[tokio::test]
async fn cheapest_first_uses_ax_without_vision_and_falls_back_to_vision_on_miss() {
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
        title: "Canvas App".into(),
        bounds: Rect::new(0.0, 0.0, 1000.0, 800.0),
        is_focused: true,
        is_minimized: false,
    });
    driver.set_window_elements(
        42,
        vec![elem(
            "btn-save",
            "AXButton",
            Some("Save"),
            None,
            NormalizedRect::new(100.0, 100.0, 100.0, 40.0),
        )],
    );
    driver.set_screenshot(
        42,
        WindowScreenshot {
            png_bytes: vec![0xFF, 0xD8, 0xFF, 0xE0],
            width: 1000,
            height: 800,
            scale_factor: 1.0,
        },
    );

    // AX hit: zero vision calls!
    let fake_vision = Arc::new(FakeVisionGrounder::new(Some((777, 333))));
    let ax_hit = resolve_target_in_window(&driver, fake_vision.as_ref(), 42, "Save button")
        .await
        .unwrap()
        .expect("AX hit");
    assert_eq!(ax_hit.source, GroundingSource::AxTree);
    assert_eq!(ax_hit.element_id.as_deref(), Some("btn-save"));
    assert_eq!(fake_vision.call_count(), 0);

    // AX miss with NoopVisionGrounder: returns Ok(None).
    assert!(
        resolve_target_in_window(&driver, &NoopVisionGrounder, 42, "Unlabeled canvas icon")
            .await
            .unwrap()
            .is_none()
    );

    // AX miss with FakeVisionGrounder: invokes fallback and returns normalized coords.
    let vision_hit = resolve_target_in_window(
        &driver,
        fake_vision.as_ref(),
        42,
        r#"@"Unlabeled canvas icon""#,
    )
    .await
    .unwrap()
    .expect("vision fallback hit");
    assert_eq!(fake_vision.call_count(), 1);
    assert_eq!(vision_hit.source, GroundingSource::VisionFallback);
    assert_eq!(vision_hit.center_x, 777.0);
    assert_eq!(vision_hit.center_y, 333.0);
    assert!(vision_hit.element_id.is_none());

    // Out-of-bounds vision coordinates are rejected cleanly.
    let bad_vision = FakeVisionGrounder::new(Some((1200, 500)));
    assert!(
        resolve_target_in_window(&driver, &bad_vision, 42, "Offscreen icon")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn resolve_window_target_propagates_list_apps_errors() {
    use orbyn_computer::{
        AxAction, ComputerError, DesktopDriver, KeyAction, NativeDisplay, ObserveOptions,
        PasteOptions, PasteResult, PermissionDiagnostics, PointerAction, WindowObservation,
    };

    struct ListAppsFailingDriver(FakeDesktopDriver);

    #[async_trait::async_trait]
    impl DesktopDriver for ListAppsFailingDriver {
        async fn permissions(&self) -> Result<PermissionDiagnostics, ComputerError> {
            self.0.permissions().await
        }
        async fn list_apps(&self) -> Result<Vec<NativeApp>, ComputerError> {
            Err(ComputerError::PlatformError("list_apps ipc failed".into()))
        }
        async fn list_windows(&self, app_id: &str) -> Result<Vec<NativeWindow>, ComputerError> {
            self.0.list_windows(app_id).await
        }
        async fn resolve_window(&self, window_id: u64) -> Result<NativeWindow, ComputerError> {
            self.0.resolve_window(window_id).await
        }
        async fn observe_window(
            &self,
            window_id: u64,
            options: ObserveOptions,
        ) -> Result<WindowObservation, ComputerError> {
            self.0.observe_window(window_id, options).await
        }
        async fn ax_action(
            &self,
            window_id: u64,
            snapshot_id: &str,
            element_id: &str,
            action: AxAction,
        ) -> Result<(), ComputerError> {
            self.0
                .ax_action(window_id, snapshot_id, element_id, action)
                .await
        }
        async fn pointer(
            &self,
            window_id: u64,
            action: PointerAction,
        ) -> Result<(), ComputerError> {
            self.0.pointer(window_id, action).await
        }
        async fn key(&self, window_id: u64, action: KeyAction) -> Result<(), ComputerError> {
            self.0.key(window_id, action).await
        }
        async fn paste(
            &self,
            window_id: u64,
            text: &str,
            options: PasteOptions,
        ) -> Result<PasteResult, ComputerError> {
            self.0.paste(window_id, text, options).await
        }
        async fn activate_window(&self, window_id: u64) -> Result<(), ComputerError> {
            self.0.activate_window(window_id).await
        }
        async fn launch_app(&self, app_ref: &str) -> Result<NativeApp, ComputerError> {
            self.0.launch_app(app_ref).await
        }
        async fn list_displays(&self) -> Result<Vec<NativeDisplay>, ComputerError> {
            self.0.list_displays().await
        }
        async fn capture_display(
            &self,
            display_id: Option<u32>,
        ) -> Result<WindowScreenshot, ComputerError> {
            self.0.capture_display(display_id).await
        }
    }

    let fake = FakeDesktopDriver::new();
    fake.add_window(NativeWindow {
        id: 77,
        app_id: "com.apple.Safari".into(),
        pid: 100,
        title: "Test".into(),
        bounds: Rect::new(0.0, 0.0, 800.0, 600.0),
        is_focused: true,
        is_minimized: false,
    });
    let driver = ListAppsFailingDriver(fake);
    let err = super::super::native::resolve_window_target(&driver, 77)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("list_apps ipc failed"), "{err:?}");
}
