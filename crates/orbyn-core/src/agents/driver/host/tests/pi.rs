//! The Pi family on the engine host: the flag that selects it, the one mode it offers, and one real run through
//! the stand-in host proving `open`, `send`, Pi's own events, the `session` frame and `runDone` become the timeline
//! with no permission or question frame (Pi has no approval gate). Nothing here runs a real `pi`.

use std::sync::Arc;

use orbyn_contracts::{AgUiEvent, CustomEngine, EngineTier, PermissionMode};

use super::{fast, standin_family, start};
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::host::delta::DeltaMapper;
use crate::agents::driver::host::{HostConfig, HostDriver, HostHub};
use crate::agents::driver::{EngineDriver, EngineEvent, EngineOutcome};

/// A Pi run with no MCP endpoint: nothing is written for the extension (its own tests below give the run a folder).
fn spec(prompt: &str) -> crate::agents::driver::RunSpec {
    let mut run = super::spec(prompt);
    run.mcp_url = None;
    run
}

fn inner() -> Arc<dyn EngineDriver> {
    let known = crate::agents::engines::known::known_engine("pi").expect("pi is a known engine");
    Arc::new(AcpDriver::known(known.as_custom(), known))
}

fn text(events: &[EngineEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::TextMessageContent { delta, .. }) => Some(delta.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn the_pi_flag_wraps_the_family_and_offers_no_approvals_only() {
    use crate::agents::driver::host::{HostState, NotUsed};

    assert!(
        DeltaMapper::for_family("pi").is_some(),
        "the core maps Pi deltas"
    );
    let rust = inner();
    // Even the Rust driver for a program that cannot ask offers the one mode.
    assert_eq!(
        rust.descriptor().capabilities.permission_modes,
        [PermissionMode::NoApprovals]
    );
    let default_on = HostConfig::from_env(Some("/x/orbyn-engine-host".into()), Some("0")).unwrap();
    assert!(default_on.pi && default_on.cursor && default_on.acp);
    for raw in [None, Some(""), Some("1"), Some("true")] {
        assert!(
            default_on.clone().with_pi(raw).pi,
            "Pi stays on for {raw:?}"
        );
    }
    for raw in [Some("0"), Some("false")] {
        let off = default_on.clone().with_pi(raw);
        assert!(!off.pi, "Pi opts out for {raw:?}");
        let hub = HostHub::new(&off);
        assert!(hub.knows("pi") && !hub.runs_on_host("pi"));
        assert!(Arc::ptr_eq(
            &hub.wrap("pi", rust.clone(), "pi".into()),
            &rust
        ));
        if !cfg!(all(target_os = "macos", target_arch = "x86_64")) {
            let status = hub
                .statuses()
                .await
                .into_iter()
                .find(|status| status.family == "pi")
                .expect("the pi family is listed");
            assert_eq!(status.state, HostState::NotUsed(NotUsed::FlagOff));
        }
    }
    let hub = HostHub::new(&default_on);
    assert!(hub.knows("pi") && hub.knows("cursor"));
    if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        return;
    }
    assert!(hub.runs_on_host("pi"));
    let hosted = hub.wrap("pi", rust.clone(), "pi".into());
    assert!(!Arc::ptr_eq(&hosted, &rust), "the default-on flag wraps Pi");
    assert_eq!(
        hosted.descriptor().capabilities.permission_modes,
        [PermissionMode::NoApprovals]
    );
}

#[tokio::test]
async fn a_pi_run_maps_open_send_events_and_run_done_through_the_host_without_asking() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    // The core's own flag decides the host's: the stand-in sees the family argument, the real host the env var.
    let driver = HostDriver::new(
        Arc::new(AcpDriver::new(CustomEngine {
            id: "pi".into(),
            name: "Pi".into(),
            tier: EngineTier::Acp,
            target: "pi".into(),
            args: Vec::new(),
        })),
        rig.pool.clone(),
        "/people/bin/pi".into(),
    );
    let mut run = spec("hello pi");
    run.mode = PermissionMode::NoApprovals;
    run.model = Some("openrouter/deepseek/deepseek-v4-flash".into());
    run.effort = Some("high".into());
    let (events, outcome) = start(&driver, run)
        .await
        .expect("the host accepted the Pi run")
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    assert_eq!(text(&events), "pi says hello");
    let reasoning: String = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::ReasoningMessageContent { delta, .. }) => {
                Some(delta.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(reasoning, "Looking");
    assert!(events.iter().any(|event| matches!(
        event,
        EngineEvent::Agui(AgUiEvent::ToolCallStart { tool_call_name, .. }) if tool_call_name == "bash"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        EngineEvent::Agui(AgUiEvent::ToolCallResult { content, .. }) if content == "a.txt"
    )));
    // The session file path is the engine session, and the turn id is Pi's first user entry.
    assert!(events.iter().any(|event| matches!(
        event,
        EngineEvent::Session(id) if id.ends_with("run-1.jsonl")
    )));
    assert!(
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Turn(id) if id == "pi-entry-1"))
    );
    assert!(events.iter().any(|event| matches!(
        event,
        EngineEvent::Usage(usage) if usage.total_tokens == Some(10)
    )));

    let log = rig.log();
    let open = log
        .iter()
        .find(|request| request["type"] == "open")
        .expect("an open");
    assert_eq!(open["operation"], "create");
    let kinds: Vec<&str> = log
        .iter()
        .filter_map(|request| request["type"].as_str())
        .collect();
    assert!(kinds.contains(&"send"));
    assert!(!kinds.contains(&"permission") && !kinds.contains(&"question"));
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn the_options_name_the_persons_own_pi_program_and_its_model_and_thinking_level() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "/people/bin/pi".into());
    let mut run = spec("options");
    run.model = Some("openrouter/deepseek/deepseek-v4-flash".into());
    run.effort = Some("high".into());
    start(&driver, run).await.unwrap().outcome().await;
    let raw: Vec<serde_json::Value> = rig
        .raw()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let open = raw
        .iter()
        .find(|request| request["type"] == "open")
        .unwrap();
    assert_eq!(open["options"]["piPath"], "/people/bin/pi");
    assert_eq!(
        open["options"]["model"],
        "openrouter/deepseek/deepseek-v4-flash"
    );
    assert_eq!(open["options"]["effort"], "high");
    assert!(
        open["options"].get("mcpServers").is_none(),
        "Pi gets Orbyn's tools through its extension, not an mcpServers option"
    );
    assert!(open["options"].get("extensionPath").is_none());
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_session_file_that_moved_is_the_one_the_next_resume_names() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "pi".into());
    let (events, outcome) = start(&driver, spec("[pi-moved]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let sessions: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Session(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        sessions.last().is_some_and(|last| last.ends_with(".moved")),
        "the session frame's file is the last one named: {sessions:?}"
    );
    rig.pool.shutdown().await;
}

/// The core's own rules over a Pi driver whose host is the stand-in: Supervised is refused with the reason, and
/// No approvals starts a run through the host that finishes.
#[tokio::test]
async fn supervised_is_refused_with_the_reason_and_no_approvals_runs_through_the_host() {
    use orbyn_contracts::{CreateThread, RunState, UpdateThread};

    use crate::Core;
    use crate::app::CoreConfig;
    use crate::error::CoreError;
    use crate::testing::TempDir;

    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    core.engines.register(Arc::new(HostDriver::new(
        inner(),
        rig.pool.clone(),
        "pi".into(),
    )));
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core.new_project("project", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id.clone()),
            engine: "pi".into(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: std::collections::BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap()
        .id;
    let save = |mode: PermissionMode| {
        let patch = UpdateThread {
            permission_mode: Some(mode),
            ..Default::default()
        };
        core.store.update_thread(&thread, &patch, "t").unwrap();
    };
    // The notice comes first, as for every engine that never asks.
    save(PermissionMode::Supervised);
    let first = core.runs.admit(&thread, "go", "t").unwrap_err();
    assert!(
        matches!(&first, CoreError::EngineRefused { code, .. } if *code == "engine_notice_required"),
        "{first:?}"
    );
    core.engines
        .acknowledge_notice(&project.id, "pi", "person")
        .unwrap();
    for mode in [PermissionMode::Supervised, PermissionMode::AutoEdits] {
        save(mode);
        match core.runs.admit(&thread, "go", "t").unwrap_err() {
            CoreError::EngineRefused {
                code,
                message,
                fields,
            } => {
                assert_eq!(code, "engine_mode_refused");
                assert!(
                    message.starts_with("Pi never asks before it acts"),
                    "{message}"
                );
                assert_eq!(fields["allowed"], serde_json::json!(["no_approvals"]));
            }
            other => panic!("expected the typed refusal, got {other:?}"),
        }
    }
    assert!(core.store.thread(&thread).unwrap().active_run.is_none());
    save(PermissionMode::NoApprovals);
    let run = core.runs.admit(&thread, "[pi] go", "t").unwrap();
    let mut state = core.store.run(&run.id).unwrap().state;
    for _ in 0..4000 {
        state = core.store.run(&run.id).unwrap().state;
        if state.is_terminal() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(state, RunState::Completed);
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_steer_reaches_the_pi_host_and_a_refusal_is_reported_against_its_message() {
    use crate::agents::driver::SteerMessage;
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "pi".into());
    let started = start(&driver, spec("[pi-hang]")).await.unwrap();
    let input = started.handle.input.clone().unwrap();
    for (id, prompt) in [("m-ok", "fine"), ("m-bad", "please reject")] {
        input
            .send(SteerMessage {
                message_id: id.into(),
                prompt: prompt.into(),
            })
            .unwrap();
    }
    let mut events = started.events;
    let failed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            match events.recv().await {
                Some(EngineEvent::SteerFailed(steer)) => return steer,
                Some(_) => {}
                None => panic!("the event stream closed before SteerFailed"),
            }
        }
    })
    .await
    .expect("no SteerFailed");
    assert_eq!(failed.message_id, "m-bad");
    assert!(
        rig.log()
            .iter()
            .any(|r| r["type"] == "steer" && r["text"] == "fine")
    );
    started.handle.cancel.cancel();
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn pi_is_sent_the_workspace_context_with_the_prompt_and_a_resume_keeps_its_session_file() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "pi".into());
    let mut run = spec("ask");
    run.resume = Some("/pi/sessions/earlier.jsonl".into());
    let (events, outcome) = start(&driver, run).await.unwrap().outcome().await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let raw: Vec<serde_json::Value> = rig
        .raw()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let send = raw.iter().find(|r| r["type"] == "send").expect("a send");
    assert_eq!(
        send["message"], "context\n\nask",
        "Pi has no context channel"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            EngineEvent::Session(id) if id == "/pi/sessions/earlier.jsonl"
        )),
        "the resumed session file is the one reported"
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn pi_advertises_orbyns_mcp_tools_because_its_extension_carries_them() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "pi".into());
    let capabilities = driver.descriptor().capabilities;
    assert!(capabilities.mcp, "an MCP endpoint is minted for Pi");
    assert_eq!(
        capabilities.skill_delivery,
        inner().descriptor().capabilities.skill_delivery,
        "the skill tools Pi's engine offers come with the endpoint"
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_pi_run_with_an_mcp_endpoint_opens_with_the_hash_checked_extension_and_no_token_in_the_frame()
 {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let folder = crate::testing::TempDir::new();
    let driver = HostDriver::new(inner(), rig.pool.clone(), "pi".into());
    let mut run = super::spec("tools");
    run.run_dir = folder.path().to_path_buf();
    run.mcp_url = Some("http://127.0.0.1:7/mcp/never-in-a-frame".into());
    start(&driver, run).await.unwrap().outcome().await;
    let raw = rig.raw();
    assert!(
        !raw.contains("never-in-a-frame"),
        "the token reaches no frame"
    );
    let open = raw
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|request| request["type"] == "open")
        .unwrap();
    let path = std::path::PathBuf::from(open["options"]["extensionPath"].as_str().unwrap());
    assert_eq!(path, folder.path().join("orbyn-mcp.mjs"));
    assert_eq!(
        open["options"]["extensionSha256"],
        crate::util::sha256_hex(&std::fs::read(&path).unwrap())
    );
    assert_eq!(
        open["options"]["extensionEnv"]["ORBYN_PI_MCP_ENDPOINT_FILE"],
        folder
            .path()
            .join("acp-mcp-endpoint")
            .to_string_lossy()
            .as_ref()
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_pi_instances_configured_launch_arguments_reach_the_host_at_open() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "pi".into())
        .with_args(vec!["--account".into(), "work".into()]);
    start(&driver, spec("args")).await.unwrap().outcome().await;
    let raw: Vec<serde_json::Value> = rig
        .raw()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let open = raw
        .iter()
        .find(|request| request["type"] == "open")
        .unwrap();
    assert_eq!(
        open["options"]["args"],
        serde_json::json!(["--account", "work"])
    );
    rig.pool.shutdown().await;
}

fn pi_driver(rig: &super::Rig) -> HostDriver {
    HostDriver::new(inner(), rig.pool.clone(), "/people/bin/pi".into())
        .with_args(vec!["--offline".into(), "--verbose".into()])
}

#[tokio::test]
async fn pi_models_come_from_the_host_with_their_thinking_levels_as_efforts() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let catalog = pi_driver(&rig)
        .models()
        .await
        .unwrap()
        .expect("Pi answers a catalog");
    assert_eq!(
        catalog
            .models
            .iter()
            .map(|model| (model.id.as_str(), model.label.as_str()))
            .collect::<Vec<_>>(),
        [
            ("anthropic/claude-sonnet-4", "Claude Sonnet 4"),
            ("openrouter/plain", "Plain")
        ]
    );
    let effort = &catalog.models[0].options[0];
    assert_eq!(effort.id, "effort");
    assert_eq!(
        effort
            .values
            .iter()
            .map(|value| (value.id.as_str(), value.label.as_str(), value.default))
            .collect::<Vec<_>>(),
        [
            ("low", "Low", false),
            ("medium", "Medium", true),
            ("high", "High", false),
            ("xhigh", "Extra High", false)
        ]
    );
    assert!(catalog.models[0].is_default && !catalog.models[1].is_default);
    assert!(catalog.models[1].options.is_empty());
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn the_pi_models_request_names_the_persons_program_and_arguments_in_a_private_folder() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    pi_driver(&rig).models().await.unwrap();
    let request = rig
        .raw()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|line| line["type"] == "models")
        .expect("models went to the host");
    assert_eq!(request["piPath"], "/people/bin/pi");
    assert_eq!(
        request["args"],
        serde_json::json!(["--offline", "--verbose"])
    );
    assert!(
        request["cwd"]
            .as_str()
            .is_some_and(|cwd| cwd.contains("orbyn-probe-"))
    );
    assert!(request.get("sessionId").is_none());
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_failed_pi_models_request_is_an_error_not_an_empty_list() {
    let Some(rig) = standin_family("pi", &[("STANDIN_PI_MODELS_FAIL", "1")], fast()) else {
        return;
    };
    let error = pi_driver(&rig)
        .models()
        .await
        .expect_err("the failure must reach the caller");
    assert!(
        error.to_string().contains("Invalid model inventory"),
        "the engine's own message is shown: {error}"
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_host_without_the_models_capability_leaves_pi_with_no_catalog() {
    let Some(rig) = standin_family("pi", &[("STANDIN_CAPS", "steer,rollback")], fast()) else {
        return;
    };
    assert!(pi_driver(&rig).models().await.unwrap().is_none());
    rig.pool.shutdown().await;
}

#[test]
fn pi_keeps_turn_overrides_while_acp_does_not() {
    use crate::agents::driver::host::{HostAcpAgent, HostSpec, Pool, acp};
    use crate::agents::selection;
    use orbyn_contracts::ModelSelection;

    let dummy_spec = |family: &str| HostSpec {
        program: "node".into(),
        args: Vec::new(),
        env: Vec::new(),
        instance: format!("test-{family}"),
    };
    let pi_pool = Pool::new("pi", dummy_spec("pi"), fast(), None);
    let acp_pool = Pool::new("acp", dummy_spec("acp"), fast(), None);
    let rust_pi = inner();
    assert!(!rust_pi.keeps_turn_overrides());

    let pi_host = HostDriver::new(rust_pi.clone(), pi_pool, "pi".into());
    assert!(pi_host.keeps_turn_overrides());

    let acp_host = HostDriver::for_acp(
        rust_pi,
        acp_pool,
        HostAcpAgent::new("default", "agent", Vec::new(), Vec::new(), None),
    );
    assert!(!acp_host.keeps_turn_overrides());

    // Non-active reasoning models in Pi's catalog carry efforts without defaultEffort so
    // `set_model` resets thinking inside Pi instead of forcing an old default.
    let catalog = acp::catalog(&serde_json::json!({
        "models": [
            {
                "id": "anthropic/claude-sonnet-4",
                "name": "Claude Sonnet 4",
                "isDefault": true,
                "efforts": [
                    { "id": "low", "label": "Low" },
                    { "id": "medium", "label": "Medium", "isDefault": true },
                    { "id": "high", "label": "High" }
                ],
                "defaultEffort": "medium"
            },
            {
                "id": "openai/o3",
                "name": "o3",
                "isDefault": false,
                "efforts": [
                    { "id": "low", "label": "Low" },
                    { "id": "high", "label": "High" }
                ]
            }
        ]
    }))
    .models;
    let engine_models = orbyn_contracts::EngineModels {
        engine: "pi".into(),
        source: "engine".into(),
        models: catalog,
        error: None,
        checked_at: String::new(),
        fallback: false,
        options: Vec::new(),
        agents: Vec::new(),
        output_styles: Vec::new(),
        output_style: None,
        remembered: None,
    };

    let empty = selection::with_defaults(&engine_models, &ModelSelection::default());
    assert_eq!(empty.model.as_deref(), Some("anthropic/claude-sonnet-4"));
    assert_eq!(empty.effort.as_deref(), Some("medium"));

    let active_no_effort = selection::with_defaults(
        &engine_models,
        &ModelSelection {
            model: Some("anthropic/claude-sonnet-4".into()),
            effort: None,
            options: Default::default(),
        },
    );
    assert_eq!(active_no_effort.effort.as_deref(), Some("medium"));

    let non_active_no_default_effort = selection::with_defaults(
        &engine_models,
        &ModelSelection {
            model: Some("openai/o3".into()),
            effort: None,
            options: Default::default(),
        },
    );
    assert_eq!(
        non_active_no_default_effort.model.as_deref(),
        Some("openai/o3")
    );
    assert_eq!(non_active_no_default_effort.effort, None);
}

async fn open_pi_core(rig: &super::Rig) -> (crate::Core, String, crate::testing::TempDir) {
    use crate::Core;
    use crate::app::CoreConfig;
    use crate::testing::TempDir;

    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    core.engines.register(Arc::new(HostDriver::new(
        inner(),
        rig.pool.clone(),
        "pi".into(),
    )));
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core.new_project("project", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    core.engines
        .acknowledge_notice(&project.id, "pi", "person")
        .unwrap();
    (core, project.id, dir)
}

async fn run_pi_turn(core: &crate::Core, thread: &str, prompt: &str) -> orbyn_contracts::RunState {
    let run = core.runs.admit(thread, prompt, "t").unwrap();
    for _ in 0..4000 {
        let state = core.store.run(&run.id).unwrap().state;
        if state.is_terminal() {
            return state;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("Pi run {} never ended", run.id);
}

fn raw_requests(rig: &super::Rig) -> Vec<serde_json::Value> {
    rig.raw()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn thread_custom_events(core: &crate::Core, thread: &str, name: &str) -> Vec<serde_json::Value> {
    core.store
        .events_after(thread, 0, 200)
        .unwrap()
        .into_iter()
        .filter_map(|event| match event.event {
            AgUiEvent::Custom {
                name: event_name,
                value,
            } if event_name == name => Some(value),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn pi_default_model_and_thinking_defaults_are_sent_and_non_active_models_leave_effort_unset()
{
    use orbyn_contracts::{CreateThread, RunState, UpdateThread};

    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let (core, project_id, _dir) = open_pi_core(&rig).await;
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project_id),
            engine: "pi".into(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: std::collections::BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap()
        .id;
    core.store
        .update_thread(
            &thread,
            &UpdateThread {
                permission_mode: Some(PermissionMode::NoApprovals),
                ..Default::default()
            },
            "t",
        )
        .unwrap();

    // Turn 1: no model or effort chosen -> fills Pi catalog's isDefault model and defaultEffort.
    assert_eq!(
        run_pi_turn(&core, &thread, "[pi] default").await,
        RunState::Completed
    );
    let selections = thread_custom_events(&core, &thread, "engine.selection");
    assert_eq!(
        selections.last().unwrap(),
        &serde_json::json!({
            "model": "anthropic/claude-sonnet-4",
            "effort": "medium"
        })
    );
    let requests = raw_requests(&rig);
    let opens: Vec<_> = requests.iter().filter(|r| r["type"] == "open").collect();
    let sends: Vec<_> = requests.iter().filter(|r| r["type"] == "send").collect();
    assert_eq!(opens[0]["options"]["model"], "anthropic/claude-sonnet-4");
    assert_eq!(opens[0]["options"]["effort"], "medium");
    assert_eq!(sends[0]["options"]["model"], "anthropic/claude-sonnet-4");
    assert_eq!(sends[0]["options"]["effort"], "medium");

    // Turn 2: explicit thinking level overrides defaultEffort.
    core.store
        .update_thread(
            &thread,
            &UpdateThread {
                model: Some("anthropic/claude-sonnet-4".into()),
                effort: Some("high".into()),
                ..Default::default()
            },
            "t",
        )
        .unwrap();
    assert_eq!(
        run_pi_turn(&core, &thread, "[pi] high").await,
        RunState::Completed
    );
    let selections = thread_custom_events(&core, &thread, "engine.selection");
    assert_eq!(
        selections.last().unwrap(),
        &serde_json::json!({
            "model": "anthropic/claude-sonnet-4",
            "effort": "high"
        })
    );
    let requests = raw_requests(&rig);
    let sends: Vec<_> = requests.iter().filter(|r| r["type"] == "send").collect();
    assert_eq!(sends[1]["options"]["effort"], "high");

    // Turn 3: non-active model with no defaultEffort leaves effort unset so Pi resets thinking on set_model.
    core.store
        .update_thread(
            &thread,
            &UpdateThread {
                model: Some("openrouter/plain".into()),
                effort: Some(String::new()),
                ..Default::default()
            },
            "t",
        )
        .unwrap();
    assert_eq!(
        run_pi_turn(&core, &thread, "[pi] plain").await,
        RunState::Completed
    );
    let selections = thread_custom_events(&core, &thread, "engine.selection");
    assert_eq!(
        selections.last().unwrap(),
        &serde_json::json!({
            "model": "openrouter/plain"
        })
    );
    let requests = raw_requests(&rig);
    let opens: Vec<_> = requests.iter().filter(|r| r["type"] == "open").collect();
    let sends: Vec<_> = requests.iter().filter(|r| r["type"] == "send").collect();
    assert_eq!(opens[2]["options"]["model"], "openrouter/plain");
    assert!(opens[2]["options"].get("effort").is_none());
    assert_eq!(sends[2]["options"]["model"], "openrouter/plain");
    assert!(sends[2]["options"].get("effort").is_none());

    // Turn 4: clearing back to default fills isDefault model and defaultEffort again.
    core.store
        .update_thread(
            &thread,
            &UpdateThread {
                model: Some(String::new()),
                effort: Some(String::new()),
                ..Default::default()
            },
            "t",
        )
        .unwrap();
    assert_eq!(
        run_pi_turn(&core, &thread, "[pi] reset").await,
        RunState::Completed
    );
    let selections = thread_custom_events(&core, &thread, "engine.selection");
    assert_eq!(
        selections.last().unwrap(),
        &serde_json::json!({
            "model": "anthropic/claude-sonnet-4",
            "effort": "medium"
        })
    );
    rig.pool.shutdown().await;
    drop(core);
}

#[tokio::test]
async fn pi_fallback_model_runs_when_selected_model_is_gone_and_keeps_unconfigured_contract() {
    use orbyn_contracts::{CreateThread, RunState, UpdateThread};

    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let (core, project_id, _dir) = open_pi_core(&rig).await;
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project_id.clone()),
            engine: "pi".into(),
            model: Some("retired/model".into()),
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: Some("high".into()),
            options: std::collections::BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap()
        .id;
    core.store
        .update_thread(
            &thread,
            &UpdateThread {
                permission_mode: Some(PermissionMode::NoApprovals),
                ..Default::default()
            },
            "t",
        )
        .unwrap();

    // Without fallback_model set, an unlisted model is left untouched (no silent override).
    assert_eq!(
        run_pi_turn(&core, &thread, "[pi] no-fallback").await,
        RunState::Completed
    );
    assert!(thread_custom_events(&core, &thread, "engine.warning").is_empty());
    assert_eq!(
        thread_custom_events(&core, &thread, "engine.selection")
            .last()
            .unwrap(),
        &serde_json::json!({
            "model": "retired/model",
            "effort": "high"
        })
    );

    // With fallback_model set to Pi's default reasoning model, the turn runs on it with its defaultEffort.
    core.set_preferences(
        Some(&project_id),
        &std::collections::BTreeMap::from([(
            "fallback_model".into(),
            serde_json::json!("anthropic/claude-sonnet-4"),
        )]),
    )
    .unwrap();
    assert_eq!(
        run_pi_turn(&core, &thread, "[pi] fallback-default").await,
        RunState::Completed
    );
    let warnings = thread_custom_events(&core, &thread, "engine.warning");
    assert_eq!(warnings.len(), 1);
    let warning = warnings[0]["message"].as_str().unwrap();
    assert!(
        warning.contains("retired/model") && warning.contains("anthropic/claude-sonnet-4"),
        "{warning}"
    );
    assert_eq!(
        thread_custom_events(&core, &thread, "engine.selection")
            .last()
            .unwrap(),
        &serde_json::json!({
            "model": "anthropic/claude-sonnet-4",
            "effort": "medium"
        })
    );
    let requests = raw_requests(&rig);
    let sends: Vec<_> = requests.iter().filter(|r| r["type"] == "send").collect();
    assert_eq!(sends[1]["options"]["model"], "anthropic/claude-sonnet-4");
    assert_eq!(sends[1]["options"]["effort"], "medium");
    let kept = core.store.thread(&thread).unwrap();
    assert_eq!(kept.model.as_deref(), Some("retired/model"));
    assert_eq!(kept.effort.as_deref(), Some("high"));

    // With fallback_model set to a model with no defaultEffort, old effort is dropped and effort stays unset.
    core.set_preferences(
        Some(&project_id),
        &std::collections::BTreeMap::from([(
            "fallback_model".into(),
            serde_json::json!("openrouter/plain"),
        )]),
    )
    .unwrap();
    assert_eq!(
        run_pi_turn(&core, &thread, "[pi] fallback-plain").await,
        RunState::Completed
    );
    assert_eq!(
        thread_custom_events(&core, &thread, "engine.selection")
            .last()
            .unwrap(),
        &serde_json::json!({
            "model": "openrouter/plain"
        })
    );
    let requests = raw_requests(&rig);
    let sends: Vec<_> = requests.iter().filter(|r| r["type"] == "send").collect();
    assert_eq!(sends[2]["options"]["model"], "openrouter/plain");
    assert!(sends[2]["options"].get("effort").is_none());
    rig.pool.shutdown().await;
    drop(core);
}
