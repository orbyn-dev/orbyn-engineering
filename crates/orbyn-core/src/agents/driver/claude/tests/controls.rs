#![cfg(unix)]

use super::*;

use crate::agents::driver::EngineDriver;
use orbyn_contracts::ProviderInstance;

#[cfg(unix)]
fn write_script(path: &std::path::Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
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
    }
}
