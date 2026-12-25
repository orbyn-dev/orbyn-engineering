//! Shared deterministic test harness for `orbyn-computer-helper` UDS integration tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_computer::{
    AxElement, FakeDesktopDriver, HelperEvent, HelperPermissionPane, HelperPermissionsStatus,
    HelperRequest, HelperRequestEnvelope, HelperResponseEnvelope, HelperResult, NativeApp,
    NativeDisplay, NativeWindow, NormalizedRect, Rect, WindowScreenshot, encode_ndjson_line,
    read_bounded_line,
};
use orbyn_computer_helper::PermissionBackend;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::timeout;

static DIR_COUNTER: AtomicU64 = AtomicU64::new(1);

pub struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    pub fn new(label: &str) -> Self {
        let id = DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = PathBuf::from(format!("/tmp/orbyn-ch-{label}-{pid}-{id}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    pub fn socket_path(&self) -> PathBuf {
        self.path.join("h.sock")
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub struct FakePermissionBackend {
    opened: Mutex<Vec<HelperPermissionPane>>,
}

impl FakePermissionBackend {
    pub fn new() -> Self {
        Self {
            opened: Mutex::new(Vec::new()),
        }
    }

    pub fn opened_panes(&self) -> Vec<HelperPermissionPane> {
        self.opened.lock().expect("lock opened").clone()
    }
}

#[async_trait]
impl PermissionBackend for FakePermissionBackend {
    async fn status(&self) -> HelperPermissionsStatus {
        HelperPermissionsStatus {
            platform: "test".to_owned(),
            accessibility: true,
            screen_recording: true,
            microphone: false,
            all_granted: true,
            screen_recording_requires_relaunch: Some(false),
            ad_hoc_signed: Some(false),
            bundle_id: Some(format!(
                "{}.test",
                orbyn_contracts::COMPUTER_HELPER_BUNDLE_ID
            )),
            bundle_path: Some("/Applications/OrbynComputerUse.app".to_owned()),
            executable_path: Some("/usr/local/bin/orbyn-computer-use".to_owned()),
            helper_pid: std::process::id(),
            detail: None,
        }
    }

    async fn open_pane(&self, pane: HelperPermissionPane) -> Result<(), String> {
        self.opened.lock().expect("lock opened").push(pane);
        Ok(())
    }
}

pub struct TestClient {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    next_id: u64,
}

impl TestClient {
    pub async fn connect(socket_path: &Path) -> Self {
        let stream = UnixStream::connect(socket_path)
            .await
            .expect("connect to helper socket");
        let (read_half, write_half) = stream.into_split();
        Self {
            reader: BufReader::new(read_half),
            writer: write_half,
            next_id: 1,
        }
    }

    pub async fn send_request(&mut self, request: HelperRequest) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let env = HelperRequestEnvelope::new(id, request);
        let bytes = encode_ndjson_line(&env, 1024 * 1024).expect("encode request");
        self.writer.write_all(&bytes).await.expect("write request");
        self.writer.flush().await.expect("flush request");
        id
    }

    pub async fn read_envelope(&mut self) -> HelperResponseEnvelope {
        let line = timeout(
            Duration::from_secs(5),
            read_bounded_line(&mut self.reader, 1024 * 1024),
        )
        .await
        .expect("timed out waiting for helper frame")
        .expect("read helper frame")
        .expect("unexpected EOF from helper");
        serde_json::from_str(&line).expect("decode helper envelope")
    }

    pub async fn rpc(&mut self, request: HelperRequest) -> HelperResult {
        let expected_id = self.send_request(request).await;
        loop {
            match self.read_envelope().await {
                HelperResponseEnvelope::Response { id, result } if id == expected_id => {
                    return result;
                }
                HelperResponseEnvelope::Event { .. } => continue,
                other => panic!("unexpected envelope while awaiting id {expected_id}: {other:?}"),
            }
        }
    }

    pub async fn wait_for_event<F>(&mut self, mut predicate: F) -> HelperEvent
    where
        F: FnMut(&HelperEvent) -> bool,
    {
        loop {
            match self.read_envelope().await {
                HelperResponseEnvelope::Event { event } if predicate(&event) => return event,
                HelperResponseEnvelope::Event { .. } => continue,
                other => panic!("unexpected non-event while waiting for event: {other:?}"),
            }
        }
    }

    pub async fn expect_closed(&mut self) {
        let res = timeout(
            Duration::from_secs(5),
            read_bounded_line(&mut self.reader, 1024),
        )
        .await
        .expect("timed out waiting for server disconnect");
        assert!(
            matches!(res, Ok(None) | Err(_)),
            "expected server to close connection, got {res:?}"
        );
    }
}

pub fn seeded_fake_driver() -> Arc<FakeDesktopDriver> {
    let driver = Arc::new(FakeDesktopDriver::new());
    driver.add_app(NativeApp {
        id: "com.apple.TextEdit".to_owned(),
        name: "TextEdit".to_owned(),
        pid: 4242,
        bundle_id: Some("com.apple.TextEdit".to_owned()),
        icon_png: None,
        is_active: true,
    });
    driver.add_window(NativeWindow {
        id: 101,
        app_id: "com.apple.TextEdit".to_owned(),
        pid: 4242,
        title: "Scratchpad".to_owned(),
        bounds: Rect::new(0.0, 0.0, 1000.0, 800.0),
        is_focused: true,
        is_minimized: false,
    });
    driver.add_display(NativeDisplay {
        id: 1,
        bounds: Rect::new(0.0, 0.0, 2560.0, 1440.0),
        is_main: true,
        scale_factor: 2.0,
    });
    driver.set_window_elements(
        101,
        vec![AxElement {
            element_id: "btn-save".to_owned(),
            role: "AXButton".to_owned(),
            subrole: None,
            title: Some("Save".to_owned()),
            label: Some("Save".to_owned()),
            value: None,
            bounds: Some(NormalizedRect::new(100.0, 100.0, 120.0, 40.0)),
            enabled: true,
            focused: true,
            is_secure: false,
            actions: vec!["AXPress".to_owned()],
            depth: 1,
            children: Vec::new(),
        }],
    );
    driver.set_screenshot(
        101,
        WindowScreenshot {
            png_bytes: vec![137, 80, 78, 71, 13, 10, 26, 10],
            width: 1000,
            height: 800,
            scale_factor: 2.0,
        },
    );
    driver
}
