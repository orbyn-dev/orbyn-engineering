use super::super::events::UpdateMapper;
use super::*;
use orbyn_contracts::AgUiEvent;

#[test]
fn deferred_tool_call_update_raw_input_emits_tool_call_args_once() {
    let mut mapper = UpdateMapper::default();
    let start = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call_1",
        "title": "edit",
        "rawInput": {}
    }));
    assert!(
        !start
            .iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallArgs { .. }))),
        "empty rawInput {{}} must not emit ToolCallArgs on initial pending tool_call: {start:?}"
    );

    let progress = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_1",
        "status": "in_progress",
        "rawInput": { "path": "src/main.rs" }
    }));
    assert!(
        matches!(
            progress.as_slice(),
            [EngineEvent::Agui(AgUiEvent::ToolCallArgs { tool_call_id, delta })]
                if tool_call_id == "call_1" && delta == r#"{"path":"src/main.rs"}"#
        ),
        "expected ToolCallArgs on first populated update: {progress:?}"
    );

    let finish = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_1",
        "status": "completed",
        "rawInput": { "path": "src/main.rs" },
        "rawOutput": "ok"
    }));
    assert!(
        !finish
            .iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallArgs { .. }))),
        "must not duplicate ToolCallArgs after already emitted: {finish:?}"
    );
    assert!(
        finish
            .iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallEnd { tool_call_id }) if tool_call_id == "call_1")),
        "expected ToolCallEnd on completion: {finish:?}"
    );
}

#[test]
fn tool_call_with_populated_raw_input_does_not_duplicate_on_update() {
    let mut mapper = UpdateMapper::default();
    let start = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call_2",
        "title": "read",
        "rawInput": { "path": "README.md" }
    }));
    assert!(
        start.iter().any(|e| matches!(
            e,
            EngineEvent::Agui(AgUiEvent::ToolCallArgs { tool_call_id, delta })
                if tool_call_id == "call_2" && delta == r#"{"path":"README.md"}"#
        )),
        "expected ToolCallArgs on initial populated tool_call: {start:?}"
    );
    let finish = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_2",
        "status": "completed",
        "rawInput": { "path": "README.md" },
        "rawOutput": "hello"
    }));
    assert!(
        !finish
            .iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallArgs { .. }))),
        "must not duplicate ToolCallArgs when already emitted on tool_call: {finish:?}"
    );
}

#[test]
fn acp_native_subagent_tool_calls_emit_subagent_activity_with_model_and_lifecycle() {
    let mut mapper = UpdateMapper::default();
    let start = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "sub_1",
        "title": "invoke_subagent",
        "rawInput": {}
    }));
    assert!(start.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::ToolCallStart { tool_call_id, tool_call_name })
            if tool_call_id == "sub_1" && tool_call_name == "invoke_subagent"
    )));
    let start_act = start
        .iter()
        .find_map(|e| match e {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "subagent.activity" => {
                Some(value)
            }
            _ => None,
        })
        .expect("subagent.activity on tool_call");
    assert_eq!(start_act["id"], "sub_1");
    assert_eq!(start_act["parentToolCallId"], "sub_1");
    assert_eq!(start_act["tool"], "invoke_subagent");
    assert_eq!(start_act["status"], "running");

    // Deferred rawInput + _meta updates the tracked subagent's model, effort, and agent label.
    let progress = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "sub_1",
        "status": "in_progress",
        "rawInput": {
            "agent": "explore",
            "model": "claude-haiku-4-5",
            "description": "Find redirect callers"
        },
        "_meta": { "effort": "low", "toolCount": 4 }
    }));
    let prog_act = progress
        .iter()
        .find_map(|e| match e {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "subagent.activity" => {
                Some(value)
            }
            _ => None,
        })
        .expect("subagent.activity on deferred rawInput update");
    assert_eq!(prog_act["agentPath"], "explore");
    assert_eq!(prog_act["model"], "claude-haiku-4-5");
    assert_eq!(prog_act["effort"], "low");
    assert_eq!(prog_act["toolCount"], 4);

    // Terminal update closes the parent tool call and reports completed subagent.activity.
    let done = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "sub_1",
        "status": "completed",
        "rawOutput": "Found 3 callers"
    }));
    assert!(done.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::ToolCallResult { tool_call_id, content, .. })
            if tool_call_id == "sub_1" && content == "Found 3 callers"
    )));
    let done_act = done
        .iter()
        .find_map(|e| match e {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "subagent.activity" => {
                Some(value)
            }
            _ => None,
        })
        .expect("subagent.activity on completion");
    assert_eq!(done_act["status"], "completed");
    assert_eq!(done_act["model"], "claude-haiku-4-5");
    assert_eq!(done_act["agentPath"], "explore");
}

#[test]
fn denied_acp_permission_surfaces_reason_instead_of_silent_cancelled() {
    let slot: super::super::permissions::DenialSlot =
        std::sync::Arc::new(std::sync::Mutex::new(Some("Refused by N1".into())));
    assert_eq!(
        super::super::resolve_denied_outcome(EngineOutcome::Cancelled, false, &slot),
        EngineOutcome::Failed("Refused by N1".into())
    );
    let slot_user: super::super::permissions::DenialSlot =
        std::sync::Arc::new(std::sync::Mutex::new(Some("Refused by N1".into())));
    assert_eq!(
        super::super::resolve_denied_outcome(EngineOutcome::Cancelled, true, &slot_user),
        EngineOutcome::Cancelled
    );
}

async fn run_compact_peer(scenario: &str, kiro: bool) -> (Vec<EngineEvent>, Vec<Value>) {
    use crate::agents::driver::{EngineDriver, RunKind, RunSpec};
    use crate::agents::engines::known::known_engine;
    use orbyn_contracts::PermissionMode;
    use std::collections::BTreeMap;

    let dir = ProbeDir::new().unwrap();
    let script = dir.path().join("compact_peer.cjs");
    let record = dir.path().join("calls.jsonl");
    let cwd = dir.path().join("project");
    std::fs::create_dir(&cwd).unwrap();
    let peer_js = r#"
const fs = require("node:fs");
const readline = require("node:readline");
const [scenario, record] = process.argv.slice(2);
const log = (v) => fs.appendFileSync(record, JSON.stringify(v) + "\n");
const send = (v) => fs.writeSync(1, JSON.stringify({ jsonrpc: "2.0", ...v }) + "\n");
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const msg = JSON.parse(line);
  if (!msg.method) return;
  log(msg);
  const id = msg.id;
  if (msg.method === "initialize") {
    const kiroMeta =
      scenario === "kiro-supported" || scenario === "kiro-fail"
        ? { _meta: { kiro: { extensionMethods: ["_kiro/session/compact"] } } }
        : scenario === "kiro-unsupported"
          ? { _meta: { kiro: { extensionMethods: [] } } }
          : {};
    return send({
      id,
      result: {
        protocolVersion: 1,
        agentCapabilities: { loadSession: false, ...kiroMeta },
      },
    });
  }
  if (msg.method === "session/new") {
    send({ id, result: { sessionId: "s-compact" } });
    if (scenario === "acp-advertised") {
      send({
        method: "session/update",
        params: {
          sessionId: "s-compact",
          update: {
            sessionUpdate: "available_commands_update",
            availableCommands: [{ name: "compact", description: "Compact" }],
          },
        },
      });
    } else if (scenario === "acp-unadvertised") {
      send({
        method: "session/update",
        params: {
          sessionId: "s-compact",
          update: {
            sessionUpdate: "available_commands_update",
            availableCommands: [{ name: "help", description: "Help" }],
          },
        },
      });
    }
    return;
  }
  if (msg.method === "_kiro/session/compact") {
    return send({ id, result: { success: scenario === "kiro-supported" } });
  }
  if (msg.method === "session/prompt") {
    return send({ id, result: { stopReason: "end_turn" } });
  }
  send({ id, error: { code: -32601, message: "unsupported" } });
});
"#;
    std::fs::write(&script, peer_js).unwrap();
    let node = crate::host::process::resolve("node")
        .expect("Node is required by the repository's protocol fixture");
    let args = vec![
        script.to_string_lossy().into_owned(),
        scenario.to_owned(),
        record.to_string_lossy().into_owned(),
    ];
    let driver = if kiro {
        let known = known_engine("kiro").unwrap();
        let mut custom = known.as_custom();
        custom.id = "kiro-compact-test".into();
        custom.target = node.path.to_string_lossy().into_owned();
        custom.args = args;
        AcpDriver::known(custom, known)
    } else {
        AcpDriver::new(CustomEngine {
            id: "acp-compact-test".into(),
            name: "ACP Compact Test".into(),
            tier: EngineTier::Acp,
            target: node.path.to_string_lossy().into_owned(),
            args,
        })
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(32);
    let spec = RunSpec {
        run_id: "run".into(),
        thread_id: "thread".into(),
        cwd: cwd.clone(),
        checkout: cwd.clone(),
        library: cwd,
        local_skills: None,
        prompt: "SYSTEM CONTEXT\n\n/compact".into(),
        user_prompt: "/compact".into(),
        context: "SYSTEM CONTEXT".into(),
        kind: RunKind::Compact,
        mode: PermissionMode::NoApprovals,
        model: None,
        effort: None,
        options: BTreeMap::new(),
        resume: None,
        mcp_url: None,
        server_url: None,
        run_dir: dir.path().join("run"),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
        forge_identity: None,
    };
    let handle = driver.start_run(spec, tx).await.unwrap();
    let mut collected = Vec::new();
    while let Some(event) = tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .unwrap()
    {
        let done = matches!(event, EngineEvent::Finished(_));
        collected.push(event);
        if done {
            break;
        }
    }
    handle.task.await.unwrap();
    let calls = std::fs::read_to_string(&record)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (collected, calls)
}

#[tokio::test]
async fn compact_gates_acp_commands_and_kiro_extension() {
    let (events, calls) = run_compact_peer("acp-unadvertised", false).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Failed(msg)))
                if msg == "This provider does not support /compact. Start a new thread to continue with a fresh context."
        ),
        "{events:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.get("method").and_then(Value::as_str) == Some("session/prompt")),
        "unadvertised agent must not receive session/prompt: {calls:?}"
    );

    let (events, calls) = run_compact_peer("acp-no-commands", false).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Failed(msg)))
                if msg == "This provider does not support /compact. Start a new thread to continue with a fresh context."
        ),
        "{events:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.get("method").and_then(Value::as_str) == Some("session/prompt")),
        "agent without available_commands_update must not receive session/prompt: {calls:?}"
    );

    let (events, calls) = run_compact_peer("acp-advertised", false).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Completed))
        ),
        "{events:?}"
    );
    let prompt = calls
        .iter()
        .find(|c| c.get("method").and_then(Value::as_str) == Some("session/prompt"))
        .expect("advertised compact should call session/prompt");
    assert_eq!(prompt["params"]["prompt"][0]["text"], json!("/compact"));

    let (events, calls) = run_compact_peer("kiro-supported", true).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Completed))
        ),
        "{events:?}"
    );
    assert!(
        calls
            .iter()
            .any(|c| c.get("method").and_then(Value::as_str) == Some("_kiro/session/compact")),
        "{calls:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.get("method").and_then(Value::as_str) == Some("session/prompt")),
        "{calls:?}"
    );
    assert!(events.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "context.compacting" && value["trigger"] == "manual"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "context.compacted" && value["trigger"] == "manual"
    )));

    let (events, _) = run_compact_peer("kiro-fail", true).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Failed(_)))
        ),
        "{events:?}"
    );

    let (events, calls) = run_compact_peer("kiro-unsupported", true).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Failed(msg)))
                if msg == "This version of Kiro does not support /compact. Start a new thread to continue with a fresh context."
        ),
        "{events:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.get("method").and_then(Value::as_str) == Some("_kiro/session/compact")),
        "{calls:?}"
    );
}

#[tokio::test]
async fn static_unsupported_acp_route_fails_before_dispatch() {
    use crate::agents::context_recovery::{CompactionOwner, UNSUPPORTED_COMPACT_MESSAGE};
    use crate::agents::driver::{EngineDriver, RunKind, RunSpec};
    use crate::agents::engines::known::known_engine;
    use orbyn_contracts::PermissionMode;
    use std::collections::BTreeMap;

    let known = known_engine("fx").unwrap();
    let mut custom = known.as_custom();
    custom.id = "fx-static-route-test".into();
    let driver = AcpDriver::known(custom, known);
    let route = driver.compaction_route();
    assert_eq!(route.owner, CompactionOwner::Unsupported);
    assert!(route.refuses_compact());

    let cwd = std::path::PathBuf::from("/nonexistent/order3-slice1");
    let spec = RunSpec {
        run_id: "run".into(),
        thread_id: "thread".into(),
        cwd: cwd.clone(),
        checkout: cwd.clone(),
        library: cwd.clone(),
        local_skills: None,
        prompt: "SYSTEM CONTEXT\n\n/compact".into(),
        user_prompt: "/compact".into(),
        context: "SYSTEM CONTEXT".into(),
        kind: RunKind::Compact,
        mode: PermissionMode::NoApprovals,
        model: None,
        effort: None,
        options: BTreeMap::new(),
        resume: None,
        mcp_url: None,
        server_url: None,
        run_dir: cwd.join("run"),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
        forge_identity: None,
    };
    let (events, _receiver) = tokio::sync::mpsc::channel(4);
    let error = driver
        .start_run(spec, events)
        .await
        .err()
        .expect("statically unsupported route must not start");
    assert!(
        matches!(error, crate::error::CoreError::Unsupported(ref message) if message == UNSUPPORTED_COMPACT_MESSAGE),
        "{error:?}"
    );
}
