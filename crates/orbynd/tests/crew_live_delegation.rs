//! Integration tests for the live Chief of Staff coordinator context injection,
//! Crew thread-channel bot drain execution, SSE live updates, failure handling
//! without silent model swap, FIFO / `max_parallel_bots` draining, and `crew_delegate`
//! depth-1 enforcement against the real `orbynd` service and `orbyn-fake-engine`.

mod support;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    BotEffort, BotFaceShape, BotSessionState, CreateThread, CrewBotConfig, CrewBotRole,
    CrewThreadMode, PermissionMode, ProjectCrewProfile, ProjectCrewProfileState, WorkspaceSetup,
};
use orbyn_core::governance::approvals::RunScope;
use orbyn_core::store::Store;
use orbyn_core::tools::mcp::McpBinding;
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};
use support::{FAKE, Options, Service, TempDir, library, run_git};

fn init_git_project(dir: &TempDir, name: &str) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::create_dir_all(&path).unwrap();
    run_git(&path, &["init", "-q", "-b", "main"]);
    run_git(&path, &["config", "user.email", "test@example.com"]);
    run_git(&path, &["config", "user.name", "Test"]);
    run_git(&path, &["config", "commit.gpgsign", "false"]);
    std::fs::write(path.join("README.md"), "# Demo\n").unwrap();
    run_git(&path, &["add", "."]);
    run_git(&path, &["commit", "-q", "-m", "initial"]);
    support::canonical(&path)
}

fn crew_options(launch_file: &Path) -> Options {
    Options {
        env: vec![
            ("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned()),
            (
                "ORBYN_FAKE_LAUNCH_FILE".to_owned(),
                launch_file.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    }
}

async fn put_json(service: &Service, path: &str, body: Value) -> (u16, Value) {
    let mut request = service
        .client
        .put(format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .json(&body);
    if let Some(key) = &service.person_key {
        request = request.header("x-orbyn-person", key);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn ready_profile_json(
    project_id: &str,
    mode: &str,
    max_parallel_bots: u32,
    roster: Value,
) -> Value {
    json!({
        "project_id": project_id,
        "state": "ready",
        "stale_reasons": [],
        "default_thread_mode": mode,
        "roster": roster,
        "max_parallel_bots": max_parallel_bots,
        "turn_budget": 20,
        "cleanup_worktrees": true,
        "max_depth": 1,
        "checks": [],
        "detected_stack": []
    })
}

fn bot_json(id: &str, name: &str, role: &str, provider: &str, isolated: bool) -> Value {
    let effort = if provider == "codex" {
        "medium"
    } else {
        "high"
    };
    json!({
        "id": id,
        "name": name,
        "role": role,
        "face_shape": "squircle",
        "face_color": "#4F8EF7",
        "provider": provider,
        "model": "default",
        "effort": effort,
        "worktree_isolated": isolated,
        "enabled": true
    })
}

fn codex_thread_instructions(service: &Service) -> Vec<String> {
    service
        .launches()
        .into_iter()
        .filter(|launch| launch["mode"] == "codex-thread")
        .filter_map(|launch| {
            let raw = launch["args"].as_array()?.first()?.as_str()?;
            let params: Value = serde_json::from_str(raw).ok()?;
            params["developerInstructions"].as_str().map(str::to_owned)
        })
        .collect()
}

fn codex_turn_prompts(service: &Service) -> Vec<String> {
    service
        .launches()
        .into_iter()
        .filter(|launch| launch["mode"] == "codex-turn")
        .filter_map(|launch| {
            let raw = launch["args"].as_array()?.first()?.as_str()?;
            let params: Value = serde_json::from_str(raw).ok()?;
            params["input"][0]["text"].as_str().map(str::to_owned)
        })
        .collect()
}

async fn wait_for_bot(
    service: &Service,
    thread_id: &str,
    bot_id: &str,
    predicate: impl Fn(&Value) -> bool,
) -> Value {
    for _ in 0..1_200 {
        let bots_resp = service
            .json(&format!("/api/crew/threads/{thread_id}/bots"))
            .await;
        if let Some(bot) = bots_resp["bots"]
            .as_array()
            .and_then(|list| list.iter().find(|entry| entry["bot_id"] == bot_id))
            && predicate(bot)
        {
            return bot.clone();
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let last = service
        .json(&format!("/api/crew/threads/{thread_id}/bots"))
        .await;
    panic!("bot '{bot_id}' on thread '{thread_id}' did not satisfy predicate in time: {last}");
}

#[tokio::test]
async fn team_mode_injects_chief_of_staff_context_and_solo_mode_omits_it() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), crew_options(&launches));
    let project = service.project(&checkout, true).await;
    let lead = service.thread(&project, "codex").await;

    // 1. Unconfigured profile omits Chief of Staff coordinator context.
    service.admit(&lead, "unconfigured prompt").await;
    assert_eq!(service.finished(&lead).await, "completed");
    let contexts = codex_thread_instructions(&service);
    let last_context = contexts.last().expect("unconfigured context recorded");
    assert!(
        !last_context.contains("<chief_of_staff_coordinator>"),
        "{last_context}"
    );

    // 2. Ready profile in Team mode injects <chief_of_staff_coordinator> naming bots and crew_delegate.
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

    let before_team = codex_thread_instructions(&service).len();
    service.admit(&lead, "team mode prompt").await;
    assert_eq!(service.finished(&lead).await, "completed");
    let contexts = codex_thread_instructions(&service);
    assert!(contexts.len() > before_team, "{contexts:?}");
    let team_context = contexts.last().unwrap();
    assert!(
        team_context.contains("<chief_of_staff_coordinator>"),
        "{team_context}"
    );
    assert!(
        team_context.contains("</chief_of_staff_coordinator>"),
        "{team_context}"
    );
    assert!(team_context.contains("Builder"), "{team_context}");
    assert!(team_context.contains("crew_delegate"), "{team_context}");

    // 3. Solo mode omits <chief_of_staff_coordinator>.
    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "solo",
            4,
            json!([bot_json("builder", "Builder", "builder", "codex", false)]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    let before_solo = codex_thread_instructions(&service).len();
    service.admit(&lead, "solo mode prompt").await;
    assert_eq!(service.finished(&lead).await, "completed");
    let contexts = codex_thread_instructions(&service);
    assert!(contexts.len() > before_solo, "{contexts:?}");
    let solo_context = contexts.last().unwrap();
    assert!(
        !solo_context.contains("<chief_of_staff_coordinator>"),
        "{solo_context}"
    );

    // 4. Unconfigured project with run_solo_once omits <chief_of_staff_coordinator>.
    let unconfigured_repo = init_git_project(&dir, "unconfigured-project");
    let unconfigured_project = service.project(&unconfigured_repo, true).await;
    let solo_once_thread = service.thread(&unconfigured_project, "codex").await;
    let (status, post_body) = service
        .send(
            &format!("/api/crew/threads/{solo_once_thread}/channel/post"),
            json!({
                "project_id": unconfigured_project,
                "text": "Explain this module",
                "run_solo_once": true
            }),
        )
        .await;
    assert_eq!(status, 200, "{post_body}");
    assert_eq!(post_body["state"], "cos_direct", "{post_body}");

    let before_solo_once = codex_thread_instructions(&service).len();
    service
        .admit(&solo_once_thread, "run solo once prompt")
        .await;
    assert_eq!(service.finished(&solo_once_thread).await, "completed");
    let contexts = codex_thread_instructions(&service);
    assert!(contexts.len() > before_solo_once, "{contexts:?}");
    let solo_once_context = contexts.last().unwrap();
    assert!(
        !solo_once_context.contains("<chief_of_staff_coordinator>"),
        "{solo_once_context}"
    );

    // 5. Switch back to Team mode and verify child worker threads omit <chief_of_staff_coordinator>.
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

    let before_worker_contexts = codex_thread_instructions(&service).len();
    let before_worker = codex_turn_prompts(&service).len();
    let (status, dispatch) = service
        .send(
            &format!("/api/crew/threads/{lead}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder check child context omission"
            }),
        )
        .await;
    assert_eq!(status, 200, "{dispatch}");
    assert_eq!(dispatch["state"], "dispatched", "{dispatch}");

    wait_for_bot(&service, &lead, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done"
    })
    .await;
    let prompts = codex_turn_prompts(&service);
    assert!(
        prompts[before_worker..]
            .iter()
            .any(|p| p.contains("check child context omission")),
        "missing worker prompt in {prompts:?}"
    );
    let contexts = codex_thread_instructions(&service);
    assert!(contexts.len() > before_worker_contexts, "{contexts:?}");
    for worker_context in &contexts[before_worker_contexts..] {
        assert!(
            !worker_context.contains("<chief_of_staff_coordinator>"),
            "child worker thread must omit chief_of_staff_coordinator: {worker_context}"
        );
    }
    service.stop().await;
}

#[tokio::test]
async fn posting_at_builder_drains_queue_executes_real_worker_and_streams_updates() {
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
            json!([bot_json("builder", "Builder", "builder", "codex", true)]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    let mut sse = service
        .sse(&format!("/api/crew/threads/{thread}/channel/stream"))
        .await;
    let initial = sse.next().await.expect("initial snapshot frame");
    assert_eq!(initial["thread_id"], thread.as_str(), "{initial}");
    assert_eq!(initial["state"], "idle", "{initial}");

    let (status, decision) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder inspect project files"
            }),
        )
        .await;
    assert_eq!(status, 200, "{decision}");
    assert_eq!(decision["state"], "dispatched", "{decision}");

    let mut updates = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let final_frame = loop {
        let remaining = deadline
            .checked_duration_since(tokio::time::Instant::now())
            .expect("timed out waiting for channel SSE completion update");
        let frame = tokio::time::timeout(remaining, sse.next())
            .await
            .expect("SSE stream timed out")
            .expect("SSE stream closed unexpectedly");
        updates.push(frame.clone());
        if frame["bots"].as_array().is_some_and(|list| {
            list.iter().any(|bot| {
                bot["bot_id"] == "builder"
                    && bot["state"] == "dormant"
                    && bot["status_label"] == "Done"
                    && bot["queue_depth"] == 0
            })
        }) {
            break frame;
        }
    };
    assert!(
        !updates.is_empty(),
        "expected live SSE updates for bot execution"
    );
    let sse_bot = final_frame["bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|bot| bot["bot_id"] == "builder")
        .unwrap();
    assert!(
        sse_bot["worker_thread_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty()),
        "{sse_bot}"
    );
    assert!(
        sse_bot["last_summary"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty()),
        "{sse_bot}"
    );

    let polled = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done"
    })
    .await;
    assert_eq!(polled["queue_depth"], 0, "{polled}");
    assert_eq!(
        polled["worker_thread_id"], sse_bot["worker_thread_id"],
        "{polled}"
    );
    assert!(
        polled["last_summary"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty()),
        "{polled}"
    );

    let worker_thread_id = sse_bot["worker_thread_id"]
        .as_str()
        .expect("worker_thread_id present")
        .to_owned();
    let worker_events = service.all_events(&worker_thread_id).await;
    assert!(
        worker_events.iter().any(|event| {
            event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && event["event"]["delta"]
                    .as_str()
                    .is_some_and(|delta| delta.contains("inspect project files"))
        }),
        "expected worker prompt in worker transcript: {worker_events:?}"
    );
    assert!(
        !support::text_of(&worker_events).trim().is_empty(),
        "expected worker assistant output in transcript: {worker_events:?}"
    );

    let saw_bot_result = Cell::new(false);
    let assistant_text = RefCell::new(String::new());
    let events = service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "crew.bot_result" {
                saw_bot_result.set(true);
            }
            if event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && !event["event"]["messageId"]
                    .as_str()
                    .unwrap_or_default()
                    .ends_with(":prompt")
                && let Some(delta) = event["event"]["delta"].as_str()
            {
                assistant_text.borrow_mut().push_str(delta);
            }
            saw_bot_result.get() && assistant_text.borrow().contains("**Builder**")
        })
        .await;
    let bot_result = events
        .iter()
        .find(|event| {
            event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "crew.bot_result"
        })
        .unwrap_or_else(|| panic!("missing crew.bot_result event: {events:?}"));
    assert_eq!(
        bot_result["event"]["value"]["workerThreadId"], sse_bot["worker_thread_id"],
        "{bot_result}"
    );
    assert!(
        assistant_text.borrow().contains("**Builder**"),
        "{}",
        assistant_text.borrow()
    );
    service.stop().await;
}

#[tokio::test]
async fn unavailable_bot_provider_fails_cleanly_without_silent_swap_or_queue_hang() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let temp_claude = dir.path().join("temp-claude");
    #[cfg(unix)]
    std::os::unix::fs::symlink(FAKE, &temp_claude).unwrap();
    #[cfg(not(unix))]
    std::fs::copy(FAKE, &temp_claude).unwrap();

    let mut options = crew_options(&launches);
    options.env.push((
        "ORBYN_CLAUDE_BIN".to_owned(),
        temp_claude.to_string_lossy().into_owned(),
    ));
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), options);
    let project = service.project(&checkout, true).await;
    let thread = service.thread(&project, "codex").await;

    // Confirm Ready while temp_claude is present (populates EngineManager status cache).
    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([bot_json("builder", "Builder", "builder", "claude", false)]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    // Make Builder's provider unavailable before drain without modifying the profile.
    std::fs::remove_file(&temp_claude).unwrap();
    let launches_before = service.launches().len();

    let (status, decision) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder attempt work on unavailable provider"
            }),
        )
        .await;
    assert_eq!(status, 200, "{decision}");
    assert_eq!(decision["state"], "dispatched", "{decision}");

    let failed_bot = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Failed"
    })
    .await;
    assert_eq!(failed_bot["queue_depth"], 0, "{failed_bot}");
    assert!(
        failed_bot["last_error"]
            .as_str()
            .is_some_and(|err| !err.trim().is_empty()),
        "{failed_bot}"
    );

    let saw_bot_result = Cell::new(false);
    let assistant_text = RefCell::new(String::new());
    service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "crew.bot_result" {
                saw_bot_result.set(true);
            }
            if event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && !event["event"]["messageId"]
                    .as_str()
                    .unwrap_or_default()
                    .ends_with(":prompt")
                && let Some(delta) = event["event"]["delta"].as_str()
            {
                assistant_text.borrow_mut().push_str(delta);
            }
            saw_bot_result.get() && assistant_text.borrow().contains("Builder")
        })
        .await;
    assert!(
        assistant_text.borrow().contains("Builder"),
        "{}",
        assistant_text.borrow()
    );

    // NoSilentModelSwap: no fallback provider (such as codex) was ever launched.
    let new_launches = &service.launches()[launches_before..];
    assert!(
        !new_launches
            .iter()
            .any(|launch| launch["mode"] == "codex" || launch["mode"] == "codex-turn"),
        "fallback provider launched unexpectedly: {new_launches:?}"
    );
    service.stop().await;
}

#[tokio::test]
async fn fifo_queue_and_max_parallel_bots_drain_sequentially_without_stranding() {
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
            1,
            json!([
                bot_json("builder", "Builder", "builder", "codex", false),
                bot_json("reviewer", "Reviewer", "reviewer", "claude", false),
            ]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    // 1. Two @Builder requests in a row drain FIFO without stranding.
    let (status, first) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder first sequential task"
            }),
        )
        .await;
    assert_eq!(status, 200, "{first}");
    let (status, second) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder second sequential task"
            }),
        )
        .await;
    assert_eq!(status, 200, "{second}");

    let builder_done = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    assert_eq!(builder_done["queue_depth"], 0, "{builder_done}");

    let result_count = Cell::new(0usize);
    let summary_count = Cell::new(0usize);
    service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "crew.bot_result" {
                result_count.set(result_count.get() + 1);
            }
            if event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && event["event"]["delta"]
                    .as_str()
                    .is_some_and(|d| d.contains("**Builder**"))
            {
                summary_count.set(summary_count.get() + 1);
            }
            result_count.get() >= 2 && summary_count.get() >= 2
        })
        .await;

    // 2. @everyone with max_parallel_bots = 1 drains both enabled bots sequentially.
    let (status, everyone) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@everyone verify sequential parallel cap"
            }),
        )
        .await;
    assert_eq!(status, 200, "{everyone}");

    wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    wait_for_bot(&service, &thread, "reviewer", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;

    let total_results = Cell::new(0usize);
    let all_text = RefCell::new(String::new());
    service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "crew.bot_result" {
                total_results.set(total_results.get() + 1);
            }
            if event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && !event["event"]["messageId"]
                    .as_str()
                    .unwrap_or_default()
                    .ends_with(":prompt")
                && let Some(delta) = event["event"]["delta"].as_str()
            {
                all_text.borrow_mut().push_str(delta);
            }
            total_results.get() >= 4
                && all_text.borrow().contains("**Builder**")
                && all_text.borrow().contains("**Reviewer**")
        })
        .await;
    service.stop().await;
}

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

    let mut finished_bot = None;
    for _ in 0..1_200 {
        let bots = core.crew_thread_bots(&lead.id).unwrap();
        if let Some(bot) = bots.bots.into_iter().find(|b| {
            b.bot_id == "builder"
                && b.state == BotSessionState::Dormant
                && b.status_label == "Done"
                && b.queue_depth == 0
        }) {
            finished_bot = Some(bot);
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let bot = finished_bot.expect("crew_delegate worker never completed");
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

    let mut worker_running = false;
    for _ in 0..1_200 {
        let worker_thread = service
            .json(&format!("/api/threads/{worker_thread_id}"))
            .await;
        if worker_thread["last_run_state"] == "running"
            && worker_thread["active_run"]["state"] == "running"
        {
            worker_running = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        worker_running,
        "worker thread '{worker_thread_id}' never entered running state"
    );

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

#[tokio::test]
async fn unsupported_bot_effort_fails_without_silent_strip_and_drains_follow_up_queue() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), crew_options(&launches));
    let project = service.project(&checkout, true).await;
    let thread = service.thread(&project, "codex").await;

    // Populate codex's known_models cache so Fake Big's supported efforts (medium, xhigh) are known.
    let models = service.json("/api/engines/codex/models").await;
    assert!(
        models["models"]
            .as_array()
            .is_some_and(|list| !list.is_empty()),
        "{models}"
    );

    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([{
                "id": "builder",
                "name": "Builder",
                "role": "builder",
                "face_shape": "squircle",
                "face_color": "#4F8EF7",
                "provider": "codex",
                "model": "default",
                "effort": "high",
                "worktree_isolated": false,
                "enabled": true
            }]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    let launches_before = service.launches().len();
    let post_path = format!("/api/crew/threads/{thread}/channel/post");
    let ((status1, first), (status2, second)) = tokio::join!(
        service.send(
            &post_path,
            json!({
                "project_id": project,
                "text": "@Builder t-1 unsupported effort"
            }),
        ),
        service.send(
            &post_path,
            json!({
                "project_id": project,
                "text": "@Builder t-2 unsupported effort"
            }),
        ),
    );
    assert_eq!(status1, 200, "{first}");
    assert_eq!(first["state"], "dispatched", "{first}");
    assert_eq!(status2, 200, "{second}");
    assert_eq!(second["state"], "dispatched", "{second}");

    let failed_bot = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Failed" && bot["queue_depth"] == 0
    })
    .await;
    assert_eq!(failed_bot["queue_depth"], 0, "{failed_bot}");
    assert!(
        failed_bot["last_error"]
            .as_str()
            .is_some_and(|err| err.contains("Effort")),
        "expected unsupported effort error without silent strip: {failed_bot}"
    );

    let failed_results = Cell::new(0usize);
    let assistant_text = RefCell::new(String::new());
    let events = service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM"
                && event["event"]["name"] == "crew.bot_result"
                && event["event"]["value"]["status"] == "Failed"
            {
                failed_results.set(failed_results.get() + 1);
            }
            if event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && !event["event"]["messageId"]
                    .as_str()
                    .unwrap_or_default()
                    .ends_with(":prompt")
                && let Some(delta) = event["event"]["delta"].as_str()
            {
                assistant_text.borrow_mut().push_str(delta);
            }
            failed_results.get() >= 2 && assistant_text.borrow().matches("**Builder**").count() >= 2
        })
        .await;
    assert_eq!(failed_results.get(), 2, "{events:?}");
    assert!(
        assistant_text.borrow().matches("**Builder**").count() >= 2,
        "{}",
        assistant_text.borrow()
    );

    let new_launches = &service.launches()[launches_before..];
    assert!(
        !new_launches
            .iter()
            .any(|launch| launch["mode"] == "codex-turn"),
        "NoSilentModelSwap must not execute worker turns when effort is unsupported: {new_launches:?}"
    );
    service.stop().await;
}

#[tokio::test]
async fn crew_worker_does_not_swap_explicit_model_to_fallback_model() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), crew_options(&launches));
    let project = service.project(&checkout, true).await;
    let thread = service.thread(&project, "codex").await;

    for unlisted_model in ["DeepSeek V4", "gone"] {
        let (status, err_body) = put_json(
            &service,
            &format!("/api/crew/projects/{project}/profile"),
            ready_profile_json(
                &project,
                "team",
                4,
                json!([{
                    "id": "builder",
                    "name": "Builder",
                    "role": "builder",
                    "face_shape": "squircle",
                    "face_color": "#4F8EF7",
                    "provider": "codex",
                    "model": unlisted_model,
                    "effort": "medium",
                    "worktree_isolated": false,
                    "enabled": true
                }]),
            ),
        )
        .await;
        assert_eq!(status, 400, "{err_body}");
        assert!(
            err_body.to_string().contains("not offered by provider"),
            "expected model validation refusal for '{unlisted_model}', got: {err_body}"
        );
    }

    let (status, prefs) = put_json(
        &service,
        "/api/preferences",
        json!({
            "values": {
                "fallback_model": "fake-small",
                "custom_models": [{ "engine": "codex", "id": "gone" }]
            }
        }),
    )
    .await;
    assert_eq!(status, 200, "{prefs}");

    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([{
                "id": "builder",
                "name": "Builder",
                "role": "builder",
                "face_shape": "squircle",
                "face_color": "#4F8EF7",
                "provider": "codex",
                "model": "gone",
                "effort": "medium",
                "worktree_isolated": false,
                "enabled": true
            }]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    let (status, dispatch) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder check explicit model without fallback swap"
            }),
        )
        .await;
    assert_eq!(status, 200, "{dispatch}");
    assert_eq!(dispatch["state"], "dispatched", "{dispatch}");

    let done_bot = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    let worker_thread_id = done_bot["worker_thread_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .expect("worker_thread_id populated")
        .to_owned();

    let worker_events = service.all_events(&worker_thread_id).await;
    let selection = worker_events
        .iter()
        .rfind(|event| event["event"]["name"] == "engine.selection")
        .expect("engine.selection event logged on worker thread")["event"]["value"]
        .clone();
    assert_eq!(
        selection["model"], "gone",
        "Crew worker must keep explicit model instead of swapping to fallback_model: {selection}"
    );
    assert_eq!(selection["effort"], "medium", "{selection}");
    assert!(
        !worker_events
            .iter()
            .any(|event| event["event"]["name"] == "engine.warning"),
        "Crew worker must not emit fallback warning: {worker_events:?}"
    );
    service.stop().await;
}

#[tokio::test]
async fn crew_probe_proposes_real_model_ids_and_resolves_unique_display_label() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), crew_options(&launches));
    let project = service.project(&checkout, true).await;
    let thread = service.thread(&project, "codex").await;

    let (status, proposal) = service
        .send(
            &format!("/api/crew/projects/{project}/profile/probe"),
            json!({}),
        )
        .await;
    assert_eq!(status, 200, "{proposal}");
    let roster = proposal["profile"]["roster"]
        .as_array()
        .expect("probe returned roster");
    let codex_bot = roster
        .iter()
        .find(|bot| bot["provider"] == "codex")
        .expect("probe included a codex bot");
    assert_eq!(
        codex_bot["model"], "fake-big",
        "probe must propose real codex default model ID: {codex_bot}"
    );
    for bot in roster {
        let model = bot["model"].as_str().unwrap_or_default();
        assert_ne!(model, "Fake Big", "{bot}");
        assert_ne!(model, "DeepSeek V4", "{bot}");
    }

    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([{
                "id": "builder",
                "name": "Builder",
                "role": "builder",
                "face_shape": "squircle",
                "face_color": "#4F8EF7",
                "provider": "codex",
                "model": "Fake Small",
                "effort": "low",
                "worktree_isolated": false,
                "enabled": true
            }]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(
        saved["roster"][0]["model"], "fake-small",
        "saving unique display label must normalize to model ID: {saved}"
    );

    let (status, dispatch) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder run normalized label"
            }),
        )
        .await;
    assert_eq!(status, 200, "{dispatch}");
    assert_eq!(dispatch["state"], "dispatched", "{dispatch}");

    let done_bot = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    let worker_thread_id = done_bot["worker_thread_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .expect("worker_thread_id populated")
        .to_owned();
    let worker_events = service.all_events(&worker_thread_id).await;
    let selection = worker_events
        .iter()
        .rfind(|event| event["event"]["name"] == "engine.selection")
        .expect("engine.selection event logged on worker thread")["event"]["value"]
        .clone();
    assert_eq!(selection["model"], "fake-small", "{selection}");
    service.stop().await;
}

#[tokio::test]
async fn legacy_saved_profile_with_unrecognized_display_label_becomes_stale_and_fails_cleanly() {
    // 1. Real service path: persisted legacy Ready profile transitions Ready -> Stale on read
    // and returns setup_gate with stale_reasons without launching codex-turn.
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&data, crew_options(&launches));
    let project = service.project(&checkout, true).await;
    let thread = service.thread(&project, "codex").await;

    let (status, prefs) = put_json(
        &service,
        "/api/preferences",
        json!({ "values": { "fallback_model": "fake-small" } }),
    )
    .await;
    assert_eq!(status, 200, "{prefs}");
    service.stop().await;

    let legacy_bot = CrewBotConfig {
        id: "builder".into(),
        name: "Builder".into(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".into(),
        provider: "codex".into(),
        model: "DeepSeek V4".into(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
    };
    let legacy_profile = ProjectCrewProfile {
        project_id: project.clone(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        roster: vec![legacy_bot.clone()],
        max_parallel_bots: 4,
        turn_budget: 20,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        updated_at: None,
    };
    {
        let store = Store::open(&data.join("orbyn.sqlite3"), "legacy-fixture").unwrap();
        store
            .save_project_crew_profile(&legacy_profile, "legacy")
            .unwrap();
    }

    let service = Service::start(&data, crew_options(&launches));
    let launches_before = service.launches().len();

    let fetched = service
        .json(&format!("/api/crew/projects/{project}/profile"))
        .await;
    assert_eq!(fetched["state"], "stale", "{fetched}");
    let stale_reasons = fetched["stale_reasons"]
        .as_array()
        .expect("stale_reasons array");
    assert!(
        stale_reasons
            .iter()
            .any(|r| r.as_str().is_some_and(|s| s.contains("DeepSeek V4"))),
        "{fetched}"
    );
    assert_eq!(
        fetched["roster"][0]["model"], "DeepSeek V4",
        "NoSilentModelSwap must preserve configured bot.model: {fetched}"
    );

    let (status, gate_decision) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder should hit setup gate"
            }),
        )
        .await;
    assert_eq!(status, 200, "{gate_decision}");
    assert_eq!(gate_decision["state"], "setup_gate", "{gate_decision}");
    assert!(
        gate_decision["stale_reasons"]
            .as_array()
            .is_some_and(|list| list
                .iter()
                .any(|r| r.as_str().is_some_and(|s| s.contains("DeepSeek V4")))),
        "{gate_decision}"
    );
    let new_launches = &service.launches()[launches_before..];
    assert!(
        !new_launches
            .iter()
            .any(|launch| launch["mode"] == "codex-turn"),
        "setup_gate must not launch any codex-turn: {new_launches:?}"
    );
    service.stop().await;

    // 2. Direct runner drain path: dispatching a legacy unrecognized model hits fail_acquiring
    // with NoSilentModelSwap and queue_depth == 0 without launching a worker turn.
    let core_dir = TempDir::new();
    let lib = library(&core_dir.path().join("library"));
    let mut config = CoreConfig::new(core_dir.path().join("data"), "http://127.0.0.1:1".into());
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
    core.set_preferences(
        None,
        &BTreeMap::from([("fallback_model".into(), json!("fake-small"))]),
    )
    .unwrap();

    let core_project = core.new_project("project", false, None).await.unwrap();
    core.store.trust_project(&core_project.id, "test").unwrap();
    let lead = core
        .create_thread(CreateThread {
            project_id: Some(core_project.id.clone()),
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

    let mut core_legacy_profile = legacy_profile;
    core_legacy_profile.project_id = core_project.id.clone();
    core.store
        .save_project_crew_profile(&core_legacy_profile, "legacy")
        .unwrap();

    core.dispatch_bot_delegation_for_test(
        &lead.id,
        &core_legacy_profile,
        &legacy_bot,
        "run legacy",
    )
    .unwrap();
    core.drain_project_queues_for_test(&core_project.id).await;

    let bots = core.crew_thread_bots(&lead.id).unwrap();
    let failed = bots
        .bots
        .into_iter()
        .find(|b| b.bot_id == "builder")
        .expect("builder summary present");
    assert_eq!(failed.state, BotSessionState::Dormant, "{failed:?}");
    assert_eq!(failed.status_label, "Failed", "{failed:?}");
    assert_eq!(failed.queue_depth, 0, "{failed:?}");
    assert!(failed.worker_thread_id.is_none(), "{failed:?}");
    assert!(
        failed
            .last_error
            .as_deref()
            .is_some_and(|err| err.contains("NoSilentModelSwap") && err.contains("DeepSeek V4")),
        "{failed:?}"
    );
    assert_eq!(
        core.store
            .list_threads(Some(&core_project.id), false)
            .unwrap()
            .len(),
        1,
        "fail_acquiring must not create a worker thread or launch codex-turn"
    );
    core.runs.shutdown().await;
}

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

    let mut finished = false;
    for _ in 0..1_200 {
        let bots = core.crew_thread_bots(&lead.id).unwrap();
        if bots.bots.iter().any(|b| {
            b.bot_id == "review"
                && b.state == BotSessionState::Dormant
                && b.status_label == "Done"
                && b.queue_depth == 0
        }) {
            finished = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(finished, "crew_delegate review worker never completed");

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

#[tokio::test]
async fn plain_messages_in_team_mode_stay_cos_direct_without_spawning_builder() {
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

    let turns_before = codex_turn_prompts(&service).len();

    for text in ["Proceed", "retry this", "continue"] {
        let (status, decision) = service
            .send(
                &format!("/api/crew/threads/{thread}/channel/post"),
                json!({
                    "project_id": project,
                    "text": text,
                }),
            )
            .await;
        assert_eq!(status, 200, "{text}: {decision}");
        assert_eq!(decision["state"], "cos_direct", "{text}: {decision}");
        assert_eq!(
            decision["target"]["kind"], "cos_direct",
            "{text}: {decision}"
        );
        assert_eq!(decision["delegated_bots"], json!([]), "{text}: {decision}");
    }

    let bots_resp = service
        .json(&format!("/api/crew/threads/{thread}/bots"))
        .await;
    assert_eq!(bots_resp["state"], "cos_direct", "{bots_resp}");
    assert_eq!(bots_resp["bots"], json!([]), "{bots_resp}");
    assert_eq!(
        codex_turn_prompts(&service).len(),
        turns_before,
        "plain messages must spawn zero worker turns"
    );

    // Explicit @Builder mention still dispatches and runs a worker normally.
    let (status, mention) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder run after plain messages",
            }),
        )
        .await;
    assert_eq!(status, 200, "{mention}");
    assert_eq!(mention["state"], "dispatched", "{mention}");
    wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    assert!(
        codex_turn_prompts(&service).len() > turns_before,
        "explicit @Builder dispatch should execute a worker turn"
    );

    service.stop().await;
}
