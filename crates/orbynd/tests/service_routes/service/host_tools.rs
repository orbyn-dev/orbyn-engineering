//! Profiles, folder browser, external AG-UI, git, terminal, updates and desktop actions.

use super::*;

#[tokio::test]
async fn profiles_keep_the_builtin_default_and_skills_show_the_revision() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let status = service.json("/api/skills").await;
    assert_eq!(status["digest"].as_str().unwrap().len(), 40);
    assert_eq!(status["skills"][0]["name"], "how");
    let (status, created) = service
        .send(
            "/api/skills/profiles",
            json!({ "id": "", "name": "Backend", "skills": ["how"] }),
        )
        .await;
    assert_eq!(status, 201);
    let profiles = service.json("/api/skills/profiles").await;
    assert_eq!(profiles[0]["id"], "default");
    assert_eq!(profiles.as_array().unwrap().len(), 2);
    let client = reqwest::Client::new();
    let refused = client
        .delete(format!("{}/api/skills/profiles/default", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);
    let deleted = client
        .delete(format!(
            "{}/api/skills/profiles/{}",
            service.url,
            created["id"].as_str().unwrap()
        ))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 204);
}

#[tokio::test]
async fn folder_browser_lists_directories_only() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    std::fs::create_dir_all(dir.path().join("root/repo/.git")).unwrap();
    std::fs::create_dir_all(dir.path().join("root/plain")).unwrap();
    std::fs::write(dir.path().join("root/file.txt"), "x").unwrap();
    let path = dir.path().join("root");
    let listing = service
        .get("/api/fs/browse")
        .query(&[("path", path.to_str().unwrap())])
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let names: Vec<_> = listing["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["name"].as_str().unwrap(),
                entry["is_git"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(names, [("plain", false), ("repo", true)]);
    assert_eq!(listing["parent"], dir.path().to_str().unwrap());
}

/// A hidden folder, a system folder and a junction say nothing a person picks as a project,
/// and Windows marks the loop-prone aliases in a profile exactly this way. `attrib` and
/// `mklink` are used because a junction, unlike a symlink, needs no administrator.
#[cfg(windows)]
#[tokio::test]
async fn folder_browser_skips_windows_hidden_system_and_junction_folders() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let root = dir.path().join("root");
    for folder in ["plain", "hidden", "system", "target"] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
    }
    for (attribute, folder) in [("+h", "hidden"), ("+s", "system")] {
        let output = std::process::Command::new("attrib")
            .arg(attribute)
            .arg(root.join(folder))
            .output()
            .unwrap();
        assert!(output.status.success(), "attrib {attribute} {folder}");
    }
    let junction = root.join("junction");
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(root.join("target"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "mklink /J: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let listing = service
        .get("/api/fs/browse")
        .query(&[("path", root.to_str().unwrap())])
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let names: Vec<_> = listing["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["plain", "target"]);
}

#[tokio::test]
async fn external_agui_projects_a_pause_and_resumes_the_same_process() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    let input = json!({
        "threadId": thread, "runId": "external-1",
        "messages": [{ "id": "m", "role": "user", "content": "[approve]" }],
    });
    let (frames, _) = agui_stream(&service, &thread, input).await;
    let first = frames.first().unwrap();
    assert_eq!(first["type"], "RUN_STARTED");
    assert_eq!(first["runId"], "external-1");
    let last = frames.last().unwrap();
    assert_eq!(last["type"], "RUN_FINISHED");
    assert_eq!(last["outcome"]["type"], "interrupt");
    let interrupt = &last["outcome"]["interrupts"][0];
    let interrupt_id = interrupt["id"].as_str().unwrap().to_owned();
    assert_eq!(service.run_state(&thread).await, "awaiting_approval");

    // New input while paused is refused by the interrupt contract.
    let blocked = json!({
        "threadId": thread, "runId": "external-x",
        "messages": [{ "id": "m", "role": "user", "content": "other" }],
    });
    let (frames, _) = agui_stream(&service, &thread, blocked).await;
    assert_eq!(frames.last().unwrap()["type"], "RUN_ERROR");

    let resume = json!({
        "threadId": thread, "runId": "external-2", "messages": [],
        "resume": [{ "interruptId": interrupt_id, "status": "resolved",
                     "payload": { "approved": true } }],
    });
    let (frames, _) = agui_stream(&service, &thread, resume.clone()).await;
    assert_eq!(frames.first().unwrap()["runId"], "external-2");
    let last = frames.last().unwrap();
    assert_eq!(last["type"], "RUN_FINISHED");
    assert_eq!(last["outcome"]["type"], "success");
    assert_eq!(last["runId"], "external-2");
    let text: String = frames
        .iter()
        .filter(|frame| frame["type"] == "TEXT_MESSAGE_CONTENT")
        .filter_map(|frame| frame["delta"].as_str())
        .collect();
    assert_eq!(text, "decision accept");
    assert_eq!(service.finished(&thread).await, "completed");

    // Replaying the same resume is harmless.
    let (frames, _) = agui_stream(&service, &thread, resume).await;
    assert_eq!(frames.last().unwrap()["type"], "RUN_FINISHED");
}

#[tokio::test]
async fn external_agui_rejects_a_mismatched_thread() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let (status, _) = service
        .send(
            &format!("/agui/threads/{thread}"),
            json!({ "threadId": "other", "runId": "r", "messages": [] }),
        )
        .await;
    assert_eq!(status, 400);
}

async fn agui_stream(service: &Service, thread: &str, input: Value) -> (Vec<Value>, u16) {
    let response = service
        .post(&format!("/agui/threads/{thread}"))
        .header("Accept", "text/event-stream")
        .json(&input)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let mut body = response.bytes_stream();
    let mut parser = orbyn_core::agents::sse::SseParser::default();
    let mut frames = Vec::new();
    use futures_util::StreamExt;
    loop {
        let chunk = tokio::time::timeout(Duration::from_secs(15), body.next())
            .await
            .expect("stream stalled");
        let Some(chunk) = chunk else { break };
        for frame in parser
            .push(&chunk.unwrap())
            .expect("test SSE frames fit the cap")
        {
            frames.push(serde_json::from_str(&frame).unwrap());
        }
    }
    (frames, status)
}

#[tokio::test]
async fn remote_images_require_auth_and_refuse_local_destinations() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let client = reqwest::Client::new();
    let path = "/api/media/image?url=https%3A%2F%2F127.0.0.1%2Fsecret";
    let url = format!("{}{path}", service.url);
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    let refused = service.get(path).send().await.unwrap();
    assert_eq!(refused.status(), 502);
    assert_eq!(
        refused.json::<Value>().await.unwrap()["code"],
        "image_unavailable"
    );
    let query_url = format!("{url}&token={}", service.token);
    assert_eq!(client.get(&query_url).send().await.unwrap().status(), 502);
    assert_eq!(client.head(&query_url).send().await.unwrap().status(), 502);
    assert_eq!(client.post(&query_url).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .get(format!(
                "{}/api/media/image/extra?token={}",
                service.url, service.token
            ))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .get(&query_url)
            .header("Origin", "https://evil.example")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
}

#[tokio::test]
async fn git_worktree_and_diff_through_the_api() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.email", "t@example.com"]);
    git(&["config", "user.name", "T"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    let project = service.project(&repo, true).await;
    let (status, thread) = service
        .send(
            "/api/threads",
            json!({ "project_id": project, "engine": "codex", "model": null, "title": "T",
                    "worktree": "feature-x", "skill_profile": null }),
        )
        .await;
    assert_eq!(status, 201, "{thread}");
    let path = dir.path().join("repo-wt").join("feature-x");
    assert_eq!(thread["cwd"], path.to_str().unwrap());
    assert_eq!(thread["worktree"]["branch"], "feat/feature-x");
    std::fs::write(path.join("b.txt"), "new\n").unwrap();
    let diff = service
        .json(&format!(
            "/api/threads/{}/diff",
            thread["id"].as_str().unwrap()
        ))
        .await;
    assert_eq!(diff[0]["path"], "b.txt");
    assert_eq!(diff[0]["status"], "added");
    assert!(repo.join(".git").exists());
    assert!(!repo.join("b.txt").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn terminal_websocket_echoes_and_resizes() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::Message;

    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let url = format!(
        "{}/ws/terminal/{thread}?token={}",
        service.url.replacen("http", "ws", 1),
        service.token
    );
    let (mut socket, _) = connect_async(url).await.unwrap();
    socket
        .send(Message::text(r#"{"cols":100,"rows":30}"#))
        .await
        .unwrap();
    socket
        .send(Message::binary(b"echo orbyn-terminal-$((40+2))\r".to_vec()))
        .await
        .unwrap();
    let mut seen = String::new();
    let found = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(Ok(frame)) = socket.next().await {
            if let Message::Binary(bytes) = frame {
                seen.push_str(&String::from_utf8_lossy(&bytes));
                if seen.contains("orbyn-terminal-42") {
                    return true;
                }
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(found, "terminal output: {seen}");
    let audit = service.audit(&thread).await;
    assert!(audit.iter().any(|row| row["action"] == "terminal.open"));
}

#[tokio::test]
async fn terminal_needs_a_trusted_folder() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let folder = dir.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let project = service.project(&folder, false).await;
    let thread = service.thread(&project, "codex").await;
    let url = format!(
        "{}/ws/terminal/{thread}?token={}",
        service.url.replacen("http", "ws", 1),
        service.token
    );
    let refused = tokio_tungstenite::connect_async(url.clone()).await;
    match refused {
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
            assert_eq!(response.status(), 403, "{response:?}");
            let body: Value = serde_json::from_slice(response.body().as_deref().unwrap_or(b"null"))
                .expect("the refusal body is JSON");
            assert_eq!(body["code"], "folder_untrusted", "{body}");
        }
        other => panic!("expected an HTTP 403 refusal, got {other:?}"),
    }
    let (status, body) = service
        .send(&format!("/api/projects/{project}/trust"), json!({}))
        .await;
    assert_eq!(status, 200, "{body}");
    let (mut socket, response) = tokio_tungstenite::connect_async(url)
        .await
        .expect("a trusted folder opens the terminal socket");
    assert_eq!(response.status(), 101);
    let _ = socket.close(None).await;
}

#[tokio::test]
async fn computer_action_without_a_run_needs_an_allow_rule() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let (status, body) = service
        .send(
            &format!("/api/threads/{thread}/computer"),
            json!({ "action": "browser.navigate", "target": "https://example.com", "args": null }),
        )
        .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "policy_denied");
    let audit = service.audit(&thread).await;
    assert_eq!(audit[0]["action"], "action.deny");
    assert_eq!(audit[0]["target"], "https://example.com/");
}

#[tokio::test]
async fn update_without_provable_ownership_is_refused() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let (status, body) = service.send("/api/engines/codex/update", json!({})).await;
    assert_eq!(status, 422);
    assert_eq!(body["code"], "update_unavailable");
}

#[tokio::test]
async fn update_all_skips_an_engine_no_installer_owns() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let (status, body) = service.send("/api/engines/update-all", json!({})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!([]));
}

#[tokio::test]
async fn engine_update_progress_is_an_event_stream() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let response = service
        .get("/api/engines/update-events")
        .header("Accept", "text/event-stream")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
}

#[cfg(unix)]
#[tokio::test]
async fn desktop_action_passes_through_the_sidecar_envelope() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    let sidecar = dir.path().join("agent-desktop");
    let log = dir.path().join("sidecar-log");
    write(
        &sidecar,
        &format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\necho '{{\"version\":\"2.5\",\"ok\":true,\"command\":\"click\",\"data\":{{\"action\":\"click\"}}}}'\n",
            log.display()
        ),
    );
    std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (service, thread) = setup(
        &dir,
        Options {
            env: vec![(
                "ORBYN_AGENT_DESKTOP".into(),
                sidecar.to_string_lossy().into_owned(),
            )],
            ..Options::default()
        },
        "codex",
    )
    .await;
    let status = service.json("/api/computer").await;
    assert_eq!(status["desktop_control"], true);

    let action = json!({ "action": "desktop.click", "target": "@s1:e2", "args": null });
    let path = format!("/api/threads/{thread}/computer");
    let (code, _) = service.send(&path, action.clone()).await;
    assert_eq!(code, 403);
    assert!(!log.exists(), "a denied action must not reach the sidecar");

    let (code, _) = service
        .send(
            "/api/policy/rules",
            json!({ "effect": "allow", "kind": "computer", "pattern": "click *",
                    "engine": null, "note": null }),
        )
        .await;
    assert_eq!(code, 201);
    let (code, _) = service.send(&path, action.clone()).await;
    assert_eq!(code, 403);
    assert!(!log.exists(), "Computer Use Off must not reach the sidecar");
    let put = |sub: &str, body: Value| {
        let req = service
            .client
            .put(format!("{}{sub}", service.url))
            .bearer_auth(&service.token)
            .json(&body);
        async move { req.send().await.unwrap().status() }
    };
    assert_eq!(
        put(
            "/api/computer/config",
            json!({ "enabled": true, "mode": "controlled", "pointer_pause": true, "double_esc_abort": true }),
        )
        .await,
        200
    );
    assert_eq!(
        put(
            "/api/computer/grants",
            json!({ "app_id": "com.example.App", "bundle_or_aumid": "com.example.App", "display_name": "App", "decision": "always_allow" }),
        )
        .await,
        200
    );
    let consented = json!({ "action": "desktop.click", "target": "@s1:e2", "args": { "app_id": "com.example.App" } });
    let (code, result) = service.send(&path, consented).await;
    assert_eq!(code, 200, "{result}");
    assert_eq!(result["data"]["action"], "click");
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().trim(),
        "click @s1:e2"
    );
    let audit = service.audit(&thread).await;
    let actions: Vec<_> = audit
        .iter()
        .filter_map(|row| row["action"].as_str())
        .collect();
    assert_eq!(
        actions[..3],
        ["computer.result", "computer.act", "action.allow"]
    );
}

/// Drives a real browser: `support::browser_env` finds one, or says why the test skips.
#[tokio::test]
async fn real_browser_navigates_reads_clicks_and_captures() {
    let Some(env) = support::browser_env(&[("ORBYN_BROWSER_HEADLESS", "1")]) else {
        return;
    };
    let dir = TempDir::new();
    let ui = dir.path().join("ui");
    write(
        &ui.join("index.html"),
        "<!doctype html><title>t</title><button id=go>go</button><p>hello-browser</p><script src=/app.js></script>",
    );
    // An external file, because this service's CSP refuses inline handlers.
    write(
        &ui.join("app.js"),
        "document.getElementById('go').addEventListener('click', () => document.body.append('clicked-ok'));",
    );
    let (service, thread) = setup(
        &dir,
        Options {
            args: vec!["--ui-dir".into(), ui.to_string_lossy().into_owned()],
            env,
        },
        "codex",
    )
    .await;
    assert_eq!(service.json("/api/computer").await["browser_control"], true);
    service
        .send(
            "/api/policy/rules",
            json!({ "effect": "allow", "kind": "browser", "pattern": "*",
                    "engine": null, "note": null }),
        )
        .await;
    let path = format!("/api/threads/{thread}/computer");
    let act = |action: &'static str, target: String| {
        let (service, path) = (&service, path.clone());
        async move {
            let (code, body) = service
                .send(
                    &path,
                    json!({ "action": action, "target": target, "args": null }),
                )
                .await;
            assert_eq!(code, 200, "{action}: {body}");
            body
        }
    };
    let opened = act("browser.navigate", format!("{}/", service.url)).await;
    assert!(
        opened["data"]["url"]
            .as_str()
            .unwrap()
            .starts_with(&service.url)
    );
    let text = act("browser.text", String::new()).await;
    assert!(
        text["data"]["text"]
            .as_str()
            .unwrap()
            .contains("hello-browser")
    );
    assert!(text["target"].as_str().unwrap().starts_with(&service.url));
    act("browser.click", "#go".to_owned()).await;
    let after = act("browser.text", String::new()).await;
    assert!(
        after["data"]["text"]
            .as_str()
            .unwrap()
            .contains("clicked-ok")
    );
    let shot = act("browser.screenshot", String::new()).await;
    assert!(shot["data"]["data"].as_str().unwrap().len() > 100);
    service.stop().await;
}
