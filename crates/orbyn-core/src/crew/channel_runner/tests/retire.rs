use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AuthState, BotEffort, BotFaceShape, BotSessionState, CrewBotConfig, CrewBotRole,
    DelegationOrigin, EngineCapabilities, EngineTier, PermissionMode, RunState, UpdateThread,
    WorkspaceSetup,
};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use super::{NewProject, NewThread, TempDir, test_bot, test_profile, wait_until};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::error::Result as CoreResult;

#[tokio::test]
async fn retire_crew_channel_thread_stops_sessions_cancels_active_child_and_cleans_unshared_worktree()
 {
    struct BlockingDriver {
        started: Arc<Mutex<Vec<String>>>,
        /// Signalled the moment a run reaches the driver, so a test waits for that
        /// event instead of checking on a fixed budget.
        start_signal: Arc<Notify>,
    }

    #[async_trait]
    impl EngineDriver for BlockingDriver {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: "alpha".into(),
                name: "Alpha".into(),
                tier: EngineTier::Acp,
                capabilities: EngineCapabilities {
                    streaming: true,
                    approvals: true,
                    resume: true,
                    mcp: true,
                    sandbox: true,
                    managed: true,
                    skill_delivery: Vec::new(),
                    permission_modes: PermissionMode::ALL.to_vec(),
                    ..Default::default()
                },
            }
        }

        async fn probe(&self) -> EngineProbe {
            EngineProbe {
                path: std::env::current_exe().ok(),
                version: Some("1.0.0".into()),
                auth: Some(AuthState::NotApplicable),
                ..EngineProbe::default()
            }
        }

        async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
            Ok(Some(ModelCatalog::engine(Vec::new())))
        }

        async fn start_run(
            &self,
            spec: RunSpec,
            events: mpsc::Sender<EngineEvent>,
        ) -> CoreResult<RunHandle> {
            self.started.lock().unwrap().push(spec.run_id.clone());
            self.start_signal.notify_one();
            let cancel = CancellationToken::new();
            let child_cancel = cancel.clone();
            let task = tokio::spawn(async move {
                child_cancel.cancelled().await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                    .await;
            });
            Ok(RunHandle {
                cancel,
                task,
                input: None,
                control: None,
            })
        }
    }

    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    for args in [
        vec!["init", "-b", "main"],
        vec!["config", "user.email", "test@orbyn.dev"],
        vec!["config", "user.name", "Orbyn Test"],
        vec!["commit", "--allow-empty", "-m", "init"],
    ] {
        let status = std::process::Command::new("git")
            .args(&args)
            .current_dir(&repo_dir)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    }
    let wt_root = dir.path().join("repo-wt");
    std::fs::create_dir_all(&wt_root).unwrap();
    let wt_unshared = wt_root.join("crew-bot-builder");
    let wt_shared = wt_root.join("crew-bot-reviewer");
    let wt_keep = wt_root.join("crew-bot-noclean");
    for (wt, branch) in [
        (&wt_unshared, "crew-bot-builder"),
        (&wt_shared, "crew-bot-reviewer"),
        (&wt_keep, "crew-bot-noclean"),
    ] {
        let status = std::process::Command::new("git")
            .args(["worktree", "add", "-b", branch])
            .arg(wt)
            .current_dir(&repo_dir)
            .status()
            .unwrap();
        assert!(status.success(), "git worktree add {branch} failed");
    }

    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    config.crew_writer_worktrees = false;
    let core = Arc::new(Core::open(config).unwrap());
    let started = Arc::new(Mutex::new(Vec::new()));
    let start_signal = Arc::new(Notify::new());
    core.engines.register(Arc::new(BlockingDriver {
        started: started.clone(),
        start_signal: start_signal.clone(),
    }));
    core.runs.ensure_crew_bound(&core);
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();

    let repo_path = repo_dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &repo_path,
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();

    let builder = test_bot(BotEffort::Medium);
    let reviewer = CrewBotConfig {
        id: "reviewer".into(),
        name: "Reviewer".into(),
        role: CrewBotRole::Reviewer,
        face_shape: BotFaceShape::Hex,
        face_style: Default::default(),
        face_color: "#22C55E".into(),
        provider: "alpha".into(),
        model: "default".into(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let mut profile = test_profile(&project.id, builder.clone());
    profile.roster.push(reviewer.clone());
    profile.cleanup_worktrees = true;
    let profile = core
        .crew_save_project_profile(&project.id, profile)
        .await
        .unwrap();

    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "parent".into(),
            engine: "alpha".into(),
            model: None,
            cwd: repo_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    // Child thread owned by `parent` whose cwd IS `wt_unshared` — archiving `parent`
    // must exclude `parent`'s own child from `active_cwds` so `wt_unshared` gets cleaned.
    let child = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Crew @builder".into(),
            engine: "alpha".into(),
            model: None,
            cwd: wt_unshared.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    // Another live parent + its child sharing `wt_shared` — must NOT be removed.
    let other_parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "other-parent".into(),
            engine: "alpha".into(),
            model: None,
            cwd: repo_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let _other_child = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Crew @reviewer".into(),
            engine: "alpha".into(),
            model: None,
            cwd: wt_shared.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(other_parent.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();

    // Put `builder` in Executing on `parent` with a live running child turn, and `reviewer`
    // in Executing/Dormant with `wt_shared`.
    let (task_b, _, _) = core
        .crew
        .channels
        .dispatch_bot_delegation(&parent.id, &profile, &builder, "build work", Vec::new(), 0)
        .unwrap();
    core.crew
        .bot_drain
        .try_acquire(&parent.id, "builder", 4)
        .unwrap();
    let snap_b = core
        .crew
        .bot_drain
        .grant_execution(&parent.id, "builder")
        .unwrap();
    core.crew.channels.sync_bot_executing(
        &parent.id,
        "builder",
        &snap_b,
        &child.id,
        Some(wt_unshared.to_string_lossy().into_owned()),
        Vec::new(),
        None,
    );
    core.crew
        .channels
        .dispatch_bot_delegation(&parent.id, &profile, &reviewer, "review", Vec::new(), 0)
        .unwrap();
    core.crew
        .bot_drain
        .try_acquire(&parent.id, "reviewer", 4)
        .unwrap();
    let snap_r = core
        .crew
        .bot_drain
        .grant_execution(&parent.id, "reviewer")
        .unwrap();
    core.crew.channels.sync_bot_executing(
        &parent.id,
        "reviewer",
        &snap_r,
        "child-rev",
        Some(wt_shared.to_string_lossy().into_owned()),
        Vec::new(),
        None,
    );

    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.persistent_child
            .insert((parent.id.clone(), "builder".into()), child.id.clone());
        reg.active_by_child.insert(
            child.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: parent.id.clone(),
                project_id: project.id.clone(),
                bot_id: "builder".into(),
                bot_name: "Builder".into(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: task_b,
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: Some("run-parent".into()),
                caller_thread_id: None,
                worktree: Some(wt_unshared.to_string_lossy().into_owned()),
                owned_paths: Vec::new(),
                engine: "claude".into(),
                reports_subagents: true,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 20,
                execution_policy: Default::default(),
                turns_used: 0,
                step_count: 0,
            },
        );
    }

    // Start a real active run on `child` and wait for BlockingDriver to launch that exact
    // run. The driver signals the moment it starts, so a slow spawn costs time but cannot
    // fail the test early; the deadline only catches a run the driver never starts at all.
    let run = core.runs.admit(&child.id, "do build", "crew").unwrap();
    let deadline = Duration::from_secs(20);
    let waiting_since = std::time::Instant::now();
    let began = tokio::time::timeout(deadline, async {
        loop {
            let launched = started.lock().unwrap().contains(&run.id);
            if launched {
                break;
            }
            start_signal.notified().await;
        }
    })
    .await;
    assert!(
        began.is_ok(),
        "BlockingDriver did not start run {} within {deadline:?} (waited {:?}); it started {:?}",
        run.id,
        waiting_since.elapsed(),
        started.lock().unwrap()
    );

    // Archiving `parent` triggers `retire_crew_channel_thread`.
    core.update_thread(
        &parent.id,
        &UpdateThread {
            archived: Some(true),
            ..Default::default()
        },
        "test",
    )
    .unwrap();

    // 1. Both Executing bot sessions were stopped then retired via stop_thread + retire_session.
    for bot_id in ["builder", "reviewer"] {
        assert_eq!(
            core.crew
                .bot_drain
                .snapshot(&parent.id, bot_id)
                .unwrap()
                .state,
            BotSessionState::Retired,
            "{bot_id} must transition to Retired"
        );
    }
    assert!(core.crew.channels.active_bots(&parent.id).is_empty());
    {
        let reg = core.crew.channel_runs.lock().unwrap();
        assert!(!reg.active_by_child.contains_key(&child.id));
        assert!(
            !reg.persistent_child
                .contains_key(&(parent.id.clone(), "builder".into()))
        );
    }

    // 2. Active child run was cancelled cleanly.
    let cancelled = wait_until(200, Duration::from_millis(10), || {
        (core.store.run(&run.id).unwrap().state == RunState::Cancelled).then_some(())
    })
    .await
    .is_some();
    assert!(cancelled, "active child run should be cancelled on archive");

    // 3. Unshared bot worktree (even though owned by `parent`'s child thread) is removed,
    // while `wt_shared` (used by `other_parent`'s live child thread) stays on disk.
    wait_until(200, Duration::from_millis(20), || {
        (!wt_unshared.exists()).then_some(())
    })
    .await;
    assert!(
        !wt_unshared.exists(),
        "unshared bot worktree should be cleaned up on thread archive"
    );
    assert!(
        wt_shared.exists(),
        "worktree still used by another active thread must not be removed"
    );

    // 4. When cleanup_worktrees is disabled, retiring a thread leaves its worktree intact.
    let mut no_clean = profile.clone();
    no_clean.cleanup_worktrees = false;
    let no_clean = core
        .crew_save_project_profile(&project.id, no_clean)
        .await
        .unwrap();
    let keep_parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "keep-parent".into(),
            engine: "alpha".into(),
            model: None,
            cwd: repo_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    core.crew
        .channels
        .dispatch_bot_delegation(&keep_parent.id, &no_clean, &builder, "work", Vec::new(), 0)
        .unwrap();
    core.crew
        .bot_drain
        .try_acquire(&keep_parent.id, "builder", 4)
        .unwrap();
    let snap_k = core
        .crew
        .bot_drain
        .grant_execution(&keep_parent.id, "builder")
        .unwrap();
    core.crew.channels.sync_bot_executing(
        &keep_parent.id,
        "builder",
        &snap_k,
        "child-keep",
        Some(wt_keep.to_string_lossy().into_owned()),
        Vec::new(),
        None,
    );
    core.retire_crew_channel_thread(&keep_parent.id, &project.id);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        wt_keep.exists(),
        "worktree must remain when cleanup_worktrees is false"
    );

    // 5. lifecycle_tick prunes retired sessions, and delete_thread removes sessions immediately.
    assert!(core.crew_bot_drain().session_count() >= 3);
    core.lifecycle_tick(crate::util::unix_now()).unwrap();
    assert_eq!(
        core.crew_bot_drain().session_count(),
        0,
        "lifecycle_tick must prune retired bot sessions"
    );

    let live_parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "delete-parent".into(),
            engine: "alpha".into(),
            model: None,
            cwd: wt_keep.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    core.crew_bot_drain()
        .register_dormant(&live_parent.id, &project.id, "builder");
    assert_eq!(core.crew_bot_drain().session_count(), 1);
    core.delete_thread(&live_parent.id, "test").unwrap();
    assert_eq!(
        core.crew_bot_drain().session_count(),
        0,
        "delete_thread must remove bot drain sessions for the deleted thread"
    );

    core.runs.shutdown().await;
}

#[tokio::test]
async fn retire_worktree_cleanup_skips_all_removals_when_list_threads_errors() {
    let dir = TempDir::new();
    let core = super::stub_core(&dir, Vec::new());
    let repo = dir.path().join("repo");
    let wt_in_use = dir.path().join("wt-in-use");
    let wt_unused = dir.path().join("wt-unused");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&wt_in_use).unwrap();
    std::fs::create_dir_all(&wt_unused).unwrap();

    let project = core
        .store
        .add_project(NewProject {
            path: &repo.to_string_lossy(),
            name: "repo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let mk = |title: &str, cwd: &std::path::Path| {
        core.store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: title.into(),
                engine: "alpha".into(),
                model: None,
                cwd: cwd.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap()
    };
    let retiring = mk("Retiring", &repo);
    let _other_active = mk("Active", &wt_in_use);

    let retired = vec![
        ("b1".into(), Some(wt_in_use.to_string_lossy().into_owned())),
        ("b2".into(), Some(wt_unused.to_string_lossy().into_owned())),
    ];
    let normal = core.collect_worktrees_to_remove(&retiring.id, &project.id, &retired);
    assert_eq!(normal.len(), 1, "only unshared worktree should be queued");
    assert_eq!(
        normal[0],
        crate::util::canonicalize(&wt_unused).unwrap_or_else(|_| wt_unused.clone())
    );

    // Fail `list_threads`: must fail closed and refuse to schedule any worktree removal.
    let db_path = core.config.data_dir.join("orbyn.sqlite3");
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute_batch("DROP TABLE threads")
        .unwrap();
    assert!(core.store.list_threads(Some(&project.id), false).is_err());
    let on_error = core.collect_worktrees_to_remove(&retiring.id, &project.id, &retired);
    assert!(
        on_error.is_empty(),
        "must not prune any worktrees when list_threads fails: {on_error:?}"
    );

    core.runs.shutdown().await;
}
