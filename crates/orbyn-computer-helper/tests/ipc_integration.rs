//! Real Unix domain socket integration tests for `orbyn-computer-helper`.
//!
//! Uses deterministic `FakeDesktopDriver`, fake permission backend, and pure-state safety
//! controller over real `UnixListener` / `UnixStream` connections with zero sleeps.

#![cfg(unix)]

mod support;

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use orbyn_computer::{
    AxAction, HELPER_PROTOCOL_VERSION, HelperErrorKind, HelperEvent, HelperPayload,
    HelperPermissionPane, HelperRequest, HelperResponseEnvelope, HelperResult, KeyAction,
    KeyModifier, PasteOptions, PasteResult, PointerAction, PointerButton, RecordedAction,
    read_bounded_line,
};
use orbyn_computer_helper::{
    HelperSafetyController, HelperServer, HelperServerConfig, PermissionBackend, read_token_file,
};
use support::{FakePermissionBackend, TempDirGuard, TestClient, seeded_fake_driver};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::time::timeout;

#[tokio::test]
async fn unauthenticated_wrong_token_protocol_mismatch_and_oversized_frames_rejected() {
    let dir = TempDirGuard::new("auth");
    let socket = dir.socket_path();
    let mut config = HelperServerConfig::new(&socket, "top-secret-token");
    config.max_frame_bytes = 512;

    let server = HelperServer::new(
        config,
        seeded_fake_driver(),
        Arc::new(FakePermissionBackend::new()),
        Arc::new(HelperSafetyController::without_native_hook()),
    );
    let handle = server.bind_and_spawn().expect("start helper server");

    let mode = fs::metadata(&socket)
        .expect("stat socket")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);

    // Second instance attempting to bind the same live socket must fail with AddrInUse.
    let duplicate = HelperServer::new(
        HelperServerConfig::new(&socket, "top-secret-token"),
        seeded_fake_driver(),
        Arc::new(FakePermissionBackend::new()),
        Arc::new(HelperSafetyController::without_native_hook()),
    );
    let err = duplicate
        .bind_and_spawn()
        .err()
        .expect("duplicate server must fail");
    assert_eq!(err.kind(), ErrorKind::AddrInUse);

    let mut client = TestClient::connect(&socket).await;
    assert!(matches!(
        client.rpc(HelperRequest::Health).await,
        HelperResult::Err {
            kind: HelperErrorKind::Unauthorized,
            ..
        }
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::Hello {
                protocol_version: HELPER_PROTOCOL_VERSION + 99,
                token: "top-secret-token".to_owned(),
            })
            .await,
        HelperResult::Err {
            kind: HelperErrorKind::ProtocolMismatch,
            ..
        }
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::Hello {
                protocol_version: HELPER_PROTOCOL_VERSION,
                token: "wrong-token".to_owned(),
            })
            .await,
        HelperResult::Err {
            kind: HelperErrorKind::Unauthorized,
            ..
        }
    ));

    // After 3 failed auth attempts on the same connection, server disconnects the peer.
    client.expect_closed().await;

    // Oversized frame is rejected cleanly without crashing the server.
    let mut bad_stream = UnixStream::connect(&socket).await.expect("connect");
    let mut huge = vec![b'a'; 1024];
    huge.push(b'\n');
    bad_stream.write_all(&huge).await.expect("write huge frame");
    bad_stream.flush().await.expect("flush huge frame");
    let (bad_read, _) = bad_stream.into_split();
    let mut bad_reader = BufReader::new(bad_read);
    let reply = read_bounded_line(&mut bad_reader, 4096)
        .await
        .expect("read oversized reply")
        .expect("expected error reply");
    let env: HelperResponseEnvelope = serde_json::from_str(&reply).expect("decode reply");
    assert!(matches!(
        env,
        HelperResponseEnvelope::Response {
            result: HelperResult::Err {
                kind: HelperErrorKind::InvalidInput,
                ..
            },
            ..
        }
    ));

    // Fresh authenticated client succeeds after the rejected oversized connection.
    let mut good = TestClient::connect(&socket).await;
    assert!(matches!(
        good.rpc(HelperRequest::Hello {
            protocol_version: HELPER_PROTOCOL_VERSION,
            token: "top-secret-token".to_owned(),
        })
        .await,
        HelperResult::Ok {
            payload: HelperPayload::Hello {
                protocol_version: HELPER_PROTOCOL_VERSION,
                ..
            }
        }
    ));

    handle.shutdown().await;
    assert!(!socket.exists(), "socket file must be removed on shutdown");
}

#[tokio::test]
async fn full_authenticated_rpc_roundtrip_and_graceful_shutdown() {
    let dir = TempDirGuard::new("full");
    let socket = dir.socket_path();
    let driver = seeded_fake_driver();
    let perms = Arc::new(FakePermissionBackend::new());
    let safety = Arc::new(HelperSafetyController::without_native_hook());

    let server = HelperServer::new(
        HelperServerConfig::new(&socket, "valid-token-4562"),
        Arc::clone(&driver) as Arc<dyn orbyn_computer::DesktopDriver>,
        Arc::clone(&perms) as Arc<dyn PermissionBackend>,
        Arc::clone(&safety) as Arc<dyn orbyn_computer_helper::SafetyBackend>,
    );
    let handle = server.bind_and_spawn().expect("start helper server");

    let mut client = TestClient::connect(&socket).await;
    assert!(matches!(
        client
            .rpc(HelperRequest::Hello {
                protocol_version: HELPER_PROTOCOL_VERSION,
                token: "valid-token-4562".to_owned(),
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Hello { .. }
        }
    ));

    assert!(matches!(
        client.rpc(HelperRequest::Health).await,
        HelperResult::Ok {
            payload: HelperPayload::Health(h)
        } if h.protocol_version == HELPER_PROTOCOL_VERSION && h.pid == std::process::id()
    ));

    assert!(matches!(
        client.rpc(HelperRequest::PermissionsStatus).await,
        HelperResult::Ok {
            payload: HelperPayload::PermissionsStatus(p)
        } if p.accessibility && p.screen_recording && p.all_granted
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::PermissionsOpenPane {
                pane: HelperPermissionPane::Accessibility,
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Ack
        }
    ));
    assert_eq!(
        perms.opened_panes(),
        vec![HelperPermissionPane::Accessibility]
    );

    assert!(matches!(
        client.rpc(HelperRequest::ListApps).await,
        HelperResult::Ok {
            payload: HelperPayload::Apps(apps)
        } if apps.len() == 1 && apps[0].id == "com.apple.TextEdit"
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::ListWindows { app_id: None })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Windows(wins)
        } if wins.len() == 1 && wins[0].id == 101
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::ListWindows {
                app_id: Some("com.apple.TextEdit".to_owned()),
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Windows(wins)
        } if wins.len() == 1 && wins[0].id == 101
    ));

    assert!(matches!(
        client.rpc(HelperRequest::ListDisplays).await,
        HelperResult::Ok {
            payload: HelperPayload::Displays(displays)
        } if displays.len() == 1 && displays[0].is_main
    ));

    let snapshot_id = match client
        .rpc(HelperRequest::ObserveWindow {
            window_id: 101,
            max_elements: 64,
            max_depth: 8,
            include_screenshot: true,
            include_ocr: false,
        })
        .await
    {
        HelperResult::Ok {
            payload: HelperPayload::Observation(obs),
        } => {
            assert_eq!(obs.window.id, 101);
            assert!(obs.screenshot.is_some());
            assert_eq!(obs.snapshot.elements.len(), 1);
            obs.snapshot.snapshot_id
        }
        other => panic!("expected observation, got {other:?}"),
    };

    assert!(matches!(
        client
            .rpc(HelperRequest::CaptureWindow { window_id: 101 })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Screenshot(shot)
        } if shot.width == 1000 && shot.height == 800
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::FocusedElement {
                window_id: Some(101),
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::FocusedElement(Some(el))
        } if el.element_id == "btn-save"
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::Pointer {
                window_id: 101,
                action: PointerAction::Click {
                    x: 500.0,
                    y: 400.0,
                    button: PointerButton::Left,
                    click_count: 1,
                },
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Ack
        }
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::Key {
                window_id: 101,
                action: KeyAction::Press {
                    key: "s".to_owned(),
                    modifiers: vec![KeyModifier::Meta],
                },
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Ack
        }
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::Paste {
                window_id: 101,
                text: "hello helper".to_owned(),
                options: PasteOptions::default(),
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::PasteResult(PasteResult::Consumed { restored: true })
        }
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::AxAction {
                window_id: 101,
                snapshot_id,
                element_id: "btn-save".to_owned(),
                action: AxAction::Press,
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Ack
        }
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::LaunchApp {
                bundle_or_name: "com.apple.Calculator".to_owned(),
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::App(app)
        } if app.id == "com.apple.Calculator"
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::CloseApp {
                app_id: "com.apple.Calculator".to_owned(),
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Ack
        }
    ));

    let actions = driver.recorded_actions();
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, RecordedAction::Pointer { window_id: 101, .. }))
    );
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, RecordedAction::Key { window_id: 101, .. }))
    );
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, RecordedAction::Paste { window_id: 101, .. }))
    );
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, RecordedAction::Ax { window_id: 101, .. }))
    );
    assert!(actions.iter().any(
        |a| matches!(a, RecordedAction::LaunchApp { app_ref } if app_ref == "com.apple.Calculator")
    ));
    assert!(actions.iter().any(
        |a| matches!(a, RecordedAction::CloseApp { app_id } if app_id == "com.apple.Calculator")
    ));

    assert!(matches!(
        client.rpc(HelperRequest::Shutdown).await,
        HelperResult::Ok {
            payload: HelperPayload::Ack
        }
    ));
    timeout(Duration::from_secs(5), handle.wait())
        .await
        .expect("server did not shut down in time");
    assert!(
        !socket.exists(),
        "socket file must be cleaned up on Shutdown"
    );
}

#[tokio::test]
async fn safety_live_push_events_deliver_paused_by_human_and_aborted_by_esc() {
    let dir = TempDirGuard::new("safety");
    let socket = dir.socket_path();
    let safety = Arc::new(HelperSafetyController::without_native_hook());

    let server = HelperServer::new(
        HelperServerConfig::new(&socket, "safety-token"),
        seeded_fake_driver(),
        Arc::new(FakePermissionBackend::new()),
        Arc::clone(&safety) as Arc<dyn orbyn_computer_helper::SafetyBackend>,
    );
    let handle = server.bind_and_spawn().expect("start helper server");

    let mut client = TestClient::connect(&socket).await;
    assert!(matches!(
        client
            .rpc(HelperRequest::Hello {
                protocol_version: HELPER_PROTOCOL_VERSION,
                token: "safety-token".to_owned(),
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Hello { .. }
        }
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::SafetyStart {
                pointer_pause: true,
                double_esc_abort: true,
                initial_anchor: Some((100.0, 100.0)),
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::SafetyStatus(s)
        } if s.active && s.pointer_pause && s.double_esc_abort
    ));

    assert!(matches!(
        client
            .rpc(HelperRequest::SafetyConfigure {
                pointer_pause: Some(true),
                double_esc_abort: Some(true),
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::SafetyStatus(s)
        } if s.active
    ));

    safety.inject_pointer_move(140.0, 100.0, 50);
    let paused = client
        .wait_for_event(|ev| matches!(ev, HelperEvent::PausedByHuman { .. }))
        .await;
    assert!(matches!(
        paused,
        HelperEvent::PausedByHuman {
            delta_px: Some(d),
            ..
        } if d >= 39.9
    ));

    safety.inject_key_press(53, true, 1_000);
    safety.inject_key_press(53, true, 1_400);
    let aborted = client
        .wait_for_event(|ev| matches!(ev, HelperEvent::AbortedByEsc))
        .await;
    assert_eq!(aborted, HelperEvent::AbortedByEsc);

    assert!(matches!(
        client.rpc(HelperRequest::SafetyStatus).await,
        HelperResult::Ok {
            payload: HelperPayload::SafetyStatus(s)
        } if s.aborted_by_esc && !s.active
    ));

    assert!(matches!(
        client.rpc(HelperRequest::SafetyStop).await,
        HelperResult::Ok {
            payload: HelperPayload::SafetyStatus(s)
        } if !s.active && !s.paused_by_human && !s.aborted_by_esc
    ));

    handle.shutdown().await;
}

#[test]
fn token_file_enforces_strict_0600_permissions_and_rejects_symlinks_and_redacts_debug() {
    let dir = TempDirGuard::new("token");
    let token_path = dir.path().join("token");
    fs::write(&token_path, "my-secret-token\n").expect("write token");

    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o644)).expect("chmod 644");
    assert!(
        read_token_file(&token_path).is_err(),
        "0644 token file must be rejected"
    );

    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 600");
    assert_eq!(
        read_token_file(&token_path).expect("0600 token file must succeed"),
        "my-secret-token"
    );

    let link_path = dir.path().join("token-link");
    std::os::unix::fs::symlink(&token_path, &link_path).expect("create symlink");
    assert!(
        read_token_file(&link_path).is_err(),
        "symlink token file must be rejected"
    );

    let cfg = HelperServerConfig::new(dir.socket_path(), "super-secret-value-xyz");
    let debug_str = format!("{cfg:?}");
    assert!(!debug_str.contains("super-secret-value-xyz"));
    assert!(debug_str.contains("<redacted>"));
}

#[tokio::test]
async fn panic_stop_and_shutdown_bypass_slow_inflight_rpc_on_same_socket() {
    struct BlockingPerms(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>);
    #[async_trait::async_trait]
    impl PermissionBackend for BlockingPerms {
        async fn status(&self) -> orbyn_computer::HelperPermissionsStatus {
            FakePermissionBackend::new().status().await
        }
        async fn open_pane(&self, _: HelperPermissionPane) -> Result<(), String> {
            self.0.notify_one();
            self.1.notified().await;
            Ok(())
        }
    }
    async fn next_resp(c: &mut TestClient) -> (u64, HelperResult) {
        loop {
            match timeout(Duration::from_millis(500), c.read_envelope())
                .await
                .expect("timed out")
            {
                HelperResponseEnvelope::Response { id, result } => return (id, result),
                HelperResponseEnvelope::Event { .. } => continue,
            }
        }
    }
    let dir = TempDirGuard::new("oob-panic");
    let (started, release) = (
        Arc::new(tokio::sync::Notify::new()),
        Arc::new(tokio::sync::Notify::new()),
    );
    let safety = Arc::new(HelperSafetyController::without_native_hook());
    let server = HelperServer::new(
        HelperServerConfig::new(dir.socket_path(), "oob-tok"),
        seeded_fake_driver(),
        Arc::new(BlockingPerms(Arc::clone(&started), Arc::clone(&release))),
        Arc::clone(&safety) as Arc<dyn orbyn_computer_helper::SafetyBackend>,
    );
    let handle = server.bind_and_spawn().expect("start server");
    let mut client = TestClient::connect(&dir.socket_path()).await;
    let _ = client
        .rpc(HelperRequest::Hello {
            protocol_version: HELPER_PROTOCOL_VERSION,
            token: "oob-tok".into(),
        })
        .await;

    let slow_id = client
        .send_request(HelperRequest::PermissionsOpenPane {
            pane: HelperPermissionPane::Accessibility,
        })
        .await;
    timeout(Duration::from_secs(2), started.notified())
        .await
        .expect("slow RPC entered");
    let panic_id = client.send_request(HelperRequest::SafetyPanicStop).await;
    let (got_id, got_res) = next_resp(&mut client).await;
    assert_eq!(got_id, panic_id);
    assert!(
        matches!(got_res, HelperResult::Ok { payload: HelperPayload::SafetyStatus(s) } if s.aborted_by_esc)
    );

    release.notify_one();
    assert_eq!(next_resp(&mut client).await.0, slow_id);

    let _stuck = client
        .send_request(HelperRequest::PermissionsOpenPane {
            pane: HelperPermissionPane::ScreenRecording,
        })
        .await;
    timeout(Duration::from_secs(2), started.notified())
        .await
        .expect("second slow RPC entered");
    let shut_id = client.send_request(HelperRequest::Shutdown).await;
    assert_eq!(next_resp(&mut client).await.0, shut_id);
    timeout(Duration::from_secs(2), handle.wait())
        .await
        .expect("server must shut down promptly");
}
