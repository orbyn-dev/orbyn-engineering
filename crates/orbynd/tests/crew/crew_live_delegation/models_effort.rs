use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;

use orbyn_contracts::{
    BotEffort, BotFaceShape, BotSessionState, CreateThread, CrewBotConfig, CrewBotRole,
    CrewThreadMode, CrewWorkMode, ProjectCrewProfile, ProjectCrewProfileState, WorkspaceSetup,
};
use orbyn_core::store::Store;
use orbyn_core::{Core, CoreConfig};
use serde_json::json;

use super::support::{FAKE, Service, TempDir, library};
use super::{crew_options, init_git_project, put_json, ready_profile_json, wait_for_bot};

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
        work_mode: CrewWorkMode::Isolated,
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
