//! Named setups of an engine, and CLIs found on this machine, through the service.

use crate::support;

use serde_json::{Value, json};
use support::*;

#[tokio::test]
async fn engine_feedback_refuses_wrong_types_without_echoing_values() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let response = service
        .post("/api/engines/codex/feedback")
        .json(&json!({ "reason": 48190273 }))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let body = response.text().await.unwrap();
    assert!(
        !body.contains("48190273"),
        "value leaked in refusal: {body}"
    );
    assert_eq!(status, 400);
    assert!(
        body.contains("reason"),
        "field missing from refusal: {body}"
    );
    service.stop().await;
}

#[tokio::test]
async fn engine_capabilities_and_readiness_are_shared_reads() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;

    // The capability matrix is generated from the live registry plus the known catalog.
    let matrix = service.json("/api/engines/capabilities").await;
    let entries = matrix["entries"].as_array().expect("matrix entries");
    let codex = entries
        .iter()
        .find(|entry| entry["engine"] == "codex")
        .expect("codex row");
    assert_eq!(codex["reasoning"]["kind"], "enumeration");
    assert_eq!(codex["service_tier"]["option_id"], "service_tier");
    assert_eq!(codex["tested_version"], "0.166.0");
    assert_eq!(codex["unverified"], false);
    assert!(
        entries
            .iter()
            .any(|entry| entry["engine"] == "gemini" && entry["unverified"] == true)
    );

    // One readiness record, served from the shared ledger: the repeated read is the same
    // record (same key and probe time), not a second probe.
    let readiness = service.json("/api/engines/codex/readiness").await;
    assert_eq!(readiness["engine"], "codex");
    assert_eq!(readiness["host"], "local");
    assert_eq!(readiness["runtime"]["source"], "external");
    assert_eq!(readiness["stages"].as_array().expect("stages").len(), 5);
    assert!(readiness["role_capabilities"]["follow_up"].is_boolean());
    let again = service.json("/api/engines/codex/readiness").await;
    assert_eq!(again["key"], readiness["key"]);
    assert_eq!(again["probed_at"], readiness["probed_at"]);
    assert_eq!(again["generation"], readiness["generation"]);

    // An unknown engine names the missing engine rather than fabricating readiness.
    let missing = service
        .get("/api/engines/not-an-engine/readiness")
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status().as_u16(), 404);

    service.stop().await;
}

async fn set_instances(service: &Service, list: Value) -> (u16, Value) {
    let response = service
        .client
        .put(format!("{}/api/preferences", service.url))
        .bearer_auth(&service.token)
        .json(&json!({ "values": { "provider_instances": list } }))
        .send()
        .await
        .unwrap();
    let code = response.status().as_u16();
    (code, response.json().await.unwrap())
}

async fn listed(service: &Service, id: &str) -> Option<Value> {
    let engines = service.json("/api/engines").await;
    engines.as_array()?.iter().find(|e| e["id"] == id).cloned()
}

fn launches(path: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn simultaneous_fixture_launch_records_remain_complete_json_lines() {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let dir = TempDir::new();
    let path = dir.path().join("launches");
    let payload = "escaped\\\"".repeat(120);
    let mut children = Vec::new();
    for _ in 0..12 {
        let spawned = Command::new(env!("CARGO_BIN_EXE_orbyn-fake-engine"))
            .arg("app-server")
            .args(std::iter::repeat_n(&payload, 8))
            .env("ORBYN_FAKE_LAUNCH_FILE", &path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match spawned {
            Ok(child) => children.push(child),
            Err(error) => {
                for child in &mut children {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                panic!("could not start fixture: {error}");
            }
        }
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut successful = true;
    for child in &mut children {
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    successful &= status.success();
                    break;
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                _ => {
                    successful = false;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        }
    }
    assert!(
        successful,
        "every owned fixture process exits and is reaped"
    );
    let records = launches(&path);
    assert_eq!(records.len(), 12);
    for record in records {
        assert_eq!(record["args"].as_array().unwrap().len(), 9);
        assert_eq!(record["args"][1], payload);
    }
}

#[tokio::test]
async fn an_instance_launches_its_own_program_under_its_own_name() {
    let dir = TempDir::new();
    let launch = dir.path().join("launches");
    let options = Options {
        env: vec![
            ("ORBYN_CLAUDE_BIN".into(), "/nowhere/claude".into()),
            (
                "ORBYN_FAKE_LAUNCH_FILE".into(),
                launch.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    let fake = env!("CARGO_BIN_EXE_orbyn-fake-engine");
    let (code, body) = set_instances(
        &service,
        json!([{ "id": "claude-beta", "driver": "claude", "name": "Beta", "accent": "#336699",
                 "program": fake }]),
    )
    .await;
    assert_eq!(code, 200, "{body}");
    let engine = listed(&service, "claude-beta").await.unwrap();
    assert_eq!(engine["name"], "Beta");
    assert_eq!(engine["instance_of"], "claude");
    assert_eq!(engine["accent"], "#336699");
    assert_eq!(engine["installed"], true, "{engine}");
    assert_eq!(
        listed(&service, "claude").await.unwrap()["installed"],
        false
    );

    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let thread = service.thread(&project, "claude-beta").await;
    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "completed");
    // Still Claude: the gate is on, however this one is named.
    let gated = launches(&launch).iter().any(|entry| {
        entry["args"]
            .to_string()
            .contains("mcp__orbyn_engineering__approve")
    });
    assert!(gated);

    // Turned off: gone from the list, no new thread and no new run.
    let (code, _) = set_instances(
        &service,
        json!([{ "id": "claude-beta", "driver": "claude", "enabled": false, "program": fake }]),
    )
    .await;
    assert_eq!(code, 200);
    assert!(listed(&service, "claude-beta").await.is_none());
    let (code, _) = service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "again" }),
        )
        .await;
    assert_eq!(code, 400);
    let (code, _) = service
        .send(
            "/api/threads",
            json!({ "project_id": project, "engine": "claude-beta" }),
        )
        .await;
    assert_eq!(code, 400);
}

#[tokio::test]
async fn an_acp_instance_adds_to_its_driver_launch() {
    let dir = TempDir::new();
    let launch = dir.path().join("launches");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            launch.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    let fake = env!("CARGO_BIN_EXE_orbyn-fake-engine");
    let (code, body) = service
        .send(
            "/api/engines/custom",
            json!({ "id": "agent", "name": "Agent", "tier": "acp", "target": fake,
                    "args": ["acp"] }),
        )
        .await;
    assert_eq!(code, 201, "{body}");
    let (code, _) = set_instances(
        &service,
        json!([{ "id": "agent-two", "driver": "agent", "args": ["--profile", "two"] }]),
    )
    .await;
    assert_eq!(code, 200);
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let thread = service.thread(&project, "agent-two").await;
    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let seen = launches(&launch);
    let run = seen.iter().rfind(|entry| entry["mode"] == "acp").unwrap();
    assert_eq!(run["args"], json!(["acp", "--profile", "two"]));
}

#[tokio::test]
async fn a_claude_instance_passes_its_auto_compact_window_to_each_run() {
    let dir = TempDir::new();
    let launch = dir.path().join("launches");
    let options = Options {
        env: vec![
            ("ORBYN_CLAUDE_BIN".into(), "/nowhere/claude".into()),
            (
                "ORBYN_FAKE_LAUNCH_FILE".into(),
                launch.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    let fake = env!("CARGO_BIN_EXE_orbyn-fake-engine");
    let (code, body) = set_instances(
        &service,
        json!([
            { "id": "claude-wide", "driver": "claude", "program": fake, "auto_compact_window": "300000" },
            { "id": "claude-plain", "driver": "claude", "program": fake },
        ]),
    )
    .await;
    assert_eq!(code, 200, "{body}");
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let settings = |entries: &[Value]| -> Vec<Value> {
        entries
            .iter()
            .filter(|entry| entry["mode"] == "claude-settings")
            .map(|entry| serde_json::from_str::<Value>(entry["args"][0].as_str().unwrap()).unwrap())
            // The capability probe has its own settings, which are only the hooks switch; a run's also carry the
            // permission protection.
            .filter(|settings| *settings != json!({ "disableAllHooks": true }))
            .collect()
    };
    let thread = service.thread(&project, "claude-wide").await;
    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "completed");
    // The completed turn may already have started the next one's process, with the
    // same settings.
    let sent = settings(&launches(&launch));
    assert!(
        !sent.is_empty() && sent.iter().all(|one| one["autoCompactWindow"] == 300000),
        "{sent:?}"
    );
    // Every run's settings also carry the connector approval guard.
    assert!(
        sent.iter().all(|one| one["permissions"]["ask"]
            .as_array()
            .is_some_and(|ask| ask.contains(&json!("mcp__*")))),
        "{sent:?}"
    );
    let thread = service.thread(&project, "claude-plain").await;
    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let sent = settings(&launches(&launch));
    assert!(
        sent.iter()
            .filter(|one| one.get("autoCompactWindow").is_some())
            .all(|one| one["autoCompactWindow"] == 300000)
            && sent
                .iter()
                .any(|one| one.get("autoCompactWindow").is_none()),
        "an instance without a window passes settings without one: {sent:?}"
    );
    // Out-of-range, malformed and non-Claude values never reach a launch.
    for bad in [
        json!({ "id": "bad", "driver": "claude", "auto_compact_window": "99999" }),
        json!({ "id": "bad", "driver": "claude", "auto_compact_window": "1000001" }),
        json!({ "id": "bad", "driver": "claude", "auto_compact_window": "30e4" }),
        json!({ "id": "bad", "driver": "codex", "auto_compact_window": "300000" }),
    ] {
        let (code, _) = set_instances(&service, json!([bad.clone()])).await;
        assert_eq!(code, 400, "{bad}");
    }
    assert!(
        listed(&service, "claude-wide").await.is_some(),
        "the refused lists changed nothing"
    );
}

#[tokio::test]
async fn a_local_acp_instance_runs_its_literal_command_without_a_base_engine() {
    let dir = TempDir::new();
    let launch = dir.path().join("launches");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            launch.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    let fake = env!("CARGO_BIN_EXE_orbyn-fake-engine");
    let (code, body) = set_instances(
        &service,
        json!([{
            "id": "local-work", "driver": "_local_acp", "name": "Local work",
            "accent": "#336699", "program": fake,
            "args": ["acp", "--profile", "work with spaces", ""]
        }]),
    )
    .await;
    assert_eq!(code, 200, "{body}");
    let engine = listed(&service, "local-work").await.unwrap();
    assert_eq!(engine["name"], "Local work");
    assert_eq!(engine["tier"], "acp");
    assert_eq!(engine["instance_of"], "_local_acp");
    assert_eq!(engine["accent"], "#336699");
    assert!(listed(&service, "_local_acp").await.is_none());
    let (code, _) = service
        .send(
            "/api/engines/custom",
            json!({
                "id": "_local_acp", "name": "Conflicting base", "tier": "acp",
                "target": fake, "args": ["acp", "inherited"]
            }),
        )
        .await;
    assert_eq!(
        code, 400,
        "a new base must not reinterpret existing local instance arguments"
    );
    assert!(listed(&service, "_local_acp").await.is_none());
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let thread = service.thread(&project, "local-work").await;
    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let seen = launches(&launch);
    let run = seen.iter().rfind(|entry| entry["mode"] == "acp").unwrap();
    assert_eq!(
        run["args"],
        json!(["acp", "--profile", "work with spaces", ""])
    );
    let (code, body) = set_instances(
        &service,
        json!([{
            "id": "local-work", "driver": "_local_acp", "program": fake, "enabled": false,
            "args": ["acp"]
        }]),
    )
    .await;
    assert_eq!(code, 200, "{body}");
    assert!(listed(&service, "local-work").await.is_none());
    let (code, _) = service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({"prompt":"again"}),
        )
        .await;
    assert_eq!(code, 400);
}

#[tokio::test]
async fn a_list_that_could_not_launch_is_refused_whole() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    for list in [
        json!([{ "id": "claude", "driver": "claude" }]),
        json!([{ "id": "a", "driver": "nothing" }]),
        json!([{ "id": "a", "driver": "claude", "args": ["--dangerously-skip-permissions"] }]),
        json!([{ "id": "a", "driver": "claude" }, { "id": "b", "driver": "a" }]),
        json!("not a list"),
    ] {
        let (code, body) = set_instances(&service, list.clone()).await;
        assert_eq!(code, 400, "{list}: {body}");
    }
    let stored = service.json("/api/preferences").await;
    let row = stored
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == "provider_instances");
    assert_eq!(row.unwrap()["value"], json!([]));
}

#[tokio::test]
async fn a_tool_cannot_reach_the_instance_list() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let project = service.json(&format!("/api/threads/{thread}")).await["project_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let response = service
        .client
        .put(format!(
            "{}/api/projects/{project}/preferences",
            service.url
        ))
        .bearer_auth(&service.token)
        .json(&json!({ "values": { "provider_instances": [] } }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        400,
        "it is global, so no project sets it"
    );
}

#[tokio::test]
async fn a_cli_on_this_machine_is_an_engine_with_its_own_launch() {
    let dir = TempDir::new();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = std::path::Path::new(env!("CARGO_BIN_EXE_orbyn-fake-engine"));
    let name = format!("kimi{}", std::env::consts::EXE_SUFFIX);
    std::fs::copy(fake, bin.join(name)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let launch = dir.path().join("launches");
    let options = Options {
        env: vec![
            ("PATH".into(), path.to_string_lossy().into_owned()),
            (
                "ORBYN_FAKE_LAUNCH_FILE".into(),
                launch.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();
    let engine = listed(&service, "kimi").await.expect("found on PATH");
    assert_eq!(engine["tier"], "acp");
    assert_eq!(engine["installed"], true);
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let thread = service.thread(&project, "kimi").await;
    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let seen = launches(&launch);
    let run = seen.iter().rfind(|entry| entry["mode"] == "acp").unwrap();
    assert_eq!(run["args"], json!(["acp"]));
}

#[tokio::test]
async fn every_extra_acp_engine_launches_with_its_documented_args_and_permission_modes() {
    let dir = TempDir::new();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = std::path::Path::new(env!("CARGO_BIN_EXE_orbyn-fake-engine"));
    for program in [
        "fx",
        "kimi",
        "dsh",
        "command-code",
        "cline",
        "kilo",
        "hermes",
        "grok",
    ] {
        let name = format!("{program}{}", std::env::consts::EXE_SUFFIX);
        std::fs::copy(fake, bin.join(name)).unwrap();
    }
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let launch = dir.path().join("launches");
    let options = Options {
        env: vec![
            ("PATH".into(), path.to_string_lossy().into_owned()),
            (
                "ORBYN_FAKE_LAUNCH_FILE".into(),
                launch.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // fx asks through `acp --ask`, so it reports the Supervised, Auto and Full access matrix of `permission_modes::offered`.
    // DeepSeek asks through `dsh --profile acp` + `DSH_PERMISSION_MODE`, offering Supervised, AutoEdits and Full access.
    let fx_modes = json!(["supervised", "auto", "full_access"]);
    let deepseek_modes = json!(["supervised", "auto_edits", "full_access"]);
    let every_mode = json!(["supervised", "auto_edits", "auto", "full_access"]);
    for (id, expected_args, expected_modes) in [
        // A new thread is Supervised, and fx's own ask mode is a launch flag.
        ("fx", json!(["acp", "--ask"]), fx_modes),
        ("kimi", json!(["acp"]), every_mode.clone()),
        ("deepseek", json!(["--profile", "acp"]), deepseek_modes),
        ("commandcode", json!(["acp"]), every_mode.clone()),
        ("cline", json!(["--acp"]), every_mode.clone()),
        ("kilo", json!(["acp"]), every_mode.clone()),
        ("hermes", json!(["acp"]), every_mode.clone()),
        // Grok Build: global flags go before `agent stdio`, and the stated mode outranks a saved `yolo`.
        (
            "grok",
            json!([
                "--no-auto-update",
                "--permission-mode",
                "default",
                "agent",
                "stdio"
            ]),
            every_mode.clone(),
        ),
    ] {
        let engine = listed(&service, id)
            .await
            .unwrap_or_else(|| panic!("no {id} engine"));
        assert_eq!(engine["tier"], "acp", "{id}");
        assert_eq!(engine["installed"], true, "{id}");
        assert_eq!(
            engine["capabilities"]["permission_modes"], expected_modes,
            "{id}"
        );

        // The fake agent answers `acp`, `--acp` (Cline), `--profile acp` (DeepSeek) and Grok's `--no-auto-update ... agent stdio`, so every
        // listed engine runs.
        let thread = service.thread(&project, id).await;
        let (code, saved) = service
            .patch(&thread, json!({ "permission_mode": "supervised" }))
            .await;
        assert_eq!(code, 200, "{saved}");
        service.admit(&thread, "hello").await;
        assert_eq!(service.finished(&thread).await, "completed", "{id}");

        let seen = launches(&launch);
        let run = seen
            .iter()
            .rfind(|entry| entry["mode"] == "acp")
            .unwrap_or_else(|| panic!("no ACP launch for {id}"));
        assert_eq!(run["args"], expected_args, "{id}");
    }
}

#[tokio::test]
async fn the_provider_list_labels_what_was_found_and_lists_what_is_not_built() {
    let dir = TempDir::new();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = std::path::Path::new(env!("CARGO_BIN_EXE_orbyn-fake-engine"));
    for program in ["fx", "kimi"] {
        let name = format!("{program}{}", std::env::consts::EXE_SUFFIX);
        std::fs::copy(fake, bin.join(name)).unwrap();
    }
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let options = Options {
        env: vec![("PATH".into(), path.to_string_lossy().into_owned())],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();
    let list = service.json("/api/providers").await;
    let row = |id: &str| {
        list["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("no {id} row in {list}"))
    };
    assert_eq!(row("fx")["group"], "found");
    assert_eq!(row("fx")["labels"], json!(["not_verified"]));
    assert_eq!(row("kimi")["labels"], json!(["not_verified"]));
    assert_eq!(row("kimi")["group"], "more");
    assert_eq!(row("fx")["openable"], true);
    assert_eq!(row("kimi")["openable"], true);
    // Engines that are not found or planned do not appear.
    for absent in ["cursor", "pi", "zcode", "antigravity"] {
        assert!(
            list["providers"]
                .as_array()
                .unwrap()
                .iter()
                .all(|entry| entry["id"] != absent),
            "{absent} should not appear in {list}"
        );
    }
}

#[tokio::test]
async fn changing_an_instance_forgets_its_previous_catalog_and_validation() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let (code, body) = set_instances(&service, json!([{ "id": "work", "driver": "claude" }])).await;
    assert_eq!(code, 200, "{body}");
    let catalog = service.json("/api/engines/work/models").await;
    assert_eq!(catalog["models"][1]["id"], "fable");
    let (code, body) = set_instances(&service, json!([{ "id": "work", "driver": "codex" }])).await;
    assert_eq!(code, 200, "{body}");
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let thread = service.thread(&project, "work").await;
    // Claude's former catalog has no service tier. It cannot validate a Codex turn.
    let (code, body) = service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "hello", "options": { "service_tier": "priority" } }),
        )
        .await;
    assert_eq!(code, 202, "{body}");
    assert_eq!(service.finished(&thread).await, "completed");
    let catalog = service.json("/api/engines/work/models").await;
    assert_eq!(catalog["models"][0]["id"], "fake-big");
}

#[tokio::test]
async fn computer_actions_on_an_instance_obey_its_native_family_deny() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let (code, body) = set_instances(&service, json!([{ "id": "work", "driver": "claude" }])).await;
    assert_eq!(code, 200, "{body}");
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let thread = service.thread(&project, "work").await;
    let (code, body) = service
        .send(
            "/api/policy/rules",
            json!({
                "effect": "deny", "kind": "computer", "pattern": "click *",
                "engine": "claude", "note": null,
            }),
        )
        .await;
    assert_eq!(code, 201, "{body}");
    service.admit(&thread, "[hang]").await;
    // A family deny must answer immediately, without creating a request to override it.
    let response = service
        .post(&format!("/api/threads/{thread}/computer"))
        .json(&json!({ "action": "desktop.click", "target": "@s1:e2", "args": null }))
        .timeout(std::time::Duration::from_secs(3))
        .send()
        .await
        .expect("a deny must not wait for approval");
    assert_eq!(response.status(), 403);
    let approvals = service
        .json(&format!("/api/approvals?thread_id={thread}"))
        .await;
    assert!(approvals.as_array().unwrap().is_empty(), "{approvals}");
}

#[tokio::test]
async fn codex_feedback_uses_the_engines_own_upload_route() {
    let dir = TempDir::new();
    let launch = dir.path().join("launches");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            launch.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    let (code, body) = service
        .send(
            "/api/engines/codex/feedback",
            json!({ "reason": " broke ", "include_logs": false }),
        )
        .await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body, json!({ "thread_id": "fake-feedback-1" }));
    let sent = launches(&launch)
        .into_iter()
        .rfind(|entry| entry["mode"] == "codex-feedback")
        .expect("feedback reached the app-server");
    let params: Value = serde_json::from_str(sent["args"][0].as_str().unwrap()).unwrap();
    assert_eq!(
        params,
        json!({ "classification": "bug", "includeLogs": false, "reason": "broke" })
    );
    // Claude has no such route, and the answer says so instead of pretending.
    let (code, body) = service
        .send(
            "/api/engines/claude/feedback",
            json!({ "include_logs": false }),
        )
        .await;
    assert_eq!(code, 422, "{body}");
    assert_eq!(body["code"], "unsupported");
}

/// These failures come from a protocol double, never an upstream submission.
#[tokio::test]
async fn codex_feedback_failure_and_malformed_receipt_do_not_retry() {
    let dir = TempDir::new();
    let launch = dir.path().join("launches");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            launch.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    let count = || {
        launches(&launch)
            .iter()
            .filter(|entry| entry["mode"] == "codex-feedback")
            .count()
    };
    for (index, (marker, status, code)) in [
        ("feedback-error", 502, "engine_unavailable"),
        ("feedback-malformed", 500, "internal"),
    ]
    .into_iter()
    .enumerate()
    {
        let marker = dir.path().join(marker);
        std::fs::write(&marker, "").unwrap();
        let (actual_status, body) = service.send("/api/engines/codex/feedback", json!({})).await;
        assert_eq!(actual_status, status, "{body}");
        assert_eq!(body["code"], code, "{body}");
        assert!(body.get("thread_id").is_none(), "{body}");
        if status == 500 {
            assert!(
                !body["message"].as_str().unwrap().contains("threadId"),
                "{body}"
            );
        }
        assert_eq!(count(), index + 1, "a failed request must not retry itself");
        std::fs::remove_file(marker).unwrap();
    }
    let (code, body) = service.send("/api/engines/codex/feedback", json!({})).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(count(), 3);
    let sent = launches(&launch)
        .into_iter()
        .rfind(|entry| entry["mode"] == "codex-feedback")
        .unwrap();
    let params: Value = serde_json::from_str(sent["args"][0].as_str().unwrap()).unwrap();
    assert_eq!(
        params,
        json!({"classification": "bug", "includeLogs": false})
    );
}

#[tokio::test]
async fn codex_feedback_routes_native_instances_and_rejects_unknown_engines() {
    let dir = TempDir::new();
    let launch = dir.path().join("launches");
    let options = Options {
        // The base cannot launch, so success proves the instance program was used.
        env: vec![
            (
                "ORBYN_CODEX_BIN".into(),
                dir.path().join("no-codex").to_string_lossy().into_owned(),
            ),
            (
                "ORBYN_FAKE_LAUNCH_FILE".into(),
                launch.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    };
    let service = Service::start(&dir.path().join("data"), options);
    let (code, body) = set_instances(
        &service,
        json!([{
            "id": "codex-feedback-instance", "driver": "codex", "name": "Feedback fixture",
            "program": FAKE,
        }]),
    )
    .await;
    assert_eq!(code, 200, "{body}");
    let (code, body) = service.send("/api/engines/codex-feedback-instance/feedback", json!({
        "reason": "  instance report  ", "include_logs": true, "thread_id": " thread-fixture ",
    })).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["thread_id"], "fake-feedback-1");
    let uploads: Vec<_> = launches(&launch)
        .into_iter()
        .filter(|entry| entry["mode"] == "codex-feedback")
        .collect();
    assert_eq!(uploads.len(), 1);
    let params: Value = serde_json::from_str(uploads[0]["args"][0].as_str().unwrap()).unwrap();
    assert_eq!(
        params,
        json!({"classification": "bug", "includeLogs": true,
        "reason": "instance report", "threadId": "thread-fixture"})
    );
    // A status read starts a detached `claude mcp list` that logs whenever it gets
    // scheduled, possibly during the rejected requests below. It is not a launch the
    // rejections caused, so both snapshots leave it out and the read runs here to
    // exercise that race on every run.
    let engine_launches = || {
        launches(&launch)
            .into_iter()
            .filter(|entry| entry["mode"] != "claude-mcp-list")
            .collect::<Vec<_>>()
    };
    let before_rejections = engine_launches();
    service.json("/api/engines").await;
    for (engine, expected_status, expected_code) in [
        ("unknown-feedback-engine", 404, "not_found"),
        ("claude", 422, "unsupported"),
    ] {
        let (code, body) = service
            .send(&format!("/api/engines/{engine}/feedback"), json!({}))
            .await;
        assert_eq!(code, expected_status, "{body}");
        assert_eq!(body["code"], expected_code, "{body}");
    }
    let records = engine_launches();
    assert_eq!(
        records, before_rejections,
        "rejections must not launch an engine"
    );
    assert_eq!(
        records
            .iter()
            .filter(|entry| entry["mode"] == "codex-feedback")
            .count(),
        1
    );
    assert!(
        !records
            .iter()
            .any(|entry| entry["mode"] == "codex-thread" || entry["mode"] == "codex-turn")
    );
}

/// Cline takes its thinking level as a launch flag, not as an ACP option. The fake agent stands in for
/// it: the real `cline` is not installed here, so the flag spelling comes from its npm README (3.0.76)
/// and is unobserved.
#[tokio::test]
async fn cline_thinking_is_a_launch_flag_chosen_per_thread() {
    let dir = TempDir::new();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = std::path::Path::new(env!("CARGO_BIN_EXE_orbyn-fake-engine"));
    let name = format!("cline{}", std::env::consts::EXE_SUFFIX);
    std::fs::copy(fake, bin.join(name)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let launch = dir.path().join("launches");
    let options = Options {
        env: vec![
            ("PATH".into(), path.to_string_lossy().into_owned()),
            (
                "ORBYN_FAKE_LAUNCH_FILE".into(),
                launch.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();
    let projects = service.json("/api/projects").await;
    let project = projects[0]["id"].as_str().unwrap().to_owned();
    let checkout = canonical(projects[0]["path"].as_str().unwrap());

    let catalog = service.json("/api/engines/cline/models").await;
    let effort = catalog["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|option| option["id"] == "effort")
        .unwrap_or_else(|| panic!("no effort option: {catalog}"));
    let levels: Vec<&str> = effort["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value["id"].as_str().unwrap())
        .collect();
    assert_eq!(levels, ["none", "low", "medium", "high", "xhigh"]);
    assert!(
        effort["values"]
            .as_array()
            .unwrap()
            .iter()
            .all(|value| value["default"] == false),
        "Cline keeps the level the person last chose, so Orbyn names no default"
    );

    // Catalog probes may run alongside a turn. Count only launches in this project and
    // reject unexpected directories, even if a valid project launch also occurred.
    let acp_launches_since = |before: usize| -> Vec<Value> {
        launches(&launch)
            .into_iter()
            .skip(before)
            .filter(|entry| entry["mode"] == "acp")
            .filter(|entry| {
                let cwd = std::path::Path::new(entry["cwd"].as_str().expect("ACP launch cwd"));
                if cwd
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("orbyn-probe-"))
                {
                    return false;
                }
                assert_eq!(canonical(cwd), checkout, "unexpected ACP launch: {entry}");
                true
            })
            .collect()
    };
    let before = launches(&launch).len();
    let plain = service.thread(&project, "cline").await;
    service.admit(&plain, "hello").await;
    assert_eq!(service.finished(&plain).await, "completed");
    let plain_runs = acp_launches_since(before);
    assert_eq!(plain_runs.len(), 1, "{plain_runs:?}");
    assert_eq!(
        plain_runs[0]["args"],
        json!(["--acp"]),
        "no level chosen: no flag, so Cline keeps its own"
    );

    let before = launches(&launch).len();
    let chosen = service.thread(&project, "cline").await;
    let (code, saved) = service.patch(&chosen, json!({ "effort": "high" })).await;
    assert_eq!(code, 200, "{saved}");
    service.admit(&chosen, "hello").await;
    assert_eq!(service.finished(&chosen).await, "completed");
    let chosen_runs = acp_launches_since(before);
    assert_eq!(chosen_runs.len(), 1, "{chosen_runs:?}");
    assert_eq!(
        chosen_runs[0]["args"],
        json!(["--acp", "--thinking", "high"])
    );
    service.stop().await;
}

#[tokio::test]
async fn install_route_rejects_unsupported_engines_and_metadata_exposes_install_command() {
    let dir = TempDir::new();
    let empty_bin = dir.path().join("empty-bin");
    std::fs::create_dir_all(&empty_bin).unwrap();
    #[cfg(unix)]
    if let Some(path) = std::env::var_os("PATH")
        && let Some(found) = std::env::split_paths(&path)
            .map(|entry| entry.join("git"))
            .find(|candidate| candidate.is_file())
    {
        let _ = std::os::unix::fs::symlink(found, empty_bin.join("git"));
    }
    let options = Options {
        env: vec![
            (
                "ORBYN_CLAUDE_BIN".into(),
                dir.path().join("no-claude").to_string_lossy().into_owned(),
            ),
            ("ORBYN_NO_LOGIN_SHELL".into(), "1".into()),
            ("HOME".into(), dir.path().to_string_lossy().into_owned()),
            (
                "USERPROFILE".into(),
                dir.path().to_string_lossy().into_owned(),
            ),
            ("PATH".into(), empty_bin.to_string_lossy().into_owned()),
        ],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;

    let providers = service.json("/api/providers").await;
    let provider_rows = providers["providers"].as_array().unwrap();
    let claude_row = provider_rows
        .iter()
        .find(|entry| entry["id"] == "claude")
        .unwrap();
    assert_eq!(
        claude_row["install_command"].as_str(),
        orbyn_core::agents::engines::install::install_command("claude").as_deref()
    );
    let codex_row = provider_rows
        .iter()
        .find(|entry| entry["id"] == "codex")
        .unwrap();
    assert!(codex_row.get("install_command").is_none());

    let engines = service.json("/api/engines").await;
    let engine_rows = engines.as_array().unwrap();
    let claude_status = engine_rows
        .iter()
        .find(|entry| entry["id"] == "claude")
        .unwrap();
    assert_eq!(claude_status["installed"], false);
    assert_eq!(
        claude_status["install_command"].as_str(),
        orbyn_core::agents::engines::install::install_command("claude").as_deref()
    );
    let codex_status = engine_rows
        .iter()
        .find(|entry| entry["id"] == "codex")
        .unwrap();
    assert_eq!(codex_status["installed"], true);
    assert!(codex_status.get("install_command").is_none());

    let claude_installs = service.json("/api/engines/claude/installs").await;
    assert_eq!(claude_installs["vendor_page"]["domain"], "code.claude.com");
    assert_eq!(
        claude_installs["install_command"].as_str(),
        orbyn_core::agents::engines::install::install_command("claude").as_deref()
    );

    let is_installed = |id: &str| {
        engine_rows
            .iter()
            .any(|entry| entry["id"] == id && entry["installed"] == true)
    };

    for id in ["antigravity", "kiro", "fx", "opencode"] {
        let expected = (!is_installed(id))
            .then(|| orbyn_core::agents::engines::install::install_command(id))
            .flatten();
        assert_eq!(
            providers["install_commands"][id].as_str(),
            expected.as_deref(),
            "{id}: {providers}"
        );
    }
    assert!(
        providers["install_commands"].get("codex").is_none(),
        "installed codex must not appear in install_commands: {providers}"
    );

    for (id, expected_domain) in [
        ("opencode", "opencode.ai"),
        ("antigravity", "antigravity.google"),
    ] {
        let installs = service.json(&format!("/api/engines/{id}/installs")).await;
        if is_installed(id) {
            assert!(installs.get("vendor_page").is_none(), "{id}: {installs}");
            assert!(
                installs.get("install_command").is_none(),
                "{id}: {installs}"
            );
        } else {
            assert_eq!(
                installs["vendor_page"]["domain"], expected_domain,
                "{id}: {installs}"
            );
            assert_eq!(
                installs["install_command"].as_str(),
                orbyn_core::agents::engines::install::install_command(id).as_deref(),
                "{id}: {installs}"
            );
        }
    }

    for unsupported in ["nobody", "grok", "muse"] {
        let (code, body) = service
            .send(&format!("/api/engines/{unsupported}/install"), json!({}))
            .await;
        assert_eq!(code, 422, "{unsupported}: {body}");
        assert_eq!(body["code"], "update_unavailable", "{unsupported}: {body}");
    }

    service.stop().await;
}
