use crate::app::{Core, CoreConfig};
use crate::browser::preview_bridge::Bridge;
use crate::governance::computer::cdp::{BrowserSession, LaunchOptions};
use crate::testing::TempDir;
use orbyn_contracts::PreviewRecordingOptions;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;

use super::crash::{CRASH_WINDOW, Crashes};
use super::expressions::{
    DEFAULT_WAIT_MS, MAX_EXPRESSION_CHARS, MAX_RESULT_BYTES, MAX_WAIT_MS, WAIT_POLL, WAIT_ROUNDS,
    bounded_result, checked_expression, focus_expression, parses_expression, scroll_expression,
    wait_selector_expression, wait_text_expression, wait_timeout,
};
use super::favicon::favicon_url;
use super::lock;
use super::open::file_url;
use super::pump::{decode_base64, pump};
use super::servers::{in_folder, parse_lsof, parse_netstat, parse_windows_listeners};
use super::snapshots::{
    DEFAULT_SNAPSHOT_ELEMENTS, MAX_ADDRESS_CHARS, MAX_NAME_CHARS, MAX_SELECTOR_CHARS,
    MAX_SNAPSHOT_ELEMENTS, MAX_SNAPSHOT_TEXT, MAX_VALUE_CHARS, capped_snapshot,
    snapshot_expression, snapshot_limit,
};
use super::*;

mod capture_tests;

mod recording_capture_tests;

mod profiles_and_lease;
mod pump_and_inspect;

#[test]
fn browser_profile_rename_counts_unicode_characters_after_trimming() {
    let dir = TempDir::new();
    let core = Core::open(CoreConfig::new(
        dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();
    let profile = core.create_browser_profile("Work").unwrap();
    let boundary = "🦀".repeat(64);
    let padded = format!("\u{2003}{boundary}\u{3000}");
    assert_eq!(
        core.rename_browser_profile(&profile.id, &padded)
            .unwrap()
            .name,
        boundary
    );

    let too_long = format!("{boundary}🦀");
    for invalid in [too_long.as_str(), "\u{2003}\u{3000}"] {
        assert!(
            matches!(
                core.rename_browser_profile(&profile.id, invalid),
                Err(CoreError::Invalid(_))
            ),
            "accepted {invalid:?}"
        );
        assert_eq!(core.browser_profiles().unwrap()[0].name, boundary);
    }
}

#[test]
fn browser_profile_rename_persists_the_selected_id_after_reopening_core() {
    let dir = TempDir::new();
    let open = || {
        Core::open(CoreConfig::new(
            dir.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap()
    };
    let core = open();
    let first = core.create_browser_profile("Work").unwrap();
    let second = core.create_browser_profile("Work").unwrap();
    core.rename_browser_profile(&second.id, "R").unwrap();
    drop(core);

    let profiles = open().browser_profiles().unwrap();
    assert_eq!(
        profiles
            .iter()
            .map(|profile| (profile.id.as_str(), profile.name.as_str()))
            .collect::<Vec<_>>(),
        vec![(first.id.as_str(), "Work"), (second.id.as_str(), "R")]
    );
}

pub(super) fn build_fixture_tab(
    session: BrowserSession,
    info: Value,
    workspace_mode: Option<orbyn_contracts::SessionWorkspaceMode>,
    workspace_id: &str,
    workspace_generation: u64,
    worker_id: &str,
    worker_name: &str,
) -> Arc<Tab> {
    let (frames, _) = broadcast::channel(8);
    let (worker_frames, _) = broadcast::channel(16);
    let (worker_pointers, _) = broadcast::channel(16);
    let (pointers, _) = broadcast::channel(16);
    let (agent_paused_tx, _) = watch::channel(AgentLeaseSignal::default());
    Arc::new(Tab {
        info: Mutex::new(serde_json::from_value(info).unwrap()),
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
        // No real browser or profile exists in this protocol fixture.
        profile: PathBuf::new(),
        keep_profile: true,
        browser: PathBuf::new(),
        options: LaunchOptions::default(),
        bridge: Mutex::new(Bridge::default()),
        files: PathBuf::new(),
        cadence_tracker: Mutex::new(super::worker_stream::PreviewCadenceTracker::default()),
        viewport_epoch: AtomicU64::new(1),
        in_flight_navigation: AtomicBool::new(false),
        workspace_mode,
        workspace_id: workspace_id.into(),
        workspace_generation,
        worker_id: worker_id.into(),
        worker_name: worker_name.into(),
    })
}

fn fixture_tab(session: BrowserSession, control: &str) -> Arc<Tab> {
    build_fixture_tab(
        session,
        json!({
            "id": "tab", "thread_id": "thread", "url": "http://fixture/",
            "control": control, "recording": false, "viewers": 0,
            "width": 100, "height": 100, "can_go_back": false,
            "can_go_forward": false, "title": "", "zoom": 1.0,
            "appearance": "system", "mobile": false, "private": false,
            "profile": null, "opened_by": "person", "crashed": false, "load": "idle"
        }),
        None,
        "ws-fixture",
        1,
        "worker-fixture",
        "Worker Fixture",
    )
}

/// A tab holding `profile`, for a test that needs a profile in use without launching a browser.
pub(super) async fn fixture_profile_tab(profile: &str) -> Arc<Tab> {
    let (session, server) = fixture_session(true).await;
    let tab = fixture_tab(session, "none");
    lock(&tab.info).profile = Some(profile.to_owned());
    drop(server);
    tab
}

async fn fixture_session(
    safe_focus: bool,
) -> (BrowserSession, tokio::task::JoinHandle<Vec<Value>>) {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let mut requests = Vec::new();
        while let Some(Ok(frame)) = socket.next().await {
            let Ok(text) = frame.to_text() else { continue };
            let request: Value = serde_json::from_str(text).unwrap();
            let result = match request["method"].as_str().unwrap() {
                "Target.getTargets" => {
                    json!({ "targetInfos": [{ "type": "page", "targetId": "target" }] })
                }
                "Target.attachToTarget" => json!({ "sessionId": "session" }),
                "Page.getFrameTree" => json!({ "frameTree": { "frame": { "id": "main" } } }),
                "Page.createIsolatedWorld" => json!({ "executionContextId": 7 }),
                "Runtime.evaluate" => json!({ "result": { "value": safe_focus } }),
                _ => json!({}),
            };
            requests.push(request.clone());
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
        requests
    });
    let session = BrowserSession::connect(&format!("ws://{address}"), None)
        .await
        .unwrap();
    (session, server)
}

#[tokio::test]
async fn unsafe_focus_suppresses_saved_labels_without_suppressing_human_dispatch() {
    let dir = TempDir::new();
    let (session, server) = fixture_session(false).await;
    let tab = fixture_tab(session, "human");
    let manager = PreviewManager::default();
    lock(&manager.tabs).insert("tab".into(), tab.clone());
    let folder = dir.path().join("recording");
    manager
        .start_recording(
            "thread",
            "tab",
            folder.clone(),
            PreviewRecordingOptions {
                show_key_presses: true,
                ..PreviewRecordingOptions::default()
            },
        )
        .unwrap();
    let owner = lock(&tab.recording).clone().unwrap();
    let input = serde_json::from_value(json!({ "kind": "key", "text": "Backspace" })).unwrap();
    manager.input("thread", "tab", &input).await.unwrap();
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(200, 100)
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
    owner.frame(owner.capture(jpeg.into_inner())).await;
    let done = manager.stop_recording("thread", "tab").await.unwrap();
    assert_eq!(done.frames, 1);
    let pixels = image::load_from_memory_with_format(
        &std::fs::read(folder.join("000000.jpg")).unwrap(),
        image::ImageFormat::Jpeg,
    )
    .unwrap()
    .to_rgb8();
    for y in 62..92 {
        for x in 8..178 {
            assert!(
                pixels.get_pixel(x, y)[0] < 70,
                "unsafe focus must not produce key-badge pixels"
            );
        }
    }
    drop(owner);
    drop(tab);
    drop(manager);
    let requests = server.await.unwrap();
    let dispatched: Vec<_> = requests
        .iter()
        .filter(|request| request["method"] == "Input.dispatchKeyEvent")
        .map(|request| request["params"]["type"].as_str().unwrap())
        .collect();
    assert_eq!(dispatched, ["keyDown", "keyUp"]);
    let world = requests
        .iter()
        .find(|request| request["method"] == "Page.createIsolatedWorld")
        .expect("the focus check makes its own world");
    assert_eq!(world["params"]["frameId"], "main");
    let focus = requests
        .iter()
        .find(|request| request["method"] == "Runtime.evaluate")
        .unwrap();
    assert_eq!(
        focus["params"]["contextId"], 7,
        "the page's own scripts never see the focus check"
    );
}

#[tokio::test]
async fn a_dialog_never_waits_behind_the_per_frame_focus_check() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let dir = TempDir::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (checking, checked) = tokio::sync::oneshot::channel();
    let mut checking = Some(checking);
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let mut evaluated = 0;
        while let Some(Ok(frame)) = socket.next().await {
            let Ok(text) = frame.to_text() else { continue };
            let request: Value = serde_json::from_str(text).unwrap();
            let event = |method: &str| {
                Message::text(
                    json!({ "method": method, "sessionId": "session", "params": {} }).to_string(),
                )
            };
            let result = match request["method"].as_str().unwrap() {
                "Target.getTargets" => {
                    json!({ "targetInfos": [{ "type": "page", "targetId": "target" }] })
                }
                "Target.attachToTarget" => json!({ "sessionId": "session" }),
                "Page.getFrameTree" => json!({ "frameTree": { "frame": { "id": "main" } } }),
                "Page.captureScreenshot" => json!({ "data": "" }),
                "Page.createIsolatedWorld" => json!({ "executionContextId": 7 }),
                "Runtime.evaluate" => {
                    evaluated += 1;
                    if evaluated == 1 {
                        // The page opens an alert; a page script never answers now.
                        socket
                            .send(event("Page.javascriptDialogOpening"))
                            .await
                            .unwrap();
                        if let Some(checking) = checking.take() {
                            let _ = checking.send(());
                        }
                        continue;
                    }
                    json!({ "result": { "value": true } })
                }
                "Page.handleJavaScriptDialog" => {
                    socket
                        .send(event("Page.javascriptDialogClosed"))
                        .await
                        .unwrap();
                    json!({})
                }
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
    });
    let session = BrowserSession::connect(&format!("ws://{address}"), None)
        .await
        .unwrap();
    let tab = fixture_tab(session, "human");
    let manager = PreviewManager::default();
    lock(&manager.tabs).insert("tab".into(), tab.clone());
    manager
        .start_recording(
            "thread",
            "tab",
            dir.path().join("recording"),
            PreviewRecordingOptions {
                show_key_presses: true,
                ..PreviewRecordingOptions::default()
            },
        )
        .unwrap();
    let pumping = tokio::spawn(pump(tab.clone()));
    // The pump is in its focus check, which the open alert would hold.
    tokio::time::timeout(Duration::from_secs(3), checked)
        .await
        .unwrap()
        .unwrap();
    let answered = tokio::time::timeout(
        Duration::from_secs(3),
        manager.answer_dialog("thread", "tab", true, None),
    )
    .await;
    pumping.abort();
    let _ = pumping.await;
    let _ = manager.stop_recording("thread", "tab").await;
    drop(tab);
    drop(manager);
    server.abort();
    assert!(
        answered.is_ok(),
        "answering the dialog waited behind the focus check"
    );
    assert!(answered.unwrap().unwrap());
}

#[tokio::test]
async fn failed_summary_publication_keeps_the_manager_owner_for_retry() {
    let dir = TempDir::new();
    let (session, server) = fixture_session(false).await;
    let tab = fixture_tab(session, "human");
    let manager = PreviewManager::default();
    lock(&manager.tabs).insert("tab".into(), tab.clone());
    let folder = dir.path().join("recording");
    manager
        .start_recording(
            "thread",
            "tab",
            folder.clone(),
            PreviewRecordingOptions::default(),
        )
        .unwrap();
    let owner = lock(&tab.recording).clone().unwrap();
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(200, 100)
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
    owner.frame(owner.capture(jpeg.into_inner())).await;
    // A directory at the final manifest path forces rename failure on both OSes.
    std::fs::create_dir(folder.join("recording.json")).unwrap();
    assert!(manager.stop_recording("thread", "tab").await.is_err());
    let retained = lock(&tab.recording).clone().unwrap();
    assert!(Arc::ptr_eq(&retained, &owner));
    assert!(!retained.active());
    assert!(tab.view().recording_error.unwrap().contains("publish"));
    assert!(
        manager
            .start_recording(
                "thread",
                "tab",
                folder.with_extension("replacement"),
                PreviewRecordingOptions::default()
            )
            .is_err()
    );
    // Move only the synthetic obstacle within this test's unique artifact folder.
    std::fs::rename(
        folder.join("recording.json"),
        folder.join("publication-obstacle"),
    )
    .unwrap();
    let done = manager.stop_recording("thread", "tab").await.unwrap();
    assert_eq!(done.frames, 1);
    assert_eq!(PathBuf::from(done.path), folder);
    assert!(lock(&tab.recording).is_none());
    let summary: Value =
        serde_json::from_slice(&std::fs::read(folder.join("recording.json")).unwrap()).unwrap();
    assert_eq!(summary["frames"], 1);
    assert!(folder.join("000000.jpg").is_file());
    assert!(!folder.join("000001.jpg").exists());
    drop(retained);
    drop(owner);
    drop(tab);
    drop(manager);
    server.await.unwrap();
}

#[tokio::test]
async fn same_count_viewer_turnover_receives_the_static_frame() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (capturing, mut captures) =
        tokio::sync::mpsc::channel::<tokio::sync::oneshot::Sender<()>>(1);
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        while let Some(Ok(frame)) = socket.next().await {
            let Ok(text) = frame.to_text() else { continue };
            let request: Value = serde_json::from_str(text).unwrap();
            let result = match request["method"].as_str().unwrap() {
                "Target.getTargets" => {
                    json!({"targetInfos":[{"type":"page","targetId":"target"}]})
                }
                "Target.attachToTarget" => json!({"sessionId":"session"}),
                "Page.getFrameTree" => json!({"frameTree":{"frame":{"id":"main"}}}),
                "Page.captureScreenshot" => {
                    let (release, released) = tokio::sync::oneshot::channel();
                    if capturing.send(release).await.is_err() || released.await.is_err() {
                        break;
                    }
                    json!({"data":"static-frame"})
                }
                _ => json!({}),
            };
            if socket
                .send(Message::text(
                    json!({"id":request["id"],"result":result}).to_string(),
                ))
                .await
                .is_err()
            {
                break;
            }
        }
    });
    let session = BrowserSession::connect(&format!("ws://{address}"), None)
        .await
        .unwrap();
    let tab = fixture_tab(session, "none");
    let manager = PreviewManager::default();
    lock(&manager.tabs).insert("tab".into(), tab.clone());
    let mut first = manager.subscribe("thread", "tab").unwrap();
    let pumping = tokio::spawn(pump(tab.clone()));

    let result = tokio::time::timeout(Duration::from_secs(5), async {
        captures.recv().await.unwrap().send(()).unwrap();
        assert_eq!(first.recv().await.unwrap().as_ref(), "static-frame");

        // The next capture has already sampled one viewer. Replace that
        // viewer before its reply, so the pump never observes a count change.
        let second = captures.recv().await.unwrap();
        drop(first);
        let mut replacement = manager.subscribe("thread", "tab").unwrap();
        assert_eq!(tab.frames.receiver_count(), 1);
        second.send(()).unwrap();

        // Observing each later screenshot proves the preceding pump iteration
        // finished. No sleep guesses whether the same-count frames were sent.
        captures.recv().await.unwrap().send(()).unwrap();
        let fourth = captures.recv().await.unwrap();
        let same_count = replacement.try_recv();

        // A true count increase must still deliver the identical frame. The
        // fourth capture sampled one viewer, so release it and then the fifth.
        let mut additional = manager.subscribe("thread", "tab").unwrap();
        assert_eq!(tab.frames.receiver_count(), 2);
        fourth.send(()).unwrap();
        captures.recv().await.unwrap().send(()).unwrap();
        let recovered = replacement.recv().await.unwrap();
        let increased = additional.recv().await.unwrap();

        // The additional subscription was made during capture. Once its
        // initial frame is delivered, stable viewers suppress duplicates.
        let sixth = captures.recv().await.unwrap();
        assert!(matches!(
            replacement.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
        assert!(matches!(
            additional.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
        sixth.send(()).unwrap();
        let _seventh = captures.recv().await.unwrap();
        assert!(matches!(
            replacement.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
        assert!(matches!(
            additional.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
        (same_count, recovered, increased)
    })
    .await;

    // Always release the synthetic owners before asserting the regression.
    pumping.abort();
    let _ = pumping.await;
    drop(captures);
    drop(manager);
    drop(tab);
    server.await.unwrap();
    let (same_count, recovered, increased) = result.expect("controlled pump must progress");
    assert_eq!(recovered.as_ref(), "static-frame");
    assert_eq!(increased.as_ref(), "static-frame");
    assert_eq!(
        same_count
            .expect("replacement viewer must receive the unchanged page")
            .as_ref(),
        "static-frame",
    );
}
