//! `POST /api/devices/{id}/start` and `/restart` through the real service with the fake platform tools: the person key,
//! the id check, the answer shape, the Android refusal, the rate cap and one audit row per call.

mod support;

use std::path::{Path, PathBuf};

use serde_json::Value;
use support::{Options, Service, TempDir};

const FAKE: &str = include_str!("fixtures/devices-fake-tool.js");

/// The same per-tool launchers `devices.rs` writes: one node script per tool that adds the tool name and fake dir.
fn fake(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("devices-fake-tool.cjs"), FAKE).unwrap();
    for tool in ["adb", "emulator", "xcrun"] {
        std::fs::write(
            bin.join(format!("{tool}.cjs")),
            format!(
                "const path = require('node:path');\n\
                 process.argv.splice(2, 0, '{tool}', path.resolve(__dirname, '..'));\n\
                 require('./devices-fake-tool.cjs');\n"
            ),
        )
        .unwrap();
        std::fs::write(
            bin.join(format!("{tool}.cmd")),
            format!("@node \"%~dp0\\{tool}.cjs\" %*\r\n"),
        )
        .unwrap();
        let unix = bin.join(tool);
        std::fs::write(
            &unix,
            format!("#!/bin/sh\nexec node \"$(dirname \"$0\")/{tool}.cjs\" \"$@\"\n"),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&unix, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    bin
}

fn service(dir: &TempDir) -> Service {
    let bin = fake(dir.path());
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path =
        std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&path))).unwrap();
    Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--parent-stdin".into()],
            env: vec![
                ("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()),
                ("ORBYN_LOG".into(), "info".into()),
                ("PATH".into(), path.to_string_lossy().into_owned()),
            ],
        },
    )
}

fn calls(dir: &TempDir) -> String {
    std::fs::read_to_string(dir.path().join("calls.ndjson")).unwrap_or_default()
}

async fn call(service: &Service, path: &str, keyed: bool) -> (u16, Value) {
    let mut request = service.post(path);
    if keyed {
        request = request.header("x-orbyn-person", service.person_key.as_deref().unwrap());
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn audit_rows(service: &Service, action: &str) -> Vec<Value> {
    service
        .json("/api/audit?limit=100")
        .await
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["action"] == action)
        .cloned()
        .collect()
}

#[tokio::test]
async fn start_and_restart_need_the_person_and_a_refused_call_starts_no_tool() {
    let dir = TempDir::new();
    let service = service(&dir);
    for path in [
        "/api/devices/ios:UDID-2/start",
        "/api/devices/ios:UDID-2/restart",
    ] {
        let (status, body) = call(&service, path, false).await;
        assert_eq!(status, 403, "{body}");
        assert_eq!(body["code"], "person_required", "{body}");
    }
    assert!(
        !calls(&dir).contains(r#""simctl","boot""#),
        "{}",
        calls(&dir)
    );
    assert!(audit_rows(&service, "devices.start").await.is_empty());
}

#[tokio::test]
async fn start_answers_the_device_row_and_writes_one_audit_row() {
    let dir = TempDir::new();
    let service = service(&dir);
    let (status, body) = call(&service, "/api/devices/ios:UDID-2/start", true).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["id"], "ios:UDID-2");
    assert_eq!(body["platform"], "ios");
    assert!(
        matches!(body["state"].as_str(), Some("booted" | "booting")),
        "{body}"
    );
    assert!(body.get("device").is_none(), "{body}");
    assert!(calls(&dir).contains(r#""args":["simctl","boot","UDID-2"]"#));

    let rows = audit_rows(&service, "devices.start").await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["target"], "ios:UDID-2");
    assert_eq!(rows[0]["detail"]["platform"], "ios");
    assert_eq!(rows[0]["detail"]["device"], "ios:UDID-2");
}

#[tokio::test]
async fn a_second_call_inside_the_cap_is_429_and_restart_is_ordered() {
    let dir = TempDir::new();
    let service = service(&dir);
    let (status, body) = call(&service, "/api/devices/ios:UDID-1/restart", true).await;
    assert_eq!(status, 200, "{body}");
    let log = calls(&dir);
    let shutdown = log
        .find(r#""args":["simctl","shutdown","UDID-1"]"#)
        .unwrap();
    let boot = log.find(r#""args":["simctl","boot","UDID-1"]"#).unwrap();
    assert!(shutdown < boot, "{log}");

    let (status, body) = call(&service, "/api/devices/ios:UDID-1/start", true).await;
    assert_eq!(status, 429, "{body}");
    assert_eq!(body["code"], "device_start_rate_limited");
    assert_eq!(audit_rows(&service, "devices.restart").await.len(), 1);
}

#[tokio::test]
async fn an_unknown_id_is_404_with_no_audit_row_and_android_is_409() {
    let dir = TempDir::new();
    let service = service(&dir);
    let (status, body) = call(&service, "/api/devices/ios:NOPE/start", true).await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["code"], "device_not_found");
    assert!(audit_rows(&service, "devices.start").await.is_empty());

    let (status, body) = call(&service, "/api/devices/android:Pixel_8/start", true).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["code"], "device_start_unsupported");
    assert_eq!(
        body["message"],
        "Starting an Android emulator is not built yet."
    );
    assert!(!calls(&dir).contains(r#""simctl","boot""#));
    assert!(!calls(&dir).contains(r#""emu","kill""#));
}
