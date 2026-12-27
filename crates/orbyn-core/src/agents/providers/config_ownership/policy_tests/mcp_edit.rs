//! Round-28: Codex MCP add/update/rename/transport/remove through Config ownership. Reads,
//! previews, results and errors carry names/transports only; command/args/url/env/headers/tokens
//! are never echoed.

use std::collections::BTreeMap;

use orbyn_contracts::{
    ConfigMcpAction, ConfigMcpEdit, ConfigMcpTransport, ProviderConfigPreviewRequest,
    ProviderConfigView,
};

use super::super::*;
use crate::testing::TempDir;

const CONFIG: &str = r#"# Codex profile, kept by hand.
model = "gpt-6-astra"
approval_policy = "on-request"
custom_setting = true

# filesystem server
[mcp_servers.filesystem]
command = "mcp-fixture-cli"
args = ["-y", "@modelcontextprotocol/server-filesystem", "secret-mcp-arg"]
env = { API_KEY = "secret-mcp-env" }
enabled = true

[mcp_servers.notion]
url = "https://secret-url.example/mcp"
http_headers = { Authorization = "Bearer secret-header" }
"#;

const SECRETS: &[&str] = &[
    "mcp-fixture-cli",
    "secret-mcp-arg",
    "@modelcontextprotocol",
    "secret-mcp-env",
    "API_KEY",
    "secret-url.example",
    "Bearer",
    "secret-header",
    "secret-command",
    "secret-url",
    "secret-arg",
    "command =",
    "args =",
];

pub(super) fn codex_plan(dir: &TempDir) -> ProfilePlan {
    ProfilePlan {
        engine: "codex".into(),
        connection: None,
        kind: AdapterKind::CodexToml,
        path: dir.path().join("config.toml"),
        orbyn_defaults: BTreeMap::new(),
        managed_policy: None,
        admin: None,
        shared: false,
        shared_warning: None,
        forced_read_only: None,
        scope_note: None,
        data_dir: dir.path().join("data"),
    }
}

pub(super) fn codex_view(plan: &ProfilePlan) -> ProviderConfigView {
    plan.preview(&ProviderConfigPreviewRequest {
        edits: Vec::new(),
        mcp_edits: Vec::new(),
        reset: false,
    })
    .unwrap()
    .config
}

pub(super) fn preview(
    plan: &ProfilePlan,
    mcp_edits: Vec<ConfigMcpEdit>,
) -> Result<ProviderConfigPreview> {
    plan.preview(&ProviderConfigPreviewRequest {
        edits: Vec::new(),
        mcp_edits,
        reset: false,
    })
}

pub(super) fn add(
    name: &str,
    transport: ConfigMcpTransport,
    command: Option<&str>,
    args: Option<&[&str]>,
    url: Option<&str>,
) -> ConfigMcpEdit {
    ConfigMcpEdit {
        action: ConfigMcpAction::Add,
        name: name.into(),
        rename_to: None,
        transport: Some(transport),
        command: command.map(str::to_owned),
        args: args.map(|args| args.iter().map(|arg| (*arg).to_owned()).collect()),
        url: url.map(str::to_owned),
    }
}

pub(super) fn update(
    name: &str,
    rename_to: Option<&str>,
    transport: Option<ConfigMcpTransport>,
    command: Option<&str>,
    args: Option<&[&str]>,
    url: Option<&str>,
) -> ConfigMcpEdit {
    ConfigMcpEdit {
        action: ConfigMcpAction::Update,
        name: name.into(),
        rename_to: rename_to.map(str::to_owned),
        transport,
        command: command.map(str::to_owned),
        args: args.map(|args| args.iter().map(|arg| (*arg).to_owned()).collect()),
        url: url.map(str::to_owned),
    }
}

pub(super) fn remove(name: &str) -> ConfigMcpEdit {
    ConfigMcpEdit {
        action: ConfigMcpAction::Remove,
        name: name.into(),
        rename_to: None,
        transport: None,
        command: None,
        args: None,
        url: None,
    }
}

pub(super) fn assert_no_secret(value: &impl serde::Serialize) {
    let text = serde_json::to_string(value).unwrap();
    for secret in SECRETS {
        assert!(
            !text.contains(secret),
            "MCP value leaked {secret:?}: {text}"
        );
    }
}

fn assert_file_no(text: &str, absent: &[&str]) {
    for value in absent {
        assert!(!text.contains(value), "{value} should be absent: {text}");
    }
}

#[test]
fn mcp_read_lists_names_and_transport_only_and_never_echoes_values() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CONFIG).unwrap();
    let plan = codex_plan(&dir);
    let view = codex_view(&plan);
    let mcp = view.mcp.as_ref().expect("codex mcp view");
    assert_eq!(
        mcp.servers
            .iter()
            .map(|server| (server.name.as_str(), &server.transport))
            .collect::<Vec<_>>(),
        vec![
            ("filesystem", &ConfigMcpTransport::Stdio),
            ("notion", &ConfigMcpTransport::Http),
        ]
    );
    assert_eq!(mcp.server_count, 2);
    assert!(mcp.editable && !mcp.structured);
    assert!(mcp.locked_by.is_none());
    assert_no_secret(&view);
    let preview = preview(&plan, Vec::new()).unwrap();
    assert!(preview.unchanged);
    assert!(preview.mcp_changes.is_empty());
    assert_no_secret(&preview);
    // Claude/unsupported profiles never expose a Codex mcp block.
    let claude = ProfilePlan {
        engine: "claude".into(),
        kind: AdapterKind::ClaudeJson,
        path: dir.path().join("settings.json"),
        ..plan.clone()
    };
    std::fs::write(
        dir.path().join("settings.json"),
        "{\"model\": \"sonnet\"}\n",
    )
    .unwrap();
    assert!(codex_view(&claude).mcp.is_none());
}

#[test]
fn mcp_protected_origin_is_checked_in_preview_and_write() {
    for field in [
        r#"http_headers = { Authorization = "Bearer secret-header" }"#,
        r#"env_http_headers = { Authorization = "KEY" }"#,
        r#"bearer_token_env_var = "KEY""#,
    ] {
        let dir = TempDir::new();
        let path = dir.path().join("config.toml");
        let original = format!("[mcp_servers.docs]\nurl = \"https://example.org/mcp\"\n{field}\n");
        std::fs::write(&path, &original).unwrap();
        let plan = codex_plan(&dir);
        let generation = codex_view(&plan).generation.unwrap();
        for url in [
            "http://example.org/mcp",
            "https://other.example/mcp",
            "https://example.org:8443",
        ] {
            let change = update("docs", None, None, None, None, Some(url));
            let error = preview(&plan, vec![change.clone()])
                .err()
                .unwrap()
                .to_string();
            assert!(
                error.contains("origin")
                    && !error.contains(url)
                    && !error.contains("secret-header")
            );
            assert!(
                plan.write_with_mcp(&[], &[change], false, &generation)
                    .is_err()
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }
        let same = update(
            "docs",
            None,
            None,
            None,
            None,
            Some("https://EXAMPLE.org:443/v2"),
        );
        plan.write_with_mcp(&[], &[same], false, &generation)
            .unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains(field));
    }
}

#[test]
fn mcp_add_update_rename_transport_remove_preview_apply_restore_and_reset() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CONFIG).unwrap();
    let plan = codex_plan(&dir);
    let current = codex_view(&plan).generation.unwrap();

    // Preview an add: names/transports only, never the write-only values.
    let docs = add(
        "docs",
        ConfigMcpTransport::Stdio,
        Some("secret-command --flag"),
        Some(&["--token", "secret-arg"]),
        None,
    );
    let preview = preview(&plan, vec![docs.clone()]).unwrap();
    assert!(!preview.unchanged);
    assert_eq!(preview.mcp_changes.len(), 1);
    let change = &preview.mcp_changes[0];
    assert_eq!(change.action, ConfigMcpAction::Add);
    assert_eq!(change.name, "docs");
    assert_eq!(change.transport, Some(ConfigMcpTransport::Stdio));
    assert!(change.transport_before.is_none() && change.rename_to.is_none());
    assert!(change.connection_changed);
    assert_no_secret(&preview);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        CONFIG,
        "preview never writes"
    );

    // Apply the add plus an http add in one atomic write; comments and other servers survive.
    let remote = add(
        "remote",
        ConfigMcpTransport::Http,
        None,
        None,
        Some("https://remote.example/rpc"),
    );
    let applied = plan
        .write_with_mcp(&[], &[docs, remote], false, &current)
        .unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    for kept in [
        "# Codex profile, kept by hand.",
        "# filesystem server",
        "[mcp_servers.filesystem]",
        "secret-mcp-env",
        "[mcp_servers.notion]",
        "secret-header",
        "[mcp_servers.docs]",
        "secret-command --flag",
        "secret-arg",
        "[mcp_servers.remote]",
        "https://remote.example/rpc",
        "custom_setting = true",
    ] {
        assert!(after.contains(kept), "{kept} should be present: {after}");
    }
    let view_after = applied.config.mcp.as_ref().unwrap();
    assert_eq!(view_after.server_count, 4);
    assert!(view_after.editable);
    assert_no_secret(&applied);

    // Rename-only update moves the table and preserves command, args, env and enabled.
    let rename = update("filesystem", Some("workspace"), None, None, None, None);
    let applied = plan
        .write_with_mcp(
            &[],
            std::slice::from_ref(&rename),
            false,
            &applied.config.generation.unwrap(),
        )
        .unwrap();
    assert_eq!(applied.mcp_changes[0].action, ConfigMcpAction::Update);
    assert_eq!(applied.mcp_changes[0].name, "filesystem");
    assert_eq!(
        applied.mcp_changes[0].rename_to.as_deref(),
        Some("workspace")
    );
    assert!(!applied.mcp_changes[0].connection_changed);
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(!after.contains("[mcp_servers.filesystem]"));
    assert!(after.contains("[mcp_servers.workspace]"));
    assert!(
        after.contains("mcp-fixture-cli")
            && after.contains("secret-mcp-env")
            && after.contains("secret-mcp-arg")
    );
    assert_no_secret(&applied);

    // stdio -> http: sets url, removes command/args, preserves env and other fields.
    let to_http = update(
        "workspace",
        None,
        Some(ConfigMcpTransport::Http),
        None,
        None,
        Some("http://workspace.example/mcp"),
    );
    let applied = plan
        .write_with_mcp(&[], &[to_http], false, &applied.config.generation.unwrap())
        .unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("http://workspace.example/mcp"));
    assert_file_no(
        &after,
        &["mcp-fixture-cli", "secret-mcp-arg", "@modelcontextprotocol"],
    );
    assert!(after.contains("secret-mcp-env"), "env preserved: {after}");
    assert!(
        after.contains("enabled = true"),
        "other field preserved: {after}"
    );
    assert_no_secret(&applied);

    // http -> stdio with explicit command and cleared args: removes url, keeps http_headers.
    let to_stdio = update(
        "notion",
        None,
        Some(ConfigMcpTransport::Stdio),
        Some("node"),
        Some(&[]),
        None,
    );
    let applied = plan
        .write_with_mcp(&[], &[to_stdio], false, &applied.config.generation.unwrap())
        .unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("command = \"node\""));
    assert_file_no(&after, &["secret-url.example"]);
    assert!(
        after.contains("secret-header"),
        "http headers preserved: {after}"
    );
    assert_no_secret(&applied);

    // Update args only: replacing then clearing args keeps env.
    let replace_args = update("docs", None, None, None, Some(&["--replaced"]), None);
    let applied = plan
        .write_with_mcp(
            &[],
            &[replace_args],
            false,
            &applied.config.generation.unwrap(),
        )
        .unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("\"--replaced\""));
    assert_file_no(&after, &["secret-arg"]);
    let clear_args = update("docs", None, None, None, Some(&[]), None);
    let applied = plan
        .write_with_mcp(
            &[],
            &[clear_args],
            false,
            &applied.config.generation.unwrap(),
        )
        .unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(!after.contains("args =") || !after.contains("\"--replaced\""));
    assert_no_secret(&applied);

    // Remove: only that server goes; comments and other servers stay.
    let removed = plan
        .write_with_mcp(
            &[],
            &[remove("remote")],
            false,
            &applied.config.generation.unwrap(),
        )
        .unwrap();
    assert_eq!(removed.mcp_changes[0].action, ConfigMcpAction::Remove);
    assert_eq!(
        removed.mcp_changes[0].transport_before,
        Some(ConfigMcpTransport::Http)
    );
    assert!(!removed.mcp_changes[0].connection_changed);
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(!after.contains("[mcp_servers.remote]"));
    assert!(after.contains("[mcp_servers.docs]") && after.contains("# filesystem server"));
    assert_no_secret(&removed);

    // Reset removes only scalar managed keys and leaves every MCP server untouched.
    let before_reset = std::fs::read_to_string(&path).unwrap();
    let reset = plan.reset(&removed.config.generation.unwrap()).unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("[mcp_servers.docs]") && after.contains("[mcp_servers.workspace]"));
    assert!(after.contains("[mcp_servers.notion]"));
    assert!(after.contains("secret-mcp-env") && after.contains("secret-header"));
    assert!(after.contains("custom_setting = true"));
    assert_ne!(after, before_reset);
    assert!(!after.contains("approval_policy"));
    assert_eq!(reset.config.mcp.as_ref().unwrap().server_count, 3);
    assert_no_secret(&reset);

    // Reset + mcp_edits is refused and writes nothing.
    let before = std::fs::read_to_string(&path).unwrap();
    let error = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: Vec::new(),
            mcp_edits: vec![remove("docs")],
            reset: true,
        })
        .unwrap_err();
    assert_eq!(error.status(), 400);
    assert_eq!(error.code(), "invalid_input");
    assert_eq!(
        error.to_string(),
        "Send either reset or MCP edits, not both."
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn mcp_preview_apply_restore_returns_prior_bytes_and_names_only_changes() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CONFIG).unwrap();
    let plan = codex_plan(&dir);
    let current = codex_view(&plan).generation.unwrap();
    let added = add(
        "docs",
        ConfigMcpTransport::Stdio,
        Some("secret-command"),
        Some(&["secret-arg"]),
        None,
    );
    let applied = plan.write_with_mcp(&[], &[added], false, &current).unwrap();
    assert_eq!(applied.mcp_changes.len(), 1);
    let next = applied.config.generation.clone().unwrap();

    let restored = plan.restore(&next).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), CONFIG);
    assert_eq!(restored.mcp_changes.len(), 1);
    assert_eq!(restored.mcp_changes[0].action, ConfigMcpAction::Remove);
    assert_eq!(restored.mcp_changes[0].name, "docs");
    assert_eq!(
        restored.mcp_changes[0].transport_before,
        Some(ConfigMcpTransport::Stdio)
    );
    assert!(!restored.mcp_changes[0].connection_changed);
    assert_no_secret(&restored);
    assert_eq!(restored.config.mcp.as_ref().unwrap().server_count, 2);
}

#[test]
fn claude_profile_rejects_mcp_edits_in_preview_and_write() {
    let dir = TempDir::new();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, "{\"model\": \"sonnet\"}\n").unwrap();
    let claude = ProfilePlan {
        engine: "claude".into(),
        kind: AdapterKind::ClaudeJson,
        path,
        ..codex_plan(&dir)
    };
    let generation = codex_view(&claude).generation.unwrap();
    let add_docs = add(
        "docs",
        ConfigMcpTransport::Stdio,
        Some("mcp-docs"),
        None,
        None,
    );
    let preview_err = preview(&claude, vec![add_docs.clone()]).unwrap_err();
    assert_eq!(preview_err.code(), "invalid_input");
    assert!(preview_err.to_string().contains("MCP servers"));

    let write_err = claude
        .write_with_mcp(&[], &[remove("missing")], false, &generation)
        .unwrap_err();
    assert_eq!(write_err.code(), "invalid_input");
    assert!(write_err.to_string().contains("MCP servers"));
}
