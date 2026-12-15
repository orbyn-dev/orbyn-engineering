use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    BotEffort, BotFaceShape, BotSessionState, CreateThread, CrewBotConfig, CrewBotRole,
    CrewThreadMode, CrewWorkMode, PermissionMode, ProjectCrewProfile, ProjectCrewProfileState,
    WorkspaceSetup,
};
use orbyn_core::governance::approvals::RunScope;
use orbyn_core::tools::mcp::McpBinding;
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};

use super::support::{self, FAKE, Service, TempDir, library, run_git};
use super::{
    bot_json, codex_thread_instructions, crew_options, init_git_project, put_json,
    ready_profile_json, wait_for_bot,
};

#[tokio::test]
async fn channel_bot_inherits_parent_full_access_and_syncs_mode_changes() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let mut options = crew_options(&launches);
    options
        .env
        .push(("ORBYN_FAKE_WRITE_PATH".to_owned(), "README.md".to_owned()));
    let service = Service::start(&dir.path().join("data"), options);
    let project = service.project(&checkout, true).await;
    let thread = service.thread(&project, "codex").await;

    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([bot_json("builder", "Builder", "builder", "codex", false)]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    let (status, patched) = service
        .patch(&thread, json!({ "permission_mode": "full_access" }))
        .await;
    assert_eq!(status, 200, "{patched}");
    assert_eq!(patched["lifecycle"]["permission_mode"], "full_access");

    let (status, dispatch) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder [outside-write] write inside checkout under full access"
            }),
        )
        .await;
    assert_eq!(status, 200, "{dispatch}");
    assert_eq!(dispatch["state"], "dispatched", "{dispatch}");

    let done_bot = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    let pending = service.json("/api/approvals?state=pending").await;
    assert_eq!(pending.as_array().unwrap().len(), 0, "{pending}");

    let worker_thread_id = done_bot["worker_thread_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .expect("worker_thread_id populated")
        .to_owned();
    let worker_thread = service
        .json(&format!("/api/threads/{worker_thread_id}"))
        .await;
    assert_eq!(
        worker_thread["lifecycle"]["permission_mode"], "full_access",
        "{worker_thread}"
    );

    let (status, patched_back) = service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    assert_eq!(status, 200, "{patched_back}");
    assert_eq!(patched_back["lifecycle"]["permission_mode"], "supervised");

    let synced_worker = service
        .json(&format!("/api/threads/{worker_thread_id}"))
        .await;
    assert_eq!(
        synced_worker["lifecycle"]["permission_mode"], "supervised",
        "{synced_worker}"
    );
    service.stop().await;
}

#[tokio::test]
async fn supervised_channel_bot_auto_approves_read_only_and_pauses_for_write_approval() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let mut options = crew_options(&launches);
    options
        .env
        .push(("ORBYN_FAKE_WRITE_PATH".to_owned(), "README.md".to_owned()));
    let service = Service::start(&dir.path().join("data"), options);
    let project = service.project(&checkout, true).await;
    let thread = service.thread(&project, "codex").await;

    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([bot_json("builder", "Builder", "builder", "codex", false)]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    let (status, patched) = service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    assert_eq!(status, 200, "{patched}");

    let (status, read_dispatch) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder [approve] check read-only ls"
            }),
        )
        .await;
    assert_eq!(status, 200, "{read_dispatch}");
    assert_eq!(read_dispatch["state"], "dispatched", "{read_dispatch}");

    let read_done = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    let worker_thread_id = read_done["worker_thread_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .expect("worker_thread_id populated")
        .to_owned();
    let pending_after_read = service.json("/api/approvals?state=pending").await;
    assert_eq!(
        pending_after_read.as_array().unwrap().len(),
        0,
        "{pending_after_read}"
    );

    let (status, write_dispatch) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder [outside-write] edit file under supervised"
            }),
        )
        .await;
    assert_eq!(status, 200, "{write_dispatch}");
    assert_eq!(write_dispatch["state"], "dispatched", "{write_dispatch}");

    wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "executing" && bot["status_label"] == "Waiting on approval"
    })
    .await;

    let approval = service.pending().await;
    assert_eq!(approval["thread_id"], worker_thread_id, "{approval}");
    let approval_id = approval["id"].as_str().unwrap();
    let (decide_status, decide_body) = service.decide(approval_id, true).await;
    assert_eq!(decide_status, 200, "{decide_body}");

    wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    service.stop().await;
}

#[tokio::test]
async fn ready_team_thread_hides_legacy_crew_route_and_directs_crew_delegate() {
    use orbyn_contracts::ThreadPostRequest;

    let dir = TempDir::new();
    let lib = library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    config.engines.lookup_latest = false;
    config.engines.claude_program = FAKE.into();
    config.engines.codex_program = FAKE.into();
    config.engines.engine_host = None;

    let core = Arc::new(Core::open(config).unwrap());
    core.mcp.bind_host(&core);
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(lib.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();

    let project = core.new_project("project", false, None).await.unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let repo = PathBuf::from(&project.path);
    std::fs::write(repo.join("README.md"), "# Demo\n").unwrap();
    run_git(&repo, &["config", "user.email", "test@example.com"]);
    run_git(&repo, &["config", "user.name", "Test"]);
    run_git(&repo, &["config", "commit.gpgsign", "false"]);
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "initial"]);

    let lead = core
        .create_thread(CreateThread {
            project_id: Some(project.id.clone()),
            engine: "codex".into(),
            model: None,
            title: Some("Lead".into()),
            worktree: None,
            branch_name_seed: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: BTreeMap::new(),
        })
        .await
        .unwrap();

    let lead_token = core
        .mcp
        .register(McpBinding {
            scope: RunScope {
                run_id: "run-lead-hide".into(),
                thread_id: lead.id.clone(),
                project_id: project.id.clone(),
                engine: "codex".into(),
                family: "codex".into(),
                write_scope: None,
                mode: PermissionMode::Auto,
            },
            permission_prompt: false,
            skills: Vec::new(),
        })
        .unwrap();

    let list_names = |reply: Value| -> Vec<String> {
        reply["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    };

    // Unconfigured: crew_route is visible alongside crew_delegate.
    let before_tools = list_names(
        core.mcp
            .handle(
                &lead_token,
                &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
            )
            .await
            .unwrap()
            .unwrap(),
    );
    assert!(
        before_tools.contains(&"crew_route".to_owned()),
        "{before_tools:?}"
    );
    assert!(
        before_tools.contains(&"crew_delegate".to_owned()),
        "{before_tools:?}"
    );

    let profile = ProjectCrewProfile {
        project_id: project.id.clone(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        work_mode: CrewWorkMode::Isolated,
        roster: vec![
            CrewBotConfig {
                id: "review".into(),
                name: "Review".into(),
                role: CrewBotRole::Reviewer,
                face_shape: BotFaceShape::Hex,
                face_color: "#22C55E".into(),
                provider: "codex".into(),
                model: "default".into(),
                effort: BotEffort::Medium,
                worktree_isolated: false,
                enabled: true,
            },
            CrewBotConfig {
                id: "research".into(),
                name: "Research".into(),
                role: CrewBotRole::Researcher,
                face_shape: BotFaceShape::Circle,
                face_color: "#06B6D4".into(),
                provider: "codex".into(),
                model: "default".into(),
                effort: BotEffort::Medium,
                worktree_isolated: false,
                enabled: true,
            },
            CrewBotConfig {
                id: "build".into(),
                name: "Build".into(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Squircle,
                face_color: "#4F8EF7".into(),
                provider: "codex".into(),
                model: "default".into(),
                effort: BotEffort::Medium,
                worktree_isolated: false,
                enabled: true,
            },
        ],
        max_parallel_bots: 4,
        turn_budget: 20,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        updated_at: None,
    };
    core.crew_save_project_profile(&project.id, profile)
        .await
        .unwrap();

    // Ready + Team: crew_route is hidden in tools/list while crew_delegate remains.
    let team_tools = list_names(
        core.mcp
            .handle(
                &lead_token,
                &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
            )
            .await
            .unwrap()
            .unwrap(),
    );
    assert!(
        !team_tools.contains(&"crew_route".to_owned()),
        "{team_tools:?}"
    );
    assert!(
        team_tools.contains(&"crew_delegate".to_owned()),
        "{team_tools:?}"
    );

    // Chief of Staff context (via live Service + fake codex engine) directs crew_delegate and bans internal subagents + legacy crew_route.
    let service_dir = TempDir::new();
    let launches = service_dir.path().join("launches.jsonl");
    let checkout = init_git_project(&service_dir, "project");
    let service = Service::start(&service_dir.path().join("data"), crew_options(&launches));
    let svc_project = service.project(&checkout, true).await;
    let svc_lead = service.thread(&svc_project, "codex").await;
    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{svc_project}/profile"),
        ready_profile_json(
            &svc_project,
            "team",
            4,
            json!([
                bot_json("review", "Review", "reviewer", "codex", false),
                bot_json("research", "Research", "researcher", "codex", false),
                bot_json("build", "Build", "builder", "codex", false),
            ]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    service.admit(&svc_lead, "inspect and review").await;
    assert_eq!(service.finished(&svc_lead).await, "completed");
    let contexts = codex_thread_instructions(&service);
    let ctx = contexts.last().expect("chief of staff context recorded");
    assert!(ctx.contains("crew_delegate"), "{ctx}");
    assert!(
        ctx.contains("explore") && ctx.contains("task") && ctx.contains("Agent"),
        "{ctx}"
    );
    assert!(ctx.contains("crew_route"), "{ctx}");
    assert!(ctx.contains("`bot`: `review`"), "{ctx}");
    assert!(ctx.contains("`bot`: `research`"), "{ctx}");
    assert!(ctx.contains("`bot`: `build`"), "{ctx}");
    service.stop().await;

    // Direct crew_route call routes cleanly via Ready profile and points to crew_delegate.
    let route_reply = core
        .mcp
        .handle(
            &lead_token,
            &json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "crew_route",
                    "arguments": {
                        "role": "code_review",
                        "brief": {
                            "kind": "review",
                            "outcome": "Review module changes",
                            "inputs": [],
                            "files": [],
                            "allowed_effects": ["read_repo"],
                            "stop_when": ["findings reported"],
                            "budget": { "turns": 8, "minutes": 10 }
                        }
                    }
                }
            }),
        )
        .await
        .unwrap()
        .unwrap();
    let route_json: Value = serde_json::from_str(
        route_reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(route_json["routed"], true, "{route_json}");
    assert_eq!(route_json["delegate_tool"], "crew_delegate", "{route_json}");
    assert_eq!(
        route_json["recommended_bot"]["bot_id"], "review",
        "{route_json}"
    );

    // crew_delegate executes real worker via Ready profile.
    let delegate_reply = core
        .mcp
        .handle(
            &lead_token,
            &json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "crew_delegate",
                    "arguments": {
                        "bot": "review",
                        "prompt": "inspect repository status"
                    }
                }
            }),
        )
        .await
        .unwrap()
        .unwrap();
    assert_ne!(
        delegate_reply["result"]["isError"], true,
        "{delegate_reply}"
    );

    support::poll_until(Duration::from_secs(30), || {
        let bots = core.crew_thread_bots(&lead.id).unwrap();
        std::future::ready(
            bots.bots
                .iter()
                .any(|b| {
                    b.bot_id == "review"
                        && b.state == BotSessionState::Dormant
                        && b.status_label == "Done"
                        && b.queue_depth == 0
                })
                .then_some(()),
        )
    })
    .await
    .expect("crew_delegate review worker never completed");

    // Switching thread to Solo restores crew_route in tools/list.
    let solo_decision = core
        .crew_post_thread_channel(
            &lead.id,
            &ThreadPostRequest {
                project_id: project.id.clone(),
                text: "switch to solo".into(),
                mode: Some(CrewThreadMode::Solo),
                reply_to_task_id: None,
                run_solo_once: false,
                estimated_files: None,
                requires_new_test: false,
                target_bot_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        solo_decision.state,
        orbyn_contracts::ThreadChannelState::CoSDirect
    );

    let solo_tools = list_names(
        core.mcp
            .handle(
                &lead_token,
                &json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/list", "params": {} }),
            )
            .await
            .unwrap()
            .unwrap(),
    );
    assert!(
        solo_tools.contains(&"crew_route".to_owned()),
        "{solo_tools:?}"
    );

    core.runs.shutdown().await;
}
