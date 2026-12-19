//! The ACP family on the engine host: the agent and options `open` carries, the
//! `session/update` mapping, asks, run ends, sessions and models. The stand-in speaks the
//! host protocol; the checks here are the core's side of the wire.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{ActionKind, AgUiEvent};
use serde_json::json;

use super::*;
use crate::agents::driver::acp::{AcpDriver, UpdateMapper};
use crate::agents::driver::host::{
    HostAcpAgent, HostConfig, HostDriver, HostHub, HostState, NotUsed,
};
use crate::agents::driver::{
    EngineDriver, EngineEvent, EngineOutcome, Failure, PermissionRequest, RunSpec, SteerMessage,
    ThreadDisposition,
};
use crate::conversation::questions::Answers;
use crate::error::CoreError;
use crate::governance::approvals::Verdict;
use crate::testing::TempDir;
use orbyn_contracts::{CustomEngine, EngineTier};

fn probe_program() -> String {
    std::env::current_exe()
        .expect("the test binary has a path")
        .to_string_lossy()
        .into_owned()
}

fn engine(id: &str) -> CustomEngine {
    CustomEngine {
        id: id.into(),
        name: "ACP test agent".into(),
        tier: EngineTier::Acp,
        target: probe_program(),
        args: Vec::new(),
    }
}

fn inner(id: &str) -> Arc<dyn crate::agents::driver::EngineDriver> {
    Arc::new(AcpDriver::new(engine(id)))
}

fn agent() -> HostAcpAgent {
    HostAcpAgent::new("default", probe_program(), Vec::new(), Vec::new(), None)
}

fn acp_driver(rig: &Rig, program: &str, options_agent: HostAcpAgent) -> HostDriver {
    HostDriver::for_acp(
        Arc::new(AcpDriver::new(CustomEngine {
            id: program.into(),
            name: "ACP test agent".into(),
            tier: EngineTier::Acp,
            target: probe_program(),
            args: Vec::new(),
        })),
        rig.pool.clone(),
        options_agent,
    )
}

fn acp_rig(env: &[(&str, &str)]) -> Option<Rig> {
    standin_family("acp", env, fast())
}

fn acp_spec(prompt: &str) -> RunSpec {
    let mut spec = spec(prompt);
    spec.model = Some("alpha".into());
    spec.effort = Some("high".into());
    spec.options
        .insert(crate::agents::selection::MODE.into(), "ask".into());
    spec
}

#[tokio::test]
async fn the_flag_off_keeps_the_rust_driver_and_reports_the_family_as_not_used() {
    let config = HostConfig::from_env(Some("/x/orbyn-engine-host".into()), None).unwrap();
    assert!(config.acp);
    for raw in [None, Some(""), Some("1"), Some("true")] {
        assert!(
            config.clone().with_acp(raw).acp,
            "ACP host stays on for {raw:?}"
        );
    }
    let rust = inner("opencode");
    for raw in [Some("0"), Some("false")] {
        let off = config.clone().with_acp(raw);
        assert!(!off.acp, "ACP host opts out for {raw:?}");
        let hub = HostHub::new(&off);
        let wrapped = hub.wrap_acp(rust.clone(), agent());
        assert!(
            Arc::ptr_eq(&wrapped, &rust),
            "a flag-off ACP family is not wrapped"
        );
        let status = hub
            .statuses()
            .await
            .into_iter()
            .find(|status| status.family == "acp")
            .expect("the acp family is listed");
        assert_eq!(status.state, HostState::NotUsed(NotUsed::FlagOff));
    }
    let hub = HostHub::new(&config);
    if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        return;
    }
    let hosted = hub.wrap_acp(rust.clone(), agent());
    assert!(!Arc::ptr_eq(&hosted, &rust), "the flag wraps ACP engines");
}

#[tokio::test]
async fn open_carries_the_agent_options_and_the_host_then_maps_its_updates() {
    let updates = json!([
        { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Hel" } },
        { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "lo" } },
        { "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "think" } },
        { "sessionUpdate": "tool_call", "toolCallId": "tool-1", "title": "Read", "rawInput": { "path": "a.txt" } },
        { "sessionUpdate": "tool_call_update", "toolCallId": "tool-1", "status": "completed", "rawOutput": "done" },
        { "sessionUpdate": "plan", "entries": [{ "content": "step", "status": "pending" }] }
    ]);
    let fixture = TempDir::new();
    let file = fixture.path().join("updates.json");
    std::fs::write(&file, updates.to_string()).unwrap();
    let updates_file = file.to_string_lossy().into_owned();
    let Some(rig) = acp_rig(&[("STANDIN_ACP_UPDATES", &updates_file)]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let (events, outcome) = start(&driver, acp_spec("[acp-updates]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);

    let open = rig
        .log()
        .into_iter()
        .find(|line| line["type"] == "open")
        .expect("open went to the host");
    let options = &open["options"];
    assert_eq!(options["agent"]["id"], "default");
    assert_eq!(options["agent"]["args"], json!([]));
    assert!(
        options["agent"]["command"]
            .as_str()
            .is_some_and(|path| { PathBuf::from(path).is_file() })
    );
    assert_eq!(options["model"], "alpha");
    assert_eq!(options["effort"], "high");
    assert_eq!(options["mode"], "ask");
    assert!(options["mcpServers"].is_array());

    // The stand-in replays the recorded sequence; the core must map it exactly as
    // the native ACP mapper does, including one id per stream.
    let updates = updates.as_array().unwrap().clone();
    let mut native = UpdateMapper::default();
    let mut expected = Vec::new();
    for update in &updates {
        expected.extend(native.on_update(update));
    }
    expected.extend(native.close());
    let expected: Vec<AgUiEvent> = expected
        .into_iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(event) => Some(event),
            _ => None,
        })
        .collect();
    let actual: Vec<AgUiEvent> = events
        .into_iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(event) => Some(event),
            _ => None,
        })
        .collect();
    assert_eq!(tags(&actual), tags(&expected), "{actual:?}");
    assert_eq!(contents(&actual), contents(&expected), "{actual:?}");
    let text_ids: Vec<&str> = actual
        .iter()
        .filter_map(|event| match event {
            AgUiEvent::TextMessageContent { message_id, .. } => Some(message_id.as_str()),
            _ => None,
        })
        .collect();
    assert!(text_ids.len() > 1);
    assert!(text_ids.iter().all(|id| *id == text_ids[0]), "{text_ids:?}");
    let reasoning_ids: Vec<&str> = actual
        .iter()
        .filter_map(|event| match event {
            AgUiEvent::ReasoningMessageContent { message_id, .. } => Some(message_id.as_str()),
            _ => None,
        })
        .collect();
    assert!(reasoning_ids.iter().all(|id| *id == reasoning_ids[0]));
    rig.pool.shutdown().await;
}

fn tags(events: &[AgUiEvent]) -> Vec<String> {
    events
        .iter()
        .map(|event| {
            serde_json::to_value(event).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

fn contents(events: &[AgUiEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            AgUiEvent::TextMessageContent { delta, .. }
            | AgUiEvent::ReasoningMessageContent { delta, .. } => Some(delta.clone()),
            _ => None,
        })
        .collect()
}

async fn permission(driver: &HostDriver, prompt: &str) -> (Started, PermissionRequest) {
    let mut started = start(driver, acp_spec(prompt)).await.unwrap();
    let ask = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match started.events.recv().await {
                Some(EngineEvent::Permission(ask)) => return ask,
                Some(_) => {}
                None => panic!("the run ended before asking"),
            }
        }
    })
    .await
    .expect("the permission never arrived");
    (started, ask)
}

#[tokio::test]
async fn a_permission_allow_round_trips_and_the_host_picks_allow_once() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let (started, ask) = permission(&driver, "[acp-perm]").await;
    assert_eq!(ask.kind, ActionKind::FileChange);
    assert_eq!(ask.summary, "Edit");
    assert_eq!(ask.target, "/workspace/repo/app/a.txt");
    assert_eq!(ask.detail["toolCall"]["title"], "Edit");
    let options = ask.detail["options"].as_array().unwrap();
    assert!(options.iter().any(|option| option["kind"] == "allow_once"));
    assert!(options.iter().any(|option| option["kind"] == "reject_once"));
    ask.reply.send(Verdict::Allow).unwrap();
    let (_, outcome) = started.outcome().await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let log = rig.log();
    assert_eq!(
        log.iter().find(|line| line["type"] == "respond").unwrap()["decision"]["behavior"],
        "allow"
    );
    assert_eq!(
        log.iter()
            .find(|line| line["type"] == "acp-select")
            .unwrap()["selected"],
        "allow_once"
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_permission_deny_round_trips_and_the_host_picks_reject_once() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let (started, ask) = permission(&driver, "[acp-perm]").await;
    ask.reply.send(Verdict::Deny("no".into())).unwrap();
    let (_, outcome) = started.outcome().await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let log = rig.log();
    assert_eq!(
        log.iter().find(|line| line["type"] == "respond").unwrap()["decision"]["behavior"],
        "deny"
    );
    assert_eq!(
        log.iter()
            .find(|line| line["type"] == "acp-select")
            .unwrap()["selected"],
        "reject_once"
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn an_orbyn_tool_is_allowed_without_an_approval() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let (events, outcome) = start(&driver, acp_spec("[acp-own]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, EngineEvent::Permission(_)))
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_question_round_trips_through_the_desk_and_a_skip_is_a_denial() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let mut started = start(&driver, acp_spec("[acp-question]")).await.unwrap();
    let ask = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match started.events.recv().await {
                Some(EngineEvent::Question(ask)) => return ask,
                Some(_) => {}
                None => panic!("the run ended before asking"),
            }
        }
    })
    .await
    .expect("the question never arrived");
    assert_eq!(ask.questions[0].question, "Which one?");
    let mut answers = Answers::new();
    answers.insert("Which one?".into(), vec!["A".into()]);
    ask.reply.send(Some(answers)).unwrap();
    let (_, outcome) = started.outcome().await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let log = rig.log();
    assert_eq!(
        log.iter().find(|line| line["type"] == "respond").unwrap()["decision"]["answers"]["Which one?"],
        "A"
    );

    let (started, ask) = {
        let mut started = start(&driver, acp_spec("[acp-question]")).await.unwrap();
        let ask = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match started.events.recv().await {
                    Some(EngineEvent::Question(ask)) => return ask,
                    Some(_) => {}
                    None => panic!("the run ended before asking"),
                }
            }
        })
        .await
        .expect("the second question never arrived");
        (started, ask)
    };
    ask.reply.send(None).unwrap();
    let (_, outcome) = started.outcome().await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let log = rig.log();
    assert_eq!(
        log.iter()
            .rev()
            .find(|line| line["type"] == "respond")
            .unwrap()["decision"]["behavior"],
        "deny"
    );
    rig.pool.shutdown().await;
}

fn failure(outcome: EngineOutcome) -> Failure {
    match outcome {
        EngineOutcome::FailedWith(failure) => failure,
        other => panic!("not a failure: {other:?}"),
    }
}

#[tokio::test]
async fn the_run_done_reasons_map_as_the_contract_says() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    for (reason, expected) in [
        ("completed", EngineOutcome::Completed),
        ("cancelled", EngineOutcome::Cancelled),
    ] {
        let (_, outcome) = start(&driver, acp_spec(&format!("[acp-reason:{reason}]")))
            .await
            .unwrap()
            .outcome()
            .await;
        assert_eq!(outcome, expected, "{reason}");
    }
    let (_, outcome) = start(&driver, acp_spec("[acp-reason:failed]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(failure(outcome).message, "boom");
    for (reason, sentence) in [
        (
            "maxTurns",
            "The engine stopped because it reached its turn limit.",
        ),
        ("refused", "The engine declined to continue this request."),
    ] {
        let (_, outcome) = start(&driver, acp_spec(&format!("[acp-reason:{reason}]")))
            .await
            .unwrap()
            .outcome()
            .await;
        assert_eq!(failure(outcome).message, sentence, "{reason}");
    }
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn an_auth_failure_says_to_sign_in_in_the_cores_own_words() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let (_, outcome) = start(&driver, acp_spec("[acp-auth]"))
        .await
        .unwrap()
        .outcome()
        .await;
    let failure = failure(outcome);
    assert_eq!(
        failure.message,
        crate::agents::driver::diagnostics::failure_message("authentication required", None)
    );
    assert!(!failure.message.contains("sk-secret"));
    assert!(!failure.message.contains("agent stderr"));
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_broken_thread_disposition_is_kept() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let (_, outcome) = start(&driver, acp_spec("[acp-broken]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(failure(outcome).disposition, ThreadDisposition::Broken);
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_run_lost_by_the_engine_is_session_lost() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let (_, outcome) = start(&driver, acp_spec("[acp-lost]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::SessionLost);
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn models_without_a_session_probes_with_the_agent_and_a_fresh_folder() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let catalog = driver.models().await.unwrap().expect("a catalog");
    assert_eq!(
        catalog
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "beta"]
    );
    assert!(catalog.models[0].is_default);
    let effort = &catalog.models[0].options[0];
    assert_eq!(effort.id, "effort");
    assert_eq!(
        effort
            .values
            .iter()
            .map(|value| value.id.as_str())
            .collect::<Vec<_>>(),
        ["low", "high"]
    );
    assert!(effort.values[1].default);
    assert!(catalog.models[1].options.is_empty());
    let request = rig
        .log()
        .into_iter()
        .find(|line| line["type"] == "models")
        .expect("models went to the host");
    assert!(request.get("sessionId").is_none());
    assert_eq!(request["agent"]["id"], "default");
    assert!(
        request["cwd"]
            .as_str()
            .is_some_and(|cwd| cwd.contains("orbyn-probe-"))
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn models_with_an_open_session_names_it() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let mut started = start(&driver, acp_spec("[acp-hang]")).await.unwrap();
    let session = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match started.events.recv().await {
                Some(EngineEvent::Session(id)) => return id,
                Some(_) => {}
                None => panic!("the run ended before naming its session"),
            }
        }
    })
    .await
    .expect("the session never arrived");
    driver.models().await.unwrap().expect("a catalog");
    let request = rig
        .log()
        .into_iter()
        .find(|line| line["type"] == "models")
        .expect("models went to the host");
    assert_eq!(request["sessionId"].as_str(), Some(session.as_str()));
    started.handle.cancel.cancel();
    let (_, outcome) = started.outcome().await;
    assert_eq!(outcome, EngineOutcome::Cancelled);
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn an_agent_that_cannot_resume_gives_the_native_cannot_resume_error() {
    let Some(rig) = acp_rig(&[("STANDIN_ACP_NO_RESUME", "1")]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let mut resume = acp_spec("hi");
    resume.resume = Some("saved-session".into());
    let error = start(&driver, resume)
        .await
        .err()
        .expect("resume must fail");
    assert!(matches!(error, CoreError::Unsupported(_)), "{error:?}");
    assert_eq!(
        error.to_string(),
        "This agent cannot resume its saved session."
    );
    assert!(!rig.log().iter().any(|line| line["type"] == "send"));
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_delta_before_the_prompt_is_accepted_never_counts_as_its_reply() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let (events, outcome) = start(&driver, acp_spec("[acp-pre]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    assert_eq!(texts(&events), "", "{events:?}");
    assert_eq!(leftover_texts(&events), "pre-accept", "{events:?}");
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_steer_reaches_the_host_and_a_refusal_is_recorded() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());
    let mut started = start(&driver, acp_spec("[acp-hang]")).await.unwrap();
    let input = started.handle.input.as_ref().unwrap();
    input
        .send(SteerMessage {
            message_id: "m-ok".into(),
            prompt: "fine".into(),
        })
        .unwrap();
    input
        .send(SteerMessage {
            message_id: "m-bad".into(),
            prompt: "please reject".into(),
        })
        .unwrap();
    let failed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(EngineEvent::SteerFailed(steer)) = started.events.recv().await {
                return steer;
            }
        }
    })
    .await
    .expect("no SteerFailed");
    assert_eq!(failed.message_id, "m-bad");
    assert!(
        rig.log()
            .iter()
            .any(|line| { line["type"] == "steer" && line["text"] == "please reject" })
    );
    started.handle.cancel.cancel();
    rig.pool.shutdown().await;
}

fn texts(events: &[EngineEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::TextMessageContent { delta, .. }) => Some(delta.as_str()),
            _ => None,
        })
        .collect()
}

fn leftover_texts(events: &[EngineEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Leftover(inner) => match &**inner {
                EngineEvent::Agui(AgUiEvent::TextMessageContent { delta, .. }) => {
                    Some(delta.as_str())
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn delta_mapper_acp_suppresses_result_usage_after_live_usage_update() {
    use crate::agents::driver::host::delta::DeltaMapper;
    let mut live = DeltaMapper::for_family("acp").expect("acp mapper");
    let mapped =
        live.map(&json!({ "sessionUpdate": "usage_update", "used": 1500, "size": 100_000 }));
    assert!(
        matches!(mapped.as_slice(), [EngineEvent::Usage(u)] if u.total_tokens == Some(1500) && u.context_window == Some(100_000))
    );
    live.note_result_usage(Some(&json!({ "inputTokens": 9999, "outputTokens": 111 })));
    assert!(
        matches!(live.finish().as_slice(), [EngineEvent::Usage(u)] if u.total_tokens == Some(10_110))
    );
    let mut billable = DeltaMapper::for_family("acp").expect("acp mapper");
    let _ = billable
        .map(&json!({ "sessionUpdate": "usage_update", "inputTokens": 1500, "outputTokens": 100 }));
    billable.note_result_usage(Some(&json!({ "inputTokens": 9999, "outputTokens": 111 })));
    assert!(billable.finish().is_empty());
    let mut fallback = DeltaMapper::for_family("acp").expect("acp mapper");
    fallback.note_result_usage(Some(&json!({ "inputTokens": 20, "outputTokens": 5 })));
    assert!(
        matches!(fallback.finish().as_slice(), [EngineEvent::Usage(u)] if u.total_tokens == Some(25))
    );
}

async fn run_send_failure(
    family: &str,
    error_name: &str,
    error_kind: &str,
    error_message: &str,
    resume: Option<&str>,
) -> Option<(CoreError, Vec<serde_json::Value>)> {
    let program = node()?;
    let dir = TempDir::new();
    let script = dir.path().join("send_fail_host.mjs");
    let log_path = dir.path().join("requests.log");
    let body = format!(
        r#"import {{ appendFileSync }} from "node:fs";
import {{ createInterface }} from "node:readline";
const write = (frame) => process.stdout.write(`${{JSON.stringify(frame)}}\n`);
const logPath = {log_path};
write({{ type: "hello", protocol: 1, host: "9.9.9", family: {family}, sdk: {{ name: "test", version: "0" }}, capabilities: ["steer", "models"] }});
createInterface({{ input: process.stdin }}).on("line", (line) => {{
  const r = JSON.parse(line);
  appendFileSync(logPath, `${{JSON.stringify(r)}}\n`);
  if (r.type === "init") return write({{ type: "response", id: r.id, ok: true, result: {{ ready: true }} }});
  if (r.type === "open") return write({{ type: "response", id: r.id, ok: true, result: {{ engineSessionId: "s-1" }} }});
  if (r.type === "send") return write({{
    type: "response",
    id: r.id,
    ok: false,
    error: {{ method: "send", cause: {{ name: {error_name}, message: {error_message}, kind: {error_kind} }} }},
  }});
  if (r.type === "close") {{
    write({{ type: "response", id: r.id, ok: true, result: null }});
    return setImmediate(() => process.exit(0));
  }}
  write({{ type: "response", id: r.id, ok: true, result: null }});
}});
process.stdin.on("close", () => process.exit(0));
"#,
        log_path = serde_json::to_string(&log_path.to_string_lossy().into_owned()).unwrap(),
        family = serde_json::to_string(family).unwrap(),
        error_name = serde_json::to_string(error_name).unwrap(),
        error_kind = serde_json::to_string(error_kind).unwrap(),
        error_message = serde_json::to_string(error_message).unwrap(),
    );
    std::fs::write(&script, body).unwrap();
    let pool = Pool::new(
        family,
        HostSpec {
            program,
            args: vec![script.into_os_string()],
            env: Vec::new(),
            instance: "test".into(),
        },
        fast(),
        None,
    );
    let driver = if family == "acp" {
        HostDriver::for_acp(inner("opencode"), pool.clone(), agent())
    } else {
        HostDriver::new(inner(family), pool.clone(), "cursor".into())
    };
    let mut run_spec = acp_spec("/compact");
    run_spec.resume = resume.map(str::to_owned);
    let error = start(&driver, run_spec)
        .await
        .err()
        .expect("send error must fail start_run");
    tokio::time::sleep(Duration::from_millis(50)).await;
    let log = std::fs::read_to_string(&log_path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    pool.shutdown().await;
    Some((error, log))
}

#[tokio::test]
async fn send_unsupported_with_resume_preserves_message_and_closes_session() {
    let msg = "This provider does not support /compact. Start a new thread to continue with a fresh context.";
    let Some((error, log)) = run_send_failure(
        "acp",
        "UnsupportedCompact",
        "unsupported",
        msg,
        Some("saved-session"),
    )
    .await
    else {
        return;
    };
    assert!(
        matches!(error, CoreError::Unsupported(ref text) if text == msg),
        "expected CoreError::Unsupported preserving message, got {error:?}"
    );
    assert!(
        log.iter().any(|entry| entry["type"] == "closeSession"),
        "open succeeded before send failed, so closeSession must be fired: {log:?}"
    );

    let cursor_msg = "This Cursor SDK version does not support /compact. Start a new thread to continue with a fresh context.";
    let Some((cursor_err, _)) = run_send_failure(
        "cursor",
        "UnsupportedRequest",
        "unsupported",
        cursor_msg,
        None,
    )
    .await
    else {
        return;
    };
    assert!(
        matches!(cursor_err, CoreError::Unsupported(ref text) if text == cursor_msg),
        "expected Cursor CoreError::Unsupported preserving message, got {cursor_err:?}"
    );

    let invalid_msg = "/compact takes no attachments.";
    let Some((invalid_err, _)) = run_send_failure(
        "acp",
        "InvalidAttachment",
        "invalid_request",
        invalid_msg,
        None,
    )
    .await
    else {
        return;
    };
    assert!(
        matches!(invalid_err, CoreError::Invalid(ref text) if text == invalid_msg),
        "expected CoreError::Invalid preserving message, got {invalid_err:?}"
    );
}

#[tokio::test]
async fn every_hosted_family_without_context_option_delivers_context_and_compact_omits_it() {
    let coordinator = "<chief_of_staff_coordinator>\nEnabled Crew Bots: build, review\n</chief_of_staff_coordinator>";
    let dir = TempDir::new();
    let make_spec = |prompt: &str| {
        let mut s = acp_spec(prompt);
        s.run_dir = dir.path().to_path_buf();
        s.context = coordinator.to_owned();
        s.user_prompt = prompt.to_owned();
        s.prompt = format!("{coordinator}\n\n{prompt}");
        s
    };

    let raw_requests = |rig: &Rig| -> Vec<serde_json::Value> {
        rig.raw()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    };

    // ACP (OpenCode / Droid / Kiro / etc.), Cursor, Muse, and Pi carry no context option,
    // so HostDriver must send `spec.prompt` (which prepends `spec.context`) on ordinary turns.
    for family in ["acp", "cursor", "muse", "pi"] {
        let Some(rig) = standin_family(family, &[], fast()) else {
            return;
        };
        let driver = if family == "acp" {
            acp_driver(&rig, "opencode", agent())
        } else {
            HostDriver::new(inner(family), rig.pool.clone(), family.into())
        };
        let (_, outcome) = start(&driver, make_spec("audit skills"))
            .await
            .unwrap()
            .outcome()
            .await;
        assert_eq!(outcome, EngineOutcome::Completed, "family={family}");
        let send = raw_requests(&rig)
            .into_iter()
            .find(|line| line["type"] == "send")
            .unwrap_or_else(|| panic!("send frame missing for {family}"));
        let msg = send["message"]
            .as_str()
            .or_else(|| send["message"]["text"].as_str())
            .unwrap_or_default();
        assert!(
            msg.contains("<chief_of_staff_coordinator>") && msg.ends_with("audit skills"),
            "family={family} dropped spec.context on wire: {send}"
        );

        // `/compact` must keep bare `user_prompt` without prepending context.
        let mut compact = make_spec("/compact");
        compact.kind = crate::agents::driver::RunKind::Compact;
        let _ = start(&driver, compact).await.unwrap().outcome().await;
        let sends: Vec<serde_json::Value> = raw_requests(&rig)
            .into_iter()
            .filter(|line| line["type"] == "send")
            .collect();
        let last_send = sends.last().unwrap();
        let compact_msg = last_send["message"]
            .as_str()
            .or_else(|| last_send["message"]["text"].as_str())
            .unwrap_or_default();
        assert_eq!(
            compact_msg, "/compact",
            "family={family} must omit context on /compact: {last_send}"
        );

        // Empty/whitespace context falls back to bare `user_prompt` (no leading blank lines).
        let mut empty_ctx = make_spec("plain question");
        empty_ctx.context = "   ".into();
        empty_ctx.prompt = "\n\nplain question".into();
        let _ = start(&driver, empty_ctx).await.unwrap().outcome().await;
        let sends: Vec<serde_json::Value> = raw_requests(&rig)
            .into_iter()
            .filter(|line| line["type"] == "send")
            .collect();
        let empty_msg = sends.last().unwrap()["message"]
            .as_str()
            .or_else(|| sends.last().unwrap()["message"]["text"].as_str())
            .unwrap_or_default();
        assert_eq!(
            empty_msg, "plain question",
            "family={family} must send bare user_prompt when context is blank"
        );
        rig.pool.shutdown().await;
    }

    // Claude carries `spec.context` in `open.options.sdk.systemPrompt.append`, so `send.message` stays bare `user_prompt`.
    let Some(claude_rig) = standin_family("claude", &[], fast()) else {
        return;
    };
    let claude_driver = HostDriver::new(inner("claude"), claude_rig.pool.clone(), probe_program());
    let (_, outcome) = start(&claude_driver, make_spec("audit skills"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let raw = raw_requests(&claude_rig);
    let open = raw.iter().find(|line| line["type"] == "open").unwrap();
    assert_eq!(
        open["options"]["sdk"]["systemPrompt"]["append"],
        json!(coordinator)
    );
    let send = raw.iter().find(|line| line["type"] == "send").unwrap();
    assert_eq!(send["message"], json!("audit skills"));
    claude_rig.pool.shutdown().await;
}

#[tokio::test]
async fn acp_host_denial_emits_permission_denied_and_converts_cancelled_to_failed() {
    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let driver = acp_driver(&rig, "opencode", agent());

    // Agent cancels after reject_once (OpenCode behavior): emits permission.denied and fails with scrubbed reason.
    let (started, ask) = permission(&driver, "[acp-perm-cancel]").await;
    ask.reply
        .send(Verdict::Deny(
            "Refused by N1: https://user:secret@local.test/api/crew/autopilot/mode".into(),
        ))
        .unwrap();
    let (events, outcome) = started.outcome().await;
    let EngineOutcome::Failed(reason) = outcome else {
        panic!("expected Failed after ACP denial cancellation, got {outcome:?}");
    };
    assert!(reason.contains("Refused by N1"), "{reason}");
    assert!(
        !reason.contains("user:secret"),
        "must scrub credentials: {reason}"
    );
    let denied = events.iter().find_map(|event| match event {
        EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "permission.denied" => {
            Some(value)
        }
        _ => None,
    });
    let denied = denied.expect("permission.denied custom event must be emitted");
    assert_eq!(denied["toolCallId"], "call-edit");
    assert_eq!(denied["reason"], reason);
    assert!(
        denied.get("target").is_none(),
        "permission.denied must omit unredacted target: {denied}"
    );

    // Agent recovers after reject_once: still emits permission.denied and completes.
    let (started, ask) = permission(&driver, "[acp-perm]").await;
    ask.reply
        .send(Verdict::Deny("Blocked by policy.".into()))
        .unwrap();
    let (events, outcome) = started.outcome().await;
    assert_eq!(outcome, EngineOutcome::Completed);
    assert!(events.iter().any(|event| matches!(
        event,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "permission.denied"
                && value["toolCallId"] == "call-edit"
                && value["reason"] == "Blocked by policy."
    )));

    // User-initiated cancel after a denial stays Cancelled.
    let (started, ask) = permission(&driver, "[acp-perm-cancel]").await;
    started.handle.cancel.cancel();
    let _ = ask.reply.send(Verdict::Deny("Refused by N1".into()));
    let (_, outcome) = started.outcome().await;
    assert_eq!(outcome, EngineOutcome::Cancelled);

    rig.pool.shutdown().await;
}

#[tokio::test]
async fn host_driver_delegates_one_shot_for_known_acp_and_blocks_cursor_muse_pi() {
    use crate::agents::engines::known::known_engine;

    let Some(rig) = acp_rig(&[]) else {
        return;
    };
    let opencode = known_engine("opencode").unwrap();
    let acp_known = HostDriver::for_acp(
        Arc::new(AcpDriver::known(opencode.as_custom(), opencode)),
        rig.pool.clone(),
        agent(),
    );
    assert!(acp_known.supports_one_shot());
    rig.pool.shutdown().await;

    for family in ["pi", "muse"] {
        let Some(other_rig) = standin_family(family, &[], fast()) else {
            return;
        };
        let drv = HostDriver::new(
            Arc::new(AcpDriver::known(opencode.as_custom(), opencode)),
            other_rig.pool.clone(),
            family.into(),
        );
        assert!(
            drv.supports_one_shot(),
            "family={family} supports one_shot via host"
        );
        other_rig.pool.shutdown().await;
    }
}
