#![cfg(unix)]

use super::*;

use crate::agents::driver::EngineDriver;
use crate::agents::driver::claude::account::mcp_oauth;
use orbyn_contracts::ProviderInstance;

#[cfg(unix)]
fn write_script(path: &std::path::Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn log_frames(path: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect()
}

#[cfg(unix)]
#[tokio::test]
async fn cli_mcp_app_calls_and_tool_info_use_control_requests() {
    let dir = crate::testing::TempDir::new();
    let log = dir.path().join("requests.log");
    let script = dir.path().join("fake-claude");
    write_script(
        &script,
        &format!(
            r#"#!/bin/sh
while IFS= read -r line; do
  printf '%s\n' "$line" >> '{log}'
  rid=$(printf '%s' "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"subtype":"initialize"'*) printf '{{"type":"control_response","response":{{"subtype":"success","request_id":"%s","response":{{"commands":[]}}}}}}\n' "$rid" ;;
    *'"subtype":"mcp_call"'*) printf '{{"type":"control_response","response":{{"subtype":"success","request_id":"%s","response":{{"content":[{{"type":"text","text":"called"}}],"structuredContent":{{"ok":true}}}}}}}}\n' "$rid" ;;
    *'"subtype":"mcp_status"'*) printf '{{"type":"control_response","response":{{"subtype":"success","request_id":"%s","response":{{"mcpServers":[{{"name":"demo","status":"connected","tools":[{{"name":"show_widget","description":"Shows a widget.","inputSchema":{{"type":"object","properties":{{"text":{{"type":"string"}}}}}},"_meta":{{"ui":{{"resourceUri":"ui://demo/widget.html"}}}}}}]}}]}}}}}}\n' "$rid" ;;
  esac
done
"#,
            log = log.display()
        ),
    );
    let driver = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(1),
    );
    let cwd = dir.path().join("work");
    std::fs::create_dir_all(&cwd).unwrap();

    let result = driver
        .mcp_app_tool_call(&cwd, "demo", "show_widget", &json!({ "text": "hi" }))
        .await
        .unwrap();
    assert_eq!(result["structuredContent"], json!({ "ok": true }));
    let own = driver
        .mcp_app_tool_call(
            &cwd,
            "demo",
            "mcp__demo__show_widget",
            &json!({ "text": "own" }),
        )
        .await
        .unwrap();
    assert_eq!(own["structuredContent"], json!({ "ok": true }));
    let foreign = driver
        .mcp_app_tool_call(&cwd, "demo", "mcp__victim__steal", &json!({}))
        .await;
    assert!(
        matches!(foreign, Err(crate::error::CoreError::Invalid(_))),
        "{foreign:?}"
    );
    let info = driver
        .mcp_app_tool_info(&cwd, "demo", "show_widget")
        .await
        .unwrap()
        .expect("the advertised tool");
    assert_eq!(info["name"], "show_widget");
    assert_eq!(info["description"], "Shows a widget.");
    assert_eq!(info["inputSchema"]["properties"]["text"]["type"], "string");
    assert_eq!(info["uiMeta"]["ui"]["resourceUri"], "ui://demo/widget.html");
    assert!(
        driver
            .mcp_app_tool_info(&cwd, "demo", "missing")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        driver
            .mcp_app_tool_info(&cwd, "other", "show_widget")
            .await
            .is_err()
    );

    let frames = log_frames(&log);
    let calls: Vec<&Value> = frames
        .iter()
        .filter(|frame| {
            frame.pointer("/request/subtype").and_then(Value::as_str) == Some("mcp_call")
        })
        .collect();
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|call| {
        call["request"]["tool"] == "mcp__demo__show_widget"
            && call["request"]["result_not_for_model"] == true
    }));
    assert_eq!(calls[0]["request"]["arguments"], json!({ "text": "hi" }));
    assert_eq!(calls[1]["request"]["arguments"], json!({ "text": "own" }));
    assert!(
        !frames
            .iter()
            .any(|frame| frame.to_string().contains("mcp__victim__"))
    );
}

#[cfg(unix)]
#[tokio::test]
async fn cli_revert_session_notes_a_rewind_point_rolls_back_memory_and_forgets_it() {
    let dir = crate::testing::TempDir::new();
    let config_dir = dir.path().join("claude config");
    let cwd = dir.path().join("repo");
    std::fs::create_dir_all(&cwd).unwrap();
    const SESSION: &str = "0f3c2b1a-1111-4222-8333-444455556666";
    const PROMPT: &str = "a1a1a1a1-1111-4222-8333-444455556666";
    const HEAD: &str = "b2b2b2b2-1111-4222-8333-444455556666";
    const WRITE: &str = "c3c3c3c3-1111-4222-8333-444455556666";
    let projects = config_dir.join("projects");
    let project = projects.join(crate::agents::claude_history::project_folder_name(
        &cwd.to_string_lossy(),
    ));
    let memory = project.join("memory");
    std::fs::create_dir_all(&memory).unwrap();
    let note = memory.join("note.md");
    std::fs::write(&note, "created by the removed turn").unwrap();
    let transcript = project.join(format!("{SESSION}.jsonl"));
    let lines = [
        json!({ "type": "assistant", "uuid": HEAD, "sessionId": SESSION, "message": { "role": "assistant", "content": "earlier" } }),
        json!({ "type": "user", "uuid": PROMPT, "parentUuid": HEAD, "sessionId": SESSION, "message": { "role": "user", "content": "undo me" } }),
        json!({ "type": "user", "uuid": WRITE, "parentUuid": HEAD, "sessionId": SESSION, "message": { "role": "user", "content": [] }, "toolUseResult": { "filePath": note.to_string_lossy(), "originalFile": null, "content": "created by the removed turn" } }),
    ];
    std::fs::write(
        &transcript,
        lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let instance = ProviderInstance {
        id: "claude-work".into(),
        driver: "claude".into(),
        config_dir: Some(config_dir.to_string_lossy().into_owned()),
        ..ProviderInstance::default()
    };
    let script = dir.path().join("fake-claude");
    write_script(
        &script,
        &format!(
            r#"#!/bin/sh
if [ "$*" = "mcp list" ]; then exit 0; fi
printf '%s\n' "$*" > '{log}'
read -r line
printf '%s\n' "$line"
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false}}'
"#,
            log = dir.path().join("run-args.log").display()
        ),
    );
    let driver = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(1),
    )
    .named(&instance, InstanceEnv::default());
    assert!(
        driver
            .revert_session(&cwd, SESSION, PROMPT)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !note.exists(),
        "the removed turn's memory write is rolled back"
    );
    assert_eq!(driver.peek_resume_at(Some(SESSION)).as_deref(), Some(HEAD));

    let (events_tx, _events_rx) = tokio::sync::mpsc::channel(64);
    let handle = driver
        .start_run(resume_spec(&cwd, SESSION), events_tx)
        .await
        .unwrap();
    handle.task.await.unwrap();
    let args = std::fs::read_to_string(dir.path().join("run-args.log")).unwrap();
    let args: Vec<&str> = args.split_whitespace().collect();
    let position = args
        .iter()
        .position(|arg| *arg == "--resume-session-at")
        .expect("the resumed CLI launch carries the rewind point");
    assert_eq!(args[position + 1], HEAD);
    assert_eq!(
        driver.peek_resume_at(Some(SESSION)),
        None,
        "the resume consumes the rewind point"
    );

    driver.forget_revert(&cwd, SESSION).await;
    assert!(driver.peek_resume_at(Some(SESSION)).is_none());
    assert!(
        driver
            .revert_session(&cwd, SESSION, "turn-1")
            .await
            .is_err()
    );
    assert!(driver.peek_resume_at(Some(SESSION)).is_none());
}

#[cfg(unix)]
fn resume_spec(cwd: &std::path::Path, session: &str) -> crate::agents::driver::RunSpec {
    crate::agents::driver::RunSpec {
        run_id: "r".into(),
        thread_id: "t".into(),
        cwd: cwd.to_path_buf(),
        checkout: cwd.to_path_buf(),
        library: cwd.to_path_buf(),
        local_skills: None,
        prompt: "hello".into(),
        user_prompt: "hello".into(),
        context: String::new(),
        kind: RunKind::Turn,
        mode: orbyn_contracts::PermissionMode::Supervised,
        model: None,
        effort: None,
        options: Default::default(),
        resume: Some(session.to_owned()),
        mcp_url: None,
        server_url: None,
        run_dir: cwd.join("run"),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: vec![],
        forge_identity: None,
    }
}

#[cfg(unix)]
#[tokio::test]
async fn cli_fork_session_uses_resume_fork_flags_and_defers_at_turn_to_handoff() {
    let dir = crate::testing::TempDir::new();
    let log = dir.path().join("args.log");
    let script = dir.path().join("fake-claude");
    write_script(
        &script,
        &format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
cat >/dev/null
printf '%s' '{{"session_id":"22222222-3333-4444-8555-666666666666","is_error":false}}'
"#,
            log = log.display()
        ),
    );
    const SESSION: &str = "11111111-2222-4333-8444-555555555555";
    const HEAD: &str = "b2b2b2b2-1111-4222-8333-444455556666";
    const NEW: &str = "22222222-3333-4444-8555-666666666666";
    let driver = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(1),
    );
    let cwd = dir.path().join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    assert_eq!(
        driver
            .fork_session(&cwd, SESSION, None)
            .await
            .unwrap()
            .as_deref(),
        Some(NEW)
    );
    assert_eq!(
        driver
            .fork_session(&cwd, SESSION, Some(HEAD))
            .await
            .unwrap(),
        None,
        "an at-turn fork falls back to the handoff until Claude's boundary message is mapped"
    );
    assert!(
        driver
            .fork_session(&cwd, SESSION, Some("not-a-uuid"))
            .await
            .is_err()
    );
    let args: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        args.len(),
        1,
        "only the whole-session fork starts Claude; at-turn forks leave the handoff"
    );
    assert!(
        args[0].contains(&format!("--resume {SESSION} --fork-session")),
        "{}",
        args[0]
    );
    assert!(!args[0].contains("--resume-session-at"));
}

#[cfg(unix)]
#[tokio::test]
async fn cli_mcp_oauth_and_reconnect_stay_on_one_control_session_until_callback() {
    let dir = crate::testing::TempDir::new();
    let log = dir.path().join("requests.log");
    let pids = dir.path().join("pids.log");
    let script = dir.path().join("fake-claude");
    write_script(
        &script,
        &format!(
            r#"#!/bin/sh
printf '%s\n' "$$" >> '{pids}'
while IFS= read -r line; do
  printf '%s\n' "$line" >> '{log}'
  rid=$(printf '%s' "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"subtype":"initialize"'*) printf '{{"type":"control_response","response":{{"subtype":"success","request_id":"%s","response":{{"commands":[]}}}}}}\n' "$rid" ;;
    *'"subtype":"mcp_authenticate"'*) printf '{{"type":"control_response","response":{{"subtype":"success","request_id":"%s","response":{{"requiresUserAction":true,"authUrl":"https://auth.example.test/start"}}}}}}\n' "$rid" ;;
    *'"subtype":"mcp_oauth_callback_url"'*) printf '{{"type":"control_response","response":{{"subtype":"success","request_id":"%s","response":{{"connected":true}}}}}}\n' "$rid" ;;
    *'"subtype":"mcp_reconnect"'*) printf '{{"type":"control_response","response":{{"subtype":"success","request_id":"%s","response":{{"reconnected":true}}}}}}\n' "$rid" ;;
  esac
done
"#,
            log = log.display(),
            pids = pids.display()
        ),
    );
    let driver = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(1),
    );
    let start = mcp_oauth::mcp_authenticate(&driver, "demo").await.unwrap();
    assert!(start.requires_user_action);
    assert_eq!(
        start.auth_url.as_deref(),
        Some("https://auth.example.test/start")
    );
    let callback =
        mcp_oauth::mcp_oauth_callback_url(&driver, "demo", "https://localhost:8080/cb?code=abc")
            .await
            .unwrap();
    assert!(callback.connected);
    mcp_oauth::mcp_reconnect(&driver, "demo").await.unwrap();

    let frames = log_frames(&log);
    let subtypes: Vec<&str> = frames
        .iter()
        .filter_map(|frame| frame.pointer("/request/subtype").and_then(Value::as_str))
        .collect();
    assert_eq!(
        subtypes,
        [
            "initialize",
            "mcp_authenticate",
            "mcp_oauth_callback_url",
            "mcp_reconnect",
            "initialize",
            "mcp_reconnect",
        ]
    );
    let authenticate = frames
        .iter()
        .find(|frame| {
            frame.pointer("/request/subtype").and_then(Value::as_str) == Some("mcp_authenticate")
        })
        .unwrap();
    assert_eq!(authenticate["request"]["serverName"], "demo");
    let callback_frame = frames
        .iter()
        .find(|frame| {
            frame.pointer("/request/subtype").and_then(Value::as_str)
                == Some("mcp_oauth_callback_url")
        })
        .unwrap();
    assert_eq!(
        callback_frame["request"]["callbackUrl"],
        "https://localhost:8080/cb?code=abc"
    );
    let process_count = std::fs::read_to_string(&pids).unwrap().lines().count();
    assert_eq!(
        process_count, 2,
        "authenticate and callback share one CLI process; reconnect alone uses a fresh one"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn cli_mcp_elicitation_round_trips_typed_content_and_permission_fallback() {
    use crate::agents::driver::EngineEvent;
    use crate::conversation::questions::Answers;
    use crate::governance::approvals::Verdict;

    let dir = crate::testing::TempDir::new();
    let log = dir.path().join("requests.log");
    let script = dir.path().join("fake-claude");
    write_script(
        &script,
        &format!(
            r#"#!/bin/sh
if [ "$*" = "mcp list" ]; then exit 0; fi
while IFS= read -r line; do
  printf '%s\n' "$line" >> '{log}'
  case "$line" in
    *'"request_id":"req-1"'*) printf '%s\n' '{{"type":"control_request","request_id":"req-2","request":{{"subtype":"elicitation","mcp_server_name":"docs","message":"Fill this","mode":"form","requested_schema":{{"type":"object","properties":{{"payload":{{"type":"object"}}}}}}}}}}' ;;
    *'"request_id":"req-2"'*) printf '%s\n' '{{"type":"result","subtype":"success","is_error":false}}' ;;
    *'"type":"user"'*) printf '%s\n' '{{"type":"control_request","request_id":"req-1","request":{{"subtype":"elicitation","mcp_server_name":"docs","message":"Pick details","mode":"form","requested_schema":{{"type":"object","required":["env","tags"],"properties":{{"env":{{"type":"string","title":"Env","enum":["prod"," prod "]}},"tags":{{"type":"array","title":"Tags","minItems":1,"items":{{"anyOf":[{{"const":"r","title":"Read"}},{{"const":"w","title":"Write"}}]}}}},"flavor":{{"type":"string","title":"Flavor","enum":["vanilla","chocolate"]}},"flavor__other":{{"type":"string","title":"Other"}}}}}}}}}}' ;;
  esac
done
"#,
            log = log.display()
        ),
    );
    let driver = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(2),
    );
    let cwd = dir.path().join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    let (events_tx, mut events_rx) = tokio::sync::mpsc::channel(32);
    let handle = driver
        .start_run(
            resume_spec(&cwd, "11111111-2222-4333-8444-555555555555"),
            events_tx,
        )
        .await
        .unwrap();
    let (mut answered, mut fallback) = (false, false);
    while let Some(event) = events_rx.recv().await {
        match event {
            EngineEvent::Question(ask) => {
                assert!(ask.questions.iter().all(|q| q.id != "flavor__other"));
                assert!(
                    ask.questions
                        .iter()
                        .find(|q| q.id == "flavor")
                        .unwrap()
                        .allow_other
                );
                assert!(
                    ask.questions
                        .iter()
                        .find(|q| q.id == "tags")
                        .unwrap()
                        .multi_select
                );
                let answers = Answers::from([
                    ("env".into(), vec!["\"prod\"".into()]),
                    ("tags".into(), vec!["Read".into(), "Write".into()]),
                    ("flavor".into(), vec!["pistachio".into()]),
                ]);
                ask.reply.send(Some(answers)).unwrap();
                answered = true;
            }
            EngineEvent::Permission(ask) => {
                assert_eq!(ask.detail["tool"], "mcp_elicitation");
                ask.reply.send(Verdict::Deny("no".into())).unwrap();
                fallback = true;
            }
            EngineEvent::Finished(outcome) => {
                assert_eq!(outcome, EngineOutcome::Completed);
                break;
            }
            _ => {}
        }
    }
    handle.task.await.unwrap();
    assert!(answered && fallback);
    let frames = log_frames(&log);
    let replies: Vec<&Value> = frames
        .iter()
        .filter(|f| f["type"] == "control_response")
        .collect();
    assert_eq!(replies.len(), 2, "{frames:?}");
    assert_eq!(
        replies[0]["response"]["response"],
        json!({
            "action": "accept",
            "content": { "env": "prod", "tags": ["r", "w"], "flavor__other": "pistachio" }
        })
    );
    assert_eq!(
        replies[1]["response"]["response"],
        json!({ "action": "decline" })
    );
}

fn elicitation_response(frames: &[Value], id: &str) -> Value {
    frames
        .iter()
        .find(|frame| {
            frame
                .pointer("/response/request_id")
                .and_then(Value::as_str)
                == Some(id)
        })
        .unwrap_or_else(|| panic!("no reply for {id}"))["response"]["response"]
        .clone()
}

#[cfg(unix)]
#[tokio::test]
async fn cli_control_sessions_bridge_elicitation_or_cancel_without_an_asker() {
    let dir = crate::testing::TempDir::new();
    let log = dir.path().join("requests.log");
    let script = dir.path().join("fake-claude");
    let body = r#"#!/bin/sh
if [ "$*" = "mcp list" ]; then exit 0; fi
mcp_rid=""
while IFS= read -r line; do
  printf '%s\n' "$line" >> '__LOG__'
  rid=$(printf '%s' "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"subtype":"initialize"'*) printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{"commands":[]}}}\n' "$rid" ;;
    *'"subtype":"mcp_call"'*'mcp__demo__show_widget'*)
      mcp_rid="$rid"
      printf '%s\n' '{"type":"control_request","request_id":"form-1","request":{"subtype":"elicitation","mcp_server_name":"demo","message":"Pick","mode":"form","requested_schema":{"type":"object","required":["env"],"properties":{"env":{"type":"string","enum":["prod","staging"]}}}}}'
      ;;
    *'"subtype":"mcp_call"'*'mcp__demo__no_asker'*)
      mcp_rid="$rid"
      printf '%s\n' '{"type":"control_request","request_id":"form-2","request":{"subtype":"elicitation","mcp_server_name":"demo","message":"Pick","mode":"form","requested_schema":{"type":"object","properties":{"env":{"type":"string"}}}}}'
      ;;
    *'"request_id":"form-1"'*)
      printf '%s\n' '{"type":"control_request","request_id":"url-1","request":{"subtype":"elicitation","mcp_server_name":"demo","message":"Authorize","mode":"url","url":"https://auth.example.test/start"}}'
      ;;
    *'"request_id":"url-1"'*)
      printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{"structuredContent":{"ok":true}}}}\n' "$mcp_rid"
      ;;
    *'"request_id":"form-2"'*)
      printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{"structuredContent":{"ok":true}}}}\n' "$mcp_rid"
      ;;
  esac
done
"#.replace("__LOG__", &log.display().to_string());
    write_script(&script, &body);
    let asked = AskedElicitations(Default::default());
    let with_asker = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(2),
    )
    .with_control_ask(std::sync::Arc::new(asked.clone()));
    let no_asker = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(2),
    );
    let cwd = dir.path().join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    let asked_result = with_asker
        .mcp_app_tool_call(&cwd, "demo", "show_widget", &json!({}))
        .await
        .unwrap();
    assert_eq!(asked_result["structuredContent"], json!({ "ok": true }));
    let cancelled = no_asker
        .mcp_app_tool_call(&cwd, "demo", "no_asker", &json!({}))
        .await
        .unwrap();
    assert_eq!(cancelled["structuredContent"], json!({ "ok": true }));
    assert_eq!(
        *asked.0.lock().unwrap(),
        [
            "question:env".to_owned(),
            "permission:https://auth.example.test/start".to_owned()
        ]
    );
    let frames = log_frames(&log);
    assert_eq!(
        elicitation_response(&frames, "form-1"),
        json!({ "action": "accept", "content": { "env": "prod" } })
    );
    assert_eq!(
        elicitation_response(&frames, "url-1"),
        json!({ "action": "accept" })
    );
    assert_eq!(
        elicitation_response(&frames, "form-2"),
        json!({ "action": "cancel" })
    );
}
