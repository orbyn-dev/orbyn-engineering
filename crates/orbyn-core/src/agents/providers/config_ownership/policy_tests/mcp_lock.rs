//! Round-28: Codex MCP admin/MDM locks, structured shapes, shared/isolated/fallback, bounds and
//! restore lock enforcement. Reads and errors never echo command/args/url/env/headers/tokens.

use std::collections::BTreeMap;

use orbyn_contracts::{
    ConfigEdit, ConfigMcpAction, ConfigMcpEdit, ConfigMcpTransport, ProviderConfigPreviewRequest,
    ProviderConfigView,
};

use super::super::*;
use crate::testing::TempDir;

const CONFIG: &str = r#"# kept comment
model = "gpt-6-astra"
approval_policy = "on-request"

[mcp_servers.filesystem]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "secret-mcp-arg"]
env = { API_KEY = "secret-mcp-env" }

[mcp_servers.notion]
url = "https://secret-url.example/mcp"
http_headers = { Authorization = "Bearer secret-header" }
"#;

fn codex_plan(dir: &TempDir, admin: bool, shared: bool, forced_read_only: bool) -> ProfilePlan {
    ProfilePlan {
        engine: "codex".into(),
        connection: None,
        kind: AdapterKind::CodexToml,
        path: dir.path().join("config.toml"),
        orbyn_defaults: BTreeMap::new(),
        managed_policy: None,
        admin: admin.then(|| {
            ConfigPaths {
                provider_home: Some(dir.path().to_owned()),
            }
            .codex_admin_paths()
        }),
        shared,
        shared_warning: shared.then(|| "This is the shared Codex config.".to_owned()),
        forced_read_only: forced_read_only.then(|| {
            "This connection's own Codex home could not be isolated; edits are refused.".to_owned()
        }),
        scope_note: None,
        data_dir: dir.path().join("data"),
    }
}

fn codex_view(plan: &ProfilePlan) -> ProviderConfigView {
    plan.preview(&ProviderConfigPreviewRequest {
        edits: Vec::new(),
        mcp_edits: Vec::new(),
        reset: false,
    })
    .unwrap()
    .config
}

fn add_docs() -> ConfigMcpEdit {
    ConfigMcpEdit {
        action: ConfigMcpAction::Add,
        name: "docs".into(),
        rename_to: None,
        transport: Some(ConfigMcpTransport::Stdio),
        command: Some("secret-command".into()),
        args: Some(vec!["secret-arg".into()]),
        url: None,
    }
}

fn preview_mcp(plan: &ProfilePlan, mcp_edits: Vec<ConfigMcpEdit>) -> Result<ProviderConfigPreview> {
    plan.preview(&ProviderConfigPreviewRequest {
        edits: Vec::new(),
        mcp_edits,
        reset: false,
    })
}

fn assert_no_secret(value: &impl serde::Serialize) {
    let text = serde_json::to_string(value).unwrap();
    for secret in [
        "npx",
        "secret-mcp-arg",
        "@modelcontextprotocol",
        "secret-mcp-env",
        "API_KEY",
        "secret-url.example",
        "Bearer",
        "secret-header",
        "secret-command",
        "secret-arg",
        "command =",
        "args =",
    ] {
        assert!(!text.contains(secret), "leaked {secret:?}: {text}");
    }
}

#[test]
fn admin_readable_legacy_and_unreadable_lock_mcp_edits_with_exact_reason() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CONFIG).unwrap();
    let before = std::fs::read_to_string(&path).unwrap();

    // A readable local admin layer owns MCP policy: names/transports stay visible, edits refuse.
    std::fs::write(
        dir.path().join("codex-requirements.toml"),
        "allowed_approval_policies = [\"never\"]\n",
    )
    .unwrap();
    let plan = codex_plan(&dir, true, true, false);
    let locked = codex_view(&plan);
    let mcp = locked.mcp.as_ref().unwrap();
    assert!(!mcp.editable);
    assert_eq!(mcp.locked_by.as_deref(), Some("Codex admin requirements"));
    assert!(!mcp.structured);
    assert_eq!(mcp.server_count, 2);
    assert_no_secret(&locked);
    let error = preview_mcp(&plan, vec![add_docs()]).unwrap_err();
    assert_eq!(error.status(), 409);
    assert_eq!(error.code(), "config_locked");
    assert_eq!(
        error.to_string(),
        "Codex admin requirements lock `mcp_servers`. Orbyn cannot change it here."
    );
    assert_no_secret(&error.to_string());
    // Scalar edits stay available on the same profile.
    plan.preview(&ProviderConfigPreviewRequest {
        edits: vec![ConfigEdit {
            key: "model".into(),
            value: Some("gpt-6-max".into()),
        }],
        mcp_edits: Vec::new(),
        reset: false,
    })
    .expect("model stays editable while MCP is admin-locked");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

    // Legacy managed_config.toml is the same admin layer.
    std::fs::remove_file(dir.path().join("codex-requirements.toml")).unwrap();
    std::fs::write(
        dir.path().join("codex-managed-config.toml"),
        "model = \"legacy-model\"\n",
    )
    .unwrap();
    let legacy = codex_view(&plan);
    assert!(!legacy.mcp.as_ref().unwrap().editable);
    assert_eq!(
        legacy.mcp.as_ref().unwrap().locked_by.as_deref(),
        Some("Codex admin requirements")
    );
    assert_eq!(
        preview_mcp(&plan, vec![add_docs()]).unwrap_err().code(),
        "config_locked"
    );

    // An unreadable admin file makes locks unknown and refuses every edit.
    std::fs::remove_file(dir.path().join("codex-managed-config.toml")).unwrap();
    std::fs::write(dir.path().join("codex-requirements.toml"), "[not toml").unwrap();
    let unknown = codex_view(&plan);
    assert!(unknown.locks_unknown && unknown.read_only);
    assert!(!unknown.mcp.as_ref().unwrap().editable);
    let error = preview_mcp(&plan, vec![add_docs()]).unwrap_err();
    assert_eq!(error.code(), "config_locks_unknown");
    assert!(error.to_string().contains("Nothing was changed"), "{error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

    // Removing the admin layer makes MCP editable again.
    std::fs::remove_file(dir.path().join("codex-requirements.toml")).unwrap();
    let user = codex_view(&plan);
    assert!(!user.locks_unknown && !user.read_only);
    assert!(user.mcp.as_ref().unwrap().editable);
    preview_mcp(&plan, vec![add_docs()]).expect("user-owned MCP is editable");
}

#[test]
fn mcp_structured_shapes_are_preserved_refused_and_reset_preserves_them() {
    // `mcp_servers` as an inline table cannot be edited safely: no servers listed, structured.
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    let inline = "# kept\nmodel = \"gpt-6-astra\"\nmcp_servers = { alpha = { command = \"secret-command\" } }\n";
    std::fs::write(&path, inline).unwrap();
    let plan = codex_plan(&dir, false, false, false);
    let view = codex_view(&plan);
    let mcp = view.mcp.as_ref().unwrap();
    assert!(mcp.structured && !mcp.editable);
    assert_eq!(mcp.server_count, 0);
    assert!(mcp.servers.is_empty());
    assert_no_secret(&view);
    let error = preview_mcp(&plan, vec![add_docs()]).unwrap_err();
    assert_eq!(error.status(), 409);
    assert_eq!(error.code(), "config_mcp_structured");
    assert_eq!(
        error.to_string(),
        "The Codex profile's `mcp_servers` has a shape Orbyn cannot edit. Edit MCP servers in the provider's own configuration."
    );
    assert_no_secret(&error.to_string());
    // Scalar edits still work and preserve the structured MCP content; reset preserves it too.
    let current = codex_view(&plan).generation.unwrap();
    let applied = plan
        .write_with_mcp(
            &[ConfigEdit {
                key: "model".into(),
                value: Some("gpt-6-max".into()),
            }],
            &[],
            false,
            &current,
        )
        .unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(
        after.contains("mcp_servers = { alpha = { command = \"secret-command\" } }"),
        "{after}"
    );
    assert!(after.contains("model = \"gpt-6-max\""), "{after}");
    assert_no_secret(&applied);
    let reset = plan.reset(&applied.config.generation.unwrap()).unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(
        after.contains("mcp_servers = { alpha = { command = \"secret-command\" } }"),
        "{after}"
    );
    assert!(!after.contains("model ="));
    assert_no_secret(&reset);

    // A standard table with unsupported entries lists names + unknown transport and refuses edits.
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    let mixed = r#"# kept
model = "gpt-6-astra"

[mcp_servers]
broken = "secret-mcp-arg"

[mcp_servers.both]
command = "npx"
url = "https://secret-url.example/mcp"

[mcp_servers.ok]
command = "npx"
"#;
    std::fs::write(&path, mixed).unwrap();
    let plan = codex_plan(&dir, false, false, false);
    let view = codex_view(&plan);
    let mcp = view.mcp.as_ref().unwrap();
    assert!(mcp.structured && !mcp.editable);
    assert_eq!(mcp.server_count, 3);
    assert_eq!(
        mcp.servers
            .iter()
            .map(|server| (server.name.as_str(), &server.transport))
            .collect::<Vec<_>>(),
        vec![
            ("both", &ConfigMcpTransport::Unknown),
            ("broken", &ConfigMcpTransport::Unknown),
            ("ok", &ConfigMcpTransport::Stdio),
        ]
    );
    assert_no_secret(&view);
    let error = preview_mcp(&plan, vec![add_docs()]).unwrap_err();
    assert_eq!(error.code(), "config_mcp_structured");
    assert_no_secret(&error.to_string());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), mixed);
}

#[test]
fn mcp_missing_empty_shared_isolated_fallback_and_count_bounds() {
    // Missing config: empty editable MCP view; adding one is a valid preview (no write).
    let dir = TempDir::new();
    let plan = codex_plan(&dir, false, false, false);
    let missing = codex_view(&plan);
    let mcp = missing.mcp.as_ref().unwrap();
    assert_eq!(mcp.server_count, 0);
    assert!(mcp.servers.is_empty() && mcp.editable && !mcp.structured && mcp.locked_by.is_none());
    preview_mcp(&plan, vec![add_docs()]).expect("missing config is editable");
    assert!(!dir.path().join("config.toml").exists());

    // Readable empty config: same empty editable view.
    let dir = TempDir::new();
    std::fs::write(dir.path().join("config.toml"), "model = \"gpt-6-astra\"\n").unwrap();
    let plan = codex_plan(&dir, false, false, false);
    let empty = codex_view(&plan);
    let mcp = empty.mcp.as_ref().unwrap();
    assert_eq!(mcp.server_count, 0);
    assert!(mcp.servers.is_empty() && mcp.editable && !mcp.structured);

    // Shared base and isolated instance are editable; fallback is read-only.
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CONFIG).unwrap();
    let shared = codex_plan(&dir, false, true, false);
    assert!(codex_view(&shared).mcp.as_ref().unwrap().editable);
    preview_mcp(&shared, vec![add_docs()]).expect("shared base editable");
    let isolated = codex_plan(&dir, false, false, false);
    assert!(codex_view(&isolated).mcp.as_ref().unwrap().editable);
    preview_mcp(&isolated, vec![add_docs()]).expect("isolated editable");
    let fallback = codex_plan(&dir, false, true, true);
    let fallback_view = codex_view(&fallback);
    assert!(fallback_view.read_only);
    assert!(!fallback_view.mcp.as_ref().unwrap().editable);
    assert!(fallback_view.mcp.as_ref().unwrap().locked_by.is_none());
    let error = preview_mcp(&fallback, vec![add_docs()]).unwrap_err();
    assert_eq!(error.code(), "config_read_only");
    assert!(error.to_string().contains("Nothing was changed"), "{error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), CONFIG);

    // 64 servers is the cap; the 65th add is refused.
    let dir = TempDir::new();
    let mut many = String::new();
    for n in 0..64 {
        many.push_str(&format!("[mcp_servers.s{n:02}]\ncommand = \"cmd-{n}\"\n"));
    }
    std::fs::write(dir.path().join("config.toml"), &many).unwrap();
    let plan = codex_plan(&dir, false, false, false);
    assert_eq!(codex_view(&plan).mcp.as_ref().unwrap().server_count, 64);
    let error = preview_mcp(&plan, vec![add_docs()]).unwrap_err();
    assert_eq!(error.status(), 400);
    assert_eq!(error.code(), "invalid_input");
    assert_eq!(
        error.to_string(),
        "The Codex profile can have at most 64 MCP servers."
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("config.toml")).unwrap(),
        many
    );
}

#[test]
fn mcp_restore_honors_admin_lock_and_names_only_changes() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CONFIG).unwrap();
    let plan = codex_plan(&dir, false, false, false);
    let current = codex_view(&plan).generation.unwrap();
    let applied = plan
        .write_with_mcp(&[], &[add_docs()], false, &current)
        .unwrap();
    assert_eq!(applied.mcp_changes.len(), 1);
    let with_docs = std::fs::read_to_string(&path).unwrap();
    let next = applied.config.generation.clone().unwrap();

    // A readable admin layer owning MCP refuses a restore that would change MCP content.
    std::fs::write(
        dir.path().join("codex-requirements.toml"),
        "allowed_approval_policies = [\"never\"]\n",
    )
    .unwrap();
    let admin = codex_plan(&dir, true, false, false);
    let error = admin.restore(&next).unwrap_err();
    assert_eq!(error.status(), 409);
    assert_eq!(error.code(), "config_locked");
    assert_eq!(
        error.to_string(),
        "Codex admin requirements lock `mcp_servers`. Orbyn cannot restore a different value for it here."
    );
    assert_no_secret(&error.to_string());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), with_docs);

    // Without the admin layer the same restore succeeds and reports names only.
    std::fs::remove_file(dir.path().join("codex-requirements.toml")).unwrap();
    let restored = plan.restore(&next).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), CONFIG);
    assert_eq!(restored.mcp_changes.len(), 1);
    assert_eq!(restored.mcp_changes[0].action, ConfigMcpAction::Remove);
    assert_eq!(restored.mcp_changes[0].name, "docs");
    assert_no_secret(&restored);
}
