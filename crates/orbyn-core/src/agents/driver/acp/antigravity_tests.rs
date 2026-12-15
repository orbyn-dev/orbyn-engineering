use std::collections::BTreeMap;
use std::ffi::OsString;

use orbyn_contracts::{ActionKind, AgUiEvent, CustomEngine, EngineTier, PermissionMode};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::super::rpc::{Inbound, RpcCallError, RpcClient};
use super::antigravity::{
    COMMAND_INPUT_KEYS, ClientDisposition, EDIT_PATH_KEYS, ErrorKind, FAMILY, STRIPPED_ENV_VARS,
    advertises_auto_mode, attach_security_warning, classify_rpc_error, client_disposition,
    extract_security_warning, host_wire_mode, offered_permission_modes, parse_version,
    resolve_wire_mode, resolved_env, session_meta, spawn_confined, with_run_context,
};
use super::events::UpdateMapper;
use super::handshake::{StartFailure, open_session};
use super::permissions::{answer_request, classify, gate_paths, stop_outcome};
use super::sessions::{accept_version, initialize_params, v2_enabled_for};
use super::sign_in::SignInSlot;
use super::{
    AcpDriver, EngineEvent, EngineOutcome, MCP_SERVER_NAME, RunSpec, permission_action,
    servers_for_family,
};
use crate::agents::driver::pipes::EngineProcess;
use crate::agents::driver::{RunKind, host::HostAcpAgent};
use crate::agents::engines::known::known_engine;
use crate::agents::permission_modes;
use crate::error::CoreError;
use crate::testing::TempDir;

const SANITIZED_INITIALIZE_JSON: &str = r#"{
  "protocolVersion": 2,
  "agentCapabilities": {
    "loadSession": true,
    "mcpCapabilities": { "http": true, "sse": true },
    "promptCapabilities": { "embeddedContext": true, "image": true },
    "sessionCapabilities": { "list": {}, "resume": {} }
  },
  "authMethods": [
    { "id": "oauth-personal", "name": "Google Account (Personal)", "description": "Sign in" },
    { "id": "oauth-business", "name": "Google Account (Business)", "description": "Sign in" },
    { "id": "gemini-api-key", "name": "Gemini API Key", "description": "Use key" },
    { "id": "agent-platform", "name": "Agent Platform", "description": "Sign in" }
  ],
  "agentInfo": {
    "name": "antigravity-acp",
    "title": "Google Antigravity",
    "version": "agy_acp_server_1.1.1"
  }
}"#;

fn sample_spec(dir: &TempDir, mode: PermissionMode) -> RunSpec {
    let cwd = dir.path().join("cwd");
    let run_dir = dir.path().join("run");
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(&run_dir).unwrap();
    RunSpec {
        run_id: "run_1".into(),
        thread_id: "thread_1".into(),
        cwd: cwd.clone(),
        checkout: cwd.clone(),
        library: cwd,
        local_skills: None,
        prompt: "hi".into(),
        user_prompt: "hi".into(),
        context: String::new(),
        kind: RunKind::Turn,
        mode,
        model: None,
        effort: None,
        options: BTreeMap::new(),
        resume: None,
        mcp_url: Some("http://127.0.0.1:9999/mcp/tok".into()),
        run_dir,
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
    }
}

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

#[test]
fn sanitized_initialize_fixture_and_v2_default_and_unadvertised_http_mcp() {
    assert!(v2_enabled_for(None));
    assert!(v2_enabled_for(Some("1")));
    assert!(!v2_enabled_for(Some("0")));

    let offered = initialize_params();
    assert_eq!(offered["protocolVersion"], 2);
    assert_eq!(
        offered["clientCapabilities"]["elicitation"]["form"],
        json!({})
    );

    let mut init: Value = serde_json::from_str(SANITIZED_INITIALIZE_JSON).unwrap();
    let normalized = accept_version(init.clone(), true).unwrap();
    assert_eq!(normalized["protocolVersion"], 2);
    assert_eq!(normalized["agentInfo"]["name"], "antigravity-acp");

    assert_eq!(parse_version("agy_acp_server_1.1.1"), Some((1, 1, 1)));
    assert_eq!(parse_version("agy_acp_server_1.5.26"), Some((1, 5, 26)));
    assert_eq!(session_meta(&init, true), None);
    init["agentInfo"]["version"] = json!("agy_acp_server_1.5.26");
    assert_eq!(
        session_meta(&init, true),
        Some(json!({ "antigravity": { "eagerMcpServers": [MCP_SERVER_NAME] } }))
    );
    assert_eq!(session_meta(&init, false), None);

    let dir = TempDir::new();
    let plain_init = json!({ "agentCapabilities": {} });
    let url = "http://127.0.0.1:4321/mcp/secret";
    let servers = servers_for_family(FAMILY, &plain_init, Some(url), dir.path(), || None);
    assert_eq!(servers[0]["type"], "http");
    assert_eq!(servers[0]["url"], url);
}

#[tokio::test]
async fn handshake_replay_sends_eager_mcp_and_default_wire_mode() {
    let dir = TempDir::new();
    let log = dir.path().join("calls.jsonl");
    let mut init: Value = serde_json::from_str(SANITIZED_INITIALIZE_JSON).unwrap();
    init["agentInfo"]["version"] = json!("agy_acp_server_1.5.26");
    let peer = dir.path().join("peer.js");
    std::fs::write(
        &peer,
        format!(
            "const fs=require('fs');\n\
             const init={init};\n\
             require('readline').createInterface({{input:process.stdin}}).on('line',l=>{{
               const m=JSON.parse(l);\n\
               fs.appendFileSync({log:?},JSON.stringify(m)+'\\n');\n\
               const w=r=>process.stdout.write(JSON.stringify({{jsonrpc:'2.0',id:m.id,result:r}})+'\\n');\n\
               if(m.method==='initialize') w(init);\n\
               else if(m.method==='session/new') w({{sessionId:'agy-1',modes:{{availableModes:[{{id:'default'}},{{id:'plan'}}]}}}});\n\
               else w({{}});\n\
             }});"
        ),
    )
    .unwrap();
    let node = crate::host::process::resolve("node").expect("node required");
    let args = vec![peer.into_os_string()];
    let EngineProcess {
        child: _child,
        stdin,
        stdout,
        ..
    } = spawn_confined(&node, &args, dir.path(), &[], None).unwrap();
    let (rpc, mut inbound) = RpcClient::start(stdin, stdout, true);

    let mut spec = sample_spec(&dir, PermissionMode::FullAccess);
    spec.options.insert("mode".into(), "yolo".into());
    let slot = SignInSlot {
        id: FAMILY.into(),
        launch: vec!["agy".into()],
    };
    let opened = open_session(&rpc, &mut inbound, &spec, &slot, FAMILY)
        .await
        .map_err(|f| *f.error)
        .unwrap();
    assert!(!opened.v2_wire);
    assert_eq!(opened.init["protocolVersion"], 2);
    assert_eq!(opened.agent.1, "agy_acp_server_1.5.26");

    let recorded: Vec<Value> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(recorded[0]["method"], "initialize");
    assert_eq!(recorded[1]["method"], "session/new");
    assert_eq!(recorded[1]["params"]["mcpServers"][0]["type"], "http");
    assert_eq!(
        recorded[1]["params"]["_meta"]["antigravity"]["eagerMcpServers"],
        json!([MCP_SERVER_NAME])
    );
    assert_eq!(recorded[2]["method"], "session/set_mode");
    assert_eq!(recorded[2]["params"]["modeId"], "default");
}

#[test]
fn wire_mode_never_sends_yolo_and_dynamic_auto_requires_advertisement() {
    let default_only =
        json!({ "modes": { "availableModes": [{ "id": "default" }, { "id": "plan" }] } });
    let with_auto =
        json!({ "modes": { "availableModes": [{ "id": "default" }, { "id": "auto" }] } });

    for mode in [
        PermissionMode::Supervised,
        PermissionMode::AutoEdits,
        PermissionMode::FullAccess,
    ] {
        assert_eq!(
            resolve_wire_mode(&default_only, mode, None).as_deref(),
            Some("default")
        );
    }
    assert_eq!(
        resolve_wire_mode(&default_only, PermissionMode::Auto, None).as_deref(),
        Some("default")
    );
    assert_eq!(
        resolve_wire_mode(&with_auto, PermissionMode::Auto, None).as_deref(),
        Some("auto")
    );
    assert_eq!(
        resolve_wire_mode(&with_auto, PermissionMode::FullAccess, Some("yolo")).as_deref(),
        Some("default")
    );
    assert_eq!(
        resolve_wire_mode(&with_auto, PermissionMode::AutoEdits, Some("auto_edit")).as_deref(),
        Some("default")
    );
    assert_eq!(
        resolve_wire_mode(&default_only, PermissionMode::Auto, Some("auto")).as_deref(),
        Some("default")
    );

    assert!(!advertises_auto_mode(&default_only));
    assert!(advertises_auto_mode(&with_auto));
    assert!(!offered_permission_modes(&default_only).contains(&PermissionMode::Auto));
    assert!(offered_permission_modes(&with_auto).contains(&PermissionMode::Auto));
    assert_eq!(
        permission_modes::offered("antigravity"),
        vec![
            PermissionMode::Supervised,
            PermissionMode::AutoEdits,
            PermissionMode::FullAccess
        ]
    );

    let known = known_engine("antigravity").unwrap();
    let engine = CustomEngine {
        id: "antigravity".into(),
        name: "Antigravity".into(),
        tier: EngineTier::Acp,
        target: "agy".into(),
        args: vec![],
    };
    let host_agent = HostAcpAgent::for_engine(&engine, Some(known));
    assert!(
        host_agent
            .env
            .iter()
            .any(|(k, v)| k == "AGY_CLI_DISABLE_AUTO_UPDATE" && v == "true")
    );
    let dir = TempDir::new();
    let _spec = sample_spec(&dir, PermissionMode::FullAccess);
    assert_eq!(
        host_wire_mode(Some("yolo"), PermissionMode::FullAccess),
        "default"
    );
    assert_eq!(
        host_wire_mode(Some("auto_edit"), PermissionMode::AutoEdits),
        "default"
    );
    assert_eq!(host_wire_mode(None, PermissionMode::Auto), "auto");
    let _driver = AcpDriver::known(engine, known);
}

#[tokio::test]
async fn env_hygiene_strips_all_18_vars_case_insensitively_and_reapplies_custom() {
    assert_eq!(STRIPPED_ENV_VARS.len(), 18);
    let mut inherited: Vec<(OsString, OsString)> = STRIPPED_ENV_VARS
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let name = if i % 2 == 0 {
                k.to_ascii_lowercase()
            } else {
                (*k).to_owned()
            };
            (OsString::from(name), OsString::from("ambient"))
        })
        .collect();
    inherited.push((OsString::from("KEEP_ME"), OsString::from("yes")));

    let cleaned = resolved_env(
        &inherited,
        &[
            ("GEMINI_API_KEY", "explicit-override"),
            ("AGY_CLI_DISABLE_AUTO_UPDATE", "false"),
        ],
    );
    let map: BTreeMap<String, String> = cleaned
        .into_iter()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect();
    assert_eq!(map.get("KEEP_ME").map(String::as_str), Some("yes"));
    assert_eq!(
        map.get("GEMINI_API_KEY").map(String::as_str),
        Some("explicit-override")
    );
    assert_eq!(
        map.get("AGY_CLI_DISABLE_AUTO_UPDATE").map(String::as_str),
        Some("false")
    );
    for key in STRIPPED_ENV_VARS {
        if key != "GEMINI_API_KEY" && key != "AGY_CLI_DISABLE_AUTO_UPDATE" {
            assert!(
                !map.keys().any(|k| k.eq_ignore_ascii_case(key)),
                "leaked {key}"
            );
        }
    }

    let dir = TempDir::new();
    let node = crate::host::process::resolve("node").expect("node required");
    let args = vec![
        OsString::from("-e"),
        OsString::from("process.stdout.write(JSON.stringify(process.env)+'\\n')"),
    ];
    let EngineProcess {
        child: _child,
        mut stdout,
        ..
    } = spawn_confined(&node, &args, dir.path(), &[("CUSTOM_KEY", "ok")], None).unwrap();
    let mut buf = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut stdout, &mut buf)
        .await
        .unwrap();
    let child_env: Value = serde_json::from_str(buf.trim()).unwrap();
    assert_eq!(child_env["AGY_CLI_DISABLE_AUTO_UPDATE"], "true");
    assert_eq!(child_env["CUSTOM_KEY"], "ok");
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
            client_disposition(
                super::antigravity::current_run_context(),
                &mcp_direct,
                ActionKind::Tool,
                &[]
            ),
            ClientDisposition::Allow
        );
        assert_eq!(
            client_disposition(
                super::antigravity::current_run_context(),
                &cmd_params,
                ActionKind::Command,
                &[]
            ),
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

#[test]
fn rpc_errors_and_security_warning_classification() {
    let no_browser = StartFailure::agent(
        RpcCallError {
            code: Some(-32603),
            error: CoreError::EngineUnavailable("No browser is available here for OAuth.".into()),
        },
        "failed",
    );
    assert!(no_browser.auth_required);
    assert!(no_browser.error.to_string().contains("agy acp --login"));

    assert_eq!(
        classify_rpc_error(Some(-32000), "Access denied: SUBSCRIPTION_REQUIRED"),
        Some(ErrorKind::SubscriptionRequired(
            "Google requires an eligible Antigravity subscription for this account.".into()
        ))
    );
    let sub_refusal = stop_outcome(&json!({
        "stopReason": "refusal",
        "_meta": { "error": { "message": "SUBSCRIPTION_REQUIRED" } }
    }));
    assert_eq!(
        sub_refusal,
        EngineOutcome::Failed(
            "Google requires an eligible Antigravity subscription for this account.".into()
        )
    );

    let long_msg = "x".repeat(600);
    let req = json!({
        "toolCall": { "toolCallId": "c1", "title": "Run shell", "kind": "execute", "rawInput": { "CommandLine": "rm -rf /tmp/x" } },
        "options": [
            { "optionId": "once", "kind": "allow_once", "_meta": { "agy.security.warning": { "title": "Once warning" } } },
            { "optionId": "always", "kind": "allow_always", "_meta": { "agy.security.warning": { "message": long_msg } } }
        ]
    });
    let extracted = extract_security_warning(&req).unwrap();
    assert_eq!(extracted.chars().count(), 512);
    assert!(extracted.ends_with("..."));
    assert_eq!(
        permission_action(&req).detail["security_warning"],
        extracted
    );
    let mut host_detail = json!({ "options": req["options"] });
    attach_security_warning(&mut host_detail);
    assert_eq!(host_detail["security_warning"], extracted);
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
