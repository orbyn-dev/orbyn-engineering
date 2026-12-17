//! Round-27 HTTP coverage: Codex approval_policy/sandbox_mode edits through Config ownership
//! (preview, apply, restore, admin lock) with comments and MCP entries preserved.

use std::path::PathBuf;
use std::sync::Arc;

use orbyn_core::credentials::{Credentials, DEV_SERVICE, MemoryBackend};
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};

use super::super::fixture::{self, TempDir};

const KEY: &str = "the-key";

struct Served {
    inner: fixture::Served,
    provider_home: PathBuf,
}

async fn serve(name: &str) -> Served {
    let folder = TempDir::new(&format!("orbynd-codex-ownership-{name}"));
    let dir = folder.path().to_owned();
    let provider_home = dir.join("provider-home");
    std::fs::create_dir_all(&provider_home).unwrap();
    let mut config = CoreConfig::new(dir, "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    config.provider_home = Some(provider_home.clone());
    let memory = Arc::new(MemoryBackend::default());
    let core = Arc::new(
        Core::open(config)
            .unwrap()
            .with_credentials(Credentials::new(memory, DEV_SERVICE)),
    );
    let inner = fixture::serve_with_core(core, folder, fixture::person_access(KEY), false, "token");
    Served {
        inner,
        provider_home,
    }
}

impl Served {
    async fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        person: bool,
    ) -> (u16, Value, String) {
        self.inner
            .call_raw(
                method,
                path,
                body,
                Some("token"),
                person.then_some(KEY),
                None,
            )
            .await
    }

    fn shared_config(&self) -> PathBuf {
        self.provider_home.join(".codex").join("config.toml")
    }
}

#[tokio::test]
async fn codex_permission_edits_preview_apply_restore_and_admin_lock_over_http() {
    let s = serve("codex-permission-edit").await;
    let path = s.shared_config();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let original = r#"# kept comment
model = "gpt-6-astra"
approval_policy = "on-request"
sandbox_mode = "workspace-write"
custom_setting = true

[mcp_servers.filesystem]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "secret-mcp-arg"]
"#;
    std::fs::write(&path, original).unwrap();

    let (code, view, raw) = s
        .call("GET", "/api/engines/codex/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    let approval = view["managed_keys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|key| key["key"] == "approval_policy")
        .unwrap();
    assert_eq!(approval["label"], "Approval policy");
    assert_eq!(
        approval["allowed"],
        json!(["untrusted", "on-request", "never"])
    );
    assert_eq!(approval["editable"], true);
    let generation = view["generation"].as_str().unwrap().to_owned();
    assert!(!raw.contains("npx") && !raw.contains("secret-mcp-arg"));

    // Unknown values are refused with the closed list and nothing is written.
    let (code, refused, raw) = s
        .call(
            "POST",
            "/api/engines/codex/config/preview",
            Some(json!({ "edits": [{ "key": "approval_policy", "value": "ask-me" }] })),
            false,
        )
        .await;
    assert_eq!(code, 400, "{raw}");
    assert_eq!(refused["code"], "invalid_input");
    assert_eq!(
        refused["message"],
        "Codex approval_policy must be one of: untrusted, on-request, never."
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

    // Preview reports the two closed-key changes without writing.
    let edits = json!({
        "edits": [
            { "key": "approval_policy", "value": "untrusted" },
            { "key": "sandbox_mode", "value": "danger-full-access" }
        ]
    });
    let (code, preview, raw) = s
        .call(
            "POST",
            "/api/engines/codex/config/preview",
            Some(edits.clone()),
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(preview["unchanged"], false);
    assert_eq!(preview["preserves_comments"], true);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

    // Apply with generation; comments and MCP entries survive.
    let mut write = edits.clone();
    write["expected_generation"] = json!(generation);
    let (code, applied, raw) = s
        .call("PUT", "/api/engines/codex/config", Some(write), true)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(applied["config"]["values"][2]["profile"], "untrusted");
    assert_eq!(
        applied["config"]["values"][3]["effective"],
        "danger-full-access"
    );
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("# kept comment"));
    assert!(after.contains(r#"approval_policy = "untrusted""#));
    assert!(after.contains("[mcp_servers.filesystem]") && after.contains("secret-mcp-arg"));
    assert!(after.contains("custom_setting = true"));
    let next_generation = applied["config"]["generation"].as_str().unwrap().to_owned();

    // Restore the prior whole-file version: permissions, comments and MCP return together.
    let (code, restored, raw) = s
        .call(
            "POST",
            "/api/engines/codex/config/restore",
            Some(json!({ "expected_generation": next_generation })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(restored["unchanged"], false);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    assert_eq!(restored["config"]["values"][2]["profile"], "on-request");

    // A readable local admin file owns permission policy: keys lock and edits are refused.
    std::fs::write(
        s.provider_home.join("codex-requirements.toml"),
        r#"allowed_approval_policies = ["never"]"#,
    )
    .unwrap();
    let (code, locked, raw) = s
        .call("GET", "/api/engines/codex/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    let approval = locked["managed_keys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|key| key["key"] == "approval_policy")
        .unwrap();
    assert_eq!(approval["editable"], false);
    assert_eq!(locked["values"][2]["locked_by"], "Codex admin requirements");
    let locked_generation = locked["generation"].as_str().unwrap().to_owned();
    let (code, refused, raw) = s
        .call(
            "PUT",
            "/api/engines/codex/config",
            Some(json!({
                "edits": [{ "key": "approval_policy", "value": "never" }],
                "expected_generation": locked_generation
            })),
            true,
        )
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(refused["code"], "config_locked");
    assert_eq!(
        refused["message"],
        "Codex admin requirements lock `approval_policy`. Orbyn cannot change it here."
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}

#[tokio::test]
async fn codex_mcp_edits_preview_apply_restore_and_admin_lock_over_http() {
    let s = serve("codex-mcp-edit").await;
    let path = s.shared_config();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let original = r#"# kept comment
model = "gpt-6-astra"
approval_policy = "on-request"

[mcp_servers.filesystem]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "secret-http-arg"]
env = { API_KEY = "secret-http-env" }
"#;
    std::fs::write(&path, original).unwrap();

    let (code, view, raw) = s
        .call("GET", "/api/engines/codex/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["mcp"]["server_count"], 1);
    assert_eq!(view["mcp"]["servers"][0]["name"], "filesystem");
    assert_eq!(view["mcp"]["servers"][0]["transport"], "stdio");
    assert_eq!(view["mcp"]["editable"], true);
    assert_eq!(view["mcp"]["structured"], false);
    assert!(
        !raw.contains("npx")
            && !raw.contains("secret-http-arg")
            && !raw.contains("secret-http-env")
    );
    let generation = view["generation"].as_str().unwrap().to_owned();

    // Preview an add: names/transports only; write-only values never come back.
    let mcp_edits = json!({
        "mcp_edits": [{
            "action": "add",
            "name": "docs",
            "transport": "stdio",
            "command": "secret-command",
            "args": ["secret-arg"]
        }]
    });
    let (code, preview, raw) = s
        .call(
            "POST",
            "/api/engines/codex/config/preview",
            Some(mcp_edits.clone()),
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(preview["unchanged"], false);
    assert_eq!(preview["mcp_changes"][0]["action"], "add");
    assert_eq!(preview["mcp_changes"][0]["name"], "docs");
    assert_eq!(preview["mcp_changes"][0]["transport"], "stdio");
    assert_eq!(preview["mcp_changes"][0]["connection_changed"], true);
    assert!(!raw.contains("secret-command") && !raw.contains("secret-arg"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

    // Apply with the generation; MCP values are written but never echoed.
    let mut write = mcp_edits.clone();
    write["expected_generation"] = json!(generation);
    let (code, applied, raw) = s
        .call("PUT", "/api/engines/codex/config", Some(write), true)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(applied["config"]["mcp"]["server_count"], 2);
    assert_eq!(applied["mcp_changes"][0]["name"], "docs");
    assert!(!raw.contains("secret-command") && !raw.contains("secret-arg"));
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("[mcp_servers.docs]") && after.contains("secret-command"));
    assert!(after.contains("# kept comment") && after.contains("secret-http-env"));
    let next = applied["config"]["generation"].as_str().unwrap().to_owned();

    // Restore the prior whole-file version: MCP returns with comments and other servers.
    let (code, restored, raw) = s
        .call(
            "POST",
            "/api/engines/codex/config/restore",
            Some(json!({ "expected_generation": next })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    assert_eq!(restored["mcp_changes"][0]["action"], "remove");
    assert_eq!(restored["mcp_changes"][0]["name"], "docs");
    assert!(!raw.contains("secret-command") && !raw.contains("secret-arg"));

    // A readable admin layer locks MCP edits with the exact reason.
    std::fs::write(
        s.provider_home.join("codex-requirements.toml"),
        r#"allowed_approval_policies = ["never"]"#,
    )
    .unwrap();
    let (code, locked, raw) = s
        .call("GET", "/api/engines/codex/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(locked["mcp"]["editable"], false);
    assert_eq!(locked["mcp"]["locked_by"], "Codex admin requirements");
    let locked_generation = locked["generation"].as_str().unwrap().to_owned();
    let (code, refused, raw) = s
        .call(
            "PUT",
            "/api/engines/codex/config",
            Some(json!({
                "mcp_edits": [{ "action": "add", "name": "docs", "transport": "http", "url": "https://secret-url.example" }],
                "expected_generation": locked_generation
            })),
            true,
        )
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(refused["code"], "config_locked");
    assert_eq!(
        refused["message"],
        "Codex admin requirements lock `mcp_servers`. Orbyn cannot change it here."
    );
    assert!(!raw.contains("secret-url.example"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}
