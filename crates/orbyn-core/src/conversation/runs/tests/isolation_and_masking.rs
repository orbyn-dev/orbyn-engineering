use super::*;
use crate::tools::skills_refresh::SkillLibraryRefresh;

#[tokio::test]
async fn panicking_engine_task_fails_the_run() {
    let script: Script = Arc::new(|_, _events, _| {
        tokio::spawn(async move {
            panic!("driver bug");
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
}

#[tokio::test]
async fn mcp_token_lives_exactly_as_long_as_the_run() {
    let url: Arc<Mutex<Option<String>>> = Arc::default();
    let script: Script = {
        let url = url.clone();
        Arc::new(move |spec, events, cancel| {
            *url.lock().unwrap() = spec.mcp_url.clone();
            tokio::spawn(async move {
                cancel.cancelled().await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    let url = url.lock().unwrap().clone().unwrap();
    let token = url.rsplit('/').next().unwrap().to_owned();
    assert!(f.core.mcp.is_valid(&token));
    f.core.runs.cancel(&run.id).unwrap();
    until_terminal(&f.core, &run.id).await;
    assert!(!f.core.mcp.is_valid(&token));
    let reply = f
        .core
        .mcp
        .handle(
            &token,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        )
        .await;
    assert!(reply.is_err());
}

#[tokio::test]
async fn run_context_names_the_checkout_and_the_prompt_stays_clean_in_the_log() {
    let seen: Arc<Mutex<Option<RunSpec>>> = Arc::default();
    let script: Script = {
        let seen = seen.clone();
        Arc::new(move |spec, events, _| {
            *seen.lock().unwrap() = Some(spec);
            tokio::spawn(async move {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "do the thing", "t").unwrap();
    until_terminal(&f.core, &run.id).await;
    let spec = seen.lock().unwrap().clone().unwrap();
    let root = f.core.workspace.root().unwrap();
    assert_eq!(spec.checkout, root.join("repo/project"));
    assert_eq!(
        spec.cwd, spec.checkout,
        "a non-native engine works in the checkout"
    );
    assert!(spec.prompt.ends_with("do the thing"));
    assert_eq!(spec.user_prompt, "do the thing");
    for needle in [
        root.to_str().unwrap(),
        spec.checkout.to_str().unwrap(),
        "open its files directly",
        "They specialize shared methods",
        "skill_search",
    ] {
        assert!(spec.prompt.contains(needle), "{needle}");
    }
    for limit in ["read-only", "not guaranteed", "Selected checkout"] {
        assert!(!spec.prompt.contains(limit), "{limit}");
    }
    assert_eq!(
        f.core.store.transcript(&f.thread, 1000).unwrap().trim(),
        "do the thing"
    );
}

#[tokio::test]
async fn a_published_revision_reaches_the_prompt_and_the_native_library() {
    let seen: Arc<Mutex<Option<RunSpec>>> = Arc::default();
    let script: Script = {
        let seen = seen.clone();
        Arc::new(move |spec, events, _| {
            *seen.lock().unwrap() = Some(spec);
            tokio::spawn(async move {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    let root = f.core.workspace.root().unwrap();
    f.core
        .skills
        .refresh_library(SkillLibraryRefresh::directory(&root, "rev-prompt"))
        .await
        .unwrap();
    let (overlay_root, revision) = f.core.skills.overlay_library().unwrap();
    assert_eq!(revision, "rev-prompt");
    assert_ne!(overlay_root, root);
    let run = f.core.runs.admit(&f.thread, "do the thing", "t").unwrap();
    until_terminal(&f.core, &run.id).await;
    let spec = seen.lock().unwrap().clone().unwrap();
    assert_eq!(
        spec.library, overlay_root,
        "prompts and native discovery read the current revision root"
    );
    assert!(
        spec.prompt
            .contains(&format!("{} at rev-prompt", overlay_root.display())),
        "{}",
        spec.prompt
    );
}
#[tokio::test]
async fn a_moved_checkout_fails_the_run_instead_of_escaping() {
    let f = fixture(finished()).await;
    let thread = f.core.store.thread(&f.thread).unwrap();
    std::fs::remove_dir_all(&thread.cwd).unwrap();
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
}

#[tokio::test]
async fn second_owner_of_a_data_dir_is_refused() {
    let f = fixture(finished()).await;
    let config = f.core.config.clone();
    assert!(matches!(Core::open(config), Err(CoreError::DataDirLocked)));
}

#[tokio::test]
async fn shutdown_ends_runs_as_cancelled() {
    let script: Script = Arc::new(|_, events, cancel| {
        tokio::spawn(async move {
            cancel.cancelled().await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                .await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    f.core.shutdown().await;
    assert_eq!(
        f.core.store.run(&run.id).unwrap().state,
        RunState::Cancelled
    );
}

#[tokio::test]
async fn empty_prompt_is_rejected_before_admission() {
    let f = fixture(finished()).await;
    assert!(matches!(
        f.core.runs.admit(&f.thread, "  ", "t"),
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(f.core.store.latest_seq(&f.thread).unwrap(), 0);
}

#[tokio::test]
async fn resume_passes_the_stored_session() {
    let resumes: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
    let script: Script = {
        let resumes = resumes.clone();
        Arc::new(move |spec, events, _| {
            resumes.lock().unwrap().push(spec.resume.clone());
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("session-1".into())).await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    for _ in 0..2 {
        let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
        until_terminal(&f.core, &run.id).await;
        wait_idle(&f.core).await;
    }
    assert_eq!(
        *resumes.lock().unwrap(),
        [None, Some("session-1".to_owned())]
    );
}

#[tokio::test]
async fn no_run_starts_while_its_thread_is_rewound() {
    let f = fixture(finished()).await;
    let hold = f.core.runs.hold_for_rewind(&f.thread).unwrap();
    assert!(matches!(
        f.core.runs.admit(&f.thread, "go", "t"),
        Err(CoreError::ThreadBusy)
    ));
    assert!(matches!(
        f.core.runs.hold_for_rewind(&f.thread),
        Err(CoreError::ThreadBusy)
    ));
    drop(hold);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_terminal(&f.core, &run.id).await;
}

#[tokio::test]
async fn no_run_starts_in_a_worktree_cleanup_is_removing() {
    let f = fixture(finished()).await;
    let cwd = f.core.store.thread(&f.thread).unwrap().cwd;
    let root = crate::util::canonicalize(std::path::Path::new(&cwd)).unwrap();
    let fence = f.core.workspace.fence_removal(&root);
    assert!(matches!(
        f.core.runs.admit(&f.thread, "go", "t"),
        Err(CoreError::Invalid(_))
    ));
    assert!(
        f.core.store.thread(&f.thread).unwrap().active_run.is_none(),
        "a refused admission leaves no run behind"
    );
    drop(fence);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_terminal(&f.core, &run.id).await;
}

#[tokio::test]
async fn a_secret_in_a_message_reaches_the_engine_masked_and_stays_in_the_thread() {
    let secret = a_secret();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let f = fixture(recording(&seen)).await;
    let run = f
        .core
        .runs
        .admit(&f.thread, &format!("deploy with {secret} now"), "t")
        .unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let spec = seen.lock().unwrap().remove(0);
    for sent in [&spec.prompt, &spec.user_prompt] {
        assert!(
            !sent.contains(&secret),
            "the engine read the secret: {sent}"
        );
        assert!(
            sent.contains("deploy with [hidden: GitHub token] now"),
            "{sent}"
        );
    }
    assert!(!spec.context.contains(&secret));
    assert!(
        timeline(&f).contains(&secret),
        "the person's thread keeps what they typed"
    );
}

#[tokio::test]
async fn a_queued_follow_up_reaches_the_engine_masked_and_stays_queued_as_typed() {
    let secret = a_secret();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let release = Arc::new(tokio::sync::Notify::new());
    let gate = release.clone();
    let record = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        record.lock().unwrap().push(spec);
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.notified().await;
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;
    let first = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &first.id, RunState::Running).await;
    let queued = f
        .core
        .runs
        .enqueue(&f.thread, &format!("then use {secret}"), &[])
        .unwrap();
    assert_eq!(
        f.core.store.list_queue(&f.thread).unwrap()[0].prompt,
        format!("then use {secret}"),
        "the queue keeps the typed text ({})",
        queued.id
    );
    release.notify_one();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    poll_until(HANG_GUARD, || {
        (seen.lock().unwrap().len() == 2).then_some(())
    })
    .await
    .expect("queued follow-up never ran");
    release.notify_one();
    let specs = seen.lock().unwrap().clone();
    assert_eq!(specs.len(), 2);
    assert!(!specs[1].prompt.contains(&secret));
    assert!(
        specs[1]
            .user_prompt
            .contains("then use [hidden: GitHub token]")
    );
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_steer_reaches_the_engine_masked_and_the_timeline_keeps_it_as_typed() {
    let secret = a_secret();
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let release = Arc::new(tokio::sync::Notify::new());
    let gate = release.clone();
    let script: Script = Arc::new(move |_, events, _| {
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.notified().await;
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_steering(
        script,
        "echo updated",
        Duration::from_secs(30),
        None,
        capabilities(),
        false,
        Some(log.clone()),
    )
    .await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    f.core
        .runs
        .steer(&f.thread, Some("s1"), &format!("also {secret}"))
        .unwrap();
    poll_until(HANG_GUARD, || {
        (!log.lock().unwrap().is_empty()).then_some(())
    })
    .await
    .expect("steer never reached engine");
    let got = log.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].prompt, "also [hidden: GitHub token]");
    assert!(
        timeline(&f).contains(&secret),
        "the timeline keeps the typed steer"
    );
    // A refused steer goes back to the queue as the person typed it.
    let scope = RunScope {
        run_id: run.id.clone(),
        thread_id: f.thread.clone(),
        project_id: f
            .core
            .store
            .thread(&f.thread)
            .expect("the fixture thread exists")
            .project_id,
        engine: "script".into(),
        family: "script".into(),
        write_scope: None,
        mode: PermissionMode::Supervised,
    };
    f.core.runs.requeue_steer(&scope, &got[0]);
    let queued = f.core.store.list_queue(&f.thread).unwrap();
    assert_eq!(queued[0].prompt, format!("also {secret}"));
    release.notify_one();
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn the_agents_switch_and_a_person_pattern_decide_what_the_engine_reads() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let f = fixture(recording(&seen)).await;
    f.core
        .change_redaction_surfaces(
            "t",
            &orbyn_contracts::RedactionSurfaceChange {
                terminal: None,
                agents: Some(false),
            },
        )
        .unwrap();
    let secret = a_secret();
    let run = f
        .core
        .runs
        .admit(&f.thread, &format!("use {secret}"), "t")
        .unwrap();
    until_terminal(&f.core, &run.id).await;
    assert!(
        seen.lock().unwrap()[0].user_prompt.contains(&secret),
        "with the switch off nothing is hidden"
    );
}

#[tokio::test]
async fn a_person_pattern_is_masked_for_the_engine_before_any_cut() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let f = fixture(recording(&seen)).await;
    f.core
        .save_redaction_pattern(
            "t",
            None,
            &orbyn_contracts::RedactionPatternInput {
                name: "Project code".into(),
                pattern: "corp_[a-z]{6}".into(),
                kind: orbyn_contracts::PatternKind::Regex,
                applies_to: orbyn_contracts::PatternScope::Anywhere,
                accept_broad: None,
            },
        )
        .unwrap();
    let run = f
        .core
        .runs
        .admit(&f.thread, "the code is corp_abcdef ok", "t")
        .unwrap();
    until_terminal(&f.core, &run.id).await;
    let sent = seen.lock().unwrap()[0].user_prompt.clone();
    assert_eq!(sent, "the code is [hidden: Project code] ok");
    assert!(timeline(&f).contains("corp_abcdef"));
}
