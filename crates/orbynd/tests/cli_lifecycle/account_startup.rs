//! macOS startup with an empty HOME / no login keychain completes quickly without blocking on a
//! system keychain dialog.
#![cfg(target_os = "macos")]

use crate::support;

use std::io::Read as _;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::Value;
use support::TempDir;

const ORBYND: &str = env!("CARGO_BIN_EXE_orbynd");

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    async fn shutdown(mut self) {
        if let Some(mut child) = self.0.take() {
            let pid = child.id().to_string();
            let _ = Command::new("kill").args(["-TERM", &pid]).status();
            let status = support::poll_until(Duration::from_secs(5), || {
                std::future::ready(child.try_wait().unwrap())
            })
            .await
            .unwrap_or_else(|| {
                let _ = child.kill();
                let _ = child.wait();
                panic!("orbynd did not shut down cleanly within 5s");
            });
            assert!(status.success(), "orbynd exited with {status}");
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[tokio::test]
async fn orbynd_starts_cleanly_without_macos_keychain_and_serves_info_and_account() {
    let home = TempDir::new();
    let data = TempDir::new();

    let mut command = Command::new(ORBYND);
    command
        .arg("serve")
        .env("HOME", home.path())
        .env("CFFIXED_USER_HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("ORBYN_DATA_DIR", data.path())
        .env("ORBYN_LAUNCH_PROFILE", "smoke")
        .env("ORBYN_OFFLINE", "1")
        .env("ORBYN_KNOWN_ENGINE_IDS", "[]")
        .current_dir(home.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut guard = ChildGuard::new(command.spawn().expect("orbynd should spawn"));
    let service_file = data.path().join("service.json");

    let service: Value = support::poll_until(Duration::from_secs(15), || {
        let parsed = std::fs::read_to_string(&service_file)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        if parsed.is_none()
            && let Some(status) = guard.0.as_mut().unwrap().try_wait().unwrap()
        {
            let mut stderr = String::new();
            if let Some(mut pipe) = guard.0.as_mut().unwrap().stderr.take() {
                let _ = pipe.read_to_string(&mut stderr);
            }
            panic!("orbynd exited before writing service.json ({status}): {stderr}");
        }
        std::future::ready(parsed)
    })
    .await
    .unwrap_or_else(|| {
        panic!(
            "service.json did not appear within 15s at {}",
            service_file.display()
        )
    });

    let url = service["url"].as_str().expect("service.json url");
    let token = service["token"].as_str().expect("service.json token");
    let client = reqwest::Client::new();

    for path in ["/api/info", "/api/account"] {
        let response = tokio::time::timeout(
            Duration::from_secs(5),
            client.get(format!("{url}{path}")).bearer_auth(token).send(),
        )
        .await
        .unwrap_or_else(|_| panic!("timed out calling {path}"))
        .unwrap_or_else(|err| panic!("failed calling {path}: {err}"));
        assert_eq!(response.status(), 200, "unexpected status for {path}");
    }

    guard.shutdown().await;
}
