use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use orbyn_contracts::{
    PointerKind, PointerPhase, PreviewInput, SessionWorkspaceMode, WorkerPointerEvent,
    WorkerPreviewFrameMeta,
};
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

use super::crash::{Crashes, bring_back, watch_document};
use super::pump::pump;
use super::worker_stream::{
    FOCUSED_CADENCE_INTERVAL, FrameEpochGuard, PreviewCadence, PreviewCadenceTracker,
    PrivacyDecision, THUMBNAIL_CADENCE_INTERVAL, build_worker_frame, classify_private_surface,
    ensure_preview_input_allowed, pointer_kind_for_workspace,
};
use super::{AgentControl, AgentLeaseSignal, PreviewManager, Tab, lock};
use crate::browser::preview_bridge::Bridge;
use crate::governance::computer::cdp::{BrowserSession, LaunchOptions};

fn sample_meta(
    workspace_id: &str,
    generation: u64,
    surface_id: &str,
    viewport_epoch: u64,
    sequence: u64,
) -> WorkerPreviewFrameMeta {
    WorkerPreviewFrameMeta {
        workspace_id: workspace_id.into(),
        generation,
        surface_id: surface_id.into(),
        viewport_epoch,
        sequence,
        captured_at_ms: 1_700_000_000_000 + sequence * 80,
        width: 1280,
        height: 800,
        scroll_x: 0.0,
        scroll_y: 120.0,
        scale: 1.0,
        redacted: false,
        redact_reason: None,
    }
}

fn sample_pointer(
    workspace_id: &str,
    generation: u64,
    surface_id: &str,
    viewport_epoch: u64,
    sequence: u64,
    x: f64,
    y: f64,
) -> WorkerPointerEvent {
    WorkerPointerEvent {
        workspace_id: workspace_id.into(),
        generation,
        surface_id: surface_id.into(),
        viewport_epoch,
        sequence,
        captured_at_ms: 1_700_000_000_000 + sequence * 50,
        x,
        y,
        width: 1280,
        height: 800,
        scale: 1.0,
        worker_id: format!("worker-{workspace_id}"),
        worker_name: format!("Worker {workspace_id}"),
        kind: PointerKind::ActionMarker,
        phase: PointerPhase::Click,
        acknowledged: true,
        action_label: Some("Click Submit".into()),
    }
}

async fn mock_cdp_session(
    probe_value: Value,
    notify_navigated: Option<tokio::sync::oneshot::Receiver<()>>,
) -> (BrowserSession, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let Ok((tcp, _)) = listener.accept().await else {
            return;
        };
        let Ok(mut socket) = tokio_tungstenite::accept_async(tcp).await else {
            return;
        };
        let mut notify_navigated = notify_navigated;
        loop {
            tokio::select! {
                _ = async {
                    if let Some(rx) = notify_navigated.as_mut() {
                        let _ = rx.await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    notify_navigated = None;
                    let _ = socket
                        .send(Message::text(
                            json!({
                                "sessionId": "session",
                                "method": "Page.frameNavigated",
                                "params": { "frame": { "id": "main", "url": "https://localhost:3000/next" } }
                            })
                            .to_string(),
                        ))
                        .await;
                }
                msg = socket.next() => {
                    let Some(Ok(frame)) = msg else { break };
                    let Ok(text) = frame.to_text() else { continue };
                    let request: Value = serde_json::from_str(text).unwrap();
                    let result = match request["method"].as_str().unwrap() {
                        "Target.getTargets" => {
                            json!({ "targetInfos": [{ "type": "page", "targetId": "target" }] })
                        }
                        "Target.attachToTarget" => json!({ "sessionId": "session" }),
                        "Page.getFrameTree" => json!({ "frameTree": { "frame": { "id": "main" } } }),
                        "Page.createIsolatedWorld" => json!({ "executionContextId": 9 }),
                        "Runtime.evaluate" => json!({ "result": { "value": probe_value } }),
                        "Page.captureScreenshot" => json!({ "data": "U0VDUkVUX0pQRUdfQllURVM=" }),
                        "Page.reload" => json!({}),
                        _ => json!({}),
                    };
                    if socket
                        .send(Message::text(
                            json!({ "id": request["id"], "result": result }).to_string(),
                        ))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    });
    let session = BrowserSession::connect(&format!("ws://{address}"), None)
        .await
        .unwrap();
    (session, server)
}

fn make_tab(
    session: BrowserSession,
    url: &str,
    control: &str,
    workspace_mode: Option<SessionWorkspaceMode>,
) -> Arc<Tab> {
    let (frames, _) = broadcast::channel(8);
    let (worker_frames, _) = broadcast::channel(16);
    let (worker_pointers, _) = broadcast::channel(16);
    let (pointers, _) = broadcast::channel(16);
    let (agent_paused_tx, _) = watch::channel(AgentLeaseSignal::default());
    Arc::new(Tab {
        info: Mutex::new(
            serde_json::from_value(json!({
                "id": "tab-1", "thread_id": "thread-1", "url": url,
                "control": control, "recording": false, "viewers": 0,
                "width": 1280, "height": 800, "can_go_back": false,
                "can_go_forward": false, "title": "App", "zoom": 1.0,
                "appearance": "system", "mobile": false, "private": false,
                "profile": null, "opened_by": "agent", "crashed": false, "load": "idle"
            }))
            .unwrap(),
        ),
        session: tokio::sync::Mutex::new(session),
        frames,
        worker_frames,
        worker_frame_sequence: AtomicU64::new(0),
        worker_pointers,
        worker_pointer_sequence: AtomicU64::new(0),
        initial_frame_pending: AtomicBool::new(false),
        pointers,
        trace: Mutex::new(crate::browser::preview_trace::Trace::default()),
        recording: Mutex::new(None),
        stop: CancellationToken::new(),
        stop_load: tokio::sync::Notify::new(),
        agent_control: Mutex::new(AgentControl::Idle),
        agent_paused_tx,
        profile: PathBuf::new(),
        keep_profile: true,
        browser: PathBuf::new(),
        options: LaunchOptions::default(),
        bridge: Mutex::new(Bridge::default()),
        files: PathBuf::new(),
        cadence_tracker: Mutex::new(PreviewCadenceTracker::default()),
        viewport_epoch: AtomicU64::new(1),
        in_flight_navigation: AtomicBool::new(false),
        workspace_mode,
        workspace_id: "ws-worker-1".into(),
        workspace_generation: 3,
        worker_id: "worker-1".into(),
        worker_name: "Worker One".into(),
    })
}

#[test]
fn two_simultaneous_same_origin_sessions_stay_isolated() {
    let mut guard_a = FrameEpochGuard::new("ws-alpha", 1, "tab-same-origin", 1);
    let mut guard_b = FrameEpochGuard::new("ws-beta", 2, "tab-same-origin", 1);

    let frame_a = sample_meta("ws-alpha", 1, "tab-same-origin", 1, 1);
    let frame_b = sample_meta("ws-beta", 2, "tab-same-origin", 1, 1);
    let ptr_a = sample_pointer("ws-alpha", 1, "tab-same-origin", 1, 1, 320.0, 240.0);
    let ptr_b = sample_pointer("ws-beta", 2, "tab-same-origin", 1, 1, 900.0, 500.0);

    assert!(!guard_a.accept_frame(&frame_b));
    assert!(!guard_b.accept_frame(&frame_a));
    assert!(!guard_a.accept_pointer(&ptr_b, false));
    assert!(!guard_b.accept_pointer(&ptr_a, false));

    assert!(guard_a.accept_frame(&frame_a));
    assert!(guard_b.accept_frame(&frame_b));
    assert!(guard_a.accept_pointer(&ptr_a, false));
    assert!(guard_b.accept_pointer(&ptr_b, false));
}

#[test]
fn stale_generation_epoch_sequence_and_invalid_meta_are_dropped() {
    let mut guard = FrameEpochGuard::new("ws-1", 4, "tab-1", 2);

    assert!(guard.accept_frame(&sample_meta("ws-1", 4, "tab-1", 2, 10)));
    assert!(guard.accept_pointer(
        &sample_pointer("ws-1", 4, "tab-1", 2, 5, 100.0, 100.0),
        false
    ));

    // Regressed or duplicate sequence dropped.
    assert!(!guard.accept_frame(&sample_meta("ws-1", 4, "tab-1", 2, 10)));
    assert!(!guard.accept_frame(&sample_meta("ws-1", 4, "tab-1", 2, 9)));
    assert!(!guard.accept_pointer(
        &sample_pointer("ws-1", 4, "tab-1", 2, 5, 100.0, 100.0),
        false
    ));

    // Invalid dimensions or non-finite/out-of-range scale/scroll dropped.
    let mut zero_w = sample_meta("ws-1", 4, "tab-1", 2, 11);
    zero_w.width = 0;
    assert!(!guard.accept_frame(&zero_w));
    let mut bad_scale = sample_meta("ws-1", 4, "tab-1", 2, 12);
    bad_scale.scale = 4.0;
    assert!(!guard.accept_frame(&bad_scale));
    let mut nan_scroll = sample_meta("ws-1", 4, "tab-1", 2, 13);
    nan_scroll.scroll_y = f64::NAN;
    assert!(!guard.accept_frame(&nan_scroll));

    // Generation regression on rebind for same workspace is rejected.
    assert!(!guard.rebind_lease("ws-1", 3, "tab-2", 1));
    assert_eq!(guard.generation(), 4);
    assert!(guard.rebind_lease("ws-1", 5, "tab-2", 1));
    assert!(guard.accept_frame(&sample_meta("ws-1", 5, "tab-2", 1, 1)));
}

#[test]
fn private_origins_adversarial_bypasses_and_password_focus_suppress_before_transmission() {
    let suppressed_cases = [
        ("https://accounts.google.com/v3/signin", "Welcome", false),
        ("https://accounts.google.com./v3/signin", "Welcome", false),
        ("https://sub.accounts.google.com/home", "Home", false),
        ("https://okta.com/home", "Home", false),
        ("https://acme.okta.com/home", "Home", false),
        ("https://sub.vault.bitwarden.com/items", "Items", false),
        (
            "https://login.microsoftonline.com/common/oauth2",
            "Org",
            false,
        ),
        ("https://github.com/login", "GitHub", false),
        (
            "https://app.example.com/oauth/authorize?client=1",
            "App",
            false,
        ),
        ("https://app.example.com/oauth2_callback", "App", false),
        ("https://app.example.com/login.html", "App", false),
        ("https://app.example.com/signin-oidc", "App", false),
        ("https://app.example.com/signin.aspx", "App", false),
        ("https://app.example.com/%6cogin", "App", false),
        ("https://app.example.com/#/login", "App", false),
        ("https://app.example.com\\login", "App", false),
        ("file:///Users/alice/.ssh/id_rsa", "Key", false),
        ("chrome://autofill", "Autofill", false),
        ("chrome://settings/passwords", "Settings", false),
        (
            "view-source:https://accounts.google.com/signin",
            "Source",
            false,
        ),
        ("blob:https://okta.com/1234-5678", "Blob", false),
        ("data:text/html,<h1>secret</h1>", "Data", false),
        ("about:blank", "Blank", false),
        (
            "https://app.example.com/dashboard",
            "Enter 2FA Verification Code",
            false,
        ),
        ("https://app.example.com/settings", "Settings", true),
        ("", "", false),
    ];

    for (url, title, password_focus) in suppressed_cases {
        let decision = classify_private_surface(url, title, password_focus);
        assert!(
            decision.is_suppressed(),
            "expected suppression for url={url:?} title={title:?} password_focus={password_focus}"
        );

        let raw_bytes = "SECRET_JPEG_BYTES_MUST_NEVER_LEAK".to_owned();
        let meta = sample_meta("ws-1", 1, "tab-1", 1, 1);
        let frame = build_worker_frame(meta, Some(raw_bytes), decision);
        assert!(frame.meta.redacted);
        assert!(frame.meta.redact_reason.is_some());
        assert!(frame.jpeg_base64.is_none());
    }

    // Pre-existing meta.redacted == true is preserved even with PrivacyDecision::Allow.
    let mut pre_redacted = sample_meta("ws-1", 1, "tab-1", 1, 2);
    pre_redacted.redacted = true;
    pre_redacted.redact_reason = Some("Policy redacted".into());
    let preserved = build_worker_frame(
        pre_redacted,
        Some("RAW_BYTES".into()),
        PrivacyDecision::Allow,
    );
    assert!(preserved.meta.redacted);
    assert_eq!(
        preserved.meta.redact_reason.as_deref(),
        Some("Policy redacted")
    );
    assert!(preserved.jpeg_base64.is_none());

    // Normal app surface is allowed and preserves frame bytes.
    let allowed = classify_private_surface(
        "https://localhost:3000/dashboard/catalog",
        "Orbyn Board",
        false,
    );
    assert_eq!(allowed, PrivacyDecision::Allow);
    let frame = build_worker_frame(
        sample_meta("ws-1", 1, "tab-1", 1, 3),
        Some("SAFE_JPEG_FRAME".into()),
        allowed,
    );
    assert!(!frame.meta.redacted);
    assert_eq!(frame.jpeg_base64.as_deref(), Some("SAFE_JPEG_FRAME"));
}

#[test]
fn per_viewer_cadence_refcounts_prevent_hidden_thumbnail_from_pausing_focused_viewer() {
    assert_eq!(PreviewCadence::Hidden.interval(), None);
    assert_eq!(
        PreviewCadence::Thumbnail.interval(),
        Some(THUMBNAIL_CADENCE_INTERVAL)
    );
    assert_eq!(
        PreviewCadence::Focused.interval(),
        Some(FOCUSED_CADENCE_INTERVAL)
    );

    let mut tracker = PreviewCadenceTracker::default();
    assert_eq!(tracker.effective(), None);

    tracker.register(PreviewCadence::Focused);
    tracker.register(PreviewCadence::Thumbnail);
    assert_eq!(tracker.effective(), Some(PreviewCadence::Focused));

    // Hiding the thumbnail must NOT pause the focused viewer.
    tracker.transition(PreviewCadence::Thumbnail, PreviewCadence::Hidden);
    assert_eq!(tracker.effective(), Some(PreviewCadence::Focused));

    // Closing the focused viewer drops effective cadence to Hidden while hidden viewer remains,
    // and unregistering the hidden viewer restores legacy `None` cadence.
    tracker.unregister(PreviewCadence::Focused);
    assert_eq!(tracker.effective(), Some(PreviewCadence::Hidden));
    tracker.unregister(PreviewCadence::Hidden);
    assert_eq!(tracker.effective(), None);
}

#[test]
fn personal_desktop_input_is_forbidden_and_code_workers_never_draw_pointers() {
    assert!(ensure_preview_input_allowed(SessionWorkspaceMode::Personal).is_err());
    assert!(ensure_preview_input_allowed(SessionWorkspaceMode::Code).is_err());
    assert!(ensure_preview_input_allowed(SessionWorkspaceMode::Browser).is_ok());
    assert!(ensure_preview_input_allowed(SessionWorkspaceMode::GuestDesktop).is_ok());

    assert_eq!(
        pointer_kind_for_workspace(SessionWorkspaceMode::Personal),
        None
    );
    assert_eq!(pointer_kind_for_workspace(SessionWorkspaceMode::Code), None);
    assert_eq!(
        pointer_kind_for_workspace(SessionWorkspaceMode::Browser),
        Some(PointerKind::ActionMarker)
    );
    assert_eq!(
        pointer_kind_for_workspace(SessionWorkspaceMode::GuestDesktop),
        Some(PointerKind::GuestPointer)
    );
}

#[tokio::test]
async fn pump_emits_redacted_worker_frame_and_scroll_from_live_surface_probe() {
    let probe = json!({
        "url": "https://accounts.google.com/v3/signin",
        "title": "Sign in",
        "scrollX": 12.5,
        "scrollY": 240.0,
        "passwordFocus": true
    });
    let (session, server) = mock_cdp_session(probe, None).await;
    // Deliberately keep tab.info.url stale/safe to prove pump classifies the LIVE probe!
    let tab = make_tab(
        session,
        "https://localhost:3000/safe-stale-url",
        "none",
        Some(SessionWorkspaceMode::Browser),
    );
    let manager = PreviewManager::default();
    lock(&manager.tabs).insert("tab-1".into(), tab.clone());

    let mut worker_rx = manager
        .subscribe_worker_frames("thread-1", "tab-1")
        .unwrap();
    let mut legacy_rx = manager.subscribe("thread-1", "tab-1").unwrap();
    let mut pointer_rx = manager
        .subscribe_worker_pointers("thread-1", "tab-1")
        .unwrap();
    let pumping = tokio::spawn(pump(tab.clone()));

    let worker_frame = tokio::time::timeout(Duration::from_secs(2), worker_rx.recv())
        .await
        .expect("expected redacted worker frame")
        .unwrap();

    assert!(worker_frame.meta.redacted);
    assert_eq!(
        worker_frame.meta.redact_reason.as_deref(),
        Some("Password field focused")
    );
    assert_eq!(worker_frame.meta.scroll_x, 12.5);
    assert_eq!(worker_frame.meta.scroll_y, 240.0);
    assert!(worker_frame.jpeg_base64.is_none());
    assert!(
        legacy_rx.try_recv().is_err(),
        "legacy JPEG channel must not receive unredacted pixels"
    );

    // Tab::pointer emits verified WorkerPointerEvent on Browser tabs.
    tab.pointer("click", 200.0, 150.0);
    let ptr = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let ev = pointer_rx.recv().await.unwrap();
            if ev.phase == PointerPhase::Click {
                break ev;
            }
        }
    })
    .await
    .expect("expected verified worker pointer event");
    assert_eq!(ptr.workspace_id, "ws-worker-1");
    assert_eq!(ptr.generation, 3);
    assert_eq!(ptr.kind, PointerKind::ActionMarker);
    assert!(ptr.acknowledged);
    assert_eq!((ptr.x, ptr.y), (200.0, 150.0));

    tab.stop.cancel();
    let _ = pumping.await;
    server.abort();
}

#[tokio::test]
async fn preview_manager_input_rejects_personal_mode_and_reload_document_crash_bump_epoch() {
    let probe = json!({
        "url": "https://localhost:3000/app",
        "title": "App",
        "scrollX": 0.0,
        "scrollY": 0.0,
        "passwordFocus": false
    });
    let (nav_tx, nav_rx) = tokio::sync::oneshot::channel();
    let (session, server) = mock_cdp_session(probe, Some(nav_rx)).await;
    let tab = make_tab(
        session,
        "https://localhost:3000/app",
        "human",
        Some(SessionWorkspaceMode::Personal),
    );
    let manager = PreviewManager::default();
    lock(&manager.tabs).insert("tab-1".into(), tab.clone());

    let click: PreviewInput =
        serde_json::from_value(json!({ "kind": "click", "x": 10.0, "y": 10.0 })).unwrap();
    let err = manager
        .input("thread-1", "tab-1", &click)
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("Personal desktop input is forbidden")
    );

    let e0 = manager.viewport_epoch("thread-1", "tab-1").unwrap();
    manager.reload("thread-1", "tab-1", false).await.unwrap();
    let e1 = manager.viewport_epoch("thread-1", "tab-1").unwrap();
    assert!(e1 > e0, "reload must bump viewport_epoch");

    watch_document(&mut *tab.session.lock().await, &tab);
    let mut ptr_rx = tab.pointers.subscribe();
    let _ = nav_tx.send(());
    let clear = tokio::time::timeout(Duration::from_secs(1), ptr_rx.recv())
        .await
        .expect("Page.frameNavigated via watch_document must trigger clear_pointer & epoch bump")
        .unwrap();
    assert_eq!(clear.phase, "clear");
    let e2 = tab.viewport_epoch.load(Ordering::Acquire);
    assert!(e2 > e1, "watch_document must bump viewport_epoch");

    let mut crashes = Crashes::default();
    bring_back(&tab, &mut crashes).await;
    let e3 = tab.viewport_epoch.load(Ordering::Acquire);
    assert!(e3 > e2, "bring_back must bump viewport_epoch");

    server.abort();
}
