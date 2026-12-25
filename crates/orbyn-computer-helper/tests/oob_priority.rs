//! Out-of-band urgent RPC priority tests for `orbyn-computer-helper`.
//!
//! Verifies that `SafetyPanicStop`, `StreamStop`, and `Shutdown` bypass slow in-flight
//! non-urgent RPCs on the same Unix domain socket connection.

#![cfg(unix)]

#[allow(dead_code)]
mod support;

use std::sync::Arc;
use std::time::Duration;

use orbyn_computer::{
    DesktopDriver, HELPER_PROTOCOL_VERSION, HelperPayload, HelperPermissionPane, HelperRequest,
    HelperResponseEnvelope, HelperResult, StreamConfig,
};
use orbyn_computer_helper::{
    HelperSafetyController, HelperServer, HelperServerConfig, PermissionBackend, SafetyBackend,
};
use support::{FakePermissionBackend, TempDirGuard, TestClient, seeded_fake_driver};
use tokio::sync::Notify;
use tokio::time::timeout;

struct BlockingPerms(Arc<Notify>, Arc<Notify>);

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

async fn next_resp(client: &mut TestClient) -> (u64, HelperResult) {
    loop {
        match timeout(Duration::from_millis(500), client.read_envelope())
            .await
            .expect("timed out waiting for helper RPC response")
        {
            HelperResponseEnvelope::Response { id, result } => return (id, result),
            HelperResponseEnvelope::Event { .. } => continue,
        }
    }
}

#[tokio::test]
async fn panic_stop_stream_stop_and_shutdown_bypass_slow_inflight_rpc_on_same_socket() {
    let dir = TempDirGuard::new("oob-priority");
    let (started, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let driver = seeded_fake_driver();
    let safety = Arc::new(HelperSafetyController::without_native_hook());
    let server = HelperServer::new(
        HelperServerConfig::new(dir.socket_path(), "oob-tok"),
        Arc::clone(&driver) as Arc<dyn DesktopDriver>,
        Arc::new(BlockingPerms(Arc::clone(&started), Arc::clone(&release))),
        Arc::clone(&safety) as Arc<dyn SafetyBackend>,
    );
    let handle = server.bind_and_spawn().expect("start helper server");

    let mut client = TestClient::connect(&dir.socket_path()).await;
    let hello = client
        .rpc(HelperRequest::Hello {
            protocol_version: HELPER_PROTOCOL_VERSION,
            token: "oob-tok".into(),
        })
        .await;
    assert!(matches!(
        hello,
        HelperResult::Ok {
            payload: HelperPayload::Hello { .. }
        }
    ));

    let started_stream = client
        .rpc(HelperRequest::StreamStart {
            display_id: None,
            config: StreamConfig::default(),
        })
        .await;
    assert!(matches!(
        started_stream,
        HelperResult::Ok {
            payload: HelperPayload::StreamStarted { .. }
        }
    ));
    assert!(driver.is_stream_active());

    let slow_id = client
        .send_request(HelperRequest::PermissionsOpenPane {
            pane: HelperPermissionPane::Accessibility,
        })
        .await;
    timeout(Duration::from_secs(2), started.notified())
        .await
        .expect("slow RPC entered");

    let stream_stop_id = client.send_request(HelperRequest::StreamStop).await;
    let (got_id, got_res) = next_resp(&mut client).await;
    assert_eq!(got_id, stream_stop_id);
    assert!(matches!(
        got_res,
        HelperResult::Ok {
            payload: HelperPayload::Ack
        }
    ));
    assert!(!driver.is_stream_active());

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
