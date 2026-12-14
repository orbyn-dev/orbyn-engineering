//! The device routes through the real service: reads need only the service token,
//! every action needs the person key, and a refused write starts no tool. A fake
//! `adb`, `emulator` and `xcrun` on the service's PATH answer here.

use crate::support;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};
use support::{Options, Service, TempDir};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;

const PNG_CANARY: &str = "ORBYN_SCREEN_CANARY";

/// The one fake tool program the unit device tests run too:
/// `crates/orbynd/tests/fixtures/devices-fake-tool.js`. The launchers below carry no
/// arguments of their own: Windows follows a `.cmd` to the script it wraps and runs that
/// script with only the argv the service built, so a literal tool name or fake dir in the
/// shim would be dropped. A per-tool script adds both in front of the service's argv, the
/// same two the unit support puts in its fixed tool prefix.
const FAKE: &str = include_str!("../fixtures/devices-fake-tool.js");

fn fake(dir: &Path) -> PathBuf {
    fake_tools(dir, &["adb", "emulator", "xcrun"])
}

fn fake_tools(dir: &Path, tools: &[&str]) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("devices-fake-tool.cjs"), FAKE).unwrap();
    for tool in tools.iter().copied() {
        // This script sits in the fake dir's `bin`, so it finds the fake dir as its parent,
        // and the service's argv follows the two arguments the shared program always takes.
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

/// A service whose PATH can find only the fake tools and node, so a tool left out is
/// genuinely missing rather than found on this machine. The few programs the service
/// and the fake launchers still call by name come along on Unix.
fn service_without_tool(dir: &TempDir, missing: &str) -> Service {
    let tools: Vec<&str> = ["adb", "emulator", "xcrun"]
        .into_iter()
        .filter(|tool| *tool != missing)
        .collect();
    let bin = fake_tools(dir.path(), &tools);
    link_into(&bin, "git");
    link_into(&bin, "dirname");
    let path = std::env::join_paths([bin, node_folder()]).unwrap();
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

/// The folder the test process found `node` in, so the fake launchers can run with
/// only the fake bin and this folder on PATH.
fn node_folder() -> PathBuf {
    let name = format!("node{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|folder| folder.join(&name))
        .find(|candidate| candidate.is_file())
        .and_then(|node| node.parent().map(Path::to_path_buf))
        .expect("node is installed for the device tests")
}

/// Links the machine's own `program` into `folder`, the way the restricted PATH keeps
/// `git` (the service opens its library folder) and `dirname` (the fake launchers use
/// it) reachable. Windows finds node by folder and needs neither link.
fn link_into(folder: &Path, program: &str) {
    #[cfg(unix)]
    if let Some(found) = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
    {
        let _ = std::os::unix::fs::symlink(found, folder.join(program));
    }
    #[cfg(not(unix))]
    let _ = (folder, program);
}

fn options(bin: &Path, with_person_key: bool) -> Options {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(
        std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&path)),
    )
    .unwrap();
    Options {
        args: if with_person_key {
            vec!["--parent-stdin".into()]
        } else {
            Vec::new()
        },
        env: vec![
            ("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()),
            ("ORBYN_LOG".into(), "info".into()),
            ("PATH".into(), path.to_string_lossy().into_owned()),
        ],
    }
}

fn service(dir: &TempDir) -> Service {
    service_with(dir, true)
}

fn service_with(dir: &TempDir, with_person_key: bool) -> Service {
    let bin = fake(dir.path());
    Service::start(&dir.path().join("data"), options(&bin, with_person_key))
}

#[cfg(debug_assertions)]
fn service_with_install_url(dir: &TempDir, install_url: &str) -> Service {
    let bin = fake(dir.path());
    let mut service_options = options(&bin, true);
    service_options
        .args
        .push("--dev-agent-device-install-url".into());
    service_options.args.push(install_url.into());
    Service::start(&dir.path().join("data"), service_options)
}

fn calls(dir: &TempDir) -> String {
    std::fs::read_to_string(dir.path().join("calls.ndjson")).unwrap_or_default()
}

fn action_path() -> &'static str {
    "/api/devices/android:Pixel_8/actions"
}

async fn post_without_key(service: &Service, body: Value) -> (u16, Value) {
    let response = service
        .post(action_path())
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn post_raw(service: &Service, body: &str) -> (u16, Value) {
    let mut request = service
        .post(action_path())
        .header("content-type", "application/json");
    if let Some(key) = &service.person_key {
        request = request.header("x-orbyn-person", key);
    }
    let response = request.body(body.to_owned()).send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn device_reads_are_local_and_every_action_is_person_class() {
    let dir = TempDir::new();
    let service = service(&dir);

    // Every action type, before any read, with the service token alone.
    let actions = [
        json!({ "type": "screenshot" }),
        json!({ "type": "frame" }),
        json!({ "type": "tap", "x": 0.5, "y": 0.25 }),
        json!({
            "type": "swipe",
            "x1": 0.1,
            "y1": 0.2,
            "x2": 0.8,
            "y2": 0.9,
            "duration_ms": 300
        }),
        json!({ "type": "type_text", "text": "hello world\n" }),
        json!({ "type": "rotate", "value": "portrait" }),
        json!({ "type": "button", "value": "home" }),
        json!({ "type": "power_off" }),
        json!({ "type": "fold" }),
        json!({ "type": "unfold" }),
        json!({ "type": "hinge", "angle": 90 }),
        json!({ "type": "hinge_preset", "preset": "half_open" }),
    ];
    for body in actions {
        let (status, answer) = post_without_key(&service, body).await;
        assert_eq!(status, 403, "{answer}");
        assert_eq!(answer["code"], "person_required", "{answer}");
        assert_eq!(
            answer["message"],
            "This action needs the person at the desktop app."
        );
    }
    assert!(
        calls(&dir).is_empty(),
        "a refused write started a device tool: {}",
        calls(&dir)
    );

    // Reads need no key.
    let list = service.json("/api/devices").await;
    assert_eq!(list["devices"][0]["id"], "android:Pixel_8");
    assert_eq!(list["platforms"][0]["available"], true);
    let detail = service.json("/api/devices/android:Pixel_8").await;
    assert_eq!(detail["id"], "android:Pixel_8");
    assert_eq!(detail["name"], "Pixel_8");
    assert_eq!(detail["actions"][0], "screenshot");
    assert_eq!(detail["actions"][1], "frame");
    assert!(
        detail["actions"]
            .as_array()
            .unwrap()
            .contains(&json!("tap"))
    );
    assert!(
        detail["actions"]
            .as_array()
            .unwrap()
            .contains(&json!("swipe"))
    );
    assert!(
        detail["actions"]
            .as_array()
            .unwrap()
            .contains(&json!("type_text"))
    );
    assert!(detail.get("device").is_none(), "{detail}");
}

#[tokio::test]
async fn agent_access_state_is_off_by_default_and_does_not_shadow_a_device() {
    let dir = TempDir::new();
    let service = service(&dir);

    let access = service.json("/api/devices/agent-access").await;
    assert_eq!(
        access,
        json!({ "enabled": false, "request": null, "grant": null })
    );
    assert!(access.get("reason").is_none(), "{access}");

    // The optional project is resolved like every other scoped setting.
    let response = service
        .get("/api/devices/agent-access?project=missing")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 404);

    // The literal route does not take the place of a real device's detail route.
    let detail = service.json("/api/devices/android:Pixel_8").await;
    assert_eq!(detail["id"], "android:Pixel_8");
    assert_eq!(detail["name"], "Pixel_8");
}

#[tokio::test]
async fn a_shell_less_service_answers_desktop_required() {
    let dir = TempDir::new();
    let service = service_with(&dir, false);
    assert!(service.person_key.is_none());
    let (status, answer) = post_without_key(&service, json!({ "type": "screenshot" })).await;
    assert_eq!(status, 403, "{answer}");
    assert_eq!(answer["code"], "desktop_required", "{answer}");
    assert_eq!(
        answer["message"],
        "This action is only available in the desktop app."
    );
    assert!(
        calls(&dir).is_empty(),
        "a refused write started a device tool: {}",
        calls(&dir)
    );
}

#[tokio::test]
async fn device_errors_have_the_fixed_copy() {
    let dir = TempDir::new();
    let service = service(&dir);
    let (status, answer) = service
        .send(
            "/api/devices/android:Nope/actions",
            json!({ "type": "screenshot" }),
        )
        .await;
    assert_eq!(status, 404, "{answer}");
    assert_eq!(answer["code"], "device_not_found");
    assert_eq!(answer["message"], "That device is no longer there.");

    let _ = std::fs::remove_file(dir.path().join("calls.ndjson"));
    let (status, answer) = service
        .send(
            action_path(),
            json!({ "type": "screenshot", "extra": true }),
        )
        .await;
    assert_eq!(status, 400, "{answer}");
    assert_eq!(answer["code"], "invalid_action");
    assert_eq!(answer["message"], "That action is not valid.");

    let (status, answer) = service
        .send(action_path(), json!({ "type": "frame", "extra": true }))
        .await;
    assert_eq!(status, 400, "{answer}");
    assert_eq!(answer["code"], "invalid_action");
    assert_eq!(answer["message"], "That action is not valid.");

    let (status, answer) = service
        .send(action_path(), json!({ "type": "scroll" }))
        .await;
    assert_eq!(status, 400, "{answer}");
    assert_eq!(answer["code"], "invalid_action");
    assert_eq!(answer["message"], "That action is not valid.");

    let (status, answer) = service
        .send(action_path(), json!({ "type": "hinge", "angle": 0 }))
        .await;
    assert_eq!(status, 400, "{answer}");
    assert_eq!(answer["code"], "invalid_action");

    for body in [
        json!({ "type": "tap", "x": 0.5, "y": 0.5, "extra": true }),
        json!({
            "type": "swipe",
            "x1": 0.1,
            "y1": 0.2,
            "x2": 0.8,
            "y2": 0.9,
            "duration_ms": 300,
            "extra": true
        }),
        json!({ "type": "type_text", "text": "hello", "extra": true }),
        json!({ "type": "tap", "x": 1.5, "y": 0.5 }),
        json!({ "type": "type_text", "text": "semi;colon" }),
    ] {
        let (status, answer) = service.send(action_path(), body).await;
        assert_eq!(status, 400, "{answer}");
        assert_eq!(answer["code"], "invalid_action");
    }

    let long = format!(
        "{{\"type\":\"screenshot\",\"pad\":\"{}\"}}",
        "x".repeat(5 * 1024)
    );
    let (status, answer) = post_raw(&service, &long).await;
    assert_eq!(status, 400, "{answer}");
    assert_eq!(answer["code"], "invalid_action");
    assert_eq!(answer["message"], "That action is not valid.");
    assert!(
        calls(&dir).is_empty(),
        "an invalid action started a tool: {}",
        calls(&dir)
    );

    let (status, answer) = service.send(action_path(), json!({ "type": "fold" })).await;
    assert_eq!(status, 422, "{answer}");
    assert_eq!(answer["code"], "not_foldable");
    assert_eq!(answer["message"], "This device does not fold.");

    let (status, answer) = service
        .send(
            "/api/devices/ios:UDID-1/actions",
            json!({ "type": "rotate", "value": "portrait" }),
        )
        .await;
    assert_eq!(status, 422, "{answer}");
    assert_eq!(answer["code"], "action_unsupported");
    assert_eq!(answer["message"], "This device cannot do that.");

    std::fs::write(dir.path().join("booted"), "0").unwrap();
    let (status, answer) = service
        .send(action_path(), json!({ "type": "screenshot" }))
        .await;
    assert_eq!(status, 409, "{answer}");
    assert_eq!(answer["code"], "device_not_booted");
    assert_eq!(answer["message"], "Start the device first.");
    std::fs::write(dir.path().join("booted"), "1").unwrap();

    std::fs::write(dir.path().join("action_exit"), "2").unwrap();
    let (status, answer) = service
        .send(action_path(), json!({ "type": "button", "value": "home" }))
        .await;
    assert_eq!(status, 502, "{answer}");
    assert_eq!(answer["code"], "tool_failed");
    assert_eq!(
        answer["message"],
        "The device tool could not do that. Try again."
    );
}

#[tokio::test]
async fn a_screenshot_answers_a_png_and_the_log_keeps_no_body_or_image() {
    let dir = TempDir::new();
    let mut service = service(&dir);
    // The shared fake puts this text in the PNG after its magic bytes, so the answer can
    // be compared whole, and `image` is a string no log line may carry.
    std::fs::write(dir.path().join("screenshot_text"), PNG_CANARY).unwrap();
    let (status, answer) = service
        .send(action_path(), json!({ "type": "screenshot" }))
        .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["device"]["id"], "android:Pixel_8");
    let image = answer["image"].as_str().unwrap().to_owned();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&image)
        .expect("the image is base64");
    let mut expected = [b"\x89PNG\r\n\x1a\n".as_slice(), PNG_CANARY.as_bytes()].concat();
    expected.resize(64, b'A');
    assert_eq!(bytes, expected);

    // A refused body that carries a canary must not reach the log either.
    let (status, _) = service
        .send(
            action_path(),
            json!({ "type": "screenshot", "canary": "ORBYN_BODY_CANARY" }),
        )
        .await;
    assert_eq!(status, 400);

    service.kill();
    let mut log = String::new();
    service
        .child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut log)
        .unwrap();
    assert!(log.contains("screenshot"), "{log}");
    assert!(log.contains("android:Pixel_8"), "{log}");
    assert!(log.contains("duration_ms"), "{log}");
    for secret in [PNG_CANARY, "ORBYN_BODY_CANARY", image.as_str()] {
        assert!(!log.contains(secret), "{secret} leaked into the log");
    }
}

#[tokio::test]
async fn pointer_and_typing_actions_run_and_the_log_keeps_no_text_or_coordinates() {
    let dir = TempDir::new();
    let mut service = service(&dir);

    let (status, answer) = service
        .send(action_path(), json!({ "type": "tap", "x": 0.5, "y": 0.25 }))
        .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["ok"], true);
    assert!(answer.get("image").is_none(), "{answer}");
    assert!(calls(&dir).contains("\"tap\""), "{}", calls(&dir));

    let (status, answer) = service
        .send(
            action_path(),
            json!({
                "type": "swipe",
                "x1": 0.1,
                "y1": 0.2,
                "x2": 0.8,
                "y2": 0.9,
                "duration_ms": 300
            }),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    assert!(calls(&dir).contains("\"swipe\""), "{}", calls(&dir));

    // The typed text reaches the fake only as a device-shell input run; it must never
    // reach the service log.
    let canary = "ORBYN_TYPED_CANARY hello";
    let (status, answer) = service
        .send(
            action_path(),
            json!({ "type": "type_text", "text": canary }),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["device"]["id"], "android:Pixel_8");
    let calls = calls(&dir);
    assert!(
        calls.contains("ORBYN_TYPED_CANARY%shello"),
        "the typed text did not become an input text run: {calls}"
    );

    service.kill();
    let mut log = String::new();
    service
        .child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut log)
        .unwrap();
    assert!(log.contains("type_text"), "{log}");
    assert!(log.contains("android:Pixel_8"), "{log}");
    assert!(log.contains("duration_ms"), "{log}");
    assert!(!log.contains("ORBYN_TYPED_CANARY"), "{log}");
}

/// Waits for the shared fake's action marker, which it writes after logging its argv
/// and before the delay, so this marks the action running, not a guess about scheduling.
async fn until_action_started(dir: &TempDir) {
    for _ in 0..1000 {
        if dir.path().join("action_started").exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the first action never started");
}

#[tokio::test]
async fn a_second_action_while_one_runs_is_device_busy_and_starts_no_tool() {
    let dir = TempDir::new();
    let mut service = service(&dir);
    // The shared fake holds the first action open, so the second meets the service's
    // one-writer-per-device guard instead of racing it.
    std::fs::write(dir.path().join("action_hold"), "1").unwrap();
    let first = async {
        service
            .send(action_path(), json!({ "type": "button", "value": "home" }))
            .await
    };
    let second = async {
        until_action_started(&dir).await;
        service
            .send(action_path(), json!({ "type": "button", "value": "back" }))
            .await
    };
    // The gate opens once the refused second action has answered, so the first one ends on state, not a timer.
    let second = async {
        let answer = second.await;
        let _ = std::fs::remove_file(dir.path().join("action_hold"));
        answer
    };
    let ((first_status, first_body), (second_status, second_body)) = tokio::join!(first, second);
    assert_eq!(first_status, 200, "{first_body}");
    assert_eq!(second_status, 409, "{second_body}");
    assert_eq!(second_body["code"], "device_busy");
    assert_eq!(
        second_body["message"],
        "Another action is running on this device."
    );

    // The refused second action started no tool: only the first keyevent became argv.
    let calls = calls(&dir);
    let keyevents = calls
        .lines()
        .filter(|line| line.contains("\"input\"") && line.contains("\"keyevent\""))
        .count();
    assert_eq!(keyevents, 1, "{calls}");

    // Both attempts are in the action log, the refused one with no exit status.
    service.kill();
    let mut log = String::new();
    service
        .child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut log)
        .unwrap();
    assert_eq!(
        log.matches("device action").count(),
        2,
        "the refused attempt left no action log line: {log}"
    );
}

const TOOLS: &str = "/api/devices/tools";
const INSTALL_AGENT_DEVICE: &str = "/api/devices/tools/agent-device/install";

fn tool<'a>(list: &'a Value, id: &str) -> &'a Value {
    list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == id)
        .unwrap_or_else(|| panic!("{id} is in {list}"))
}

#[tokio::test]
async fn tool_inspection_is_local_and_the_install_needs_the_person() {
    let dir = TempDir::new();
    let service = service(&dir);

    let tools = service.json(TOOLS).await;
    let ids: Vec<&str> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["adb", "emulator", "xcrun", "agent-device"]);
    for (id, version, state) in [
        ("adb", "35.0.2-12147458", "ready"),
        ("emulator", "35.1.4.0", "ready"),
        ("xcrun", "66", "ready"),
    ] {
        let row = tool(&tools, id);
        assert_eq!(row["name"], id);
        assert_eq!(row["required"], true);
        assert_eq!(row["state"], state);
        assert_eq!(row["version"], version, "{row}");
    }
    let agent = tool(&tools, "agent-device");
    assert_eq!(agent["name"], "agent-device");
    assert_eq!(agent["required"], false);
    assert_eq!(agent["state"], "missing");
    assert!(agent.get("version").is_none(), "{agent}");
    assert!(agent.get("note").is_none(), "{agent}");

    // The service token is what an agent holds. It is refused before the handler,
    // and no download starts and no directory is written.
    let response = service.post(INSTALL_AGENT_DEVICE).send().await.unwrap();
    assert_eq!(response.status().as_u16(), 403);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "person_required", "{body}");
    assert_eq!(
        body["message"],
        "This action needs the person at the desktop app."
    );

    // A wrong key is the same refusal.
    let response = service
        .post(INSTALL_AGENT_DEVICE)
        .header("x-orbyn-person", "not-the-key")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 403);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "person_required", "{body}");
    assert!(
        !dir.path()
            .join("data/devices/agent-device/0.21.44")
            .exists(),
        "a refused install wrote the version directory"
    );
}

#[tokio::test]
async fn tool_versions_are_local_and_a_missing_tool_is_missing() {
    let dir = TempDir::new();
    let service = service_without_tool(&dir, "xcrun");

    let tools = service.json(TOOLS).await;
    assert_eq!(tool(&tools, "adb")["version"], "35.0.2-12147458");
    assert_eq!(tool(&tools, "emulator")["version"], "35.1.4.0");
    let xcrun = tool(&tools, "xcrun");
    assert_eq!(xcrun["state"], "missing", "{xcrun}");
    assert!(xcrun.get("version").is_none(), "{xcrun}");
}

#[tokio::test]
async fn tool_inspection_reports_when_it_checked() {
    let dir = TempDir::new();
    let service = service(&dir);

    let tools = service.json(TOOLS).await;
    let checked_at = tools["checked_at"]
        .as_str()
        .unwrap_or_else(|| panic!("{tools} has no checked_at"));
    assert!(
        checked_at.contains('T') && checked_at.ends_with('Z'),
        "{checked_at}"
    );
}

#[tokio::test]
async fn a_present_version_is_an_idempotent_install_and_writes_one_audit_row() {
    let dir = TempDir::new();
    let version = dir.path().join("data/devices/agent-device").join("0.21.44");
    std::fs::create_dir_all(&version).unwrap();
    let service = service(&dir);

    let response = service
        .post(INSTALL_AGENT_DEVICE)
        .header("x-orbyn-person", service.person_key.as_deref().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body,
        json!({ "state": "done", "version": "0.21.44" }),
        "{body}"
    );

    let audit = service.json("/api/audit?limit=100").await;
    let rows: Vec<&Value> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["action"] == "devices.agent_device.install")
        .collect();
    assert_eq!(rows.len(), 1, "{audit}");
    assert_eq!(rows[0]["target"], "agent-device");
    assert_eq!(
        rows[0]["detail"],
        json!({ "version": "0.21.44", "outcome": "done" })
    );

    // The pinned directory now exists, so the row carries its version. Node decides
    // whether the row is ready or failed; both are exact.
    let node = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let tools = service.json(TOOLS).await;
    let agent = tool(&tools, "agent-device");
    assert_eq!(agent["required"], false);
    assert_eq!(agent["version"], "0.21.44");
    if node {
        assert_eq!(agent["state"], "ready");
        assert!(agent.get("note").is_none(), "{agent}");
    } else {
        assert_eq!(agent["state"], "failed");
        assert_eq!(agent["note"], "agent-device needs Node.js.");
    }
}

#[cfg(debug_assertions)]
struct HeldInstall {
    base: String,
    started: Arc<Notify>,
    release: Arc<Notify>,
    task: tokio::task::JoinHandle<()>,
}

/// A listener that accepts one install request, says it has started, then waits for
/// the test to release it before answering with bytes that cannot pass the pin.
#[cfg(debug_assertions)]
async fn held_install_listener() -> HeldInstall {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let task = {
        let started = started.clone();
        let release = release.clone();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 4096];
            let _ = socket.read(&mut request).await;
            started.notify_one();
            release.notified().await;
            let body = b"not the pinned tarball".to_vec();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = socket.write_all(header.as_bytes()).await;
            let _ = socket.write_all(&body).await;
            let _ = socket.shutdown().await;
        })
    };
    HeldInstall {
        base,
        started,
        release,
        task,
    }
}

#[cfg(debug_assertions)]
#[tokio::test]
async fn a_concurrent_install_gets_409_with_the_fixed_sentence() {
    let held = held_install_listener().await;
    let dir = TempDir::new();
    let service = service_with_install_url(&dir, &held.base);
    let key = service.person_key.clone().unwrap();

    let mut first = Box::pin(
        service
            .post(INSTALL_AGENT_DEVICE)
            .header("x-orbyn-person", key.clone())
            .send(),
    );
    tokio::select! {
        answer = &mut first => panic!("the first install finished before it was held: {answer:?}"),
        result = tokio::time::timeout(Duration::from_secs(10), held.started.notified()) => {
            result.expect("the first install never reached the test listener");
        }
    }

    let second = service
        .post(INSTALL_AGENT_DEVICE)
        .header("x-orbyn-person", key)
        .send()
        .await
        .unwrap();
    assert_eq!(second.status().as_u16(), 409);
    let second_body: Value = second.json().await.unwrap();
    assert_eq!(second_body["code"], "install_busy");
    assert_eq!(
        second_body["message"],
        "Another agent-device install is already running."
    );

    held.release.notify_one();
    let first = first.await.unwrap();
    assert_eq!(first.status().as_u16(), 200);
    let first_body: Value = first.json().await.unwrap();
    assert_eq!(
        first_body,
        json!({
            "state": "failed",
            "version": "0.21.44",
            "error": "agent-device could not be installed. Try again.",
        })
    );
    assert!(
        !dir.path()
            .join("data/devices/agent-device/0.21.44")
            .exists(),
        "a refused install wrote the version directory"
    );
    held.task.abort();
}

async fn put_tools(service: &Service, keyed: bool, body: Value) -> (u16, Value) {
    let mut request = service
        .client
        .put(format!("{}/api/devices/android:Pixel_8/tools", service.url))
        .bearer_auth(&service.token)
        .json(&body);
    if keyed && let Some(key) = &service.person_key {
        request = request.header("x-orbyn-person", key);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn the_tools_state_is_a_local_read_and_a_change_or_push_needs_the_person() {
    let dir = TempDir::new();
    let service = service(&dir);

    // Without the person key a change and a push are refused before any tool runs.
    let (status, answer) = put_tools(
        &service,
        false,
        json!({ "type": "appearance", "mode": "dark" }),
    )
    .await;
    assert_eq!(status, 403, "{answer}");
    assert_eq!(answer["code"], "person_required");
    let response = service
        .post("/api/devices/ios:UDID-1/push")
        .json(&json!({ "app": "com.example.app", "payload": "{\"aps\":{}}" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 403);
    assert!(
        calls(&dir).is_empty(),
        "a refused write started a device tool: {}",
        calls(&dir)
    );

    // The read needs only the service token and lists what an Android emulator offers.
    let state = service.json("/api/devices/android:Pixel_8/tools").await;
    let controls = state["controls"].as_array().unwrap();
    assert!(controls.contains(&json!("appearance")), "{state}");
    assert!(controls.contains(&json!("reduce_motion")), "{state}");
    assert!(!controls.contains(&json!("push")), "{state}");

    // With the key a change is written and read back.
    let (status, answer) = put_tools(
        &service,
        true,
        json!({ "type": "appearance", "mode": "dark" }),
    )
    .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["appearance"]["mode"], "dark", "{answer}");

    // A bad value is a fixed 400 and starts no new tool.
    let before = calls(&dir);
    let (status, answer) =
        put_tools(&service, true, json!({ "type": "text_size", "step": 99 })).await;
    assert_eq!(status, 400, "{answer}");
    assert_eq!(answer["code"], "invalid_action");
    assert_eq!(calls(&dir), before);

    // Push is iOS only: an Android device answers action_unsupported.
    let (status, answer) = service
        .send(
            "/api/devices/android:Pixel_8/push",
            json!({ "app": "com.example.app", "payload": "{\"aps\":{}}" }),
        )
        .await;
    assert_ne!(status, 200, "{answer}");
    assert_eq!(answer["code"], "action_unsupported", "{answer}");
}

#[tokio::test]
async fn show_elements_is_a_local_read_for_android_and_unsupported_on_ios() {
    let dir = TempDir::new();
    let service = service(&dir);
    // Only the service token: no person key is sent.
    let answer = service.json("/api/devices/android:Pixel_8/elements").await;
    assert_eq!(answer["truncated"], false, "{answer}");
    assert_eq!(answer["elements"][0]["label"], "Sign in", "{answer}");
    assert_eq!(answer["elements"][0]["role"], "Button", "{answer}");
    assert_eq!(answer["elements"][0]["bounds"]["right"], 500, "{answer}");
    assert!(calls(&dir).contains("uiautomator"), "{}", calls(&dir));

    let before = calls(&dir);
    let response = service
        .get("/api/devices/ios:UDID-1/elements")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 422);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "action_unsupported", "{body}");
    assert_eq!(calls(&dir), before, "iOS started a tool");
}

async fn detail_status(service: &Service, id: &str) -> (u16, Value) {
    let response = service
        .get(&format!("/api/devices/{id}"))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

fn action_names(detail: &Value) -> Vec<&str> {
    detail["actions"]
        .as_array()
        .unwrap_or_else(|| panic!("{detail} has no actions"))
        .iter()
        .map(|action| action.as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn detail_of_a_booted_simulator_offers_the_ios_actions_and_starts_no_write() {
    let dir = TempDir::new();
    let service = service(&dir);

    let detail = service.json("/api/devices/ios:UDID-1").await;
    assert_eq!(detail["id"], "ios:UDID-1", "{detail}");
    assert_eq!(detail["name"], "iPhone 17 Pro", "{detail}");
    assert_eq!(detail["platform"], "ios", "{detail}");
    assert_eq!(detail["state"], "booted", "{detail}");
    assert_eq!(
        action_names(&detail),
        ["screenshot", "frame", "button", "power_off"],
        "{detail}"
    );
    let log = calls(&dir);
    assert!(
        !log.contains("\"boot\"") && !log.contains("shutdown"),
        "a detail read changed the simulator: {log}"
    );
}

#[tokio::test]
async fn detail_of_a_stopped_device_offers_no_action() {
    let dir = TempDir::new();
    let service = service(&dir);

    std::fs::write(dir.path().join("ios_booted"), "0").unwrap();
    let detail = service.json("/api/devices/ios:UDID-1").await;
    assert_eq!(detail["state"], "shutdown", "{detail}");
    assert!(action_names(&detail).is_empty(), "{detail}");

    std::fs::write(dir.path().join("booted"), "0").unwrap();
    let detail = service.json("/api/devices/android:Pixel_8").await;
    assert_eq!(detail["id"], "android:Pixel_8", "{detail}");
    assert_eq!(detail["state"], "shutdown", "{detail}");
    assert!(action_names(&detail).is_empty(), "{detail}");
}

#[tokio::test]
async fn detail_of_a_foldable_emulator_adds_the_fold_and_hinge_actions() {
    let dir = TempDir::new();
    let service = service(&dir);

    std::fs::write(dir.path().join("android_mode"), "foldable").unwrap();
    let detail = service.json("/api/devices/android:Pixel_Fold").await;
    assert_eq!(detail["foldable"], true, "{detail}");
    let actions = action_names(&detail);
    for expected in ["fold", "unfold", "hinge", "hinge_preset", "tap", "swipe"] {
        assert!(actions.contains(&expected), "{expected} missing: {detail}");
    }

    std::fs::write(dir.path().join("android_mode"), "flat").unwrap();
    let detail = service.json("/api/devices/android:Pixel_8").await;
    assert_eq!(detail["foldable"], false, "{detail}");
    assert!(!action_names(&detail).contains(&"fold"), "{detail}");
}

#[tokio::test]
async fn detail_of_a_device_that_is_not_listed_is_not_found() {
    let dir = TempDir::new();
    let service = service(&dir);

    // An unlisted id, an unlisted simulator, a runtime the service does not list, and ids
    // that are not a platform and an id at all.
    for id in [
        "android:Nope",
        "ios:UDID-9",
        "ios:WATCH-1",
        "pixel",
        "windows:Pixel_8",
        "android:",
    ] {
        let (status, answer) = detail_status(&service, id).await;
        assert_eq!(status, 404, "{id}: {answer}");
        assert_eq!(answer["code"], "device_not_found", "{id}: {answer}");
        assert_eq!(
            answer["message"], "That device is no longer there.",
            "{id}: {answer}"
        );
    }
}

#[tokio::test]
async fn detail_names_the_platform_whose_tool_is_missing_and_keeps_the_other() {
    let dir = TempDir::new();
    let service = service_without_tool(&dir, "xcrun");

    let (status, answer) = detail_status(&service, "ios:UDID-1").await;
    assert_eq!(status, 409, "{answer}");
    assert_eq!(answer["code"], "tool_missing", "{answer}");
    assert_eq!(
        answer["message"],
        "Xcode was not found. Install Xcode, then try again."
    );

    let detail = service.json("/api/devices/android:Pixel_8").await;
    assert_eq!(detail["id"], "android:Pixel_8", "{detail}");
    assert_eq!(detail["state"], "booted", "{detail}");
}

async fn post_shutdown(service: &Service, id: &str, key: Option<&str>) -> (u16, Value) {
    let mut request = service.post(&format!("/api/devices/{id}/shutdown"));
    if let Some(key) = key {
        request = request.header("x-orbyn-person", key);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn shutdown_audit_rows(service: &Service) -> Vec<Value> {
    service
        .json("/api/audit?limit=100")
        .await
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["action"] == "devices.shutdown")
        .cloned()
        .collect()
}

#[tokio::test]
async fn shutdown_needs_the_person_and_a_refused_call_starts_no_tool() {
    let dir = TempDir::new();
    let service = service(&dir);
    for (id, key) in [
        ("ios:UDID-1", None),
        ("ios:UDID-1", Some("not-the-key")),
        ("android:Pixel_8", None),
    ] {
        let (status, answer) = post_shutdown(&service, id, key).await;
        assert_eq!(status, 403, "{id}: {answer}");
        assert_eq!(answer["code"], "person_required", "{id}: {answer}");
        assert_eq!(
            answer["message"],
            "This action needs the person at the desktop app."
        );
    }
    assert!(
        calls(&dir).is_empty(),
        "a refused shutdown started a device tool: {}",
        calls(&dir)
    );
    assert!(shutdown_audit_rows(&service).await.is_empty());

    let shell_less_dir = TempDir::new();
    let shell_less = service_with(&shell_less_dir, false);
    let (status, answer) = post_shutdown(&shell_less, "ios:UDID-1", None).await;
    assert_eq!(status, 403, "{answer}");
    assert_eq!(answer["code"], "desktop_required", "{answer}");
    assert_eq!(
        answer["message"],
        "This action is only available in the desktop app."
    );
    assert!(calls(&shell_less_dir).is_empty());
}

#[tokio::test]
async fn shutdown_stops_an_ios_simulator_and_an_android_emulator_with_audit_rows() {
    let dir = TempDir::new();
    let service = service(&dir);
    let key = service.person_key.as_deref().unwrap();

    let (status, ios) = post_shutdown(&service, "ios:UDID-1", Some(key)).await;
    assert_eq!(status, 200, "{ios}");
    assert_eq!(ios["id"], "ios:UDID-1");
    assert_eq!(ios["platform"], "ios");
    assert_eq!(ios["state"], "shutdown");
    assert!(ios.get("device").is_none(), "{ios}");
    assert!(calls(&dir).contains(r#""args":["simctl","shutdown","UDID-1"]"#));
    assert_eq!(
        service.json("/api/devices/ios:UDID-1").await["state"],
        "shutdown"
    );

    let (status, android) = post_shutdown(&service, "android:Pixel_8", Some(key)).await;
    assert_eq!(status, 200, "{android}");
    assert_eq!(android["id"], "android:Pixel_8");
    assert_eq!(android["platform"], "android");
    assert_eq!(android["state"], "shutdown");
    assert!(android.get("device").is_none(), "{android}");
    assert!(calls(&dir).contains(r#""args":["-s","emulator-5554","emu","kill"]"#));
    assert_eq!(
        service.json("/api/devices/android:Pixel_8").await["state"],
        "shutdown"
    );

    let rows = shutdown_audit_rows(&service).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    let ios_row = rows
        .iter()
        .find(|row| row["target"] == "ios:UDID-1")
        .expect("iOS shutdown audit row");
    assert_eq!(
        ios_row["detail"],
        json!({ "device": "ios:UDID-1", "platform": "ios", "outcome": "done" })
    );
    let android_row = rows
        .iter()
        .find(|row| row["target"] == "android:Pixel_8")
        .expect("Android shutdown audit row");
    assert_eq!(
        android_row["detail"],
        json!({ "device": "android:Pixel_8", "platform": "android", "outcome": "done" })
    );
}

#[tokio::test]
async fn shutdown_refuses_an_already_shutdown_or_unknown_device_without_running_a_tool() {
    let dir = TempDir::new();
    let service = service(&dir);
    let key = service.person_key.as_deref().unwrap();

    for id in ["ios:UDID-2", "android:Tablet"] {
        let (status, answer) = post_shutdown(&service, id, Some(key)).await;
        assert_eq!(status, 409, "{id}: {answer}");
        assert_eq!(answer["code"], "device_not_booted", "{id}: {answer}");
        assert_eq!(answer["message"], "Start the device first.");
    }
    let rows = shutdown_audit_rows(&service).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows.iter().all(|row| row["detail"]["outcome"] == "refused"));

    for id in ["ios:NOPE", "android:Nope", "pixel", "android:"] {
        let (status, answer) = post_shutdown(&service, id, Some(key)).await;
        assert_eq!(status, 404, "{id}: {answer}");
        assert_eq!(answer["code"], "device_not_found", "{id}: {answer}");
        assert_eq!(answer["message"], "That device is no longer there.");
    }
    assert_eq!(shutdown_audit_rows(&service).await.len(), 2);

    let log = calls(&dir);
    assert!(!log.contains(r#""shutdown""#), "{log}");
    assert!(!log.contains(r#""kill""#), "{log}");
}

#[tokio::test]
async fn shutdown_refuses_when_the_platforms_tool_is_missing_and_keeps_the_other() {
    let no_xcrun_dir = TempDir::new();
    let no_xcrun = service_without_tool(&no_xcrun_dir, "xcrun");
    let key = no_xcrun.person_key.as_deref().unwrap();

    let (status, answer) = post_shutdown(&no_xcrun, "ios:UDID-1", Some(key)).await;
    assert_eq!(status, 409, "{answer}");
    assert_eq!(answer["code"], "tool_missing", "{answer}");
    assert_eq!(
        answer["message"],
        "Xcode was not found. Install Xcode, then try again."
    );
    let (status, android) = post_shutdown(&no_xcrun, "android:Pixel_8", Some(key)).await;
    assert_eq!(status, 200, "{android}");
    assert_eq!(android["state"], "shutdown");

    let no_adb_dir = TempDir::new();
    let no_adb = service_without_tool(&no_adb_dir, "adb");
    let key = no_adb.person_key.as_deref().unwrap();

    let (status, answer) = post_shutdown(&no_adb, "android:Pixel_8", Some(key)).await;
    assert_eq!(status, 409, "{answer}");
    assert_eq!(answer["code"], "tool_missing", "{answer}");
    assert_eq!(
        answer["message"],
        "Android tools were not found. Install Android platform-tools and the emulator."
    );
    let (status, ios) = post_shutdown(&no_adb, "ios:UDID-1", Some(key)).await;
    assert_eq!(status, 200, "{ios}");
    assert_eq!(ios["state"], "shutdown");
}
