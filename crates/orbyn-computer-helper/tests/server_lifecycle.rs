//! Integration tests for `orbyn-computer-helper` oversized response handling and idle timeout lifecycle.

#![cfg(unix)]

#[allow(dead_code)]
mod support;

use std::sync::Arc;
use std::time::Duration;

use orbyn_computer::{
    HELPER_PROTOCOL_VERSION, HelperErrorKind, HelperPayload, HelperRequest, HelperResult,
    WindowScreenshot,
};
use orbyn_computer_helper::{HelperSafetyController, HelperServer, HelperServerConfig};
use support::{FakePermissionBackend, TempDirGuard, TestClient, seeded_fake_driver};
use tokio::time::timeout;

#[tokio::test]
async fn oversized_response_frame_returns_error_instead_of_hanging() {
    let dir = TempDirGuard::new("oversized-resp");
    let socket = dir.socket_path();
    let driver = seeded_fake_driver();
    driver.set_screenshot(
        101,
        WindowScreenshot {
            png_bytes: vec![0xAB; 4096],
            width: 1000,
            height: 800,
            scale_factor: 1.0,
        },
    );

    let mut config = HelperServerConfig::new(&socket, "oversized-token");
    config.max_frame_bytes = 1024;

    let server = HelperServer::new(
        config,
        driver,
        Arc::new(FakePermissionBackend::new()),
        Arc::new(HelperSafetyController::without_native_hook()),
    );
    let handle = server.bind_and_spawn().expect("start helper server");

    let mut client = TestClient::connect(&socket).await;
    assert!(matches!(
        client
            .rpc(HelperRequest::Hello {
                protocol_version: HELPER_PROTOCOL_VERSION,
                token: "oversized-token".to_owned(),
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Hello { .. }
        }
    ));

    let res = timeout(
        Duration::from_secs(2),
        client.rpc(HelperRequest::CaptureWindow { window_id: 101 }),
    )
    .await
    .expect("oversized response must fail fast instead of hanging");
    assert!(
        matches!(
            res,
            HelperResult::Err {
                kind: HelperErrorKind::Internal,
                ref message,
                ..
            } if message.contains("exceeds limit") || message.contains("too large")
        ),
        "expected Internal encode error, got {res:?}"
    );

    // Subsequent small RPCs on the same connection keep working.
    assert!(matches!(
        client.rpc(HelperRequest::Health).await,
        HelperResult::Ok {
            payload: HelperPayload::Health(_)
        }
    ));

    handle.shutdown().await;
}

#[tokio::test]
async fn idle_timeout_resets_when_last_authenticated_client_disconnects() {
    let dir = TempDirGuard::new("idle-reset");
    let socket = dir.socket_path();
    let mut config = HelperServerConfig::new(&socket, "idle-token");
    config.idle_timeout = Some(Duration::from_millis(300));

    let server = HelperServer::new(
        config,
        seeded_fake_driver(),
        Arc::new(FakePermissionBackend::new()),
        Arc::new(HelperSafetyController::without_native_hook()),
    );
    let handle = server.bind_and_spawn().expect("start helper server");
    let mut shutdown_rx = handle.shutdown_trigger().subscribe();

    let mut client1 = TestClient::connect(&socket).await;
    assert!(matches!(
        client1
            .rpc(HelperRequest::Hello {
                protocol_version: HELPER_PROTOCOL_VERSION,
                token: "idle-token".to_owned(),
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Hello { .. }
        }
    ));

    // Hold client1 connected until right before the original 300ms startup deadline.
    assert!(
        timeout(Duration::from_millis(230), shutdown_rx.changed())
            .await
            .is_err(),
        "server must not shut down while an authenticated client is connected"
    );
    assert!(matches!(
        client1.rpc(HelperRequest::Health).await,
        HelperResult::Ok {
            payload: HelperPayload::Health(_)
        }
    ));

    // Disconnect right before the original 300ms deadline. The server must grant a fresh
    // full 300ms idle window rather than shutting down ~70ms later on the stale startup tick.
    drop(client1);
    assert!(
        timeout(Duration::from_millis(160), shutdown_rx.changed())
            .await
            .is_err(),
        "server shut down on stale startup deadline instead of resetting idle_timeout on disconnect"
    );

    let mut client2 = TestClient::connect(&socket).await;
    assert!(matches!(
        client2
            .rpc(HelperRequest::Hello {
                protocol_version: HELPER_PROTOCOL_VERSION,
                token: "idle-token".to_owned(),
            })
            .await,
        HelperResult::Ok {
            payload: HelperPayload::Hello { .. }
        }
    ));
    assert!(matches!(
        client2.rpc(HelperRequest::Health).await,
        HelperResult::Ok {
            payload: HelperPayload::Health(_)
        }
    ));

    // Once the last client disconnects and the full idle_timeout elapses, the server shuts down.
    drop(client2);
    timeout(Duration::from_secs(2), handle.wait())
        .await
        .expect("server should shut down after full idle timeout");
    assert!(!socket.exists(), "socket file must be removed on idle exit");
}

#[test]
fn self_check_reports_readiness_without_starting_a_session() {
    let binary = env!("CARGO_BIN_EXE_orbyn-computer-use");
    let output = std::process::Command::new(binary)
        .arg("--self-check")
        .output()
        .unwrap();
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["protocol_version"], HELPER_PROTOCOL_VERSION);
    assert_eq!(report["takeover"]["monitoring"], false);
    assert_eq!(
        report["permissions"]["platform"],
        orbyn_computer_helper::current_platform_name()
    );
    assert!(report["permissions"]["all_granted"].is_boolean());
    let mixed = std::process::Command::new(binary)
        .args(["--self-check", "--headless"])
        .output()
        .unwrap();
    assert!(!mixed.status.success());
}
