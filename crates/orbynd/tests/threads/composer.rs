//! Queue, steering, permission modes, attachments and slash commands through the
//! real service and the fake engine.

use crate::support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use support::{FAKE, Options, Service, TempDir, setup, text_of};

async fn queue(service: &Service, thread: &str) -> Vec<Value> {
    service
        .json(&format!("/api/threads/{thread}/queue"))
        .await
        .as_array()
        .unwrap()
        .clone()
}

async fn enqueue(service: &Service, thread: &str, prompt: &str) -> Value {
    let (code, body) = service
        .send(
            &format!("/api/threads/{thread}/queue"),
            json!({ "prompt": prompt }),
        )
        .await;
    assert_eq!(code, 201, "{body}");
    body
}

async fn until_running(service: &Service, thread: &str) {
    for _ in 0..2000 {
        if service.run_state(thread).await == "running" {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the run never started");
}

/// Waits until `count` runs have been admitted and the last one has ended.
async fn until_prompts(service: &Service, thread: &str, count: usize) {
    for _ in 0..2000 {
        let body = service.json(&format!("/api/threads/{thread}")).await;
        let audit = service.audit(thread).await;
        let admitted = audit
            .iter()
            .filter(|row| row["action"] == "run.admit")
            .count();
        if body["active_run"].is_null() && admitted >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("queued work never ran");
}

#[tokio::test]
async fn queue_runs_in_order_after_the_active_run_and_idle_starts_at_once() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[hang]").await;
    until_running(&service, &thread).await;
    enqueue(&service, &thread, "first").await;
    enqueue(&service, &thread, "second").await;
    assert_eq!(queue(&service, &thread).await.len(), 2);

    // A queued message waits for a turn that finishes on its own.
    let (code, _) = service
        .send(
            &format!("/api/threads/{thread}/steer"),
            json!({ "prompt": "finish" }),
        )
        .await;
    assert_eq!(code, 202);
    until_prompts(&service, &thread, 3).await;
    assert!(queue(&service, &thread).await.is_empty());
    let events = service
        .events_until(&thread, None, |event| event["event"]["delta"] == "second")
        .await;
    let prompts: Vec<&str> = events
        .iter()
        .filter(|event| {
            event["event"]["messageId"]
                .as_str()
                .is_some_and(|id| id.ends_with(":prompt"))
                && event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
        })
        .filter_map(|event| event["event"]["delta"].as_str())
        .collect();
    assert_eq!(prompts, ["[hang]", "finish", "first", "second"]);
}

#[tokio::test]
async fn a_stop_holds_the_queue_until_resume() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let run = service.admit(&thread, "[hang]").await;
    enqueue(&service, &thread, "later").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    service
        .send(&format!("/api/runs/{run}/cancel"), json!({}))
        .await;
    assert_eq!(service.finished(&thread).await, "cancelled");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let held = queue(&service, &thread).await;
    assert_eq!(held[0]["held"], true);
    assert!(service.json(&format!("/api/threads/{thread}")).await["active_run"].is_null());

    // New messages join a held queue instead of jumping past it.
    let added = enqueue(&service, &thread, "newer").await;
    assert_eq!(added["held"], true);

    let (code, _) = service
        .send(&format!("/api/threads/{thread}/queue/resume"), json!({}))
        .await;
    assert_eq!(code, 202);
    until_prompts(&service, &thread, 3).await;
    assert!(queue(&service, &thread).await.is_empty());
}

#[tokio::test]
async fn a_crash_holds_the_queue_across_restart() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let (mut service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[hang]").await;
    let started = async {
        while !queue(&service, &thread).await.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), started)
        .await
        .unwrap();
    enqueue(&service, &thread, "kept").await;
    service.kill();
    let reopened = Service::start(&data, Options::default());
    let held = queue(&reopened, &thread).await;
    // A prompt the crash caught before its run started is held along with it.
    let kept = held.iter().find(|row| row["prompt"] == "kept").unwrap();
    assert_eq!(kept["held"], true);
}

#[tokio::test]
async fn an_interrupted_thread_continues_after_a_restart() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let (mut service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[hang]").await;
    until_running(&service, &thread).await;
    service.kill();
    let reopened = Service::start(&data, Options::default());
    let sent = async {
        loop {
            let body = reopened
                .json(&format!("/api/threads/{thread}/messages?limit=100"))
                .await;
            if body.to_string().contains("Continue where you left off.") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), sent)
        .await
        .unwrap();
    assert_eq!(reopened.finished(&thread).await, "completed");
}

#[tokio::test]
async fn send_now_stops_the_turn_and_goes_first_edit_and_remove_work() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[hang]").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let waiting = enqueue(&service, &thread, "waiting").await;
    let edited = enqueue(&service, &thread, "tpyo").await;
    let dropped = enqueue(&service, &thread, "dropped").await;

    let edit = service
        .client
        .patch(format!(
            "{}/api/queue/{}",
            service.url,
            edited["id"].as_str().unwrap()
        ))
        .bearer_auth(&service.token)
        .json(&json!({ "prompt": "typo fixed" }))
        .send()
        .await
        .unwrap();
    assert_eq!(edit.status(), 200);
    let remove = service
        .client
        .delete(format!(
            "{}/api/queue/{}",
            service.url,
            dropped["id"].as_str().unwrap()
        ))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(remove.status(), 204);

    let (code, _) = service
        .send(
            &format!("/api/queue/{}/send-now", edited["id"].as_str().unwrap()),
            json!({}),
        )
        .await;
    assert_eq!(code, 202);
    let events = service
        .events_until(&thread, None, |event| {
            event["event"]["delta"] == "typo fixed"
        })
        .await;
    assert!(!events.is_empty());
    assert_eq!(queue(&service, &thread).await[0]["id"], waiting["id"]);
    assert_eq!(
        queue(&service, &thread).await[0]["held"],
        true,
        "the stop held the rest"
    );
}

#[tokio::test]
async fn steering_reaches_claude_and_is_refused_when_idle_or_unsupported() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "claude").await;
    let (code, _) = service
        .send(
            &format!("/api/threads/{thread}/steer"),
            json!({ "prompt": "x" }),
        )
        .await;
    assert_eq!(code, 400);
    service.admit(&thread, "[hang]").await;
    until_running(&service, &thread).await;
    let (code, body) = service
        .send(
            &format!("/api/threads/{thread}/steer"),
            json!({ "prompt": "go left" }),
        )
        .await;
    assert_eq!(code, 202);
    assert_eq!(body["state"], "delivered");
    assert_eq!(service.finished(&thread).await, "completed");
    assert_eq!(
        text_of(&service.all_events(&thread).await),
        "steered: go left"
    );
}

/// Waits until the engine's turn ended with a sub-agent running, which holds the
/// run open: a steer then has nowhere to go but the queue.
async fn codex_held(service: &Service, thread: &str) {
    service
        .events_until(thread, None, |event| {
            event["event"]["name"] == "engine.warning"
        })
        .await;
    let body = service.json(&format!("/api/threads/{thread}")).await;
    assert!(!body["active_run"].is_null(), "the run ended: {body}");
}

#[tokio::test]
async fn a_delivered_steer_is_marked_with_the_client_message_id() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "claude").await;
    service.admit(&thread, "[hang]").await;
    until_running(&service, &thread).await;
    let (code, body) = service
        .send(
            &format!("/api/threads/{thread}/steer"),
            json!({ "message_id": "client-delivered-1", "prompt": "go left" }),
        )
        .await;
    assert_eq!(code, 202, "{body}");
    assert_eq!(body["message_id"], "client-delivered-1");
    assert_eq!(body["state"], "delivered");
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    let marked: Vec<&Value> = events
        .iter()
        .filter(|event| event["event"]["name"] == "steer.state")
        .collect();
    assert_eq!(marked.len(), 1, "{events:?}");
    assert_eq!(
        marked[0]["event"]["value"],
        json!({ "message_id": "client-delivered-1", "state": "delivered" })
    );
}

#[tokio::test]
async fn a_queued_steer_returns_its_queue_row_and_is_marked_queued() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let (code, engine) = service
        .send(
            "/api/engines/custom",
            json!({ "id": "custom", "name": "Custom", "tier": "acp", "target": FAKE, "args": ["acp"] }),
        )
        .await;
    assert_eq!(code, 201, "{engine}");
    let projects = service.json("/api/projects").await;
    let project = projects.as_array().unwrap()[0]["id"].as_str().unwrap();
    let thread = service.thread(project, "custom").await;
    service.admit(&thread, "[hang]").await;
    until_running(&service, &thread).await;

    let (code, body) = service
        .send(
            &format!("/api/threads/{thread}/steer"),
            json!({ "message_id": "client-queued-1", "prompt": "wait your turn" }),
        )
        .await;
    assert_eq!(code, 202, "{body}");
    assert_eq!(body["message_id"], "client-queued-1");
    assert_eq!(body["state"], "queued");
    let queued_id = body["queued_message_id"]
        .as_str()
        .unwrap_or_else(|| panic!("no queue row id: {body}"));
    let rows = queue(&service, &thread).await;
    assert!(
        rows.iter()
            .any(|row| row["id"] == queued_id && row["prompt"] == "wait your turn"),
        "{rows:?}"
    );
    let events = service
        .events_until(&thread, None, |event| {
            event["event"]["name"] == "steer.state"
        })
        .await;
    assert_eq!(
        events.last().unwrap()["event"]["value"],
        json!({ "message_id": "client-queued-1", "state": "queued" })
    );
}

#[tokio::test]
async fn a_refused_steer_logs_a_typed_failure_with_the_client_message_id() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "go [bg-agent-hang]").await;
    codex_held(&service, &thread).await;
    let (code, body) = service
        .send(
            &format!("/api/threads/{thread}/steer"),
            json!({ "message_id": "client-refused-1", "prompt": "next please" }),
        )
        .await;
    assert_eq!(code, 202, "{body}");
    let events = service
        .events_until(&thread, None, |event| {
            event["event"]["name"] == "steer.state" && event["event"]["value"]["state"] == "failed"
        })
        .await;
    let failed = events
        .iter()
        .find(|event| event["event"]["name"] == "steer.failed")
        .unwrap_or_else(|| panic!("no steer.failed event: {events:?}"));
    assert_eq!(
        failed["event"]["value"],
        json!({ "message_id": "client-refused-1", "prompt": "next please" })
    );
    // `failed` always wins over `delivered` for a message: a client reads the last mark.
    let marked: Vec<&Value> = events
        .iter()
        .filter(|event| event["event"]["name"] == "steer.state")
        .map(|event| &event["event"]["value"])
        .collect();
    assert_eq!(
        marked,
        [
            &json!({ "message_id": "client-refused-1", "state": "delivered" }),
            &json!({ "message_id": "client-refused-1", "state": "failed" }),
        ],
        "{events:?}"
    );
}

#[tokio::test]
async fn a_client_message_id_round_trips_from_the_route_to_the_logged_message() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "claude").await;
    service.admit(&thread, "[hang]").await;
    until_running(&service, &thread).await;
    let (code, body) = service
        .send(
            &format!("/api/threads/{thread}/steer"),
            json!({ "message_id": "round-trip-7", "prompt": "carry me" }),
        )
        .await;
    assert_eq!(code, 202, "{body}");
    let messages = service
        .json(&format!("/api/threads/{thread}/messages?limit=100"))
        .await;
    let logged = messages
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["message_id"] == "round-trip-7")
        .unwrap_or_else(|| panic!("the logged message did not keep the client id: {messages}"));
    assert_eq!(logged["text"], "carry me");
    assert_eq!(logged["role"], "user");
}

#[tokio::test]
async fn oversize_prompts_are_refused_everywhere() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let long = "x".repeat(120_001);
    for path in [
        format!("/api/threads/{thread}/runs"),
        format!("/api/threads/{thread}/queue"),
    ] {
        let (code, body) = service.send(&path, json!({ "prompt": long })).await;
        assert_eq!(code, 400, "{path}");
        assert_eq!(body["code"], "invalid_input");
    }
    assert!(service.json(&format!("/api/threads/{thread}")).await["active_run"].is_null());
}

#[tokio::test]
async fn permission_modes_answer_in_the_gate_and_stop_at_the_write_scope() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let (code, body) = service
        .patch(&thread, json!({ "permission_mode": "auto" }))
        .await;
    assert_eq!(code, 200);
    assert_eq!(body["lifecycle"]["permission_mode"], "auto");
    service.admit(&thread, "[approve]").await;
    assert_eq!(service.finished(&thread).await, "completed");
    assert_eq!(
        text_of(&service.all_events(&thread).await),
        "decision accept"
    );
    assert!(
        service
            .audit(&thread)
            .await
            .iter()
            .any(|row| row["source"] == "permission_mode")
    );
    assert!(
        service
            .json("/api/approvals?state=pending")
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_run_never_starts_in_plan_mode() {
    let dir = TempDir::new();
    let file = dir.path().join("launches");
    let options = || Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            file.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options(), "claude").await;
    service.admit(&thread, "do it").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let project = service.json("/api/projects").await;
    let id = project
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["trusted"] == true)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let codex = service.thread(&id, "codex").await;
    service.admit(&codex, "do it").await;
    assert_eq!(service.finished(&codex).await, "completed");
    let log = std::fs::read_to_string(&file).unwrap();
    assert!(log.contains(r#""--permission-mode","default""#), "{log}");
    assert!(!log.contains(r#""--permission-mode","plan""#), "{log}");
    assert!(
        !log.contains(r#"\"sandboxPolicy\":{\"type\":\"readOnly\"}"#),
        "{log}"
    );
}

#[tokio::test]
async fn compact_and_goal_use_the_engines_own_commands() {
    let dir = TempDir::new();
    let file = dir.path().join("launches");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            file.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "codex").await;
    let commands = service
        .json(&format!("/api/threads/{thread}/commands"))
        .await;
    assert_eq!(commands[0]["name"], "compact");
    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "completed");
    service.admit(&thread, "/compact").await;
    assert_eq!(service.finished(&thread).await, "completed");
    service.admit(&thread, "/goal tests pass").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let log = std::fs::read_to_string(&file).unwrap();
    assert!(log.contains("codex-compact"));
    assert!(log.contains(r#"\"objective\":\"tests pass\""#), "{log}");
}

#[tokio::test]
async fn claude_gets_slash_commands_bare() {
    let dir = TempDir::new();
    let file = dir.path().join("launches");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            file.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "claude").await;
    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "completed");
    service.admit(&thread, "/compact").await;
    service.finished(&thread).await;
    let log = std::fs::read_to_string(&file).unwrap();
    assert!(log.contains(r#""args":["/compact"]"#), "{log}");
}

#[tokio::test]
async fn compact_rejects_empty_history_and_attachments() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;

    let (code, body) = service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "/compact" }),
        )
        .await;
    assert_eq!(code, 400, "{body}");
    assert_eq!(body["code"], "invalid_input", "{body}");
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|message| message.contains("Start a conversation")),
        "{body}"
    );

    let (upload_code, attachment) =
        upload(&service, &thread, "note.txt", "text/plain", b"hi".to_vec()).await;
    assert_eq!(upload_code, 201, "{attachment}");
    let attachment_id = attachment["id"].as_str().unwrap();

    let (code, body) = service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "/compact", "attachment_ids": [attachment_id] }),
        )
        .await;
    assert_eq!(code, 400, "{body}");
    assert_eq!(body["code"], "invalid_input", "{body}");

    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "completed");

    let (code, body) = service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "/compact", "attachment_ids": [attachment_id] }),
        )
        .await;
    assert_eq!(code, 400, "{body}");
    assert_eq!(body["code"], "invalid_input", "{body}");
}

fn write_skill(root: &Path, name: &str, description: &str) {
    let folder = root.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\n"),
    )
    .unwrap();
}

/// The CLI loads its own skills; the composer offers their names without a run.
#[tokio::test]
async fn claude_skills_come_from_config_the_checkout_and_enabled_plugins() {
    let dir = TempDir::new();
    let config = dir.path().join("claude");
    let options = Options {
        env: vec![(
            "CLAUDE_CONFIG_DIR".into(),
            config.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "claude").await;

    write_skill(
        &config.join("skills"),
        "config-skill",
        "From the config dir",
    );

    let body = service.json(&format!("/api/threads/{thread}")).await;
    let folder = PathBuf::from(body["cwd"].as_str().unwrap());
    write_skill(
        &folder.join(".claude/skills"),
        "project-skill",
        "From the checkout",
    );

    let plugin = config.join("plugins/cache/demo/1.0.0");
    write_skill(&plugin.join("skills"), "plugin-skill", "From a plugin");
    std::fs::create_dir_all(plugin.join(".claude-plugin")).unwrap();
    std::fs::write(
        plugin.join(".claude-plugin/plugin.json"),
        r#"{"name":"demo"}"#,
    )
    .unwrap();
    std::fs::write(
        config.join("plugins/installed_plugins.json"),
        json!({ "plugins": { "demo@market": [
            { "scope": "user", "installPath": plugin.to_string_lossy() }
        ] } })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        config.join("settings.json"),
        r#"{"enabledPlugins":{"demo@market":true}}"#,
    )
    .unwrap();

    let mentions = service
        .json(&format!("/api/threads/{thread}/mentions?q=skill"))
        .await;
    let names: Vec<&str> = mentions["skills"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        names,
        ["config-skill", "demo:plugin-skill", "project-skill"],
        "{mentions}"
    );

    let commands = service
        .json(&format!("/api/threads/{thread}/commands?skills=true"))
        .await;
    let skills: Vec<(&str, &str)> = commands
        .as_array()
        .unwrap()
        .iter()
        .filter(|command| command["source"] == "skill")
        .map(|command| {
            (
                command["name"].as_str().unwrap(),
                command["description"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        skills,
        [
            ("how", "Library skill"),
            ("config-skill", "From the config dir"),
            ("demo:plugin-skill", "From a plugin"),
            ("project-skill", "From the checkout"),
        ],
        "{commands}"
    );
}

/// Skills Claude itself hides stay out of the menu through the real service, and another engine's thread never sees them.
#[tokio::test]
async fn hidden_claude_skills_stay_out_and_other_engines_see_none() {
    let dir = TempDir::new();
    let config = dir.path().join("claude");
    let env = || {
        vec![(
            "CLAUDE_CONFIG_DIR".into(),
            config.to_string_lossy().into_owned(),
        )]
    };
    let options = Options {
        env: env(),
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "claude").await;

    for name in ["off", "kept", "seen"] {
        write_skill(&config.join("skills"), name, name);
    }
    let hidden = config.join("skills/hidden");
    std::fs::create_dir_all(&hidden).unwrap();
    std::fs::write(
        hidden.join("SKILL.md"),
        "---\nname: hidden\nuser-invocable: false\n---\n",
    )
    .unwrap();
    let plugin = config.join("plugins/cache/demo/1.0.0");
    write_skill(&plugin.join("skills"), "disabled", "no");
    std::fs::create_dir_all(plugin.join(".claude-plugin")).unwrap();
    std::fs::write(
        plugin.join(".claude-plugin/plugin.json"),
        r#"{"name":"demo"}"#,
    )
    .unwrap();
    std::fs::write(
        config.join("plugins/installed_plugins.json"),
        json!({ "plugins": { "demo@market": [
            { "scope": "user", "installPath": plugin.to_string_lossy() }
        ] } })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        config.join("settings.json"),
        r#"{"enabledPlugins":{"demo@market":false},"skillOverrides":{"off":"off","kept":"user-invocable-only"}}"#,
    )
    .unwrap();

    let mentions = service
        .json(&format!("/api/threads/{thread}/mentions?q=e"))
        .await;
    let names: Vec<&str> = mentions["skills"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        names.contains(&"kept") && names.contains(&"seen"),
        "{mentions}"
    );
    for gone in ["off", "hidden", "demo:disabled"] {
        assert!(!names.contains(&gone), "{gone} in {mentions}");
    }

    let other = TempDir::new();
    let options = Options {
        env: vec![(
            "CLAUDE_CONFIG_DIR".into(),
            config.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, thread) = setup(&other, options, "codex").await;
    let mentions = service
        .json(&format!("/api/threads/{thread}/mentions?q=seen"))
        .await;
    assert!(
        !mentions["skills"].to_string().contains("seen"),
        "{mentions}"
    );
}

async fn upload(
    service: &Service,
    thread: &str,
    name: &str,
    mime: &str,
    bytes: Vec<u8>,
) -> (u16, Value) {
    let response = service
        .post(&format!("/api/threads/{thread}/attachments"))
        .query(&[("name", name)])
        .header("Content-Type", mime)
        .body(bytes)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn attachments_stay_out_of_the_target_reach_the_prompt_and_die_with_the_thread() {
    let dir = TempDir::new();
    let file = dir.path().join("launches");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            file.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "codex").await;
    let (code, attachment) = upload(
        &service,
        &thread,
        "../../evil.txt",
        "text/plain",
        b"hi".to_vec(),
    )
    .await;
    assert_eq!(code, 201, "{attachment}");
    assert_eq!(attachment["name"], "evil.txt");
    let (code, _) = upload(
        &service,
        &thread,
        "big.png",
        "image/png",
        vec![0; 10 * 1024 * 1024 + 1],
    )
    .await;
    assert_eq!(code, 400);

    let (code, body) = service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "read it", "attachment_ids": ["missing"] }),
        )
        .await;
    assert_eq!(code, 400, "{body}");
    assert!(service.json(&format!("/api/threads/{thread}")).await["active_run"].is_null());

    let id = attachment["id"].as_str().unwrap();
    let (code, _) = service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "read it", "attachment_ids": [id] }),
        )
        .await;
    assert_eq!(code, 202);
    service.finished(&thread).await;
    let log = std::fs::read_to_string(&file).unwrap();
    assert!(log.contains("Attached files"), "{log}");
    assert!(!dir.path().join("library/repo/project/evil.txt").exists());

    let response = service
        .client
        .get(format!("{}/api/attachments/{id}/content", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/plain");
    assert_eq!(response.bytes().await.unwrap().as_ref(), b"hi");
    let response = service
        .client
        .get(format!("{}/api/attachments/missing/content", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);

    let stored = dir.path().join("data/attachments");
    assert_eq!(std::fs::read_dir(&stored).unwrap().count(), 1);
    let response = service
        .client
        .delete(format!("{}/api/threads/{thread}", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 204);
    assert_eq!(std::fs::read_dir(&stored).unwrap().count(), 0);
}

#[tokio::test]
async fn mentions_cover_profile_skills_and_unignored_files() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let checkout = dir.path().join("library/repo/project");
    std::fs::write(checkout.join("how-to.md"), "x").unwrap();
    std::fs::write(checkout.join(".gitignore"), "secret.md\n").unwrap();
    std::fs::write(checkout.join("secret.md"), "x").unwrap();
    let found = service
        .json(&format!("/api/threads/{thread}/mentions?q=ho"))
        .await;
    assert_eq!(found["skills"], json!(["how"]));
    assert_eq!(found["files"], json!(["how-to.md"]));
    let none = service
        .json(&format!("/api/threads/{thread}/mentions?q=secret"))
        .await;
    assert!(none["files"].as_array().unwrap().is_empty());
}
