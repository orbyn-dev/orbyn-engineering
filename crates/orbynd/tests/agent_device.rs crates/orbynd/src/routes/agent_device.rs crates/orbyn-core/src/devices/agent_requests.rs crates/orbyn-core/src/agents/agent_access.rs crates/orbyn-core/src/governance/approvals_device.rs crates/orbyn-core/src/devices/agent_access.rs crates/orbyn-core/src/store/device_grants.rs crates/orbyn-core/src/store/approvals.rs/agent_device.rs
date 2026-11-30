//! The agent-device permission edge (H27, docs/devices.md): the shim routes take
//! only the per-run agent token, every other route refuses that header, and the
//! token file an engine reads is owner-only and gone when the run ends.

mod support;

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use support::{Options, Service, TempDir};

const AGENT_HEADER: &str = "x-orbyn-agent-token";
const PERSON_HEADER: &str = "x-orbyn-person";
const TOKEN_FILE: &str = "agent-device-token";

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

fn launches(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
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
        reply["message"]
            .as_str()
            .unwrap()
            .contains("can't be turned on"),
        "{reply}"
    );
    let state = service.json("/api/devices/agent-access").await;
    assert_eq!(state["enabled"], false);
}
