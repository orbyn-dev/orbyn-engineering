use std::collections::BTreeMap;
use std::sync::Arc;

use orbyn_contracts::{CustomEngine, EngineTier};
use serde_json::json;

use super::auth::{
    AcpAuthLoginRequest, AcpAuthMethodKind, AcpProviderDisableRequest, AcpProviderSetRequest,
};
use super::tool_dirs::{InstallReceipt, write_receipt};
use crate::Core;
use crate::credentials::{Credentials, DEV_SERVICE, MemoryBackend};

const TEST_SECRET: &str = "sk-acp-live-0123456789abcdef9876543210";

/// Writes a Node.js fake ACP peer script and registers it as `acp-<agent_id>` in `core`.
fn register_fake_acp_agent(
    core: &Core,
    dir: &std::path::Path,
    agent_id: &str,
    peer_js: &str,
) -> std::path::PathBuf {
    let script = dir.join(format!("{agent_id}_peer.cjs"));
    let log_file = dir.join(format!("{agent_id}_calls.jsonl"));
    std::fs::write(&script, peer_js).unwrap();
    core.store
        .save_custom_engine(
            &CustomEngine {
                id: format!("acp-{agent_id}"),
                name: format!("Fake {agent_id}"),
                tier: EngineTier::Acp,
                target: "node".into(),
                args: vec![
                    script.to_string_lossy().into_owned(),
                    log_file.to_string_lossy().into_owned(),
                ],
            },
            "tester",
        )
        .unwrap();
    log_file
}

fn open_test_core(dir: &std::path::Path) -> (Core, Arc<MemoryBackend>) {
    let memory = Arc::new(MemoryBackend::default());
    let mut config = crate::app::CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let mut core = Core::open(config).unwrap();
    core.credentials = Credentials::new(memory.clone(), DEV_SERVICE);
    (core, memory)
}

const FULL_PEER_JS: &str = r#"
const fs = require("node:fs");
const readline = require("node:readline");
const [logFile] = process.argv.slice(2);
const log = (v) => fs.appendFileSync(logFile, JSON.stringify(v) + "\n");
const send = (v) => fs.writeSync(1, JSON.stringify({ jsonrpc: "2.0", ...v }) + "\n");

readline.createInterface({ input: process.stdin }).on("line", (line) => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  log({ method: msg.method, hasKeyEnv: Boolean(process.env.DEMO_API_KEY) });
  if (!msg.method) return;
  const id = msg.id;
  if (msg.method === "initialize") {
    return send({
      id,
      result: {
        protocolVersion: 1,
        authMethods: [
          { id: "oauth", name: "Browser OAuth", type: "agent", description: "Sign in via browser" },
          { id: "cli-login", name: "CLI Login", type: "terminal", args: ["login", "--browser"], description: "Run CLI login" },
          { id: "api-key", name: "API Key", type: "env_var", vars: [{ name: "DEMO_API_KEY", label: "Demo API Key", secret: true }] }
        ],
        agentCapabilities: {
          auth: { logout: {} },
          providers: {}
        }
      }
    });
  }
  if (msg.method === "authenticate") {
    if (msg.params && msg.params.methodId === "oauth") {
      send({
        id: 777,
        method: "elicitation/create",
        params: { mode: "url", url: "https://auth.example.test/login?code=abc", message: "Open browser to continue" }
      });
      return;
    }
    return send({ id, result: { ok: true } });
  }
  if (msg.method === "auth/logout") {
    return send({ id, error: { code: -32601, message: "method not found" } });
  }
  if (msg.method === "logout") {
    return send({ id, result: { ok: true } });
  }
  if (msg.method === "providers/list") {
    return send({ id, result: { providers: [{ id: "openai", enabled: true }] } });
  }
  if (msg.method === "providers/set") {
    return send({ id, result: { providerId: msg.params.providerId, saved: true } });
  }
  if (msg.method === "providers/disable") {
    return send({ id, result: { providerId: msg.params.providerId, disabled: true } });
  }
  send({ id, error: { code: -32601, message: "unknown" } });
});
"#;

#[tokio::test]
async fn acp_auth_env_var_is_write_only_and_never_leaks() {
    let dir = crate::testing::TempDir::new();
    let (core, _memory) = open_test_core(dir.path());
    let log_file = register_fake_acp_agent(&core, dir.path(), "demo", FULL_PEER_JS);

    let mut vars = BTreeMap::new();
    vars.insert("DEMO_API_KEY".into(), TEST_SECRET.into());
    let req = AcpAuthLoginRequest::EnvVar {
        method_id: Some("api-key".into()),
        vars,
    };
    let debug_str = format!("{req:?}");
    assert!(
        !debug_str.contains(TEST_SECRET),
        "Debug on AcpAuthLoginRequest must never include secret values"
    );

    let login = core.acp_agent_auth_login("demo", req).await.unwrap();
    assert_eq!(login.status, "saved");
    assert_eq!(login.saved_secret_keys, vec!["DEMO_API_KEY"]);
    let login_json = serde_json::to_string(&login).unwrap();
    assert!(!login_json.contains(TEST_SECRET));

    let status = core.acp_agent_auth_status("demo").await.unwrap();
    assert_eq!(status.agent_id, "demo");
    assert!(status.can_logout);
    assert!(status.can_configure_providers);
    assert_eq!(status.methods.len(), 3);
    assert_eq!(status.methods[0].kind, AcpAuthMethodKind::Agent);
    assert_eq!(status.methods[1].kind, AcpAuthMethodKind::Terminal);
    assert_eq!(status.methods[2].kind, AcpAuthMethodKind::EnvVar);
    assert_eq!(status.saved_secret_keys, vec!["DEMO_API_KEY"]);
    let status_json = serde_json::to_string(&status).unwrap();
    assert!(!status_json.contains(TEST_SECRET));

    // Verify the spawned agent received DEMO_API_KEY from keychain.
    let log_text = std::fs::read_to_string(&log_file).unwrap();
    assert!(log_text.contains("\"hasKeyEnv\":true"));
    assert!(!log_text.contains(TEST_SECRET));

    let assert_no_secret = |path: &std::path::Path| {
        let bytes = std::fs::read(path)
            .unwrap_or_else(|error| panic!("could not inspect {}: {error}", path.display()));
        assert!(
            !bytes
                .windows(TEST_SECRET.len())
                .any(|w| w == TEST_SECRET.as_bytes()),
            "data file {} must never store ACP env_var secret values",
            path.display()
        );
    };
    // Scan the live database and WAL before logout or shutdown can change them.
    // Windows blocks reads of the owner lock until Core releases it below.
    let data_dir = dir.path().join("data");
    let owner_lock = data_dir.join("orbynd.lock");
    for entry in std::fs::read_dir(&data_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.metadata().unwrap().is_file() && !(cfg!(windows) && path == owner_lock) {
            assert_no_secret(&path);
        }
    }

    // Logout calls auth/logout -> falls back to logout on -32601 -> clears keychain keys.
    let logout = core.acp_agent_auth_logout("demo").await.unwrap();
    assert!(logout.logged_out);
    assert_eq!(logout.cleared_keys, vec!["DEMO_API_KEY"]);
    let post_log = std::fs::read_to_string(&log_file).unwrap();
    assert!(post_log.contains("\"method\":\"auth/logout\""));
    assert!(post_log.contains("\"method\":\"logout\""));

    let post_status = core.acp_agent_auth_status("demo").await.unwrap();
    assert!(post_status.saved_secret_keys.is_empty());

    drop(core);
    if cfg!(windows) {
        assert_no_secret(&owner_lock);
    }
}

#[tokio::test]
async fn acp_auth_agent_url_elicitation_and_terminal_and_providers() {
    let dir = crate::testing::TempDir::new();
    let (core, _memory) = open_test_core(dir.path());
    let _log_file = register_fake_acp_agent(&core, dir.path(), "demo", FULL_PEER_JS);

    // Agent URL elicitation
    let agent_login = core
        .acp_agent_auth_login(
            "demo",
            AcpAuthLoginRequest::Agent {
                method_id: "oauth".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(agent_login.status, "url_required");
    assert_eq!(
        agent_login.auth_url.as_deref(),
        Some("https://auth.example.test/login?code=abc")
    );
    assert_eq!(
        agent_login.message.as_deref(),
        Some("Open browser to continue")
    );

    // Terminal sign-in helper
    let term_login = core
        .acp_agent_auth_login(
            "demo",
            AcpAuthLoginRequest::Terminal {
                method_id: Some("cli-login".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(term_login.status, "terminal_required");
    assert_eq!(term_login.command.as_deref(), Some("node"));
    assert!(
        term_login
            .args
            .ends_with(&["login".into(), "--browser".into()])
    );

    // Providers list / set / disable
    let listed = core.acp_agent_providers_list("demo").await.unwrap();
    assert_eq!(listed["providers"][0]["id"], "openai");

    let set_req = AcpProviderSetRequest {
        provider_id: "openai".into(),
        config: json!({ "apiKey": TEST_SECRET }),
    };
    assert!(!format!("{set_req:?}").contains(TEST_SECRET));
    let set_res = core.acp_agent_providers_set("demo", set_req).await.unwrap();
    assert_eq!(set_res["saved"], true);

    let dis_res = core
        .acp_agent_providers_disable(
            "demo",
            AcpProviderDisableRequest {
                provider_id: "openai".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(dis_res["disabled"], true);
}

#[tokio::test]
async fn check_and_update_acp_registry_agent_against_local_server() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let body = r#"{"agents":[{"id":"updatable","name":"Updatable Agent","version":"2.0.0","distribution":{"npx":{"package":"@acme/updatable","args":["--acp"]}}}]}"#;
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 1024];
            let _ = socket.read(&mut buf).await;
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(reply.as_bytes()).await;
        }
    });

    let dir = crate::testing::TempDir::new();
    let data_dir = dir.path().join("data");
    let mut config = crate::app::CoreConfig::new(data_dir.clone(), "http://127.0.0.1:1".into());
    config.acp_registry_url = format!("http://{addr}/registry.json");
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();

    core.store
        .save_custom_engine(
            &CustomEngine {
                id: "acp-updatable".into(),
                name: "Updatable Agent".into(),
                tier: EngineTier::Acp,
                target: "npx".into(),
                args: vec!["-y".into(), "@acme/updatable".into(), "--acp".into()],
            },
            "tester",
        )
        .unwrap();
    write_receipt(
        &data_dir,
        &InstallReceipt {
            agent_id: "updatable".into(),
            version: "1.0.0".into(),
            distribution: "npx".into(),
            package: Some("@acme/updatable".into()),
            binary_path: "npx".into(),
        },
    )
    .unwrap();

    let updates = core.check_acp_registry_updates().await.unwrap();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].installed_version, "1.0.0");
    assert_eq!(updates[0].latest_version, "2.0.0");
    assert_eq!(
        super::updates::cached_latest_version("acp-updatable").as_deref(),
        Some("2.0.0")
    );

    if crate::host::process::resolve("npx").is_some() {
        let updated = core.update_acp_agent("updatable").await.unwrap();
        assert_eq!(updated.id, "acp-updatable");
        assert_eq!(
            super::updates::installed_version_for_engine(&data_dir, "acp-updatable").as_deref(),
            Some("2.0.0")
        );
        assert_eq!(super::updates::cached_latest_version("acp-updatable"), None);
    }

    server.abort();
}
