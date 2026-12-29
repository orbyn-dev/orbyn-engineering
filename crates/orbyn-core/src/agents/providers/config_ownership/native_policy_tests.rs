use std::path::Path;

use super::native_policy::{ADMIN_REASON, ADMIN_UNREADABLE_REASON};

use std::collections::BTreeMap;

use orbyn_contracts::{NativeMcpScope, NativeMcpTransport, NativePolicyOwner, WorkspaceSetup};
use serde_json::json;

use crate::app::{Core, CoreConfig};
use crate::testing::TempDir;

fn core(dir: &TempDir, provider_home: &std::path::Path) -> Core {
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    config.provider_home = Some(provider_home.to_owned());
    Core::open(config).unwrap()
}

fn write(path: &std::path::Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn assert_no_leaks(json: &serde_json::Value, secrets: &[&str]) {
    let text = serde_json::to_string(json).unwrap();
    for secret in secrets {
        assert!(
            !text.contains(secret),
            "serialized native policy leaked {secret:?}: {text}"
        );
    }
    assert!(!text.contains("/Users/"), "no absolute home path: {text}");
    assert!(!text.contains("~/"), "no home path: {text}");
    assert!(!text.contains(".."), "no parent path: {text}");
}

#[tokio::test]
async fn codex_user_config_reads_effective_permissions_and_mcp_names_only() {
    let dir = TempDir::new();
    let home = dir.path().join("provider-home");
    let core = core(&dir, &home);
    write(
        &home.join(".codex/config.toml"),
        r#"model = "gpt-6-astra"
approval_policy = "on-request"
sandbox_mode = "workspace-write"
profile = "work"

[mcp_servers.alpha]
command = "secret-command-alpha"
args = ["--token", "secret-arg"]
env = { API_KEY = "secret-env-alpha" }

[mcp_servers.beta]
url = "https://secret-url.example/mcp"
bearer_token_env_var = "SECRET_TOKEN"

[mcp_servers.gamma]
command = "secret-command-gamma"
enabled = false

[profiles.work]
approval_policy = "never"
sandbox_mode = "read-only"

[profiles.work.mcp_servers.delta]
url = "https://secret-delta.example"
"#,
    );
    let view = core
        .provider_native_policy("codex", None)
        .unwrap()
        .expect("codex policy");
    assert_eq!(view.owner, NativePolicyOwner::User);
    assert!(view.read_only && !view.admin_managed && !view.locks_unknown);
    assert!(view.config_pointer);
    assert_eq!(view.source.as_deref(), Some("Codex config.toml"));
    assert!(view.admin_source.is_none() && view.read_only_reason.is_none());
    let permissions = view.permissions.as_ref().expect("permissions");
    assert_eq!(permissions.source, "Codex config.toml");
    assert_eq!(permissions.approval_policy.as_deref(), Some("never"));
    assert_eq!(permissions.sandbox_mode.as_deref(), Some("read-only"));
    assert!(permissions.configured);
    let mcp = view.mcp.as_ref().expect("mcp");
    assert_eq!(mcp.source, "Codex config.toml");
    assert_eq!(mcp.scope, NativeMcpScope::Config);
    assert_eq!(mcp.server_count, 4);
    assert_eq!(mcp.servers_omitted, 0);
    assert_eq!(
        mcp.servers
            .iter()
            .map(|s| (s.name.as_str(), &s.transport))
            .collect::<Vec<_>>(),
        vec![
            ("alpha", &NativeMcpTransport::Stdio),
            ("beta", &NativeMcpTransport::Http),
            ("delta", &NativeMcpTransport::Http),
            ("gamma", &NativeMcpTransport::Stdio),
        ]
    );
    let value = serde_json::to_value(&view).unwrap();
    assert_no_leaks(
        &value,
        &[
            "secret",
            "command",
            "args",
            "env",
            "url",
            "https://",
            "bearer",
            "API_KEY",
            "SECRET_TOKEN",
        ],
    );
}

#[tokio::test]
async fn codex_missing_vs_empty_config_are_distinct() {
    let dir = TempDir::new();
    let home = dir.path().join("provider-home");
    let core = core(&dir, &home);
    let missing = core.provider_native_policy("codex", None).unwrap().unwrap();
    assert_eq!(missing.owner, NativePolicyOwner::User);
    assert!(missing.permissions.is_none() && missing.mcp.is_none());
    assert!(!missing.config_pointer);
    assert!(
        missing
            .notes
            .iter()
            .any(|note| note.contains("No Codex config.toml was found"))
    );
    assert_no_leaks(
        &serde_json::to_value(&missing).unwrap(),
        &["command", "secret", "https://"],
    );

    write(
        &home.join(".codex/config.toml"),
        "model = \"gpt-6-astra\"\n",
    );
    let empty = core.provider_native_policy("codex", None).unwrap().unwrap();
    let permissions = empty.permissions.as_ref().expect("permissions present");
    assert!(!permissions.configured);
    assert!(permissions.approval_policy.is_none() && permissions.sandbox_mode.is_none());
    assert!(empty.config_pointer);
    let mcp = empty.mcp.as_ref().expect("mcp present");
    assert_eq!(mcp.server_count, 0);
    assert!(mcp.servers.is_empty() && mcp.servers_omitted == 0);
}

#[tokio::test]
async fn codex_structured_approval_policy_is_not_guessed_as_a_string() {
    let dir = TempDir::new();
    let home = dir.path().join("provider-home");
    let core = core(&dir, &home);
    write(
        &home.join(".codex/config.toml"),
        "approval_policy = { granular = { sandbox_approval = true } }\n",
    );
    let view = core.provider_native_policy("codex", None).unwrap().unwrap();
    let permissions = view.permissions.as_ref().unwrap();
    assert_eq!(
        permissions.approval_policy, None,
        "a structured value stays unreported"
    );
    assert!(
        permissions.configured,
        "the key was configured even though its value is not shown"
    );
    assert!(
        view.notes
            .iter()
            .any(|note| note.contains("structured value"))
    );
}

#[tokio::test]
async fn codex_admin_policy_hides_values_and_unreadable_admin_is_unknown() {
    let dir = TempDir::new();
    let home = dir.path().join("provider-home");
    let core = core(&dir, &home);
    write(
        &home.join(".codex/config.toml"),
        "approval_policy = \"on-request\"\n[mcp_servers.alpha]\ncommand = \"secret-command\"\n",
    );
    write(
        &home.join("codex-requirements.toml"),
        "allowed_approval_policies = [\"never\"]\n",
    );
    let locked = core.provider_native_policy("codex", None).unwrap().unwrap();
    assert_eq!(locked.owner, NativePolicyOwner::Admin);
    assert!(locked.read_only && locked.admin_managed && !locked.locks_unknown);
    assert!(locked.permissions.is_none() && locked.mcp.is_none());
    assert!(!locked.config_pointer && locked.source.is_none());
    assert_eq!(
        locked.admin_source.as_deref(),
        Some("Codex admin requirements")
    );
    assert_eq!(locked.read_only_reason.as_deref(), Some(ADMIN_REASON));
    assert_no_leaks(
        &serde_json::to_value(&locked).unwrap(),
        &["alpha", "secret-command", "on-request", "never"],
    );

    write(&home.join("codex-requirements.toml"), "[not toml");
    let unknown = core.provider_native_policy("codex", None).unwrap().unwrap();
    assert_eq!(unknown.owner, NativePolicyOwner::Unknown);
    assert!(unknown.admin_managed && unknown.locks_unknown);
    assert!(unknown.permissions.is_none() && unknown.mcp.is_none());
    assert!(!unknown.config_pointer);
    assert_eq!(
        unknown.read_only_reason.as_deref(),
        Some(ADMIN_UNREADABLE_REASON)
    );

    std::fs::remove_file(home.join("codex-requirements.toml")).unwrap();
    let user = core.provider_native_policy("codex", None).unwrap().unwrap();
    assert_eq!(user.owner, NativePolicyOwner::User);
    assert!(user.permissions.is_some() && user.mcp.is_some());
    assert!(user.config_pointer);
}

#[tokio::test]
async fn codex_instance_reads_its_own_config_and_base_reads_the_shared_one() {
    let dir = TempDir::new();
    let home = dir.path().join("provider-home");
    let core = core(&dir, &home);
    write(
        &home.join(".codex/config.toml"),
        "[mcp_servers.shared]\ncommand = \"shared-command\"\n",
    );
    core.set_preferences(
        None,
        &BTreeMap::from([(
            "provider_instances".into(),
            json!([{ "id": "codex-work", "driver": "codex", "name": "Work" }]),
        )]),
    )
    .unwrap();
    write(
        &dir.path().join("data/codex-homes/codex-work/config.toml"),
        "[mcp_servers.instance]\nurl = \"https://instance.example\"\n",
    );
    let base = core.provider_native_policy("codex", None).unwrap().unwrap();
    let base_mcp = base.mcp.as_ref().unwrap();
    assert_eq!(
        base_mcp
            .servers
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        vec!["shared"]
    );
    assert!(
        base.notes
            .iter()
            .any(|note| note.contains("shared Codex config"))
    );

    let instance = core
        .provider_native_policy("codex-work", None)
        .unwrap()
        .unwrap();
    let instance_mcp = instance.mcp.as_ref().unwrap();
    assert_eq!(
        instance_mcp
            .servers
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        vec!["instance"]
    );
    assert_eq!(instance_mcp.servers[0].transport, NativeMcpTransport::Http);
    assert!(
        instance
            .notes
            .iter()
            .any(|note| note.contains("own isolated Codex config"))
    );
    assert!(
        !base
            .notes
            .iter()
            .any(|note| note.contains("own isolated Codex config"))
    );
}

#[tokio::test]
async fn codex_mcp_list_is_capped_sorted_and_consistent() {
    let dir = TempDir::new();
    let home = dir.path().join("provider-home");
    let core = core(&dir, &home);
    let mut config = String::new();
    for index in (0..55).rev() {
        config.push_str(&format!("[mcp_servers.s{index:02}]\ncommand = \"cmd\"\n"));
    }
    write(&home.join(".codex/config.toml"), &config);
    let view = core.provider_native_policy("codex", None).unwrap().unwrap();
    let mcp = view.mcp.as_ref().unwrap();
    assert_eq!(mcp.server_count, 55);
    assert_eq!(mcp.servers.len(), 50);
    assert_eq!(mcp.servers_omitted, 5);
    assert_eq!(
        mcp.servers.len() as u32 + mcp.servers_omitted,
        mcp.server_count
    );
    assert_eq!(mcp.servers.first().unwrap().name, "s00");
    assert_eq!(mcp.servers.last().unwrap().name, "s49");
}

#[tokio::test]
async fn claude_permissions_are_counts_and_project_mcp_is_names_only() {
    let dir = TempDir::new();
    let home = dir.path().join("provider-home");
    let core = core(&dir, &home);
    write(
        &home.join(".claude/settings.json"),
        r#"{
  "permissions": {
    "defaultMode": "acceptEdits",
    "allow": ["Bash(ls)", "Read(/secret/path)"],
    "deny": ["Bash(rm -rf)"],
    "ask": [],
    "additionalDirectories": ["/secret/directory"]
  },
  "env": { "TOKEN": "secret-env-token" }
}"#,
    );
    let root = crate::testing::library(&dir.path().join("library"));
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core.new_project("proj", false, None).await.unwrap();
    write(
        &Path::new(&project.path).join(".mcp.json"),
        r#"{"mcpServers": {
  "alpha": { "command": "secret-runner", "args": ["--secret-arg"], "env": { "KEY": "secret-mcp-env" } },
  "beta": { "type": "http", "url": "https://secret-url.example" },
  "gamma": { "type": "sse", "url": "https://secret-sse.example" },
  "delta": { "type": "unexpected" }
}}"#,
    );
    let view = core
        .provider_native_policy("claude", Some(&project.id))
        .unwrap()
        .unwrap();
    assert_eq!(view.owner, NativePolicyOwner::User);
    assert!(view.read_only && !view.admin_managed && !view.locks_unknown);
    assert!(view.config_pointer);
    assert_eq!(view.source.as_deref(), Some("Claude settings.json"));
    let permissions = view.permissions.as_ref().expect("permissions");
    assert_eq!(permissions.source, "Claude settings.json");
    assert_eq!(permissions.default_mode.as_deref(), Some("acceptEdits"));
    assert_eq!(
        (
            permissions.allow_count,
            permissions.deny_count,
            permissions.ask_count
        ),
        (Some(2), Some(1), Some(0))
    );
    assert_eq!(permissions.additional_directories_count, Some(1));
    assert!(permissions.configured);
    let mcp = view.mcp.as_ref().expect("mcp");
    assert_eq!(mcp.source, "Project .mcp.json");
    assert_eq!(mcp.scope, NativeMcpScope::Project);
    assert_eq!(mcp.server_count, 4);
    assert_eq!(
        mcp.servers
            .iter()
            .map(|s| (s.name.as_str(), &s.transport))
            .collect::<Vec<_>>(),
        vec![
            ("alpha", &NativeMcpTransport::Stdio),
            ("beta", &NativeMcpTransport::Http),
            ("delta", &NativeMcpTransport::Unknown),
            ("gamma", &NativeMcpTransport::Sse),
        ]
    );
    let value = serde_json::to_value(&view).unwrap();
    assert_no_leaks(
        &value,
        &[
            "secret",
            "Bash",
            "Read(",
            "secret-runner",
            "secret-arg",
            "secret-mcp-env",
            "https://",
            "secret-url",
            "secret-sse",
            "TOKEN",
            "command",
            "args",
            "env",
            "/secret",
        ],
    );
}

#[tokio::test]
async fn claude_no_settings_no_project_and_empty_project_mcp_are_distinct() {
    let dir = TempDir::new();
    let home = dir.path().join("provider-home");
    let core = core(&dir, &home);
    let none = core
        .provider_native_policy("claude", None)
        .unwrap()
        .unwrap();
    assert_eq!(none.owner, NativePolicyOwner::User);
    assert!(none.permissions.is_none() && none.mcp.is_none());
    assert!(!none.config_pointer);
    assert!(
        none.notes
            .iter()
            .any(|note| note.contains("No Claude settings.json was found"))
    );
    assert!(
        none.notes
            .iter()
            .any(|note| note.contains("Select a project"))
    );

    let root = crate::testing::library(&dir.path().join("library"));
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core.new_project("proj", false, None).await.unwrap();
    let no_file = core
        .provider_native_policy("claude", Some(&project.id))
        .unwrap()
        .unwrap();
    assert!(no_file.mcp.is_none());
    assert!(
        no_file
            .notes
            .iter()
            .any(|note| note.contains("No project .mcp.json was found"))
    );

    write(
        &Path::new(&project.path).join(".mcp.json"),
        "{\"mcpServers\": {}}\n",
    );
    write(&home.join(".claude/settings.json"), "{}\n");
    let empty = core
        .provider_native_policy("claude", Some(&project.id))
        .unwrap()
        .unwrap();
    let permissions = empty.permissions.as_ref().expect("permissions present");
    assert!(!permissions.configured);
    assert!(permissions.default_mode.is_none());
    assert!(permissions.allow_count.is_none());
    let mcp = empty.mcp.as_ref().expect("mcp present");
    assert_eq!(mcp.server_count, 0);
    assert!(mcp.servers.is_empty() && mcp.servers_omitted == 0);
    assert!(empty.config_pointer);

    write(&Path::new(&project.path).join(".mcp.json"), "not json");
    let invalid = core
        .provider_native_policy("claude", Some(&project.id))
        .unwrap()
        .unwrap();
    assert!(invalid.mcp.is_none());
    assert!(
        invalid
            .notes
            .iter()
            .any(|note| note.contains("could not be read safely"))
    );
}

#[tokio::test]
async fn claude_admin_policy_hides_values_and_unreadable_admin_is_unknown() {
    let dir = TempDir::new();
    let home = dir.path().join("provider-home");
    let core = core(&dir, &home);
    write(
        &home.join(".claude/settings.json"),
        "{\"permissions\": {\"defaultMode\": \"plan\", \"allow\": [\"Bash(ls)\"]}}\n",
    );
    write(
        &home.join("managed-settings.json"),
        "{\"model\": \"managed-model\"}\n",
    );
    let locked = core
        .provider_native_policy("claude", None)
        .unwrap()
        .unwrap();
    assert_eq!(locked.owner, NativePolicyOwner::Admin);
    assert!(locked.read_only && locked.admin_managed && !locked.locks_unknown);
    assert!(locked.permissions.is_none() && locked.mcp.is_none());
    assert!(!locked.config_pointer && locked.source.is_none());
    assert_eq!(
        locked.admin_source.as_deref(),
        Some("Claude managed policy settings")
    );
    assert_eq!(locked.read_only_reason.as_deref(), Some(ADMIN_REASON));
    assert_no_leaks(
        &serde_json::to_value(&locked).unwrap(),
        &["plan", "Bash", "managed-model"],
    );

    write(&home.join("managed-settings.json"), "{not json");
    let unknown = core
        .provider_native_policy("claude", None)
        .unwrap()
        .unwrap();
    assert_eq!(unknown.owner, NativePolicyOwner::Unknown);
    assert!(unknown.admin_managed && unknown.locks_unknown);
    assert!(unknown.permissions.is_none() && unknown.mcp.is_none());
    assert_eq!(
        unknown.read_only_reason.as_deref(),
        Some(ADMIN_UNREADABLE_REASON)
    );

    std::fs::remove_file(home.join("managed-settings.json")).unwrap();
    let user = core
        .provider_native_policy("claude", None)
        .unwrap()
        .unwrap();
    assert_eq!(user.owner, NativePolicyOwner::User);
    assert!(user.permissions.is_some());
    assert!(user.config_pointer);
}

#[tokio::test]
async fn unsupported_providers_have_no_native_policy() {
    let dir = TempDir::new();
    let home = dir.path().join("provider-home");
    let core = core(&dir, &home);
    for engine in ["deepseek", "opencode", "antigravity"] {
        assert!(
            core.provider_native_policy(engine, None).unwrap().is_none(),
            "{engine} must report no native policy"
        );
    }
}

#[tokio::test]
async fn provider_native_policy_propagates_unknown_project_error() {
    let dir = TempDir::new();
    let home = dir.path().join("provider-home");
    let core = core(&dir, &home);
    let err = core
        .provider_native_policy("claude", Some("missing-project-id"))
        .expect_err("missing project_id must fail instead of reading as None");
    assert!(
        matches!(err, crate::error::CoreError::NotFound(_)),
        "expected NotFound, got {err:?}"
    );
}
