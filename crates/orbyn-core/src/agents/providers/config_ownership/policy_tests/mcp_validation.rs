//! Round-28: Codex MCP validation, bounds and no-echo error messages.

use std::collections::BTreeMap;

use orbyn_contracts::{
    ConfigMcpAction, ConfigMcpEdit, ConfigMcpTransport, ProviderConfigPreviewRequest,
};

use super::super::*;
use crate::testing::TempDir;

const CONFIG: &str = r#"# Codex profile, kept by hand.
model = "gpt-6-astra"
approval_policy = "on-request"

[mcp_servers.filesystem]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "secret-mcp-arg"]
env = { API_KEY = "secret-mcp-env" }

[mcp_servers.notion]
url = "https://secret-url.example/mcp"
"#;

fn codex_plan(dir: &TempDir) -> ProfilePlan {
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

fn preview(plan: &ProfilePlan, mcp_edits: Vec<ConfigMcpEdit>) -> Result<ProviderConfigPreview> {
    plan.preview(&ProviderConfigPreviewRequest {
        edits: Vec::new(),
        mcp_edits,
        reset: false,
    })
}

fn add(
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

fn update(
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

fn remove(name: &str) -> ConfigMcpEdit {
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

#[test]
fn mcp_validation_rejects_bad_shapes_and_never_echoes_values() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CONFIG).unwrap();
    let plan = codex_plan(&dir);
    let before = std::fs::read_to_string(&path).unwrap();
    let long = "x".repeat(121);
    let long_command = "c".repeat(1025);
    let long_arg = "a".repeat(513);
    let many_args: Vec<String> = (0..33).map(|n| format!("arg-{n}")).collect();
    let many_args_refs: Vec<&str> = many_args.iter().map(String::as_str).collect();
    let long_url = format!("https://example.test/{}", "u".repeat(2030));
    let cases: Vec<(ConfigMcpEdit, &str)> = vec![
        (
            add(
                "",
                ConfigMcpTransport::Stdio,
                Some("secret-command"),
                None,
                None,
            ),
            "An MCP server name must be 1 to 120 printable characters.",
        ),
        (
            add(
                &long,
                ConfigMcpTransport::Stdio,
                Some("secret-command"),
                None,
                None,
            ),
            "An MCP server name must be 1 to 120 printable characters.",
        ),
        (
            add(
                "bad\nname",
                ConfigMcpTransport::Stdio,
                Some("secret-command"),
                None,
                None,
            ),
            "An MCP server name must be 1 to 120 printable characters.",
        ),
        (
            add(
                "nosuch",
                ConfigMcpTransport::Unknown,
                Some("secret-command"),
                None,
                None,
            ),
            "Choose a transport for MCP server `nosuch`: stdio or http.",
        ),
        (
            add("docs", ConfigMcpTransport::Stdio, None, None, None),
            "The stdio MCP server `docs` needs a command.",
        ),
        (
            add(
                "docs",
                ConfigMcpTransport::Stdio,
                Some("secret-command"),
                None,
                Some("https://secret-url.example"),
            ),
            "The stdio MCP server `docs` cannot set a URL.",
        ),
        (
            add(
                "docs",
                ConfigMcpTransport::Stdio,
                Some(&long_command),
                None,
                None,
            ),
            "The command for MCP server `docs` must be 1 to 1024 printable characters.",
        ),
        (
            add("docs", ConfigMcpTransport::Http, None, None, None),
            "The http MCP server `docs` needs a URL.",
        ),
        (
            add(
                "docs",
                ConfigMcpTransport::Http,
                Some("secret-command"),
                None,
                Some("https://secret-url.example"),
            ),
            "The http MCP server `docs` cannot set a command or arguments.",
        ),
        (
            add(
                "docs",
                ConfigMcpTransport::Http,
                None,
                None,
                Some("ftp://secret-url.example"),
            ),
            "The URL for MCP server `docs` must start with http:// or https:// and be at most 2048 characters.",
        ),
        (
            add(
                "docs",
                ConfigMcpTransport::Http,
                None,
                None,
                Some(&long_url),
            ),
            "The URL for MCP server `docs` must start with http:// or https:// and be at most 2048 characters.",
        ),
        (
            add(
                "docs",
                ConfigMcpTransport::Stdio,
                Some("secret-command"),
                Some(&many_args_refs),
                None,
            ),
            "MCP server `docs` can have at most 32 arguments.",
        ),
        (
            add(
                "docs",
                ConfigMcpTransport::Stdio,
                Some("secret-command"),
                Some(&[long_arg.as_str()]),
                None,
            ),
            "Each argument for MCP server `docs` must be at most 512 printable characters.",
        ),
        (
            add(
                "filesystem",
                ConfigMcpTransport::Stdio,
                Some("secret-command"),
                None,
                None,
            ),
            "MCP server `filesystem` already exists.",
        ),
        (
            update("ghost", None, None, Some("secret-command"), None, None),
            "MCP server `ghost` was not found.",
        ),
        (remove("ghost"), "MCP server `ghost` was not found."),
        (
            update("filesystem", Some("notion"), None, None, None, None),
            "MCP server `notion` already exists.",
        ),
        (
            update("filesystem", Some(&long), None, None, None, None),
            "Use a 1 to 120 character printable name when renaming MCP server `filesystem`.",
        ),
        (
            update(
                "filesystem",
                None,
                Some(ConfigMcpTransport::Unknown),
                None,
                None,
                None,
            ),
            "Choose a transport for MCP server `filesystem`: stdio or http.",
        ),
        (
            update(
                "filesystem",
                None,
                None,
                None,
                None,
                Some("https://secret-url.example"),
            ),
            "The stdio MCP server `filesystem` cannot set a URL.",
        ),
        (
            update("notion", None, None, Some("secret-command"), None, None),
            "The http MCP server `notion` cannot set a command or arguments.",
        ),
        (
            update(
                "filesystem",
                None,
                Some(ConfigMcpTransport::Http),
                None,
                None,
                None,
            ),
            "The http MCP server `filesystem` needs a URL.",
        ),
        (
            {
                let mut edit = add(
                    "docs",
                    ConfigMcpTransport::Stdio,
                    Some("secret-command"),
                    None,
                    None,
                );
                edit.rename_to = Some("renamed".into());
                edit
            },
            "Only an update can rename an MCP server.",
        ),
        (
            {
                let mut edit = remove("filesystem");
                edit.transport = Some(ConfigMcpTransport::Http);
                edit
            },
            "A removal cannot set other fields for MCP server `filesystem`.",
        ),
        (
            update("filesystem", None, None, None, None, None),
            "An MCP server update must change the name, transport, command, arguments or URL.",
        ),
    ];
    for (edit, expected) in cases {
        let error = match preview(&plan, vec![edit]) {
            Ok(_) => panic!("case was unexpectedly valid: {expected}"),
            Err(error) => error,
        };
        assert_eq!(error.status(), 400, "{expected}");
        assert_eq!(error.code(), "invalid_input", "{expected}");
        let message = error.to_string();
        assert_eq!(message, expected);
        for secret in [
            "secret-command",
            "secret-url",
            "secret-arg",
            "ftp://",
            &long_url,
        ] {
            assert!(
                !message.contains(secret),
                "error leaked {secret:?}: {message}"
            );
        }
    }
    // Duplicate request: two operations on the same server name in one payload.
    let error = preview(
        &plan,
        vec![
            add("docs", ConfigMcpTransport::Stdio, Some("a"), None, None),
            remove("docs"),
        ],
    )
    .unwrap_err();
    assert_eq!(error.status(), 400);
    assert_eq!(error.to_string(), "MCP server `docs` is listed twice.");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        before,
        "nothing written"
    );
}
