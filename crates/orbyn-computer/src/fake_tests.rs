use super::*;
use crate::types::{KeyModifier, NormalizedRect, PointerButton, Rect};

fn sample_element(role: &str, value: Option<&str>, depth: usize, is_secure: bool) -> AxElement {
    AxElement {
        element_id: String::new(),
        role: role.to_string(),
        subrole: None,
        title: Some(format!("{role}-{depth}")),
        label: None,
        value: value.map(ToString::to_string),
        bounds: Some(NormalizedRect::new(10.0, 20.0, 100.0, 40.0)),
        enabled: true,
        focused: false,
        is_secure,
        actions: vec!["AXPress".to_string()],
        depth,
        children: Vec::new(),
    }
}

fn seeded_driver() -> FakeDesktopDriver {
    let driver = FakeDesktopDriver::new();
    driver.add_app(NativeApp {
        id: "com.example.app".to_string(),
        name: "Example".to_string(),
        pid: 4242,
        bundle_id: Some("com.example.app".to_string()),
        icon_png: None,
        is_active: true,
    });
    driver.add_window(NativeWindow {
        id: 101,
        app_id: "com.example.app".to_string(),
        pid: 4242,
        title: "Main".to_string(),
        bounds: Rect::new(0.0, 0.0, 1200.0, 800.0),
        is_focused: false,
        is_minimized: false,
    });
    driver.set_ocr_boxes(
        101,
        vec![OcrTextBox {
            text: "Sign In".to_string(),
            bounds: NormalizedRect::new(100.0, 200.0, 80.0, 30.0),
            confidence: 0.99,
        }],
    );
    driver.set_screenshot(
        101,
        WindowScreenshot {
            png_bytes: vec![1, 2, 3],
            width: 1200,
            height: 800,
            scale_factor: 2.0,
        },
    );
    driver
}

#[tokio::test]
async fn observe_enforces_limits_and_redacts_secure_fields() {
    let driver = seeded_driver();
    driver.set_window_elements(
        101,
        vec![
            sample_element("AXTextField", Some("alice"), 0, false),
            sample_element("AXSecureTextField", Some("top-secret"), 1, false),
            sample_element("AXButton", Some("Submit"), 2, true),
            sample_element("AXStaticText", Some("deep"), 5, false),
        ],
    );

    let obs = driver
        .observe_window(
            101,
            ObserveOptions {
                max_elements: 2,
                max_depth: 3,
                include_screenshot: true,
                include_ocr: true,
            },
        )
        .await
        .expect("observe window");

    assert!(obs.snapshot.truncated);
    assert_eq!(obs.snapshot.elements.len(), 2);
    assert_eq!(obs.snapshot.max_depth_reached, 1);
    assert_eq!(obs.snapshot.elements[0].value.as_deref(), Some("alice"));
    assert!(!obs.snapshot.elements[0].is_secure);
    assert_eq!(obs.snapshot.elements[1].value, None);
    assert!(obs.snapshot.elements[1].is_secure);
    assert_eq!(obs.ocr.len(), 1);
    assert!(obs.screenshot.is_some());
}

#[tokio::test]
async fn ax_action_rejects_stale_snapshots_and_unknown_elements() {
    let driver = seeded_driver();
    driver.set_window_elements(101, vec![sample_element("AXButton", None, 0, false)]);

    let first = driver
        .observe_window(101, ObserveOptions::default())
        .await
        .expect("first observe");
    let second = driver
        .observe_window(101, ObserveOptions::default())
        .await
        .expect("second observe");

    let stale = driver
        .ax_action(
            101,
            &first.snapshot.snapshot_id,
            &first.snapshot.elements[0].element_id,
            AxAction::Press,
        )
        .await;
    assert!(matches!(stale, Err(ComputerError::StaleSnapshot { .. })));

    let missing = driver
        .ax_action(
            101,
            &second.snapshot.snapshot_id,
            "missing",
            AxAction::Press,
        )
        .await;
    assert!(matches!(
        missing,
        Err(ComputerError::ElementNotFound { .. })
    ));

    driver
        .ax_action(
            101,
            &second.snapshot.snapshot_id,
            &second.snapshot.elements[0].element_id,
            AxAction::Press,
        )
        .await
        .expect("fresh ax action succeeds");
    assert_eq!(driver.recorded_actions().len(), 1);
}

#[tokio::test]
async fn pointer_key_paste_and_activate_record_actions_and_validate() {
    let driver = seeded_driver();
    driver.set_paste_outcome(PasteResult::PasteNotConsumed {
        restored: true,
        reason: "timed out waiting for target app read".to_string(),
    });

    let bad_click = driver
        .pointer(
            101,
            PointerAction::Click {
                x: 1001.0,
                y: 500.0,
                button: PointerButton::Left,
                click_count: 1,
            },
        )
        .await;
    assert!(matches!(
        bad_click,
        Err(ComputerError::InvalidCoordinates(_))
    ));

    driver
        .pointer(101, PointerAction::Move { x: 500.0, y: 250.0 })
        .await
        .expect("valid move");
    driver
        .key(
            101,
            KeyAction::Press {
                key: "Enter".to_string(),
                modifiers: vec![KeyModifier::Meta],
            },
        )
        .await
        .expect("key press");
    let paste_res = driver
        .paste(101, "hello", PasteOptions::default())
        .await
        .expect("paste");
    assert!(matches!(
        paste_res,
        PasteResult::PasteNotConsumed { restored: true, .. }
    ));
    driver.activate_window(101).await.expect("activate");

    let windows = driver
        .list_windows("com.example.app")
        .await
        .expect("windows");
    assert!(windows[0].is_focused);
    assert_eq!(driver.resolve_window(101).await.expect("resolve").id, 101);
    assert!(matches!(
        driver.resolve_window(999).await,
        Err(ComputerError::WindowNotFound(999))
    ));
    assert_eq!(driver.recorded_actions().len(), 4);
}

#[tokio::test]
async fn launch_app_list_displays_and_capture_display_work_deterministically() {
    let driver = seeded_driver();
    driver.add_display(NativeDisplay {
        id: 1,
        bounds: Rect::new(0.0, 0.0, 1440.0, 900.0),
        is_main: true,
        scale_factor: 2.0,
    });
    driver.set_display_screenshot(
        1,
        WindowScreenshot {
            png_bytes: vec![9, 8, 7],
            width: 2880,
            height: 1800,
            scale_factor: 2.0,
        },
    );

    let existing = driver
        .launch_app("Example")
        .await
        .expect("activate existing");
    assert_eq!(existing.id, "com.example.app");
    assert!(existing.is_active);

    let launched = driver
        .launch_app("com.example.new")
        .await
        .expect("launch new");
    assert_eq!(launched.id, "com.example.new");
    assert!(launched.is_active);

    let displays = driver.list_displays().await.expect("list displays");
    assert_eq!(displays.len(), 1);
    assert!(displays[0].is_main);

    let shot = driver.capture_display(None).await.expect("capture main");
    assert_eq!(shot.png_bytes, vec![9, 8, 7]);
    assert!(driver.capture_display(Some(999)).await.is_err());
}

#[tokio::test]
async fn stream_start_change_gates_frames_and_stops_cleanly() {
    use crate::stream::{CapturedFrame, StreamConfig, THUMB_HEIGHT, THUMB_WIDTH};

    let driver = seeded_driver();
    driver.add_display(NativeDisplay {
        id: 7,
        bounds: Rect::new(0.0, 0.0, 1920.0, 1080.0),
        is_main: true,
        scale_factor: 2.0,
    });

    assert!(!driver.is_stream_active());
    let display_id = driver
        .stream_start(None, StreamConfig::default())
        .await
        .expect("start stream");
    assert_eq!(display_id, 7);
    assert!(driver.is_stream_active());
    assert!(driver.stream_latest(None).await.unwrap().is_none());

    let frame = |luma: u8| CapturedFrame {
        seq: 0,
        captured_at_ms: 100,
        display_id,
        width: 1280,
        height: 720,
        scale_factor: 1.0,
        jpeg_bytes: vec![0xFF, 0xD8, 0xFF, luma],
        thumb_luma: vec![luma; THUMB_WIDTH * THUMB_HEIGHT],
    };

    let first = driver.push_stream_frame(frame(40)).expect("accept first");
    assert_eq!(first.seq, 1);
    assert!(
        driver.push_stream_frame(frame(40)).is_none(),
        "static dropped"
    );
    assert_eq!(driver.stream_latest(None).await.unwrap().unwrap().seq, 1);
    assert!(driver.stream_latest(Some(1)).await.unwrap().is_none());

    let second = driver
        .push_stream_frame(frame(180))
        .expect("accept changed");
    assert_eq!(second.seq, 2);
    assert_eq!(driver.stream_latest(Some(1)).await.unwrap().unwrap().seq, 2);

    driver.stream_stop().await.expect("stop stream");
    assert!(!driver.is_stream_active());
    assert!(driver.stream_latest(None).await.unwrap().is_none());
    let actions = driver.recorded_actions();
    assert!(matches!(
        actions[0],
        RecordedAction::StreamStart { display_id: 7, .. }
    ));
    assert!(matches!(actions[1], RecordedAction::StreamStop));
}
