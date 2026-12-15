use std::cell::Cell;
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
use serde_json::json;

use super::support::{self, FAKE, Service, TempDir, library, run_git};
use super::{bot_json, crew_options, init_git_project, put_json, ready_profile_json, wait_for_bot};

#[tokio::test]
async fn crew_delegate_mcp_tool_dispatches_real_worker_and_enforces_depth_one() {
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

    let profile = ProjectCrewProfile {
        project_id: project.id.clone(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        work_mode: CrewWorkMode::Isolated,
        roster: vec![CrewBotConfig {
            id: "builder".into(),
            name: "Builder".into(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Squircle,
            face_color: "#4F8EF7".into(),
            provider: "codex".into(),
            model: "default".into(),
            effort: BotEffort::Medium,
            worktree_isolated: false,
            enabled: true,
        }],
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

    let lead_binding = McpBinding {
        scope: RunScope {
            run_id: "run-lead-delegate".into(),
            thread_id: lead.id.clone(),
            project_id: project.id.clone(),
            engine: "codex".into(),
            family: "codex".into(),
            write_scope: None,
            mode: PermissionMode::Auto,
        },
        permission_prompt: false,
        skills: Vec::new(),
    };

    let (reply, is_error) = core
        .crew_tool_text(
            &lead_binding,
            "crew_delegate",
            &json!({
                "bot": "Builder",
                "prompt": "inspect repository status"
            }),
        )
        .await;
    assert!(!is_error, "crew_delegate failed: {reply}");

    let bot = support::poll_until(Duration::from_secs(30), || {
        let bots = core.crew_thread_bots(&lead.id).unwrap();
        std::future::ready(bots.bots.into_iter().find(|b| {
            b.bot_id == "builder"
                && b.state == BotSessionState::Dormant
                && b.status_label == "Done"
                && b.queue_depth == 0
        }))
    })
    .await
    .expect("crew_delegate worker never completed");
    let worker_thread_id = bot
        .worker_thread_id
        .clone()
        .expect("worker worker_thread_id should be recorded");
    assert!(
        bot.last_summary
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty()),
        "{bot:?}"
    );

    // Depth-1 worker attempting crew_delegate must fail with depth_exceeded.
    let worker_binding = McpBinding {
        scope: RunScope {
            run_id: "run-worker-nested".into(),
            thread_id: worker_thread_id,
            project_id: project.id.clone(),
            engine: "codex".into(),
            family: "codex".into(),
            write_scope: None,
            mode: PermissionMode::Auto,
        },
        permission_prompt: false,
        skills: Vec::new(),
    };
    let (err_reply, err_flag) = core
        .crew_tool_text(
            &worker_binding,
            "crew_delegate",
            &json!({
                "bot": "Builder",
                "prompt": "nested delegation should fail"
            }),
        )
        .await;
    assert!(
        err_flag,
        "nested delegation unexpectedly succeeded: {err_reply}"
    );
    assert!(
        err_reply.contains("depth_exceeded"),
        "expected depth_exceeded refusal, got: {err_reply}"
    );

    core.runs.shutdown().await;
}

#[tokio::test]
async fn direct_target_bot_id_routes_without_mention_reuses_worker_thread_and_steers() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), crew_options(&launches));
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

    // 1. Direct target_bot_id routes plain text without @mention and keeps worker_thread_id when Dormant.
    let (status, first_decision) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "first direct drawer reply",
                "target_bot_id": "builder"
            }),
        )
        .await;
    assert_eq!(status, 200, "{first_decision}");
    assert_eq!(first_decision["state"], "dispatched", "{first_decision}");
    assert_eq!(
        first_decision["target"],
        json!({ "kind": "direct_bot", "bot_id": "builder" }),
        "{first_decision}"
    );
    assert_eq!(first_decision["llm_routing_calls"], 0, "{first_decision}");

    let bot_after_first = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    let worker_thread_id = bot_after_first["worker_thread_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .expect("worker_thread_id populated after settling to dormant")
        .to_owned();

    // 2. Follow-up target_bot_id reuses the exact same worker_thread_id and appends to its transcript.
    let (status, second_decision) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "second direct drawer reply",
                "target_bot_id": "builder"
            }),
        )
        .await;
    assert_eq!(status, 200, "{second_decision}");
    assert_eq!(
        second_decision["target"],
        json!({ "kind": "direct_bot", "bot_id": "builder" }),
        "{second_decision}"
    );
    assert_eq!(second_decision["llm_routing_calls"], 0, "{second_decision}");

    let parent_results = Cell::new(0usize);
    service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "crew.bot_result" {
                parent_results.set(parent_results.get() + 1);
            }
            parent_results.get() >= 2
        })
        .await;

    let bot_after_second = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    assert_eq!(
        bot_after_second["worker_thread_id"].as_str(),
        Some(worker_thread_id.as_str()),
        "{bot_after_second}"
    );

    let finished_after_two = Cell::new(0usize);
    let two_turn_events = service
        .events_until(&worker_thread_id, None, |event| {
            if event["event"]["type"] == "RUN_FINISHED" {
                finished_after_two.set(finished_after_two.get() + 1);
            }
            finished_after_two.get() >= 2
        })
        .await;
    let prompt_deltas: Vec<&str> = two_turn_events
        .iter()
        .filter(|event| {
            event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && event["event"]["messageId"]
                    .as_str()
                    .is_some_and(|id| id.ends_with(":prompt"))
        })
        .filter_map(|event| event["event"]["delta"].as_str())
        .collect();
    assert!(
        prompt_deltas
            .iter()
            .any(|d| d.contains("first direct drawer reply")),
        "{prompt_deltas:?}"
    );
    assert!(
        prompt_deltas
            .iter()
            .any(|d| d.contains("second direct drawer reply")),
        "{prompt_deltas:?}"
    );

    // 3. While an active turn is running, target_bot_id steers live without incrementing queue_depth.
    let (status, hang_decision) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "[hang] wait for live steer",
                "target_bot_id": "builder"
            }),
        )
        .await;
    assert_eq!(status, 200, "{hang_decision}");

    wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "executing"
    })
    .await;

    support::poll_until(Duration::from_secs(30), || async {
        let worker_thread = service
            .json(&format!("/api/threads/{worker_thread_id}"))
            .await;
        (worker_thread["last_run_state"] == "running"
            && worker_thread["active_run"]["state"] == "running")
            .then_some(())
    })
    .await
    .unwrap_or_else(|| panic!("worker thread '{worker_thread_id}' never entered running state"));

    let (status, steer_decision) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "steered live from drawer",
                "target_bot_id": "builder"
            }),
        )
        .await;
    assert_eq!(status, 200, "{steer_decision}");
    assert_eq!(
        steer_decision["target"],
        json!({ "kind": "direct_bot", "bot_id": "builder" }),
        "{steer_decision}"
    );
    assert_eq!(steer_decision["llm_routing_calls"], 0, "{steer_decision}");
    let steered_bot_summary = steer_decision["delegated_bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["bot_id"] == "builder")
        .expect("builder summary in steer decision");
    assert_eq!(
        steered_bot_summary["queue_depth"], 0,
        "live steer must not increment queue_depth: {steered_bot_summary}"
    );

    let parent_results = Cell::new(0usize);
    service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "crew.bot_result" {
                parent_results.set(parent_results.get() + 1);
            }
            parent_results.get() >= 3
        })
        .await;

    let bot_after_steer = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    assert_eq!(
        bot_after_steer["worker_thread_id"].as_str(),
        Some(worker_thread_id.as_str()),
        "{bot_after_steer}"
    );

    let finished_after_steer = Cell::new(0usize);
    let three_turn_events = service
        .events_until(&worker_thread_id, None, |event| {
            if event["event"]["type"] == "RUN_FINISHED" {
                finished_after_steer.set(finished_after_steer.get() + 1);
            }
            finished_after_steer.get() >= 3
        })
        .await;
    assert_eq!(finished_after_steer.get(), 3, "{three_turn_events:?}");

    let steer_msg_id = three_turn_events
        .iter()
        .find_map(|event| {
            if event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && event["event"]["delta"] == "steered live from drawer"
            {
                event["event"]["messageId"].as_str().map(str::to_owned)
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            panic!("missing steered user message in worker events: {three_turn_events:?}")
        });
    assert!(
        three_turn_events.iter().any(|event| {
            event["event"]["type"] == "TEXT_MESSAGE_START"
                && event["event"]["messageId"].as_str() == Some(steer_msg_id.as_str())
                && event["event"]["role"] == "user"
        }),
        "expected steered message with role=user: {three_turn_events:?}"
    );
    assert!(
        three_turn_events.iter().any(|event| {
            event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && event["event"]["delta"]
                    .as_str()
                    .is_some_and(|d| d.contains("steered: steered live from drawer"))
        }),
        "expected fake engine steered reply in worker events: {three_turn_events:?}"
    );

    service.stop().await;
}
