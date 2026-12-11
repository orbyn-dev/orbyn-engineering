//! The Cursor family on the engine host: the flag that selects it, and one real run through
//! the stand-in host proving `open`, `send`, `delta` and `runDone` become the Cursor
//! timeline without a permission or question frame (Cursor never asks before acting).

use std::sync::Arc;

use orbyn_contracts::{AgUiEvent, CustomEngine, EngineTier};
use serde_json::json;

use super::{fast, spec, standin_family, start};
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::host::delta::DeltaMapper;
use crate::agents::driver::host::{HostConfig, HostDriver, HostHub};
use crate::agents::driver::{EngineDriver, EngineEvent, EngineOutcome};

fn inner() -> Arc<dyn EngineDriver> {
    Arc::new(AcpDriver::new(CustomEngine {
        id: "cursor".into(),
        name: "Cursor".into(),
        tier: EngineTier::Acp,
        target: std::env::current_exe()
            .expect("the test binary has a path")
            .to_string_lossy()
            .into_owned(),
        args: Vec::new(),
    }))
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

fn reasoning(events: &[EngineEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::ReasoningMessageContent { delta, .. }) => {
                Some(delta.as_str())
            }
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn the_cursor_flag_wraps_the_family_and_the_host_maps_it() {
    use crate::agents::driver::host::{HostState, NotUsed};

    assert!(
        DeltaMapper::for_family("cursor").is_some(),
        "the core maps Cursor deltas now"
    );
    let rust = inner();
    let default_on = HostConfig::from_env(Some("/x/orbyn-engine-host".into()), Some("0")).unwrap();
    assert!(default_on.cursor, "Cursor is on by default");
    for raw in [None, Some(""), Some("1"), Some("true")] {
        assert!(
            default_on.clone().with_cursor(raw).cursor,
            "Cursor stays on for {raw:?}"
        );
    }
    for raw in [Some("0"), Some("false")] {
        let off = default_on.clone().with_cursor(raw);
        assert!(!off.cursor, "Cursor opts out for {raw:?}");
        let hub = HostHub::new(&off);
        assert!(hub.knows("cursor"));
        assert!(!hub.runs_on_host("cursor"));
        assert!(Arc::ptr_eq(
            &hub.wrap("cursor", rust.clone(), "cursor-agent".into()),
            &rust
        ));
        if !cfg!(all(target_os = "macos", target_arch = "x86_64")) {
            let status = hub
                .statuses()
                .await
                .into_iter()
                .find(|status| status.family == "cursor")
                .expect("the cursor family is listed");
            assert_eq!(status.state, HostState::NotUsed(NotUsed::FlagOff));
        }
    }
    let hub = HostHub::new(&default_on);
    assert!(hub.knows("cursor"));
    if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        return;
    }
    assert!(hub.runs_on_host("cursor"));
    assert!(
        !Arc::ptr_eq(
            &hub.wrap("cursor", rust.clone(), "cursor-agent".into()),
            &rust
        ),
        "the default-on flag wraps Cursor"
    );
}

#[tokio::test]
async fn a_cursor_run_maps_open_send_deltas_and_run_done_through_the_host() {
    let Some(rig) = standin_family("cursor", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "cursor-agent".into());
    let (events, outcome) = start(&driver, spec("[cursor]"))
        .await
        .expect("the host accepted the Cursor run")
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);

    assert_eq!(text(&events), "hello world");
    assert_eq!(reasoning(&events), "Looking");
    assert!(
        !text(&events).contains("must not show"),
        "an unknown update says nothing"
    );
    assert!(
        !text(&events).contains("echo:"),
        "the stand-in's fake-family text never appears"
    );

    let starts: Vec<(&str, &str)> = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            }) => Some((tool_call_id.as_str(), tool_call_name.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        starts,
        [("call-read", "read"), ("call-todo", "updateTodos")]
    );
    let ends: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::ToolCallEnd { tool_call_id }) => {
                Some(tool_call_id.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(ends, ["call-read", "call-todo"]);
    let results: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::ToolCallResult { content, .. }) => Some(content.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(results, ["file body", ""]);

    assert!(
        events.iter().any(|event| matches!(
            event,
            EngineEvent::Agui(AgUiEvent::ActivitySnapshot { content, .. })
                if content == &json!({"steps": [{"title": "one", "status": "completed"}]})
        )),
        "the Cursor todo list becomes the plan activity"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Session(id) if id.starts_with("cursor-"))),
        "the accepted engine session is named"
    );
    let usage: Vec<u64> = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Usage(usage) => usage.total_tokens,
            _ => None,
        })
        .collect();
    assert_eq!(
        usage,
        [12],
        "turn-ended total is input + output; cache is already in input"
    );

    let requests: Vec<String> = rig
        .log()
        .iter()
        .filter_map(|request| request.get("type").and_then(|kind| kind.as_str()))
        .map(str::to_owned)
        .collect();
    assert!(requests.iter().any(|kind| kind == "open"));
    assert!(requests.iter().any(|kind| kind == "send"));
    assert!(!requests.iter().any(|kind| kind == "permission"));
    assert!(!requests.iter().any(|kind| kind == "question"));
    rig.pool.shutdown().await;
}

fn tool_results(events: &[EngineEvent]) -> Vec<(&str, &str)> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::ToolCallResult {
                tool_call_id,
                content,
                ..
            }) => Some((tool_call_id.as_str(), content.as_str())),
            _ => None,
        })
        .collect()
}

fn tool_outcomes(events: &[EngineEvent]) -> Vec<(&str, &str)> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "tool.outcome" => {
                Some((
                    value.get("toolCallId")?.as_str()?,
                    value.get("outcome")?.as_str()?,
                ))
            }
            _ => None,
        })
        .collect()
}

fn custom<'a>(events: &'a [EngineEvent], name: &str) -> Vec<&'a serde_json::Value> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::Custom { name: kind, value }) if kind == name => {
                Some(value)
            }
            _ => None,
        })
        .collect()
}

/// The disabled CLI/provider EngineDriver::start_run forwards to the Rust driver: its
/// model and mode must reach the host's open and send requests, with no secret in either.
#[tokio::test]
async fn cursor_open_and_send_carry_model_mode_and_mcp() {
    let Some(rig) = standin_family("cursor", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "cursor-agent".into());
    let mut run = spec("[cursor]");
    run.model = Some("composer-2.5".into());
    let (_, outcome) = start(&driver, run).await.unwrap().outcome().await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let log = rig.log();
    let open = log
        .iter()
        .find(|line| line["type"] == "open")
        .expect("open was sent");
    let send = log
        .iter()
        .find(|line| line["type"] == "send")
        .expect("send was sent");
    for frame in [open, send] {
        assert_eq!(frame["options"]["model"]["id"], "composer-2.5");
        assert_eq!(frame["options"]["mode"], "agent");
        assert_eq!(
            frame["options"]["mcpServers"]["orbyn_engineering"]["type"],
            "http"
        );
        let text = frame["options"].to_string();
        assert!(!text.contains("apiKey"), "no key is sent: {text}");
    }

    rig.pool.shutdown().await;
}

#[tokio::test]
async fn cursor_failed_tools_show_errors_stderr_and_exit_codes() {
    let Some(rig) = standin_family("cursor", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "cursor-agent".into());
    let (events, outcome) = start(&driver, spec("[cursor-fail]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let results = tool_results(&events);
    let result = |id: &str| {
        results
            .iter()
            .find_map(|(call, content)| (*call == id).then_some(*content))
            .unwrap_or_default()
    };
    assert!(result("call-shell").contains("out"));
    assert!(result("call-shell").contains("boom"));
    assert_eq!(result("call-error"), "missing file");
    assert_eq!(result("call-mcp"), "the server said no");
    let outcomes = tool_outcomes(&events);
    for id in ["call-shell", "call-error", "call-mcp"] {
        assert!(outcomes.contains(&(id, "failure")), "{id}: {outcomes:?}");
    }
    let finished = custom(&events, "tool.finished");
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0]["toolCallId"], "call-shell");
    assert_eq!(finished[0]["exitCode"], 1);
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn cursor_interrupt_mid_tool_closes_the_call_without_a_result() {
    let Some(rig) = standin_family("cursor", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "cursor-agent".into());
    let mut started = start(&driver, spec("[cursor-hang]")).await.unwrap();
    let wait = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            match started.events.recv().await {
                Some(EngineEvent::Agui(AgUiEvent::ToolCallStart { .. })) => return,
                Some(_) => {}
                None => panic!("the run ended before the tool started"),
            }
        }
    })
    .await;
    assert!(wait.is_ok(), "the shell tool never started");
    started.handle.cancel.cancel();
    let (events, outcome) = started.outcome().await;
    assert_eq!(outcome, EngineOutcome::Cancelled);
    // A person stopping the run before the engine answered is not the call failing: the call is
    // closed with no result and no outcome, and the timeline words it from the run's own outcome
    // (`Outcome unknown · run interrupted`, C4 row c, #1701). This test previously pinned a made-up
    // "Interrupted before a result." result and a failure outcome, which read as Failed.
    assert_eq!(
        tool_results(&events),
        Vec::new(),
        "no result is invented for a call nobody answered"
    );
    assert_eq!(
        tool_outcomes(&events),
        Vec::new(),
        "an unanswered call is not a failure"
    );
    let end_at = events
        .iter()
        .position(|event| matches!(event, EngineEvent::Agui(AgUiEvent::ToolCallEnd { .. })))
        .expect("the open call still ends");
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, EngineEvent::Agui(AgUiEvent::ToolCallResult { .. }))),
        "the call stays unanswered at the end at {end_at}"
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn cursor_duplicate_completions_and_late_starts_are_ignored() {
    let Some(rig) = standin_family("cursor", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "cursor-agent".into());
    let (events, outcome) = start(&driver, spec("[cursor-dup]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let count = |want: fn(&AgUiEvent) -> bool| {
        events
            .iter()
            .filter(|event| matches!(event, EngineEvent::Agui(inner) if want(inner)))
            .count()
    };
    assert_eq!(
        count(|event| matches!(event, AgUiEvent::ToolCallStart { .. })),
        1
    );
    assert_eq!(
        count(|event| matches!(event, AgUiEvent::ToolCallArgs { .. })),
        1
    );
    assert_eq!(
        count(|event| matches!(event, AgUiEvent::ToolCallEnd { .. })),
        1
    );
    assert_eq!(
        count(|event| matches!(event, AgUiEvent::ToolCallResult { .. })),
        1
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn cursor_huge_text_deltas_are_capped() {
    let Some(rig) = standin_family("cursor", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "cursor-agent".into());
    let (events, outcome) = start(&driver, spec("[cursor-huge]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let shown = text(&events);
    assert!(shown.chars().count() <= 70_000, "{}", shown.chars().count());
    assert!(shown.contains("truncated:"), "the cut is visible");
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn cursor_plan_and_todos_become_the_plan_activity() {
    let Some(rig) = standin_family("cursor", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "cursor-agent".into());
    let (events, outcome) = start(&driver, spec("[cursor-plan]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    assert!(text(&events).contains("<proposed_plan>"));
    assert!(text(&events).contains("Ship the cursor fix."));
    assert!(!text(&events).contains("this summary is not shown"));
    assert!(
        events.iter().any(|event| matches!(
            event,
            EngineEvent::Agui(AgUiEvent::ActivitySnapshot { content, .. })
                if content["steps"][0]["title"] == "write the test"
        )),
        "the todo list is the plan activity"
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn cursor_subagent_activity_carries_an_id_path_and_bounded_text() {
    let Some(rig) = standin_family("cursor", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "cursor-agent".into());
    let (events, outcome) = start(&driver, spec("[cursor-subagent]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let activities = custom(&events, "subagent.activity");
    assert!(!activities.is_empty());
    for activity in &activities {
        assert_eq!(activity["id"], "agent-1");
        assert_eq!(activity["agentPath"], "Read package.json");
    }
    let nested = activities
        .iter()
        .find_map(|activity| activity.get("text").and_then(|text| text.as_str()))
        .expect("nested text is surfaced");
    assert!(nested.chars().count() <= 4200);
    assert!(nested.contains("truncated:"));
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn cursor_result_usage_wins_over_turn_ended_usage() {
    let Some(rig) = standin_family("cursor", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "cursor-agent".into());
    let (events, outcome) = start(&driver, spec("[cursor-usage]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let totals: Vec<u64> = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Usage(usage) => usage.total_tokens,
            _ => None,
        })
        .collect();
    assert_eq!(totals, [220], "one usage event, from the run result");
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn cursor_credentials_reach_the_host_and_never_a_frame_or_a_log() {
    let Some(rig) =
        super::standin_family_with("cursor", &[], fast(), Some(super::secrets::source()))
    else {
        return;
    };
    let driver = HostDriver::new(inner(), rig.pool.clone(), "cursor-agent".into());
    let (events, outcome) = start(&driver, spec("[cursor]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let spawn = rig
        .log()
        .into_iter()
        .find(|line| line["type"] == "spawn")
        .expect("the host logged its spawn");
    assert_eq!(spawn["keyInEnv"], true);
    assert_eq!(spawn["keyInArgv"], false);
    assert!(
        !rig.raw().contains(super::secrets::KEY),
        "the key was sent in a frame"
    );
    assert!(
        !serde_json::to_string(&rig.log())
            .unwrap()
            .contains(super::secrets::KEY),
        "the key reached the request log"
    );
    assert!(!format!("{events:?}").contains(super::secrets::KEY));
    rig.pool.shutdown().await;
}

fn missing_cli_inner() -> Arc<dyn EngineDriver> {
    Arc::new(AcpDriver::new(CustomEngine {
        id: "cursor".into(),
        name: "Cursor".into(),
        tier: EngineTier::Acp,
        target: "orbyn-test-missing-cursor-agent-binary".into(),
        args: Vec::new(),
    }))
}

#[tokio::test]
async fn cursor_probe_uses_bundled_sdk_when_cli_is_missing_and_honors_sdk_missing() {
    use orbyn_contracts::AuthState;

    use crate::agents::driver::host::{HostSpec, Pool};
    use crate::testing::TempDir;

    for rel in [
        "sdk/node_modules/@cursor/sdk",
        "../Resources/sdk/node_modules/@cursor/sdk",
        "../node_modules/@cursor/sdk",
    ] {
        let dir = TempDir::new();
        let host_dir = dir.path().join("Contents/MacOS");
        std::fs::create_dir_all(&host_dir).unwrap();
        let host_program = host_dir.join("orbyn-engine-host");
        std::fs::write(&host_program, b"").unwrap();
        std::fs::create_dir_all(host_dir.join(rel)).unwrap();

        let pool = Pool::new(
            "cursor",
            HostSpec {
                program: host_program.clone(),
                args: vec!["cursor".into()],
                env: Vec::new(),
                instance: "cursor-default".into(),
            },
            fast(),
            None,
        );
        let driver = HostDriver::new(missing_cli_inner(), pool.clone(), "cursor-agent".into());

        let probed = driver.probe().await;
        assert_eq!(
            probed.path.as_deref(),
            Some(host_program.as_path()),
            "{rel}"
        );

        let logged_in = driver.probe_with_cursor_key(true).await;
        assert_eq!(logged_in.auth, Some(AuthState::LoggedIn), "{rel}");
        assert_eq!(logged_in.sign_in_command, None, "{rel}");
        assert_eq!(
            logged_in.path.as_deref(),
            Some(host_program.as_path()),
            "{rel}"
        );

        let logged_out = driver.probe_with_cursor_key(false).await;
        assert_eq!(logged_out.auth, Some(AuthState::LoggedOut), "{rel}");
        assert_eq!(logged_out.sign_in_command, None, "{rel}");

        pool.note_sdk_missing();
        let missing = driver.probe().await;
        assert_eq!(
            missing.path, None,
            "{rel}: sdk_missing must keep path None so installed is false"
        );
    }

    // Without @cursor/sdk on disk, probe.path stays None even if the host binary exists.
    let dir = TempDir::new();
    let host_program = dir.path().join("orbyn-engine-host");
    std::fs::write(&host_program, b"").unwrap();
    let pool = Pool::new(
        "cursor",
        HostSpec {
            program: host_program,
            args: vec!["cursor".into()],
            env: Vec::new(),
            instance: "cursor-default".into(),
        },
        fast(),
        None,
    );
    let driver = HostDriver::new(missing_cli_inner(), pool, "cursor-agent".into());
    let without_sdk = driver.probe_with_cursor_key(false).await;
    assert_eq!(without_sdk.path, None);
    assert_eq!(without_sdk.auth, Some(AuthState::Unknown));
    assert_eq!(without_sdk.sign_in_command, None);
}

#[tokio::test]
async fn cursor_probe_ignores_underlying_acp_binary_and_checks_bundled_sdk() {
    use orbyn_contracts::AuthState;

    use crate::agents::driver::host::{HostSpec, Pool};
    use crate::testing::TempDir;

    // `inner()` points AcpDriver at `std::env::current_exe()`, which resolves on disk.
    let raw_inner = inner();
    let raw_probe = raw_inner.probe().await;
    assert!(raw_probe.path.is_some());

    let dir = TempDir::new();
    let host_dir = dir.path().join("Contents/MacOS");
    std::fs::create_dir_all(&host_dir).unwrap();
    let host_program = host_dir.join("orbyn-engine-host");
    std::fs::write(&host_program, b"").unwrap();
    std::fs::create_dir_all(host_dir.join("../Resources/sdk/node_modules/@cursor/sdk")).unwrap();

    let pool = Pool::new(
        "cursor",
        HostSpec {
            program: host_program.clone(),
            args: vec!["cursor".into()],
            env: Vec::new(),
            instance: "cursor-default".into(),
        },
        fast(),
        None,
    );
    let driver = HostDriver::new(inner(), pool.clone(), "cursor-agent".into());
    let driver_with_key = HostDriver::new(inner(), pool.clone(), "cursor-agent".into())
        .with_saved_key(Arc::new(|| true));

    let probed = driver.probe().await;
    assert_eq!(probed.path.as_deref(), Some(host_program.as_path()));
    assert_eq!(probed.auth, Some(AuthState::LoggedOut));
    assert_eq!(probed.sign_in_command, None);
    assert_eq!(probed.version, None);
    assert_eq!(probed.account, None);
    assert_eq!(probed.problem, None);

    let logged_in = driver_with_key.probe().await;
    assert_eq!(logged_in.path.as_deref(), Some(host_program.as_path()));
    assert_eq!(logged_in.auth, Some(AuthState::LoggedIn));
    assert_eq!(logged_in.sign_in_command, None);

    let key_probe = driver.probe_with_cursor_key(true).await;
    assert_eq!(key_probe.path.as_deref(), Some(host_program.as_path()));
    assert_eq!(key_probe.auth, Some(AuthState::LoggedIn));

    pool.note_sdk_missing();
    let missing_logged_out = driver.probe().await;
    assert_eq!(missing_logged_out.path, None);
    assert_eq!(missing_logged_out.auth, Some(AuthState::Unknown));
    assert_eq!(missing_logged_out.sign_in_command, None);

    let missing_with_key = driver_with_key.probe().await;
    assert_eq!(missing_with_key.path, None);
    assert_eq!(missing_with_key.auth, Some(AuthState::Unknown));
    assert_eq!(missing_with_key.sign_in_command, None);

    // Without @cursor/sdk on disk, an existing ACP binary must still never leak through.
    let no_sdk_dir = TempDir::new();
    let no_sdk_host = no_sdk_dir.path().join("orbyn-engine-host");
    std::fs::write(&no_sdk_host, b"").unwrap();
    let no_sdk_pool = Pool::new(
        "cursor",
        HostSpec {
            program: no_sdk_host,
            args: vec!["cursor".into()],
            env: Vec::new(),
            instance: "cursor-default".into(),
        },
        fast(),
        None,
    );
    let no_sdk_driver = HostDriver::new(inner(), no_sdk_pool, "cursor-agent".into());
    let without_sdk = no_sdk_driver.probe().await;
    assert_eq!(without_sdk.path, None);
    assert_eq!(without_sdk.auth, Some(AuthState::Unknown));
    assert_eq!(without_sdk.sign_in_command, None);

    let without_sdk_with_key = no_sdk_driver.probe_with_cursor_key(true).await;
    assert_eq!(without_sdk_with_key.path, None);
    assert_eq!(without_sdk_with_key.auth, Some(AuthState::Unknown));
    assert_eq!(without_sdk_with_key.sign_in_command, None);
}

#[tokio::test]
async fn cursor_models_without_key_fails_cleanly_without_cursor_agent_or_start_issue() {
    use crate::agents::engines::start_issue::{clear_start_issue, start_issue};

    clear_start_issue("cursor");
    let Some(rig) = standin_family("cursor", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(missing_cli_inner(), rig.pool.clone(), "cursor-agent".into())
        .with_saved_key(Arc::new(|| false));
    let error = driver
        .models()
        .await
        .expect_err("cursor models without a key must fail");
    let message = error.to_string();
    assert!(message.contains("API key required"), "{message}");
    assert!(!message.contains("cursor-agent"), "{message}");
    assert_eq!(start_issue("cursor"), None);
    assert!(
        rig.log().is_empty(),
        "no host process should spawn without a key"
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn cursor_models_with_saved_key_queries_host_and_parses_parameters_and_variants() {
    let Some(rig) = standin_family("cursor", &[], fast()) else {
        return;
    };
    let driver = HostDriver::new(missing_cli_inner(), rig.pool.clone(), "cursor-agent".into())
        .with_saved_key(Arc::new(|| true));
    let catalog = driver
        .models()
        .await
        .expect("cursor models succeeds")
        .expect("cursor returns a catalog");
    assert_eq!(catalog.source, "engine");
    assert_eq!(catalog.models.len(), 2);

    let composer = &catalog.models[0];
    assert_eq!(composer.id, "composer-2.5");
    assert_eq!(composer.label, "Composer 2.5");
    assert_eq!(composer.description.as_deref(), Some("Fast Cursor model"));
    assert!(
        composer.is_default,
        "default variant marks model as default"
    );
    assert_eq!(composer.options.len(), 1);
    assert_eq!(composer.options[0].id, "effort");
    assert_eq!(composer.options[0].label, "Effort");
    assert_eq!(
        composer.options[0]
            .values
            .iter()
            .map(|v| (v.id.as_str(), v.label.as_str(), v.default))
            .collect::<Vec<_>>(),
        [("low", "low", false), ("high", "High", true)]
    );

    let gpt = &catalog.models[1];
    assert_eq!(gpt.id, "gpt-5");
    assert_eq!(gpt.label, "GPT-5");
    assert!(!gpt.is_default);
    assert_eq!(gpt.options.len(), 1);
    assert_eq!(gpt.options[0].id, "effort");
    assert_eq!(
        gpt.options[0]
            .values
            .iter()
            .map(|v| (v.id.as_str(), v.default))
            .collect::<Vec<_>>(),
        [("medium", false), ("high", true)]
    );

    assert!(
        rig.log().iter().any(|entry| entry["type"] == "models"),
        "models IPC request reached the host"
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn cursor_tools_and_native_sessions_never_touch_cursor_agent() {
    use crate::agents::driver::host::{HostSpec, Pool};
    use crate::testing::TempDir;

    let dir = TempDir::new();
    let pool = Pool::new(
        "cursor",
        HostSpec {
            program: dir.path().join("orbyn-engine-host"),
            args: vec!["cursor".into()],
            env: Vec::new(),
            instance: "cursor-default".into(),
        },
        fast(),
        None,
    );
    let driver = HostDriver::new(missing_cli_inner(), pool, "cursor-agent".into());
    let probe = crate::agents::tools_report::ToolsProbe::default();
    assert_eq!(
        driver.tools(dir.path(), None, false, &probe).await.unwrap(),
        None
    );
    assert!(driver.check_launch_available().is_ok());
    assert_eq!(driver.native_session_capabilities().await.unwrap(), None);
    assert_eq!(driver.sign_in_command(), None);
}

#[tokio::test]
async fn cursor_probe_reads_saved_key_from_core_credentials_via_host_hub() {
    use orbyn_contracts::AuthState;

    use crate::agents::driver::host::{HostSpec, Pool};
    use crate::app::{Core, CoreConfig};
    use crate::credentials::{Credentials, DEV_SERVICE, Failure, SecretBackend};
    use crate::testing::TempDir;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use zeroize::Zeroizing;

    #[derive(Default)]
    struct Memory(Mutex<HashMap<(String, String), Vec<u8>>>);

    impl SecretBackend for Memory {
        fn get(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .get(&(service.into(), account.into()))
                .cloned()
                .map(Zeroizing::new))
        }
        fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
            self.0
                .lock()
                .unwrap()
                .insert((service.into(), account.into()), bytes.to_vec());
            Ok(())
        }
        fn delete(&self, service: &str, account: &str) -> Result<(), Failure> {
            self.0
                .lock()
                .unwrap()
                .remove(&(service.into(), account.into()));
            Ok(())
        }
    }

    let dir = TempDir::new();
    let host_dir = dir.path().join("Contents/MacOS");
    std::fs::create_dir_all(&host_dir).unwrap();
    let host_program = host_dir.join("orbyn-engine-host");
    std::fs::write(&host_program, b"").unwrap();
    std::fs::create_dir_all(host_dir.join("../Resources/sdk/node_modules/@cursor/sdk")).unwrap();

    let memory = Arc::new(Memory::default());
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.engine_host = Some(
        HostConfig::from_env(Some(host_program.into_os_string()), Some("0"))
            .unwrap()
            .with_cursor(Some("1")),
    );
    let mut core = Core::open(config).unwrap();
    core.credentials = Credentials::new(memory, DEV_SERVICE);
    let core = Arc::new(core);
    core.engines.bind_host_core(&core);
    if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        return;
    }

    let driver = core.engines.driver("cursor").unwrap();
    let before = driver.probe().await;
    assert_eq!(before.auth, Some(AuthState::LoggedOut));
    assert_eq!(before.sign_in_command, None);

    core.set_engine_credentials_opt_in("cursor", true).unwrap();
    core.save_engine_credentials_key("cursor", "crsr_test_saved_012345")
        .unwrap();
    let after = driver.probe().await;
    assert_eq!(after.auth, Some(AuthState::LoggedIn));
    assert_eq!(after.sign_in_command, None);

    core.remove_engine_credentials_key("cursor").unwrap();
    let removed = driver.probe().await;
    assert_eq!(removed.auth, Some(AuthState::LoggedOut));

    // Also verify missing-SDK pool state directly.
    let no_sdk_pool = Pool::new(
        "cursor",
        HostSpec {
            program: dir.path().join("missing-host"),
            args: vec!["cursor".into()],
            env: Vec::new(),
            instance: "cursor-default".into(),
        },
        fast(),
        None,
    );
    let no_sdk_driver = HostDriver::new(missing_cli_inner(), no_sdk_pool, "cursor-agent".into())
        .with_saved_key(Arc::new(|| false));
    let no_sdk = no_sdk_driver.probe().await;
    assert_eq!(no_sdk.path, None);
    assert_eq!(no_sdk.auth, Some(AuthState::Unknown));
}

#[tokio::test]
async fn cursor_host_auth_error_during_models_and_runs_maps_cleanly_without_start_issue() {
    use crate::agents::engines::start_issue::{clear_start_issue, start_issue};

    clear_start_issue("cursor");
    let Some(rig) = standin_family(
        "cursor",
        &[("STANDIN_CURSOR_MODELS_AUTH_FAIL", "1")],
        fast(),
    ) else {
        return;
    };
    let driver = HostDriver::new(missing_cli_inner(), rig.pool.clone(), "cursor-agent".into())
        .with_saved_key(Arc::new(|| true));
    let error = driver
        .models()
        .await
        .expect_err("auth error from host must fail models");
    let message = error.to_string();
    assert!(message.contains("API key required"), "{message}");
    assert!(!message.contains("cursor-agent"), "{message}");
    assert_eq!(start_issue("cursor"), None);

    let (_, outcome) = start(&driver, spec("[cursor-auth]"))
        .await
        .unwrap()
        .outcome()
        .await;
    match outcome {
        EngineOutcome::FailedWith(failure) => {
            assert!(failure.message.contains("API key required"), "{failure:?}");
            assert!(!failure.message.contains("cursor-agent"), "{failure:?}");
        }
        other => panic!("expected FailedWith, got {other:?}"),
    }
    rig.pool.shutdown().await;
}
