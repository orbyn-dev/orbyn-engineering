use std::collections::BTreeMap;
use std::ffi::OsString;

use orbyn_contracts::{ActionKind, AgUiEvent, PermissionMode};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::super::super::rpc::{Inbound, RpcClient};
use super::super::events::UpdateMapper;
use super::super::permissions::{answer_request, classify, gate_paths};
use super::super::{EngineEvent, MCP_SERVER_NAME};
use super::{
    COMMAND_INPUT_KEYS, ClientDisposition, EDIT_PATH_KEYS, FAMILY, client_disposition,
    current_run_context, spawn_confined, with_run_context,
};
use crate::agents::driver::pipes::EngineProcess;
use crate::testing::TempDir;

fn spawn_echo_rpc(
    env: &[(&str, &str)],
) -> (
    TempDir,
    crate::host::process::ManagedChild,
    RpcClient,
    mpsc::Receiver<Inbound>,
) {
    let dir = TempDir::new();
    let node = crate::host::process::resolve("node").expect("node required");
    let script = r#"require('readline').createInterface({input:process.stdin}).on('line',l=>process.stdout.write(JSON.stringify({jsonrpc:'2.0',method:'echo',params:JSON.parse(l)})+'\n'));"#;
    let args = vec![OsString::from("-e"), OsString::from(script)];
    let EngineProcess {
        child,
        stdin,
        stdout,
        ..
    } = spawn_confined(&node, &args, dir.path(), env, None).unwrap();
    let (rpc, inbound) = RpcClient::start(stdin, stdout, true);
    (dir, child, rpc, inbound)
}

#[tokio::test]
async fn client_side_permissions_allow_orbyn_mcp_and_extract_antigravity_keys() {
    let mcp_direct = json!({
        "toolCall": { "toolCallId": "t1", "title": "Running mcp_orbyn_engineering_search", "kind": "other" },
        "options": [{ "optionId": "once", "kind": "allow_once" }]
    });
    let mcp_proxied = json!({
        "toolCall": {
            "toolCallId": "t2",
            "title": "MCP Tool create_note",
            "kind": "other",
            "rawInput": { "ServerName": MCP_SERVER_NAME, "ToolName": "create_note" }
        },
        "options": [{ "optionId": "once", "kind": "allow_once" }]
    });
    let cmd_params = json!({
        "toolCall": {
            "toolCallId": "t3",
            "title": "Run command",
            "kind": "execute",
            "rawInput": { "CommandLine": "git status" }
        }
    });
    let edit_params = json!({
        "toolCall": {
            "toolCallId": "t4",
            "title": "Edit file",
            "kind": "edit",
            "rawInput": { "TargetFile": "src/lib.rs", "AbsolutePath": "/repo/src/lib.rs" }
        }
    });
    assert_eq!(COMMAND_INPUT_KEYS[0], "CommandLine");
    assert_eq!(EDIT_PATH_KEYS[0], "TargetFile");
    assert_eq!(
        classify(&cmd_params),
        (
            ActionKind::Command,
            "git status".into(),
            "Run command".into()
        )
    );
    assert_eq!(
        classify(&edit_params),
        (
            ActionKind::FileChange,
            "src/lib.rs".into(),
            "Edit file".into()
        )
    );
    assert_eq!(
        gate_paths(&edit_params, ActionKind::FileChange),
        vec!["src/lib.rs", "/repo/src/lib.rs"]
    );

    let (_dir, _child, rpc, mut inbound) = spawn_echo_rpc(&[]);
    let (tx, mut rx) = mpsc::channel(8);
    let cancel = CancellationToken::new();
    with_run_context(FAMILY, PermissionMode::AutoEdits, async {
        assert_eq!(
            client_disposition(current_run_context(), &mcp_direct, ActionKind::Tool, &[]),
            ClientDisposition::Allow
        );
        assert_eq!(
            client_disposition(current_run_context(), &cmd_params, ActionKind::Command, &[]),
            ClientDisposition::Ask
        );
        answer_request(
            &rpc,
            &tx,
            &cancel,
            None,
            json!(1),
            "session/request_permission".into(),
            mcp_proxied,
        );
    })
    .await;

    let Some(Inbound::Notification { params, .. }) = inbound.recv().await else {
        panic!("expected echoed rpc response");
    };
    assert_eq!(params["id"], 1);
    assert_eq!(
        params["result"]["outcome"],
        json!({ "outcome": "selected", "optionId": "once" })
    );
    assert!(
        rx.try_recv().is_err(),
        "auto-allowed Orbyn MCP must not prompt user"
    );
}

#[tokio::test]
async fn interaction_and_ask_question_elicitation_route_as_questions() {
    let (_dir, _child, rpc, mut inbound) = spawn_echo_rpc(&[]);
    let (tx, mut rx) = mpsc::channel(8);
    let cancel = CancellationToken::new();

    let interaction = json!({
        "toolCall": { "toolCallId": "interaction_9", "title": "Proceed with deploy?" },
        "options": [
            { "optionId": "opt_yes", "name": "Deploy now" },
            { "optionId": "opt_no", "name": "Abort" }
        ]
    });
    answer_request(
        &rpc,
        &tx,
        &cancel,
        None,
        json!(10),
        "session/request_permission".into(),
        interaction,
    );
    let Some(EngineEvent::Question(ask)) = rx.recv().await else {
        panic!("expected interaction question");
    };
    assert_eq!(ask.questions[0].id, "interaction_9");
    let _ = ask.reply.send(Some(BTreeMap::from([(
        "interaction_9".into(),
        vec!["Deploy now".into()],
    )])));
    let Some(Inbound::Notification { params, .. }) = inbound.recv().await else {
        panic!("expected rpc reply");
    };
    assert_eq!(
        params["result"]["outcome"],
        json!({ "outcome": "selected", "optionId": "opt_yes" })
    );

    let elicit = json!({
        "mode": "form",
        "message": "Select targets",
        "requestedSchema": {
            "properties": {
                "q1": {
                    "type": "string",
                    "title": "Primary?",
                    "oneOf": [{ "const": "prod", "title": "Production" }]
                },
                "q1_other": { "type": "string", "title": "Other" },
                "q2": {
                    "type": "array",
                    "title": "Extras?",
                    "items": { "anyOf": [{ "const": "a", "title": "Alpha" }, { "const": "b", "title": "Beta" }] }
                },
                "q2_other": { "type": "string", "title": "Other" }
            },
            "required": ["q1"]
        }
    });
    answer_request(
        &rpc,
        &tx,
        &cancel,
        None,
        json!(11),
        "elicitation/create".into(),
        elicit,
    );
    let Some(EngineEvent::Question(ask2)) = rx.recv().await else {
        panic!("expected elicitation question");
    };
    assert_eq!(ask2.questions.len(), 2);
    assert!(!ask2.questions[0].multi_select);
    assert!(ask2.questions[1].multi_select);
    let _ = ask2.reply.send(Some(BTreeMap::from([
        (
            "q1".into(),
            vec!["Production\n\nAttached file \"spec.md\"".into()],
        ),
        ("q2".into(), vec!["Alpha".into(), "custom note".into()]),
    ])));
    let Some(Inbound::Notification { params: reply2, .. }) = inbound.recv().await else {
        panic!("expected elicitation rpc reply");
    };
    assert_eq!(
        reply2["result"],
        json!({
            "action": "accept",
            "content": {
                "q1": "prod",
                "q1_other": "Attached file \"spec.md\"",
                "q2": ["a"],
                "q2_other": "custom note"
            }
        })
    );
}

#[test]
fn tool_summary_stripping_and_antigravity_subagent_activity() {
    let mut mapper = UpdateMapper::default();
    let mcp_args = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "m1",
        "title": "MCP Tool read_file",
        "rawInput": {
            "ServerName": MCP_SERVER_NAME,
            "ToolName": "read_file",
            "toolSummary": "secret",
            "Arguments": { "path": "a.rs", "toolSummary": "nested" }
        }
    }));
    let delta = mcp_args
        .iter()
        .find_map(|e| match e {
            EngineEvent::Agui(AgUiEvent::ToolCallArgs { delta, .. }) => Some(delta.clone()),
            _ => None,
        })
        .unwrap();
    let parsed: Value = serde_json::from_str(&delta).unwrap();
    assert!(parsed.get("toolSummary").is_none());
    assert!(parsed["Arguments"].get("toolSummary").is_none());
    assert_eq!(parsed["Arguments"]["path"], "a.rs");

    let non_mcp = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "n1",
        "title": "Run shell",
        "rawInput": { "CommandLine": "ls", "toolSummary": "keep me" }
    }));
    let non_mcp_delta = non_mcp
        .iter()
        .find_map(|e| match e {
            EngineEvent::Agui(AgUiEvent::ToolCallArgs { delta, .. }) => Some(delta.clone()),
            _ => None,
        })
        .unwrap();
    assert!(non_mcp_delta.contains("keep me"));

    let invoke = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "s1",
        "title": "Run invoke_subagent?",
        "kind": "other",
        "rawInput": { "subagent": "reviewer", "model": "gemini-3" }
    }));
    assert!(invoke.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "subagent.activity" && value["tool"] == "invoke_subagent" && value["status"] == "running"
    )));

    let swarm_pending = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "sw1",
        "title": "Running swarm",
        "kind": "other"
    }));
    assert!(!swarm_pending.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, .. }) if name == "subagent.activity"
    )));
    let swarm_done = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "sw1",
        "status": "completed",
        "rawInput": { "action": "add", "agentName": "worker" },
        "rawOutput": { "conversation_id": "conv_42" }
    }));
    assert!(swarm_done.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "subagent.activity"
                && value["tool"] == "swarm"
                && value["status"] == "completed"
                && value["transcriptPath"] == "conv_42"
    )));

    let swarm_list = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "sw_list",
        "title": "Running swarm",
        "kind": "other",
        "rawInput": { "action": "list" }
    }));
    assert!(!swarm_list.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, .. }) if name == "subagent.activity"
    )));
}
