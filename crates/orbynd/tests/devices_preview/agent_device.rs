//! The agent-device permission edge (H27, docs/devices.md): the shim routes take
//! only the per-run agent token, every other route refuses that header, the token
//! file and shim an engine reads are owner-only, and the shim runs the real CLI
//! only after an answer.

use crate::support;

#[cfg(unix)]
use std::collections::VecDeque;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(unix)]
use axum::extract::{Path as RequestPath, State};
#[cfg(unix)]
use axum::http::{HeaderMap, StatusCode};
#[cfg(unix)]
use axum::routing::{get, post};
#[cfg(unix)]
use axum::{Json, Router};
#[cfg(unix)]
use orbyn_contracts::AgentDeviceDecision;
#[cfg(unix)]
use orbyn_core::devices::{PACKAGE, VERSION};
use serde_json::{Value, json};
use support::{Options, Service, TempDir};
#[cfg(unix)]
use tokio::net::TcpListener;

const AGENT_HEADER: &str = "x-orbyn-agent-token";
const PERSON_HEADER: &str = "x-orbyn-person";
const TOKEN_FILE: &str = "agent-device-token";
#[cfg(unix)]
const FAKE_DEVICE: &str = "android:Pixel_8";
#[cfg(unix)]
const FAKE_REQUEST: &str = "request-1";

fn options(launch_file: &Path) -> Options {
    Options {
        args: vec!["--parent-stdin".into()],
        env: vec![
            ("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()),
            (
                "ORBYN_FAKE_LAUNCH_FILE".into(),
                launch_file.to_string_lossy().into_owned(),
            ),
            ("ORBYN_CREW_PREVIEW".into(), "1".into()),
        ],
    }
}

/// Admits one hanging fake Claude run and returns its id.
async fn hanging_run(service: &Service, dir: &TempDir) -> (String, String) {
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = service.project(&folder, true).await;
    let thread = service.thread(&project, "claude").await;
    let run = service.admit(&thread, "[hang]").await;
    (thread, run)
}

/// Waits for the run's token file and returns its path and text.
async fn token_file(dir: &TempDir, run: &str) -> (std::path::PathBuf, String) {
    let path = dir
        .path()
        .join("data")
        .join("runs")
        .join(run)
        .join(TOKEN_FILE);
    for _ in 0..1500 {
        if let Ok(token) = std::fs::read_to_string(&path)
            && !token.is_empty()
        {
            return (path, token);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the run never wrote {}", path.display());
}

/// Waits for the run's shim and returns its path.
#[cfg(unix)]
async fn shim_file(dir: &TempDir, run: &str) -> std::path::PathBuf {
    let path = dir
        .path()
        .join("data")
        .join("runs")
        .join(run)
        .join("bin")
        .join("agent-device");
    for _ in 0..1500 {
        if path.is_file() {
            return path;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the run never wrote {}", path.display());
}

fn launches(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// One request the shim made to the stand-in service.
#[derive(Clone, Debug)]
#[cfg(unix)]
struct FakeCall {
    method: &'static str,
    path: String,
    token: Option<String>,
    body: Option<Value>,
}

#[derive(Clone)]
#[cfg(unix)]
struct FakeState {
    token: String,
    statuses: Arc<Mutex<VecDeque<&'static str>>>,
    reply: &'static str,
    calls: Arc<Mutex<Vec<FakeCall>>>,
}

/// A stand-in for the two token routes. The real service refuses the switch, so this
/// exercises the shim's wire behaviour without turning agent access on.
#[cfg(unix)]
struct FakeDeviceService {
    url: String,
    calls: Arc<Mutex<Vec<FakeCall>>>,
}

#[cfg(unix)]
impl FakeDeviceService {
    async fn start(token: String, statuses: Vec<&'static str>, reply: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let state = FakeState {
            token,
            statuses: Arc::new(Mutex::new(statuses.into())),
            reply,
            calls: calls.clone(),
        };
        let app = Router::new()
            .route("/api/devices/agent-access/requests", post(fake_open))
            .route("/api/devices/agent-access/requests/{id}", get(fake_poll))
            .with_state(state);
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self { url, calls }
    }

    fn calls(&self) -> Vec<FakeCall> {
        self.calls.lock().unwrap().clone()
    }
}

#[cfg(unix)]
fn agent_header(headers: &HeaderMap) -> Option<String> {
    headers
        .get(AGENT_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

#[cfg(unix)]
async fn fake_open(
    State(state): State<FakeState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let token = agent_header(&headers);
    state.calls.lock().unwrap().push(FakeCall {
        method: "POST",
        path: "/api/devices/agent-access/requests".into(),
        token: token.clone(),
        body: Some(body.clone()),
    });
    if token.as_deref() != Some(state.token.as_str()) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "code": "unknown_agent_token" })),
        );
    }
    if body["device"].as_str() != Some(FAKE_DEVICE) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "code": "device_not_found" })),
        );
    }
    (
        StatusCode::OK,
        Json(json!({ "id": FAKE_REQUEST, "status": "waiting" })),
    )
}

#[cfg(unix)]
async fn fake_poll(
    State(state): State<FakeState>,
    headers: HeaderMap,
    RequestPath(id): RequestPath<String>,
) -> (StatusCode, Json<Value>) {
    let token = agent_header(&headers);
    state.calls.lock().unwrap().push(FakeCall {
        method: "GET",
        path: format!("/api/devices/agent-access/requests/{id}"),
        token: token.clone(),
        body: None,
    });
    if token.as_deref() != Some(state.token.as_str()) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "code": "unknown_agent_token" })),
        );
    }
    if id != FAKE_REQUEST {
        return (StatusCode::NOT_FOUND, Json(json!({ "code": "not_found" })));
    }
    // No scripted answer left is a test failure, not a ten-minute wait.
    let status = state
        .statuses
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or("error");
    let body = if status == "denied" {
        json!({ "status": "denied", "reply": state.reply })
    } else {
        json!({ "status": status })
    };
    (StatusCode::OK, Json(body))
}

#[cfg(unix)]
fn fake_cli(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("fake-bin");
    std::fs::create_dir_all(&bin).unwrap();
    let path = bin.join("agent-device");
    std::fs::write(
        &path,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$ORBYN_TEST_ARGS\"\nprintf 'ran\\n' >> \"$ORBYN_TEST_MARKER\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

#[cfg(unix)]
async fn run_shim(
    shim: &Path,
    bin: &Path,
    service_url: &str,
    token_file: Option<&Path>,
    thread: &str,
    marker: &Path,
    args_file: &Path,
) -> std::process::Output {
    run_shim_for(
        FAKE_DEVICE,
        shim,
        bin,
        service_url,
        token_file,
        thread,
        marker,
        args_file,
    )
    .await
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
async fn run_shim_for(
    device: &str,
    shim: &Path,
    bin: &Path,
    service_url: &str,
    token_file: Option<&Path>,
    thread: &str,
    marker: &Path,
    args_file: &Path,
) -> std::process::Output {
    let mut search = vec![bin.to_path_buf()];
    search.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let mut command = tokio::process::Command::new("sh");
    command
        .arg(shim)
        .args(["--device", device, "snapshot", "-i"])
        .env_clear()
        .env("PATH", std::env::join_paths(search).unwrap())
        .env("ORBYN_SERVICE_URL", service_url)
        .env("ORBYN_THREAD_ID", thread)
        .env("ORBYN_TEST_MARKER", marker)
        .env("ORBYN_TEST_ARGS", args_file);
    if let Some(token_file) = token_file {
        command.env("ORBYN_AGENT_TOKEN_FILE", token_file);
    }
    command.output().await.unwrap()
}

/// The fake `adb`, `emulator` and `xcrun` the device edge tests share, kept first on
/// the service's PATH so its real list names `android:Pixel_8` on every machine.
#[cfg(unix)]
fn fake_device_path(dir: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;

    let bin = dir.join("device-bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        bin.join("devices-fake-tool.cjs"),
        include_str!("../fixtures/devices-fake-tool.js"),
    )
    .unwrap();
    for tool in ["adb", "emulator", "xcrun"] {
        let path = bin.join(tool);
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\nexec node \"$(dirname \"$0\")/devices-fake-tool.cjs\" {tool} \"$(dirname \"$0\")/..\" \"$@\"\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut search = vec![bin];
    search.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    std::env::join_paths(search)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// Starts the real service with the debug switch override and a fake device list,
/// and turns agent access on: first it asserts the missing CLI refuses, then the
/// pinned install folder makes the state enabled.
#[cfg(unix)]
async fn agent_access_service(dir: &TempDir) -> (Service, String) {
    let launch_file = dir.path().join("launches.jsonl");
    let mut service_options = options(&launch_file);
    service_options
        .env
        .push(("ORBYN_E2E_AGENT_DEVICE_ACCESS".into(), "1".into()));
    service_options
        .env
        .push(("PATH".into(), fake_device_path(dir.path())));
    let service = Service::start(&dir.path().join("data"), service_options);
    let key = service.person_key.clone().expect("a shell gets a key");
    let response = service
        .client
        .put(format!("{}/api/devices/agent-access", service.url))
        .bearer_auth(&service.token)
        .header(PERSON_HEADER, &key)
        .json(&json!({ "enabled": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let before = service.json("/api/devices/agent-access").await;
    assert_eq!(before["enabled"], false, "{before}");
    assert_eq!(before["reason"], json!("Install agent-device first."));
    std::fs::create_dir_all(
        dir.path()
            .join("data")
            .join("devices")
            .join(PACKAGE)
            .join(VERSION),
    )
    .unwrap();
    let after = service.json("/api/devices/agent-access").await;
    assert_eq!(after["enabled"], true, "{after}");
    assert!(after["reason"].is_null(), "{after}");
    (service, key)
}

/// Reads agent access until the shim's request is waiting, then returns that request.
#[cfg(unix)]
async fn waiting_request(service: &Service) -> Value {
    for _ in 0..1500 {
        let state = service.json("/api/devices/agent-access").await;
        if !state["request"].is_null() {
            return state["request"].clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the shim never opened a device request");
}

#[cfg(unix)]
async fn answer_device_request(service: &Service, key: &str, id: &str, body: Value) -> Value {
    let response = service
        .post(&format!("/api/devices/agent-access/requests/{id}/answer"))
        .header(PERSON_HEADER, key)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    response.json().await.unwrap()
}

#[tokio::test]
async fn the_shim_routes_take_only_the_agent_header_and_other_routes_refuse_it() {
    let dir = TempDir::new();
    let launch_file = dir.path().join("launches.jsonl");
    let service = Service::start(&dir.path().join("data"), options(&launch_file));
    let (_thread, run) = hanging_run(&service, &dir).await;
    let (path, token) = token_file(&dir, &run).await;
    let key = service.person_key.clone().expect("a shell gets a key");
    const PATH: &str = "/api/devices/agent-access/requests";
    let body = json!({ "device": "android:Pixel_8", "agent": "claude" });

    // The file is owner-only (0600) in a folder only its owner may enter (0700).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
    assert!(!std::fs::read_to_string(&path).unwrap().contains('\n'));

    // The engine was told the path, the origin and the thread, never the token.
    let token_path = path.to_string_lossy().into_owned();
    let mut launched = Value::Null;
    for _ in 0..1500 {
        if let Some(found) = launches(&launch_file)
            .into_iter()
            .find(|entry| entry["agent_token_file"].as_str() == Some(token_path.as_str()))
        {
            launched = found;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        !launched.is_null(),
        "the engine launch never named the token file"
    );
    assert_eq!(launched["thread_id"], json!(&_thread));
    assert_eq!(launched["service_url"], json!(service.url.clone()));
    assert!(
        !launched.to_string().contains(&token),
        "the token reached the launch record: {launched}"
    );
    let env: Vec<&str> = launched["env"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    assert!(!env.iter().any(|name| name.contains("TOKEN")));

    // The agent header opens the shim route; the route then refuses because the
    // switch is off (which is the only value it can have until H21/H27 is enabled).
    let accepted = service
        .post(PATH)
        .header(AGENT_HEADER, &token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = accepted.status().as_u16();
    let reply: Value = accepted.json().await.unwrap();
    assert_eq!(
        (status, reply["code"].as_str()),
        (403, Some("agent_access_off"))
    );

    // The same route takes neither the service token nor the shell's person key.
    for request in [
        service.post(PATH),
        service.post(PATH).header(PERSON_HEADER, &key),
    ] {
        let response = request.json(&body).send().await.unwrap();
        let status = response.status().as_u16();
        let reply: Value = response.json().await.unwrap();
        assert_eq!(
            (status, reply["code"].as_str()),
            (401, Some("agent_token_required")),
            "{reply}"
        );
    }

    // A valid agent token authenticates no other protected route.
    let routes: Value = serde_json::from_str(
        &std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/routes.json"))
            .unwrap(),
    )
    .unwrap();
    for row in routes["protected"].as_array().unwrap() {
        let method = row[0].as_str().unwrap();
        let route = row[1]
            .as_str()
            .unwrap()
            .replace(['{', '}'], "")
            .replace("pid", "1");
        let response = service
            .client
            .request(method.parse().unwrap(), format!("{}{route}", service.url))
            .header(AGENT_HEADER, &token)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        assert_eq!(status, 401, "{method} {route}: {text}");
        assert!(
            text.contains("\"unauthorized\""),
            "{method} {route}: {text}"
        );
    }

    // The token file goes with the run folder when the run ends.
    let cancel = service
        .post(&format!("/api/runs/{run}/cancel"))
        .send()
        .await
        .unwrap();
    assert!(cancel.status().is_success(), "{}", cancel.status());
    for _ in 0..1500 {
        if !path.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!path.exists(), "the token file outlived its run");
}

#[tokio::test]
async fn a_person_session_cookie_is_not_an_agent_token() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--remote".into(), "--tls-terminated".into()],
            env: Vec::new(),
        },
    );
    let access_key = service.access_key.clone().expect("the first remote start");
    let response = service
        .client
        .post(format!("{}/auth/session", service.url))
        .json(&json!({ "key": access_key }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 204);
    let cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let response = service
        .client
        .post(format!("{}/api/devices/agent-access/requests", service.url))
        .header("Cookie", cookie)
        .json(&json!({ "device": "android:Pixel_8", "agent": "claude" }))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let reply: Value = response.json().await.unwrap();
    assert_eq!(
        (status, reply["code"].as_str()),
        (401, Some("agent_token_required")),
        "{reply}"
    );
}

#[tokio::test]
async fn the_switch_still_refuses_to_turn_on() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("data"),
        options(&dir.path().join("launches.jsonl")),
    );
    let key = service.person_key.clone().expect("a shell gets a key");
    let refused = service
        .client
        .put(format!("{}/api/devices/agent-access", service.url))
        .bearer_auth(&service.token)
        .header("x-orbyn-person", &key)
        .json(&json!({ "enabled": true }))
        .send()
        .await
        .unwrap();
    let status = refused.status().as_u16();
    let reply: Value = refused.json().await.unwrap();
    assert_eq!(
        (status, reply["code"].as_str()),
        (400, Some("invalid_input"))
    );
    assert!(
        reply["message"].as_str().unwrap().contains("keeps it off"),
        "{reply}"
    );
    let state = service.json("/api/devices/agent-access").await;
    assert_eq!(state["enabled"], false);
}

#[cfg(unix)]
#[tokio::test]
async fn the_shim_runs_the_real_cli_after_a_once_answer() {
    let dir = TempDir::new();
    let launch_file = dir.path().join("launches.jsonl");
    let service = Service::start(&dir.path().join("data"), options(&launch_file));
    let (thread, run) = hanging_run(&service, &dir).await;
    let (token_path, token) = token_file(&dir, &run).await;
    let shim = shim_file(&dir, &run).await;
    let fake = FakeDeviceService::start(token.clone(), vec!["waiting", "once"], "").await;
    let bin = fake_cli(dir.path());
    let marker = dir.path().join("marker");
    let args_file = dir.path().join("args");

    let output = run_shim(
        &shim,
        &bin,
        &fake.url,
        Some(&token_path),
        &thread,
        &marker,
        &args_file,
    )
    .await;
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(marker.is_file(), "the real CLI did not run");
    let args = std::fs::read_to_string(&args_file).unwrap();
    assert!(args.lines().any(|line| line == "--device"), "{args}");
    assert!(args.lines().any(|line| line == FAKE_DEVICE), "{args}");
    assert!(args.lines().any(|line| line == "snapshot"), "{args}");
    assert!(
        !args.contains(&token),
        "the token reached the real CLI argv"
    );

    let calls = fake.calls();
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert_eq!(calls[0].method, "POST");
    assert_eq!(calls[0].token.as_deref(), Some(token.as_str()));
    assert_eq!(
        calls[0].body.as_ref().unwrap()["device"],
        json!(FAKE_DEVICE)
    );
    assert!(calls[1..].iter().all(|call| call.method == "GET"));
    assert!(
        calls[1..]
            .iter()
            .all(|call| call.path.ends_with(FAKE_REQUEST))
    );
    assert!(
        calls[1..]
            .iter()
            .all(|call| call.token.as_deref() == Some(token.as_str()))
    );
    let _ = service
        .post(&format!("/api/runs/{run}/cancel"))
        .send()
        .await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_shim_sends_a_device_name_with_a_space_a_quote_and_a_backslash_as_one_json_string() {
    let dir = TempDir::new();
    let launch_file = dir.path().join("launches.jsonl");
    let service = Service::start(&dir.path().join("data"), options(&launch_file));
    let (thread, run) = hanging_run(&service, &dir).await;
    let (token_path, token) = token_file(&dir, &run).await;
    let shim = shim_file(&dir, &run).await;
    // The stand-in refuses any device but its own, so the real CLI never runs; the
    // recorded body proves the value reached the service as exactly one JSON string.
    let fake = FakeDeviceService::start(token.clone(), vec!["waiting"], "").await;
    let bin = fake_cli(dir.path());
    let marker = dir.path().join("marker");
    let args_file = dir.path().join("args");
    // The payload would create this file if the value were ever run as a command.
    let never = dir.path().join("never-created");
    let name = format!(r#"Pixel 8 "Pro" \ $(touch {})"#, never.display());

    let output = run_shim_for(
        &name,
        &shim,
        &bin,
        &fake.url,
        Some(&token_path),
        &thread,
        &marker,
        &args_file,
    )
    .await;
    assert!(!output.status.success());
    assert!(!marker.exists(), "the real CLI ran");
    let calls = fake.calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].body.as_ref().unwrap()["device"], json!(name));
    assert!(!never.exists(), "the device value ran as a command");
    let _ = service
        .post(&format!("/api/runs/{run}/cancel"))
        .send()
        .await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_shim_counts_its_wait_before_the_first_request() {
    let dir = TempDir::new();
    let launch_file = dir.path().join("launches.jsonl");
    let service = Service::start(&dir.path().join("data"), options(&launch_file));
    let (thread, run) = hanging_run(&service, &dir).await;
    let (token_path, token) = token_file(&dir, &run).await;
    let shim = shim_file(&dir, &run).await;
    // An allowed answer is ready at once, but the wait is already spent.
    let fake = FakeDeviceService::start(token.clone(), vec!["once"], "").await;
    let bin = fake_cli(dir.path());
    let marker = dir.path().join("marker");
    let args_file = dir.path().join("args");
    let mut search = vec![bin.clone()];
    search.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let output = tokio::process::Command::new("sh")
        .arg(&shim)
        .args(["--device", FAKE_DEVICE, "snapshot"])
        .env_clear()
        .env("PATH", std::env::join_paths(search).unwrap())
        .env("ORBYN_SERVICE_URL", &fake.url)
        .env("ORBYN_THREAD_ID", &thread)
        .env("ORBYN_TEST_MARKER", &marker)
        .env("ORBYN_TEST_ARGS", &args_file)
        .env("ORBYN_AGENT_TOKEN_FILE", &token_path)
        .env("ORBYN_AGENT_WAIT_SECS", "0")
        .output()
        .await
        .unwrap();
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert!(
        fake.calls().is_empty(),
        "a request was made after the wait was spent"
    );
    assert!(!marker.exists(), "the real CLI ran after the deadline");
    let _ = service
        .post(&format!("/api/runs/{run}/cancel"))
        .send()
        .await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_shim_refuses_a_device_value_with_a_control_character() {
    let dir = TempDir::new();
    let launch_file = dir.path().join("launches.jsonl");
    let service = Service::start(&dir.path().join("data"), options(&launch_file));
    let (thread, run) = hanging_run(&service, &dir).await;
    let (token_path, token) = token_file(&dir, &run).await;
    let shim = shim_file(&dir, &run).await;
    let fake = FakeDeviceService::start(token.clone(), vec!["waiting"], "").await;
    let bin = fake_cli(dir.path());
    let marker = dir.path().join("marker");
    let args_file = dir.path().join("args");

    let output = run_shim_for(
        "Pixel\n8",
        &shim,
        &bin,
        &fake.url,
        Some(&token_path),
        &thread,
        &marker,
        &args_file,
    )
    .await;
    assert_eq!(output.status.code(), Some(2));
    assert!(fake.calls().is_empty(), "a request was made");
    assert!(!marker.exists());
    let _ = service
        .post(&format!("/api/runs/{run}/cancel"))
        .send()
        .await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_shim_prints_a_denial_and_does_not_run_the_real_cli() {
    let dir = TempDir::new();
    let launch_file = dir.path().join("launches.jsonl");
    let service = Service::start(&dir.path().join("data"), options(&launch_file));
    let (thread, run) = hanging_run(&service, &dir).await;
    let (token_path, token) = token_file(&dir, &run).await;
    let shim = shim_file(&dir, &run).await;
    let fake = FakeDeviceService::start(
        token.clone(),
        vec!["waiting", "denied"],
        "Use the emulator, not my phone.",
    )
    .await;
    let bin = fake_cli(dir.path());
    let marker = dir.path().join("marker");
    let args_file = dir.path().join("args");

    let output = run_shim(
        &shim,
        &bin,
        &fake.url,
        Some(&token_path),
        &thread,
        &marker,
        &args_file,
    )
    .await;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(4), "stderr: {stderr}");
    assert!(
        stderr.contains("Use the emulator, not my phone."),
        "stderr: {stderr}"
    );
    assert!(!marker.exists(), "the real CLI ran after a denial");
    let calls = fake.calls();
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert!(
        calls
            .iter()
            .all(|call| call.token.as_deref() == Some(token.as_str()))
    );
    let _ = service
        .post(&format!("/api/runs/{run}/cancel"))
        .send()
        .await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_shim_refuses_without_a_token_and_runs_nothing() {
    let dir = TempDir::new();
    let launch_file = dir.path().join("launches.jsonl");
    let service = Service::start(&dir.path().join("data"), options(&launch_file));
    let (thread, run) = hanging_run(&service, &dir).await;
    let shim = shim_file(&dir, &run).await;
    let fake = FakeDeviceService::start("unused".into(), vec!["once"], "").await;
    let bin = fake_cli(dir.path());
    let marker = dir.path().join("marker");
    let args_file = dir.path().join("args");

    let output = run_shim(&shim, &bin, &fake.url, None, &thread, &marker, &args_file).await;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr: {stderr}");
    assert!(stderr.contains("did not set up"), "stderr: {stderr}");
    assert!(!marker.exists(), "the real CLI ran without a token");
    assert!(
        fake.calls().is_empty(),
        "a request was made without a token"
    );
    let _ = service
        .post(&format!("/api/runs/{run}/cancel"))
        .send()
        .await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_real_service_answers_the_real_shim_and_the_cli_runs_after_allow_once() {
    let dir = TempDir::new();
    let (service, key) = agent_access_service(&dir).await;
    let (thread, run) = hanging_run(&service, &dir).await;
    let (token_path, token) = token_file(&dir, &run).await;
    let shim = shim_file(&dir, &run).await;
    let bin = fake_cli(dir.path());
    let marker = dir.path().join("marker");
    let args_file = dir.path().join("args");

    let task = tokio::spawn({
        let shim = shim.clone();
        let bin = bin.clone();
        let service_url = service.url.clone();
        let token_path = token_path.clone();
        let thread = thread.clone();
        let marker = marker.clone();
        let args_file = args_file.clone();
        async move {
            run_shim_for(
                FAKE_DEVICE,
                &shim,
                &bin,
                &service_url,
                Some(&token_path),
                &thread,
                &marker,
                &args_file,
            )
            .await
        }
    });

    let request = waiting_request(&service).await;
    let id = request["id"].as_str().expect("a request id").to_owned();
    assert!(!id.is_empty());
    assert_eq!(request["agent"], json!("agent"), "{request}");
    assert_eq!(request["device"], json!(FAKE_DEVICE), "{request}");
    assert_eq!(request["thread"], json!(&thread), "{request}");

    let decision = serde_json::to_value(AgentDeviceDecision::Once).unwrap();
    let state = answer_device_request(&service, &key, &id, json!({ "decision": decision })).await;
    assert!(state["request"].is_null(), "{state}");
    assert!(
        state["grant"].is_null(),
        "an allow-once answer stores no thread grant: {state}"
    );

    let output = task.await.unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(marker.is_file(), "the real CLI did not run");
    let args = std::fs::read_to_string(&args_file).unwrap();
    assert!(args.lines().any(|line| line == "--device"), "{args}");
    assert!(args.lines().any(|line| line == FAKE_DEVICE), "{args}");
    assert!(
        !args.contains(&token),
        "the token reached the real CLI argv"
    );

    let _ = service
        .post(&format!("/api/runs/{run}/cancel"))
        .send()
        .await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_real_service_denial_reaches_the_shim_and_the_cli_does_not_run() {
    let dir = TempDir::new();
    let (service, key) = agent_access_service(&dir).await;
    let (thread, run) = hanging_run(&service, &dir).await;
    let (token_path, _) = token_file(&dir, &run).await;
    let shim = shim_file(&dir, &run).await;
    let bin = fake_cli(dir.path());
    let marker = dir.path().join("marker");
    let args_file = dir.path().join("args");

    let task = tokio::spawn({
        let shim = shim.clone();
        let bin = bin.clone();
        let service_url = service.url.clone();
        let token_path = token_path.clone();
        let thread = thread.clone();
        let marker = marker.clone();
        let args_file = args_file.clone();
        async move {
            run_shim_for(
                FAKE_DEVICE,
                &shim,
                &bin,
                &service_url,
                Some(&token_path),
                &thread,
                &marker,
                &args_file,
            )
            .await
        }
    });

    let request = waiting_request(&service).await;
    let id = request["id"].as_str().expect("a request id").to_owned();
    assert_eq!(request["device"], json!(FAKE_DEVICE), "{request}");
    let decision = serde_json::to_value(AgentDeviceDecision::Deny).unwrap();
    let state = answer_device_request(
        &service,
        &key,
        &id,
        json!({ "decision": decision, "reply": "Not on this device." }),
    )
    .await;
    assert!(state["request"].is_null(), "{state}");
    assert!(state["grant"].is_null(), "{state}");

    let output = task.await.unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(4), "stderr: {stderr}");
    assert!(stderr.contains("Not on this device."), "stderr: {stderr}");
    assert!(!marker.exists(), "the real CLI ran after a denial");

    let _ = service
        .post(&format!("/api/runs/{run}/cancel"))
        .send()
        .await;
}

/// One run of the shim against the real service, for the pause test.
#[cfg(unix)]
async fn shim_once(
    service: &Service,
    dir: &TempDir,
    run: &str,
    thread: &str,
    marker: &Path,
    args_file: &Path,
) -> std::process::Output {
    let (token_path, _) = token_file(dir, run).await;
    let shim = shim_file(dir, run).await;
    let bin = fake_cli(dir.path());
    run_shim_for(
        FAKE_DEVICE,
        &shim,
        &bin,
        &service.url,
        Some(&token_path),
        thread,
        marker,
        args_file,
    )
    .await
}

#[cfg(unix)]
#[tokio::test]
async fn a_person_who_takes_the_device_over_stops_the_agent_until_they_hand_it_back() {
    let dir = TempDir::new();
    let (service, key) = agent_access_service(&dir).await;
    let (thread, run) = hanging_run(&service, &dir).await;
    let marker = dir.path().join("marker");
    let args_file = dir.path().join("args");

    // The person answers "for this thread", so the grant stands.
    let first = tokio::spawn({
        let (service_url, thread) = (service.url.clone(), thread.clone());
        let (token_path, _) = token_file(&dir, &run).await;
        let (shim, bin) = (shim_file(&dir, &run).await, fake_cli(dir.path()));
        let (marker, args_file) = (marker.clone(), args_file.clone());
        async move {
            run_shim_for(
                FAKE_DEVICE,
                &shim,
                &bin,
                &service_url,
                Some(&token_path),
                &thread,
                &marker,
                &args_file,
            )
            .await
        }
    });
    let request = waiting_request(&service).await;
    let id = request["id"].as_str().expect("a request id").to_owned();
    let decision = serde_json::to_value(AgentDeviceDecision::Thread).unwrap();
    let state = answer_device_request(&service, &key, &id, json!({ "decision": decision })).await;
    assert_eq!(state["grant"]["paused"], json!(false), "{state}");
    let output = first.await.unwrap();
    assert!(output.status.success());
    let device = state["grant"]["device"].as_str().unwrap().to_owned();
    std::fs::remove_file(&marker).unwrap();

    let put = |paused: bool, thread: &str| {
        service
            .client
            .put(format!(
                "{}/api/devices/agent-access/grant/paused",
                service.url
            ))
            .bearer_auth(&service.token)
            .header(PERSON_HEADER, &key)
            .json(&json!({ "thread": thread, "device": &device, "paused": paused }))
            .send()
    };

    // Taking over: the grant stays and shows paused, and the agent is told, runs nothing.
    let response = put(true, &thread).await.unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let state: Value = response.json().await.unwrap();
    assert_eq!(state["grant"]["paused"], json!(true), "{state}");
    let output = shim_once(&service, &dir, &run, &thread, &marker, &args_file).await;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(4), "stderr: {stderr}");
    assert!(
        stderr.contains("The person is using this device."),
        "stderr: {stderr}"
    );
    assert!(
        !marker.exists(),
        "the real CLI ran while the person had the device"
    );

    // Handing back: the same grant answers again with no new question.
    let response = put(false, &thread).await.unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let output = shim_once(&service, &dir, &run, &thread, &marker, &args_file).await;
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(marker.is_file());

    // A grant that does not exist is not found.
    let missing = put(true, "no-such-thread").await.unwrap();
    assert_eq!(missing.status().as_u16(), 404);

    let _ = service
        .post(&format!("/api/runs/{run}/cancel"))
        .send()
        .await;
}

#[cfg(unix)]
#[tokio::test]
async fn multiple_pending_device_requests_return_oldest_first_and_answer_individually() {
    let dir = TempDir::new();
    let (service, key) = agent_access_service(&dir).await;
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = service.project(&folder, true).await;
    let _thread1 = service.thread(&project, "claude").await;
    let run1 = service.admit(&_thread1, "[hang]").await;
    let (_, token1) = token_file(&dir, &run1).await;
    let _thread2 = service.thread(&project, "claude").await;
    let run2 = service.admit(&_thread2, "[hang]").await;
    let (_, token2) = token_file(&dir, &run2).await;

    let open = |token: String, device: &'static str| {
        service
            .post("/api/devices/agent-access/requests")
            .header(AGENT_HEADER, token)
            .json(&json!({ "device": device, "agent": "Claude Code" }))
            .send()
    };

    let res1 = open(token1, "android:Pixel_8").await.unwrap();
    assert_eq!(res1.status().as_u16(), 200);
    let body1: Value = res1.json().await.unwrap();
    let id1 = body1["id"].as_str().unwrap().to_owned();

    let res2 = open(token2, "ios:UDID-1").await.unwrap();
    assert_eq!(res2.status().as_u16(), 200);
    let body2: Value = res2.json().await.unwrap();
    let id2 = body2["id"].as_str().unwrap().to_owned();

    let state = service.json("/api/devices/agent-access").await;
    let requests = state["requests"].as_array().expect("requests array");
    assert_eq!(requests.len(), 2, "{state}");
    assert_eq!(requests[0]["id"], json!(&id1));
    assert_eq!(requests[1]["id"], json!(&id2));
    assert_eq!(state["request"]["id"], json!(&id2));

    let after_first =
        answer_device_request(&service, &key, &id1, json!({ "decision": "deny" })).await;
    let remaining = after_first["requests"]
        .as_array()
        .expect("remaining requests array");
    assert_eq!(remaining.len(), 1, "{after_first}");
    assert_eq!(remaining[0]["id"], json!(&id2));
    assert_eq!(after_first["request"]["id"], json!(&id2));

    let after_second =
        answer_device_request(&service, &key, &id2, json!({ "decision": "once" })).await;
    assert!(after_second.get("requests").is_none(), "{after_second}");
    assert!(after_second["request"].is_null(), "{after_second}");

    for run in [run1, run2] {
        let _ = service
            .post(&format!("/api/runs/{run}/cancel"))
            .send()
            .await;
    }
}
