//! Android `POST /api/devices/{id}/start` and `/restart` through the real service with the fake platform tools: the
//! answer shape, the spawn argv, the stop through `adb emu kill` and the audit rows. The fake `emulator -avd` is a real
//! child that exits on `adb emu kill` or by itself after `emulator_lifetime_ms`.

use crate::support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use support::{Options, Service, TempDir};

const FAKE: &str = include_str!("../fixtures/devices-fake-tool.js");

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

/// The fake emulator records its argv as a child process after the start response; wait for the
/// records to land instead of racing the node start under full-suite load.
async fn calls_until(dir: &TempDir, expected: &[&str]) -> String {
    support::poll_until(Duration::from_secs(10), || {
        let log = calls(dir);
        std::future::ready(
            expected
                .iter()
                .all(|needle| log.contains(needle))
                .then_some(log),
        )
    })
    .await
    .unwrap_or_else(|| panic!("the fake tool never logged {expected:?}: {}", calls(dir)))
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

fn set(dir: &TempDir, name: &str, value: &str) {
    std::fs::write(dir.path().join(name), value).unwrap();
}

#[tokio::test]
async fn start_spawns_the_emulator_and_answers_the_row_with_one_audit_row() {
    let dir = TempDir::new();
    set(&dir, "booted", "0");
    set(&dir, "emulator_lifetime_ms", "20000");
    let service = service(&dir);
    let (status, body) = call(&service, "/api/devices/android:Pixel_8/start", true).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["id"], "android:Pixel_8");
    assert_eq!(body["platform"], "android");
    assert_eq!(body["state"], "booting", "{body}");
    assert!(body.get("device").is_none(), "{body}");
    calls_until(&dir, &[r#""args":["-avd","Pixel_8","-no-snapshot-save"]"#]).await;

    let rows = audit_rows(&service, "devices.start").await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["target"], "android:Pixel_8");
    assert_eq!(rows[0]["detail"]["platform"], "android");
    assert_eq!(rows[0]["detail"]["outcome"], "done");

    // Another emulator may not start while this one is still coming up.
    let (status, body) = call(&service, "/api/devices/android:Tablet/start", true).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["code"], "emulator_still_booting");
    assert_eq!(
        body["message"],
        "Another emulator is still starting. Wait for it to finish."
    );
    let rows = audit_rows(&service, "devices.start").await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(
        rows.iter().any(|row| row["detail"]["outcome"] == "refused"),
        "{rows:?}"
    );
    set(&dir, "emulator_stop", "1");
}

#[tokio::test]
async fn restart_stops_through_emu_kill_then_spawns_and_is_audited() {
    let dir = TempDir::new();
    set(&dir, "emulator_lifetime_ms", "20000");
    let service = service(&dir);
    let (status, body) = call(&service, "/api/devices/android:Pixel_8/restart", true).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["id"], "android:Pixel_8");
    assert!(
        matches!(body["state"].as_str(), Some("booting" | "booted")),
        "{body}"
    );
    let log = calls_until(
        &dir,
        &[
            r#""args":["-s","emulator-5554","emu","kill"]"#,
            r#""args":["-avd","Pixel_8","-no-snapshot-save"]"#,
        ],
    )
    .await;
    let kill = log
        .find(r#""args":["-s","emulator-5554","emu","kill"]"#)
        .unwrap();
    let spawn = log
        .find(r#""args":["-avd","Pixel_8","-no-snapshot-save"]"#)
        .unwrap();
    assert!(kill < spawn, "{log}");
    assert_eq!(audit_rows(&service, "devices.restart").await.len(), 1);
    set(&dir, "emulator_stop", "1");
}

#[tokio::test]
async fn android_start_needs_the_person_and_an_unlisted_name_is_404() {
    let dir = TempDir::new();
    let service = service(&dir);
    let (status, body) = call(&service, "/api/devices/android:Pixel_8/start", false).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "person_required");
    let (status, body) = call(&service, "/api/devices/android:Nope/start", true).await;
    assert_eq!(status, 404, "{body}");
    assert!(!calls(&dir).contains(r#""-avd""#));
    assert!(audit_rows(&service, "devices.start").await.is_empty());
}
