use std::collections::BTreeMap;
use std::ffi::OsString;

use orbyn_contracts::{CustomEngine, EngineTier, PermissionMode};
use serde_json::{Value, json};

use super::super::super::rpc::{RpcCallError, RpcClient};
use super::super::handshake::{StartFailure, open_session};
use super::super::permissions::stop_outcome;
use super::super::sessions::{accept_version, initialize_params, v2_enabled_for};
use super::super::sign_in::SignInSlot;
use super::super::{
    EngineOutcome, MCP_SERVER_NAME, RunSpec, permission_action, servers_for_family,
};
use super::{
    ErrorKind, FAMILY, STRIPPED_ENV_VARS, advertises_auto_mode, attach_security_warning,
    classify_rpc_error, extract_security_warning, host_wire_mode, offered_permission_modes,
    parse_version, resolve_wire_mode, session_meta, spawn_confined_with_secret,
    stripped_inherited_keys,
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
        server_url: None,
        run_dir,
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
        forge_identity: None,
    }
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
    } = spawn_confined_with_secret(&node, &args, dir.path(), &[], None, None).unwrap();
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
    assert_eq!(
        host_wire_mode(Some("yolo"), PermissionMode::FullAccess),
        "default"
    );
    assert_eq!(
        host_wire_mode(Some("auto_edit"), PermissionMode::AutoEdits),
        "default"
    );
    assert_eq!(host_wire_mode(None, PermissionMode::Auto), "auto");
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

    let stripped = stripped_inherited_keys(&inherited);
    assert_eq!(stripped.len(), STRIPPED_ENV_VARS.len());
    assert!(
        !stripped
            .iter()
            .any(|k| k.to_string_lossy().eq_ignore_ascii_case("KEEP_ME")),
        "unrelated env var must not be stripped"
    );
    for key in STRIPPED_ENV_VARS {
        assert!(
            stripped
                .iter()
                .any(|k| k.to_string_lossy().eq_ignore_ascii_case(key)),
            "missed stripped env var {key}"
        );
    }

    let dir = TempDir::new();
    let node = crate::host::process::resolve("node").expect("node required");
    let args = vec![
        OsString::from("-e"),
        OsString::from("process.stdout.write(JSON.stringify(process.env)+'\\n')"),
    ];
    let spawn_env = |extra: &[(&str, &str)]| {
        let node = node.clone();
        let args = args.clone();
        let path = dir.path().to_path_buf();
        let extra: Vec<(String, String)> = extra
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        async move {
            let refs: Vec<(&str, &str)> = extra
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let EngineProcess {
                child: _child,
                mut stdout,
                ..
            } = spawn_confined_with_secret(&node, &args, &path, &refs, None, None).unwrap();
            let mut buf = String::new();
            tokio::io::AsyncReadExt::read_to_string(&mut stdout, &mut buf)
                .await
                .unwrap();
            serde_json::from_str::<Value>(buf.trim()).unwrap()
        }
    };
    let child_env = spawn_env(&[("CUSTOM_KEY", "ok")]).await;
    assert_eq!(child_env["AGY_CLI_DISABLE_AUTO_UPDATE"], "true");
    assert_eq!(child_env["CUSTOM_KEY"], "ok");

    let overridden_env = spawn_env(&[
        ("GEMINI_API_KEY", "explicit-override"),
        ("AGY_CLI_DISABLE_AUTO_UPDATE", "false"),
    ])
    .await;
    assert_eq!(overridden_env["GEMINI_API_KEY"], "explicit-override");
    assert_eq!(overridden_env["AGY_CLI_DISABLE_AUTO_UPDATE"], "false");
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
async fn spawn_confined_with_secret_injects_key_at_spawn_only() {
    let dir = TempDir::new();
    let node = crate::host::process::resolve("node").expect("node required");
    let args = vec![
        OsString::from("-e"),
        OsString::from("process.stdout.write(JSON.stringify(process.env)+'\\n')"),
    ];
    let source: crate::agents::driver::host::SecretSource = std::sync::Arc::new(|| {
        Some(crate::credentials::SpawnSecret::from_value(
            "GEMINI_API_KEY",
            "sk-spawn-only-999".to_owned(),
        ))
    });
    let EngineProcess {
        child: _child,
        mut stdout,
        ..
    } = super::spawn_confined_with_secret(
        &node,
        &args,
        dir.path(),
        &[("GEMINI_HOME", "/tmp/isolated-home")],
        None,
        Some(&source),
    )
    .unwrap();
    let mut buf = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut stdout, &mut buf)
        .await
        .unwrap();
    let child_env: Value = serde_json::from_str(buf.trim()).unwrap();
    assert_eq!(child_env["GEMINI_API_KEY"], "sk-spawn-only-999");
    assert_eq!(child_env["GEMINI_HOME"], "/tmp/isolated-home");
}
