use std::process::Command;
use std::time::Duration;

use orbyn_contracts::{
    BotEffort, BotFaceShape, CreateThread, CrewBotConfig, CrewBotRole, ErrorCode, PermissionMode,
    WorkspaceSetup,
};
use serde_json::json;

use super::{
    NewProject, NewThread, TempDir, stub_core, test_bot, test_profile, wait_for_drained_failures,
    wait_until,
};
use crate::governance::approvals::RunScope;
use crate::store::Admission;
use crate::tools::mcp::McpBinding;

#[tokio::test]
async fn crew_delegate_registers_before_dispatch_cleans_up_on_error_and_warns_not_to_poll() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    // The delegated prompt must drain into a real (failing) run, and a run needs the
    // library workspace root every other run-start path requires.
    let library = crate::testing::library(&dir.path().join("library"));
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(library.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project_dir = dir.path().join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let bot = test_bot(BotEffort::Default);
    core.crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
        .await
        .unwrap();

    let binding = McpBinding {
        scope: RunScope {
            run_id: "run-cos-delegate".into(),
            thread_id: parent.id.clone(),
            project_id: project.id.clone(),
            engine: "alpha".into(),
            family: "alpha".into(),
            mode: PermissionMode::FullAccess,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    };

    // 1. Dispatch failure (retired bot session) cleans up pre-registered wake entry.
    core.crew
        .bot_drain
        .register_dormant(&parent.id, &project.id, &bot.id);
    core.crew
        .bot_drain
        .retire_session(&parent.id, &bot.id)
        .unwrap();
    let err = core
        .crew_delegate_tool(&binding, &json!({ "bot": "builder", "prompt": "do work" }))
        .await
        .expect_err("retired bot session must fail dispatch");
    assert!(err.message.contains("retired"), "{err:?}");
    assert!(
        !core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .wake
            .has_pending_batches(&parent.id),
        "failed dispatch must unregister pre-registered wake delegation"
    );

    // 2. Successful dispatch on a fresh thread returns auto_wake + do-not-poll guidance and persists batch.
    let parent2 = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief2".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let binding2 = McpBinding {
        scope: RunScope {
            run_id: "run-cos-delegate-2".into(),
            thread_id: parent2.id.clone(),
            project_id: project.id.clone(),
            engine: "alpha".into(),
            family: "alpha".into(),
            mode: PermissionMode::FullAccess,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    };
    let reply = core
        .crew_delegate_tool(&binding2, &json!({ "bot": "builder", "prompt": "do work" }))
        .await
        .expect("crew_delegate must succeed");
    assert_eq!(reply["auto_wake"], true, "{reply}");
    assert!(
        reply["next_step"]
            .as_str()
            .is_some_and(|s| s.contains("orbyn_thread_wait") && s.contains("automatically wake")),
        "{reply}"
    );
    // Wait for background StubDriver drain failure to settle cleanly before shutdown.
    wait_for_drained_failures(&core, &parent2.id, 1).await;
    assert!(
        core.crew
            .channel_runs
            .lock()
            .unwrap()
            .wake
            .has_pending_batches(&parent2.id),
        "batch must stay buffered until parent run completes"
    );

    core.runs.shutdown().await;
}

#[tokio::test]
async fn chief_bot_is_excluded_from_context_delegation_and_syncs_parent_defaults() {
    let dir = TempDir::new();
    // The Chief's legacy model and High effort migrate against the live catalog before the new
    // thread's model/effort are synced onto it (H2).
    let mut chief_model = orbyn_contracts::ModelInfo {
        id: "alpha-chief-v2".into(),
        label: "Alpha Chief".into(),
        description: None,
        is_default: true,
        custom: false,
        options: Vec::new(),
        input_modalities: vec!["text".into()],
        context_window: None,
        supports_tools: None,
        upgrade: None,
    };
    chief_model
        .options
        .push(crate::agents::driver::effort_option(["high"], Some("high")));
    let core = stub_core(&dir, vec![chief_model]);
    let project_dir = dir.path().join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    let chief_bot = CrewBotConfig {
        id: "chief".into(),
        name: "Chief of Staff".into(),
        role: CrewBotRole::Architect,
        face_shape: BotFaceShape::Diamond,
        face_style: Default::default(),
        face_color: "amber".into(),
        provider: "alpha".into(),
        model: "alpha-chief-v2".into(),
        effort: BotEffort::High,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let mut profile = test_profile(&project.id, test_bot(BotEffort::Medium));
    profile.roster.insert(0, chief_bot);
    core.crew_save_project_profile(&project.id, profile)
        .await
        .unwrap();

    // #3174: chief is excluded from chief_of_staff_context's Enabled Crew Bots list.
    let ctx = core
        .chief_of_staff_context(&thread)
        .expect("chief_of_staff_context should render");
    assert!(
        !ctx.contains("`bot`: `chief`"),
        "chief must not appear in Enabled Crew Bots: {ctx}"
    );
    assert!(
        ctx.contains("`bot`: `builder`"),
        "specialist bots must still appear: {ctx}"
    );

    // #3174: crew_delegate rejects self-delegation to chief (by id, case-insensitive, and by display name).
    let binding = McpBinding {
        scope: RunScope {
            thread_id: thread.id.clone(),
            run_id: "run-chief".into(),
            project_id: project.id.clone(),
            family: "alpha".into(),
            engine: "alpha".into(),
            mode: PermissionMode::FullAccess,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    };
    for target in ["chief", "CHIEF", "Chief of Staff"] {
        let err = core
            .crew_delegate_tool(&binding, &json!({ "bot": target, "prompt": "plan" }))
            .await
            .unwrap_err();
        assert!(
            err.message.contains("Chief of Staff"),
            "unexpected error for chief self-delegation '{target}': {err:?}"
        );
    }

    // #3185: create_thread inherits chief's defaults when unspecified while honoring explicit overrides.
    let root = crate::testing::library(&dir.path().join("library"));
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    super::register_stub_engine(&core, "other", Vec::new());
    let mut draft = CreateThread {
        project_id: Some(project.id.clone()),
        engine: "other".into(),
        model: Some("previous".into()),
        title: Some("new team thread".into()),
        worktree: None,
        branch_name_seed: None,
        skill_profile: None,
        base_branch: None,
        effort: Some("low".into()),
        options: [("stale-option".into(), "old".into())].into(),
    };
    let other_thread = core.create_thread(draft.clone()).await.unwrap();
    assert_eq!(other_thread.engine, "other");
    assert_eq!(other_thread.model.as_deref(), Some("previous"));
    assert_eq!(other_thread.effort.as_deref(), Some("low"));
    assert_eq!(
        other_thread.options.get("stale-option").map(String::as_str),
        Some("old")
    );

    draft.engine = "alpha".into();
    let mut guide = draft.clone();
    guide.model = Some("guide-model".into());
    guide.options.clear();
    let job = core.create_job_thread(guide).await.unwrap();
    assert_eq!(job.model.as_deref(), Some("guide-model"));
    assert_eq!(job.effort.as_deref(), Some("low"));

    let mut default_draft = draft.clone();
    default_draft.model = None;
    default_draft.effort = None;
    default_draft.options.clear();
    let created = core.create_thread(default_draft).await.unwrap();
    assert!(created.options.is_empty());
    assert_eq!(created.model.as_deref(), Some("alpha-chief-v2"));
    assert_eq!(created.effort.as_deref(), Some("high"));

    draft.model = Some("alpha-custom".into());
    draft.effort = None;
    draft.options.clear();
    let custom = core.create_thread(draft).await.unwrap();
    assert_eq!(custom.model.as_deref(), Some("alpha-custom"));
    assert_eq!(custom.effort, None);

    // #3184: retiring thread clears channel bot sessions and persistent_child entries.
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.persistent_child
            .insert((thread.id.clone(), "review".into()), "child-1".into());
    }
    core.retire_crew_channel_thread(&thread.id, &project.id);
    assert!(core.crew.channels.active_bots(&thread.id).is_empty());
    assert!(
        core.crew
            .channel_runs
            .lock()
            .unwrap()
            .persistent_child
            .is_empty()
    );

    // #3186: clear_engine_session clears stored engine_session cleanly.
    let run = core
        .store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "hi",
            actor: "test",
        })
        .unwrap();
    core.store.set_engine_session(&run.id, "sess-123").unwrap();
    assert_eq!(
        core.store.engine_session(&thread.id).unwrap().as_deref(),
        Some("sess-123")
    );
    core.store.clear_engine_session(&thread.id).unwrap();
    assert_eq!(core.store.engine_session(&thread.id).unwrap(), None);

    core.runs.shutdown().await;
}

#[tokio::test]
async fn crew_delegate_validates_owned_paths_supports_target_repo_and_persists_worktree() {
    let init_git = |dir: &std::path::Path| {
        std::fs::create_dir_all(dir).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "test@example.com"],
            &["config", "user.name", "Test"],
            &["config", "commit.gpgsign", "false"],
        ] {
            let out = Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?} failed: {out:?}");
        }
        std::fs::write(dir.join("README.md"), "# nested\n").unwrap();
        for args in [&["add", "."][..], &["commit", "-q", "-m", "init"]] {
            let out = Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?} failed: {out:?}");
        }
    };

    let dir = TempDir::new();
    let outer = dir.path().join("outer-ws");
    init_git(&outer);
    let nested = outer.join("repo").join("app-target");
    init_git(&nested);

    let core = stub_core(&dir, Vec::new());
    let project = core
        .store
        .add_project(NewProject {
            path: outer.to_string_lossy().as_ref(),
            name: "outer-ws",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();

    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "alpha".into(),
            model: None,
            cwd: outer.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let mut bot = test_bot(BotEffort::Default);
    bot.worktree_isolated = true;
    core.crew_save_project_profile(&project.id, test_profile(&project.id, bot))
        .await
        .unwrap();

    let binding = McpBinding {
        scope: RunScope {
            run_id: "run-cos-1".into(),
            thread_id: parent.id.clone(),
            project_id: project.id.clone(),
            engine: "alpha".into(),
            family: "alpha".into(),
            write_scope: None,
            mode: PermissionMode::FullAccess,
        },
        permission_prompt: false,
        skills: Vec::new(),
    };

    // 1. Unparseable glob `src/*.rs` is rejected upfront before enqueueing anything.
    let bad_glob = core
        .crew_delegate_tool(
            &binding,
            &json!({
                "bot": "builder",
                "prompt": "fix",
                "owned_paths": ["src/*.rs"],
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(bad_glob.code, ErrorCode::InvalidObject);
    assert!(
        bad_glob.message.contains("src/*.rs"),
        "{}",
        bad_glob.message
    );
    assert!(
        core.crew
            .bot_drain
            .queued_items(&parent.id, "builder")
            .is_empty(),
        "failed upfront validation must not enqueue a doomed task"
    );

    // 2. Unknown target_repo is rejected upfront before enqueueing.
    let bad_repo = core
        .crew_delegate_tool(
            &binding,
            &json!({
                "bot": "builder",
                "prompt": "fix",
                "target_repo": "does-not-exist",
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(bad_repo.code, ErrorCode::InvalidObject);

    // 3. Valid explicit target_repo with empty owned_paths succeeds, creates a per-thread
    //    worktree under app-target-wt/crew-bot-builder-<hash>, and persists SQLite worktree metadata.
    let dispatched = core
        .crew_delegate_tool(
            &binding,
            &json!({
                "bot": "builder",
                "prompt": "fix nested bug",
                "target_repo": "app-target",
            }),
        )
        .await
        .unwrap();
    assert_eq!(dispatched["dispatched"], json!(true));
    core.drain_project_queues(&project.id).await;

    let child = wait_until(100, Duration::from_millis(10), || {
        let bots = core.crew_thread_bots(&parent.id).unwrap();
        bots.bots
            .iter()
            .find(|b| b.bot_id == "builder")
            .and_then(|b| b.worker_thread_id.as_deref())
            .and_then(|id| core.store.thread(id).ok())
    })
    .await
    .expect("delegated builder child thread must exist");
    let wt = child
        .worktree
        .as_ref()
        .expect("delegated writer child thread must persist worktree metadata in SQLite");
    assert!(
        wt.path.contains("app-target-wt"),
        "worktree must live under nested app-target-wt, got {}",
        wt.path
    );
    assert_eq!(child.cwd, wt.path);
    assert!(!wt.branch.is_empty() && !wt.base.is_empty());

    core.runs.shutdown().await;
}
