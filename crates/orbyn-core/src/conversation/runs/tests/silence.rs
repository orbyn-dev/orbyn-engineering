use super::*;

fn silent_engine() -> Script {
    Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    })
}

#[tokio::test]
async fn a_delegated_run_that_goes_silent_is_ended_and_says_why() {
    let f = fixture(silent_engine()).await;
    let task = orbyn_contracts::DelegateTask {
        prompt: "work".into(),
        title: None,
        engine: None,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
        skill_profile: None,
    };
    let child = f.core.delegate(&f.thread, &task, "t").unwrap();
    let run = f.core.store.thread(&child.id).unwrap().active_run.unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    tokio::time::pause();
    tokio::time::advance(SILENCE_LIMIT * 2).await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::resume();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let error = f.core.store.run(&run.id).unwrap().error.unwrap();
    assert!(error.contains("stopped responding"), "{error}");
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_run_someone_watches_is_never_ended_for_silence() {
    let f = fixture(silent_engine()).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    tokio::time::pause();
    tokio::time::advance(SILENCE_LIMIT * 2).await;
    tokio::time::resume();
    tokio::task::yield_now().await;
    let state = f.core.store.run(&run.id).unwrap().state;
    assert_eq!(state, RunState::Running);
    f.core.runs.force_stop(&f.thread, "t").await.unwrap();
}

#[tokio::test]
async fn a_delegated_run_with_an_in_flight_tool_survives_silence_limit_emits_heartbeats_and_completes()
 {
    let finish_tool = Arc::new(tokio::sync::Notify::new());
    let finish_for_script = finish_tool.clone();
    let script: Script = Arc::new(move |_, events, _| {
        let finish = finish_for_script.clone();
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::ToolCallStart {
                        tool_call_id: "call-1".into(),
                        tool_call_name: "bash".into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallArgs {
                        tool_call_id: "call-1".into(),
                        delta: r#"{"command":"cargo test"}"#.into(),
                    }
                    .into(),
                )
                .await;
            // Claude emits ToolCallEnd once arguments finish streaming, before execution.
            let _ = events
                .send(
                    AgUiEvent::ToolCallEnd {
                        tool_call_id: "call-1".into(),
                    }
                    .into(),
                )
                .await;
            finish.notified().await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallResult {
                        message_id: "res-1".into(),
                        tool_call_id: "call-1".into(),
                        content: "ok".into(),
                        role: Some("tool".into()),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;
    let task = orbyn_contracts::DelegateTask {
        prompt: "run tests".into(),
        title: None,
        engine: None,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
        skill_profile: None,
    };
    let child = f.core.delegate(&f.thread, &task, "t").unwrap();
    let run = f.core.store.thread(&child.id).unwrap().active_run.unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    until_event(
        &f.core,
        &child.id,
        |event| matches!(event, AgUiEvent::ToolCallEnd { tool_call_id } if tool_call_id == "call-1"),
    )
    .await;

    tokio::time::pause();
    tokio::time::advance(TOOL_HEARTBEAT_INTERVAL + Duration::from_millis(50)).await;
    tokio::time::advance(SILENCE_LIMIT + Duration::from_secs(60)).await;
    tokio::time::resume();

    assert_eq!(
        f.core.store.run(&run.id).unwrap().state,
        RunState::Running,
        "an in-flight tool call past SILENCE_LIMIT must not be mistaken for a stalled run"
    );
    let heartbeats: Vec<Value> = f
        .core
        .store
        .events_after(&child.id, 0, 200)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom { name, value } if name == "tool.heartbeat" => Some(value),
            _ => None,
        })
        .collect();
    assert!(
        !heartbeats.is_empty(),
        "expected at least one tool.heartbeat event while the tool was running"
    );
    let last = heartbeats.last().unwrap();
    assert_eq!(last["in_flight"], json!(1));
    assert_eq!(last["tools"], json!(["bash"]));
    assert!(
        last["elapsed_secs"].as_u64().unwrap_or(0) >= TOOL_HEARTBEAT_INTERVAL.as_secs(),
        "unexpected heartbeat payload: {last}"
    );

    finish_tool.notify_one();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_delegated_run_with_a_hung_tool_past_tool_silence_limit_is_ended() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::ToolCallStart {
                        tool_call_id: "call-hung".into(),
                        tool_call_name: "cargo_test".into(),
                    }
                    .into(),
                )
                .await;
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    });
    let f = fixture(script).await;
    let task = orbyn_contracts::DelegateTask {
        prompt: "hung tool".into(),
        title: None,
        engine: None,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
        skill_profile: None,
    };
    let child = f.core.delegate(&f.thread, &task, "t").unwrap();
    let run = f.core.store.thread(&child.id).unwrap().active_run.unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    until_event(
        &f.core,
        &child.id,
        |event| matches!(event, AgUiEvent::ToolCallStart { tool_call_id, .. } if tool_call_id == "call-hung"),
    )
    .await;

    tokio::time::pause();
    tokio::time::advance(TOOL_HEARTBEAT_INTERVAL + Duration::from_millis(50)).await;
    tokio::time::advance(TOOL_SILENCE_LIMIT + Duration::from_secs(120)).await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::resume();

    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let error = f.core.store.run(&run.id).unwrap().error.unwrap();
    assert!(error.contains("stopped responding"), "{error}");
    assert!(error.contains("cargo_test"), "{error}");
    let saw_heartbeat = f
        .core
        .store
        .events_after(&child.id, 0, 200)
        .unwrap()
        .iter()
        .any(
            |row| matches!(&row.event, AgUiEvent::Custom { name, .. } if name == "tool.heartbeat"),
        );
    assert!(saw_heartbeat, "expected tool.heartbeat before deadline");
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_delegated_run_that_goes_silent_after_tool_result_is_ended_at_silence_limit() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::ToolCallStart {
                        tool_call_id: "call-done".into(),
                        tool_call_name: "bash".into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallEnd {
                        tool_call_id: "call-done".into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallResult {
                        message_id: "res-done".into(),
                        tool_call_id: "call-done".into(),
                        content: "done".into(),
                        role: Some("tool".into()),
                    }
                    .into(),
                )
                .await;
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    });
    let f = fixture(script).await;
    let task = orbyn_contracts::DelegateTask {
        prompt: "silent after tool".into(),
        title: None,
        engine: None,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
        skill_profile: None,
    };
    let child = f.core.delegate(&f.thread, &task, "t").unwrap();
    let run = f.core.store.thread(&child.id).unwrap().active_run.unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    until_event(
        &f.core,
        &child.id,
        |event| matches!(event, AgUiEvent::ToolCallResult { tool_call_id, .. } if tool_call_id == "call-done"),
    )
    .await;

    tokio::time::pause();
    tokio::time::advance(SILENCE_LIMIT + Duration::from_secs(60)).await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::resume();

    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let error = f.core.store.run(&run.id).unwrap().error.unwrap();
    assert!(error.contains("stopped responding"), "{error}");
    assert!(!error.contains("while running `bash`"), "{error}");
    assert!(error.contains("Last step: bash"), "{error}");
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_stalled_delegated_run_in_a_bot_worktree_reports_work_redacts_secrets_and_checkpoints() {
    let secret = "sk-secret12345678901234567890";
    let script: Script = Arc::new(move |_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::ToolCallStart {
                        tool_call_id: "call-stall".into(),
                        tool_call_name: "cargo_test".into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallArgs {
                        tool_call_id: "call-stall".into(),
                        delta: r#"{"command":"cargo test --workspace"}"#.into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallEnd {
                        tool_call_id: "call-stall".into(),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::ToolCallResult {
                        message_id: "res-stall".into(),
                        tool_call_id: "call-stall".into(),
                        content: format!("test failed with token {secret} in stderr"),
                        role: Some("tool".into()),
                    }
                    .into(),
                )
                .await;
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    });
    let f = fixture(script).await;
    let parent = f.core.store.thread(&f.thread).unwrap();
    let repo = std::path::PathBuf::from(&parent.cwd);
    std::fs::write(repo.join("tracked.txt"), "initial\n").unwrap();
    crate::source_control::git::git(&repo, &["add", "tracked.txt"])
        .await
        .unwrap();
    crate::source_control::git::git(
        &repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@localhost",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "initial commit",
        ],
    )
    .await
    .unwrap();

    let worktree = crate::source_control::git::create_worktree(
        &repo,
        "bot-stall-test",
        &crate::source_control::git::WorktreeOptions::default(),
    )
    .await
    .unwrap();
    let wt_path = std::path::PathBuf::from(&worktree.path);
    assert!(
        wt_path.join(".git").is_file(),
        "linked bot worktree must have a .git file"
    );
    std::fs::write(wt_path.join("tracked.txt"), "edited by stalled bot\n").unwrap();
    std::fs::write(wt_path.join("new_file.txt"), "brand new work\n").unwrap();

    let task = orbyn_contracts::DelegateTask {
        prompt: "work in bot worktree".into(),
        title: None,
        engine: None,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
        skill_profile: None,
    };
    let child = f
        .core
        .delegate_then_in_worktree(&f.thread, &task, "t", &worktree, |_| Ok(()))
        .unwrap();
    assert!(child.worktree.is_some());
    let run = f.core.store.thread(&child.id).unwrap().active_run.unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    until_event(
        &f.core,
        &child.id,
        |event| matches!(event, AgUiEvent::ToolCallResult { tool_call_id, .. } if tool_call_id == "call-stall"),
    )
    .await;

    tokio::time::pause();
    tokio::time::advance(SILENCE_LIMIT + Duration::from_millis(50)).await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::resume();

    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let error = f.core.store.run(&run.id).unwrap().error.unwrap();
    assert!(error.contains("stopped responding"), "{error}");
    assert!(error.contains(&worktree.path), "{error}");
    assert!(error.contains("tracked.txt"), "{error}");
    assert!(error.contains("new_file.txt"), "{error}");
    assert!(error.contains("Checkpoint:"), "{error}");
    assert!(error.contains("cargo_test"), "{error}");
    assert!(error.contains("test failed with token"), "{error}");
    assert!(
        !error.contains(secret),
        "secret token must be redacted from stall failure message: {error}"
    );

    let head_sha = String::from_utf8_lossy(
        &crate::source_control::git::git(&wt_path, &["rev-parse", "--short", "HEAD"])
            .await
            .unwrap(),
    )
    .trim()
    .to_owned();
    assert!(
        error.contains(&format!("Checkpoint: {head_sha}")),
        "expected checkpoint SHA {head_sha} in error: {error}"
    );
    let subject = String::from_utf8_lossy(
        &crate::source_control::git::git(&wt_path, &["log", "-1", "--pretty=%s"])
            .await
            .unwrap(),
    )
    .trim()
    .to_owned();
    assert!(
        subject.starts_with("wip: checkpoint"),
        "expected wip checkpoint commit, got: {subject}"
    );
    let status = String::from_utf8_lossy(
        &crate::source_control::git::git(&wt_path, &["status", "--short"])
            .await
            .unwrap(),
    )
    .trim()
    .to_owned();
    assert!(
        status.is_empty(),
        "expected clean worktree after wip checkpoint, got: {status}"
    );
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_stalled_delegated_run_in_a_primary_checkout_reports_dirty_files_without_checkpointing() {
    let f = fixture(silent_engine()).await;
    let parent = f.core.store.thread(&f.thread).unwrap();
    let repo = std::path::PathBuf::from(&parent.cwd);
    assert!(
        repo.join(".git").is_dir(),
        "primary checkout must have a .git directory"
    );
    std::fs::write(repo.join("tracked.txt"), "initial\n").unwrap();
    crate::source_control::git::git(&repo, &["add", "tracked.txt"])
        .await
        .unwrap();
    crate::source_control::git::git(
        &repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@localhost",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "initial commit",
        ],
    )
    .await
    .unwrap();
    std::fs::write(repo.join("tracked.txt"), "primary dirty edit\n").unwrap();
    std::fs::write(repo.join("untracked.txt"), "primary new file\n").unwrap();

    let task = orbyn_contracts::DelegateTask {
        prompt: "work in primary checkout".into(),
        title: None,
        engine: None,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
        skill_profile: None,
    };
    let child = f.core.delegate(&f.thread, &task, "t").unwrap();
    assert!(child.worktree.is_none());
    let run = f.core.store.thread(&child.id).unwrap().active_run.unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;

    tokio::time::pause();
    tokio::time::advance(SILENCE_LIMIT + Duration::from_millis(50)).await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::resume();

    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let error = f.core.store.run(&run.id).unwrap().error.unwrap();
    assert!(error.contains("stopped responding"), "{error}");
    assert!(error.contains(&parent.cwd), "{error}");
    assert!(error.contains("tracked.txt"), "{error}");
    assert!(error.contains("untracked.txt"), "{error}");
    assert!(
        !error.contains("Checkpoint:"),
        "primary checkout must never auto-checkpoint: {error}"
    );
    let subject = String::from_utf8_lossy(
        &crate::source_control::git::git(&repo, &["log", "-1", "--pretty=%s"])
            .await
            .unwrap(),
    )
    .trim()
    .to_owned();
    assert_eq!(
        subject, "initial commit",
        "primary checkout must not receive a wip commit"
    );
    let status = String::from_utf8_lossy(
        &crate::source_control::git::git(&repo, &["status", "--short"])
            .await
            .unwrap(),
    )
    .trim()
    .to_owned();
    assert!(
        !status.is_empty(),
        "primary checkout dirty files must remain untouched"
    );
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn the_gate_keeps_a_files_old_bytes_before_a_write_it_allows() {
    let script: Script = Arc::new(|spec, events, _| {
        tokio::spawn(async move {
            let path = spec.checkout.join("a.txt").to_string_lossy().into_owned();
            let verdict = crate::agents::driver::ask_paths(
                &events,
                ActionKind::FileChange,
                path.clone(),
                "Edit".into(),
                Value::Null,
                Vec::new(),
            )
            .await;
            if verdict.is_allowed() {
                std::fs::write(&path, "new").unwrap();
                let _ = events.send(EngineEvent::Files(vec![path])).await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;
    set_supervised(&f);
    let cwd = f.core.store.thread(&f.thread).unwrap().cwd;
    std::fs::write(Path::new(&cwd).join("a.txt"), "old").unwrap();
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    let approval = until_pending(&f.core, &f.thread).await;
    f.core.gate.decide(&approval.id, true, false, "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let kept = f.core.changed_file(&f.thread, &run.id, "a.txt").unwrap();
    assert_eq!(kept.before.as_deref(), Some("old"));
    assert_eq!(kept.after.as_deref(), Some("new"));
    assert_eq!(kept.status, orbyn_contracts::ChangeStatus::Modified);
}
