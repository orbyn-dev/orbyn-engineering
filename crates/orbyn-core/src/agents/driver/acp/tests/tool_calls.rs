use super::super::events::UpdateMapper;
use super::*;
use orbyn_contracts::AgUiEvent;

#[test]
fn partial_raw_input_on_tool_call_is_updated_by_populated_tool_call_update() {
    let mut mapper = UpdateMapper::default();
    let start = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call_shell",
        "title": "shell",
        "status": "pending",
        "rawInput": { "cwd": "/repo" }
    }));
    assert!(
        start.iter().any(|e| matches!(
            e,
            EngineEvent::Agui(AgUiEvent::ToolCallArgs { tool_call_id, delta })
                if tool_call_id == "call_shell" && delta == r#"{"cwd":"/repo"}"#
        )),
        "expected initial placeholder ToolCallArgs: {start:?}"
    );

    let populated = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_shell",
        "status": "in_progress",
        "rawInput": { "command": "cargo test", "cwd": "/repo" }
    }));
    assert!(
        matches!(
            populated.as_slice(),
            [EngineEvent::Agui(AgUiEvent::ToolCallArgs { tool_call_id, delta })]
                if tool_call_id == "call_shell"
                    && serde_json::from_str::<Value>(delta).unwrap()
                        == json!({ "command": "cargo test", "cwd": "/repo" })
        ),
        "expected updated ToolCallArgs for richer rawInput: {populated:?}"
    );

    // Repeating identical rawInput or downgrading to a subset must not re-emit ToolCallArgs.
    let subset = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_shell",
        "status": "in_progress",
        "rawInput": { "cwd": "/repo" }
    }));
    assert!(
        subset.is_empty(),
        "strict subset must not re-emit: {subset:?}"
    );

    let finish = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_shell",
        "status": "completed",
        "rawInput": { "command": "cargo test", "cwd": "/repo" },
        "rawOutput": { "metadata": { "exit": 0, "status": "completed", "truncated": false } },
        "content": [{ "type": "content", "content": { "type": "text", "text": "test result: ok." } }]
    }));
    assert!(
        !finish
            .iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallArgs { .. }))),
        "identical rawInput on completion must not duplicate: {finish:?}"
    );
    assert!(finish.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "tool.finished" && value["toolCallId"] == "call_shell" && value["exitCode"] == 0
    )));
    assert!(finish.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "tool.outcome" && value["toolCallId"] == "call_shell" && value["outcome"] == "success"
    )));
    assert!(finish.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::ToolCallResult { tool_call_id, content, .. })
            if tool_call_id == "call_shell" && content == "test result: ok."
    )));
}

#[test]
fn metadata_only_null_and_empty_raw_output_fall_back_to_update_content() {
    let cases = [
        (
            "metadata-exit",
            json!({ "metadata": { "exit": 101, "status": "completed", "truncated": false } }),
            json!([{ "type": "content", "content": { "type": "text", "text": "error[E0425]: cannot find value" } }]),
            "error[E0425]: cannot find value",
        ),
        (
            "metadata-matches",
            json!({ "metadata": { "matches": 100, "truncated": true } }),
            json!([{ "type": "text", "text": "src/a.rs:1:hit\nsrc/b.rs:2:hit" }]),
            "src/a.rs:1:hit\nsrc/b.rs:2:hit",
        ),
        (
            "null-raw-output",
            Value::Null,
            json!([{ "type": "content", "content": { "type": "text", "text": "stdout text" } }]),
            "stdout text",
        ),
        (
            "empty-object-raw-output",
            json!({}),
            json!([{ "type": "content", "content": { "type": "text", "text": "from content" } }]),
            "from content",
        ),
        (
            "metadata-only-without-content",
            json!({ "metadata": { "exit": 0, "status": "completed" } }),
            json!([]),
            "",
        ),
        (
            "payload-object-preserved",
            json!({ "stdout": "real payload", "metadata": { "exit": 0 } }),
            json!([{ "type": "content", "content": { "type": "text", "text": "ignored" } }]),
            r#"{"metadata":{"exit":0},"stdout":"real payload"}"#,
        ),
    ];

    for (id, raw_output, content, expected) in cases {
        let mut mapper = UpdateMapper::default();
        mapper.on_update(&json!({
            "sessionUpdate": "tool_call",
            "toolCallId": id,
            "title": "shell"
        }));
        let finished = mapper.on_update(&json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": id,
            "status": "completed",
            "rawOutput": raw_output,
            "content": content
        }));
        let result = finished.iter().find_map(|e| match e {
            EngineEvent::Agui(AgUiEvent::ToolCallResult { content, .. }) => Some(content.as_str()),
            _ => None,
        });
        assert_eq!(result, Some(expected), "case {id}: {finished:?}");
    }
}

#[test]
fn non_zero_exit_code_in_completed_tool_call_update_emits_failure_and_exit_code() {
    for (id, raw_output, expected_code) in [
        (
            "meta-exit",
            json!({ "metadata": { "exit": 101, "status": "completed", "truncated": false } }),
            101,
        ),
        ("top-exit-code", json!({ "exitCode": 2 }), 2),
        ("snake-exit-code", json!({ "exit_code": 1 }), 1),
    ] {
        let mut mapper = UpdateMapper::default();
        mapper.on_update(&json!({
            "sessionUpdate": "tool_call",
            "toolCallId": id,
            "title": "shell",
            "rawInput": { "command": "cargo test" }
        }));
        let finish = mapper.on_update(&json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": id,
            "status": "completed",
            "rawOutput": raw_output,
            "content": [{ "type": "content", "content": { "type": "text", "text": "FAILED" } }]
        }));
        assert!(
            finish.iter().any(|e| matches!(
                e,
                EngineEvent::Agui(AgUiEvent::Custom { name, value })
                    if name == "tool.finished"
                        && value["toolCallId"] == id
                        && value["exitCode"] == expected_code
            )),
            "expected tool.finished exitCode={expected_code} for {id}: {finish:?}"
        );
        assert!(
            finish.iter().any(|e| matches!(
                e,
                EngineEvent::Agui(AgUiEvent::Custom { name, value })
                    if name == "tool.outcome"
                        && value["toolCallId"] == id
                        && value["outcome"] == "failure"
            )),
            "expected tool.outcome=failure for non-zero exit in {id}: {finish:?}"
        );
    }
}

#[test]
fn error_outcome_classifies_acp_transport_errors_as_retryable_network_failures() {
    for raw in [
        "Internal error: fetch failed: ECONNREFUSED 127.0.0.1:443",
        "getaddrinfo ENOTFOUND api.openai.com",
        "provider.transport: upstream socket closed",
        "read ECONNRESET",
        "connect ETIMEDOUT 10.0.0.1:443",
    ] {
        let outcome = super::super::error_outcome(&CoreError::EngineUnavailable(raw.into()));
        let EngineOutcome::FailedWith(failure) = outcome else {
            panic!("expected FailedWith for {raw}, got {outcome:?}");
        };
        assert!(
            failure
                .message
                .starts_with(crate::agents::driver::diagnostics::NETWORK_FAILURE_PREFIX),
            "expected clean network failure message for {raw}: {}",
            failure.message
        );
        assert_eq!(
            failure.retry,
            Some(crate::agents::driver::RetryInfo {
                after_ms: None,
                why: crate::agents::driver::RetryWhy::Network,
            }),
            "expected RetryWhy::Network for {raw}"
        );
    }

    let non_network =
        super::super::error_outcome(&CoreError::EngineUnavailable("invalid model id".into()));
    assert_eq!(
        non_network,
        EngineOutcome::Failed("invalid model id".into())
    );
}

#[tokio::test]
async fn acp_one_shot_runs_isolated_denies_tools_deletes_session_and_respects_managed_gate() {
    use crate::agents::driver::EngineDriver;
    use crate::agents::engines::known::known_engine;

    let custom = AcpDriver::new(CustomEngine {
        id: "custom-acp".into(),
        name: "Custom ACP".into(),
        tier: EngineTier::Acp,
        target: "node".into(),
        args: Vec::new(),
    });
    assert!(
        custom.supports_one_shot(),
        "custom and registry ACP engines support one_shot when asks=true"
    );

    let unmanaged = known_engine("droid").unwrap();
    assert!(
        !AcpDriver::known(unmanaged.as_custom(), unmanaged).supports_one_shot(),
        "unmanaged ACP engines must not run one_shot"
    );

    let dir = ProbeDir::new().unwrap();
    let script = dir.path().join("one_shot_peer.cjs");
    let record = dir.path().join("calls.jsonl");
    let peer_js = r#"
const fs = require("node:fs");
const readline = require("node:readline");
const [record] = process.argv.slice(2);
const log = (v) => fs.appendFileSync(record, JSON.stringify(v) + "\n");
const send = (v) => fs.writeSync(1, JSON.stringify({ jsonrpc: "2.0", ...v }) + "\n");
let pendingPrompt = null;
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const msg = JSON.parse(line);
  log(msg);
  if (!msg.method) {
    if (msg.id === 99 && pendingPrompt !== null) {
      send({
        method: "session/update",
        params: {
          sessionId: "s-title",
          update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Fix ACP transport errors" } },
        },
      });
      send({ id: pendingPrompt, result: { stopReason: "end_turn" } });
      pendingPrompt = null;
    }
    return;
  }
  const id = msg.id;
  if (msg.method === "initialize") {
    return send({
      id,
      result: {
        protocolVersion: 1,
        agentCapabilities: { sessionCapabilities: { delete: {} } },
      },
    });
  }
  if (msg.method === "session/new") {
    return send({
      id,
      result: {
        sessionId: "s-title",
        models: { currentModelId: "default", availableModels: [{ modelId: "fast-model", name: "Fast" }] },
      },
    });
  }
  if (msg.method === "session/set_model") {
    return send({ id, result: {} });
  }
  if (msg.method === "session/prompt") {
    pendingPrompt = id;
    // Try requesting a permission during one-shot; driver must reject_once.
    return send({
      id: 99,
      method: "session/request_permission",
      params: {
        sessionId: "s-title",
        toolCall: { toolCallId: "t1", title: "shell", kind: "execute", rawInput: { command: "ls" } },
        options: [
          { optionId: "allow", kind: "allow_once", name: "Allow" },
          { optionId: "deny", kind: "reject_once", name: "Deny" },
        ],
      },
    });
  }
  if (msg.method === "session/delete") {
    return send({ id, result: {} });
  }
  send({ id, error: { code: -32601, message: "unsupported" } });
});
"#;
    std::fs::write(&script, peer_js).unwrap();
    let node = crate::host::process::resolve("node")
        .expect("Node is required by the repository's protocol fixture");
    let known = known_engine("opencode").unwrap();
    let mut engine = known.as_custom();
    engine.target = node.path.to_string_lossy().into_owned();
    engine.args = vec![
        script.to_string_lossy().into_owned(),
        record.to_string_lossy().into_owned(),
    ];
    let driver = AcpDriver::known(engine, known);
    assert!(driver.supports_one_shot());

    let reply = driver
        .one_shot("Write a short title", Some("fast-model"))
        .await
        .unwrap();
    assert_eq!(reply, "Fix ACP transport errors");

    let lines: Vec<Value> = std::fs::read_to_string(&record)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(
        lines.iter().any(|m| {
            m.get("method").and_then(Value::as_str) == Some("session/set_model")
                && m["params"]["modelId"] == "fast-model"
        }),
        "expected session/set_model: {lines:?}"
    );
    assert!(
        lines.iter().any(|m| {
            m.get("id") == Some(&json!(99)) && m["result"]["outcome"]["optionId"] == "deny"
        }),
        "permission request during one_shot must be rejected: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|m| m.get("method").and_then(Value::as_str) == Some("session/delete")),
        "one_shot must delete its temporary session: {lines:?}"
    );
}
