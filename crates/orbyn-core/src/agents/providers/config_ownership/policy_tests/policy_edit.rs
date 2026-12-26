//! Round-27: structured Codex permission editing through Config ownership (`approval_policy`,
//! `sandbox_mode`): closed allowed values, preview/apply/restore/reset, admin locks, structured
//! values preserved, shared vs isolated, and no secret/config-value leak.

use std::collections::BTreeMap;

use orbyn_contracts::{
    ConfigEdit, ConfigValueSource, ProviderConfigPreviewRequest, ProviderConfigView,
};

use super::super::*;
use crate::testing::TempDir;

pub(super) fn edit(key: &str, value: Option<&str>) -> ConfigEdit {
    ConfigEdit {
        key: key.to_owned(),
        value: value.map(str::to_owned),
    }
}

pub(super) fn codex_plan(dir: &TempDir, admin: bool) -> ProfilePlan {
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
        shared: false,
        shared_warning: None,
        forced_read_only: None,
        scope_note: None,
        data_dir: dir.path().join("data"),
    }
}

pub(super) fn view(plan: &ProfilePlan) -> ProviderConfigView {
    plan.preview(&ProviderConfigPreviewRequest {
        edits: Vec::new(),
        reset: false,
        mcp_edits: Vec::new(),
    })
    .unwrap()
    .config
}

pub(super) fn value<'a>(view: &'a ProviderConfigView, key: &str) -> &'a ConfigValue {
    view.values
        .iter()
        .find(|value| value.key == key)
        .unwrap_or_else(|| panic!("no value for {key}"))
}

pub(super) fn key<'a>(view: &'a ProviderConfigView, name: &str) -> &'a ConfigManagedKey {
    view.managed_keys
        .iter()
        .find(|key| key.key == name)
        .unwrap_or_else(|| panic!("no managed key for {name}"))
}

pub(super) fn preview(plan: &ProfilePlan, edits: Vec<ConfigEdit>) -> Result<ProviderConfigPreview> {
    plan.preview(&ProviderConfigPreviewRequest {
        edits,
        reset: false,
        mcp_edits: Vec::new(),
    })
}

pub(super) const CODEX_CONFIG: &str = r#"# Codex profile, kept by hand.
model = "gpt-6-astra" # base model
model_reasoning_effort = "medium"
approval_policy = "on-request"
sandbox_mode = "workspace-write"
custom_setting = true

[mcp_servers.filesystem]
command = "mcp-fixture-cli"
args = ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"]
env = { API_KEY = "secret-mcp-env" }

# work profile
[profiles.work]
approval_policy = "never"
"#;

fn assert_no_profile_secret(view: &impl serde::Serialize) {
    let text = serde_json::to_string(view).unwrap();
    for secret in [
        "mcp-fixture-cli",
        "secret-mcp-env",
        "@modelcontextprotocol",
        "API_KEY",
        "command =",
        "args =",
    ] {
        assert!(
            !text.contains(secret),
            "config view leaked {secret:?}: {text}"
        );
    }
}

#[test]
fn codex_permissions_are_closed_managed_keys_and_validate_unknown_values() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CODEX_CONFIG).unwrap();
    let plan = codex_plan(&dir, false);
    let before = std::fs::read(&path).unwrap();
    let view = view(&plan);
    let keys: Vec<_> = view
        .managed_keys
        .iter()
        .map(|key| key.key.as_str())
        .collect();
    assert_eq!(
        keys,
        vec![
            "model",
            "model_reasoning_effort",
            "approval_policy",
            "sandbox_mode"
        ]
    );
    assert_eq!(key(&view, "approval_policy").label, "Approval policy");
    assert_eq!(
        key(&view, "approval_policy").allowed,
        vec!["untrusted", "on-request", "never"]
    );
    assert_eq!(key(&view, "sandbox_mode").label, "Sandbox mode");
    assert_eq!(
        key(&view, "sandbox_mode").allowed,
        vec!["read-only", "workspace-write", "danger-full-access"]
    );
    assert!(key(&view, "approval_policy").editable && key(&view, "sandbox_mode").editable);
    assert_eq!(
        value(&view, "approval_policy").profile.as_deref(),
        Some("on-request")
    );
    assert_eq!(
        value(&view, "sandbox_mode").profile.as_deref(),
        Some("workspace-write")
    );
    assert_eq!(
        view.preserved_fields, 3,
        "custom_setting, mcp_servers, profiles"
    );
    assert_no_profile_secret(&view);

    for (key, value, message) in [
        (
            "approval_policy",
            "ask-me",
            "Codex approval_policy must be one of: untrusted, on-request, never.",
        ),
        (
            "sandbox_mode",
            "world-writable",
            "Codex sandbox_mode must be one of: read-only, workspace-write, danger-full-access.",
        ),
    ] {
        let error = preview(&plan, vec![edit(key, Some(value))]).unwrap_err();
        assert_eq!(error.status(), 400);
        assert_eq!(error.code(), "invalid_input");
        assert_eq!(error.to_string(), message);
    }
    for (edits, message) in [
        (
            vec![edit("mcp_servers", None)],
            "Orbyn does not edit `mcp_servers` in the Codex profile.",
        ),
        (
            vec![edit("approval_policy", Some(""))],
            "The value for `approval_policy` is empty. Clear the key instead.",
        ),
        (
            vec![
                edit("approval_policy", Some("never")),
                edit("approval_policy", Some("untrusted")),
            ],
            "`approval_policy` is listed twice.",
        ),
    ] {
        let error = preview(&plan, edits).unwrap_err();
        assert_eq!(error.status(), 400);
        assert_eq!(error.code(), "invalid_input");
        assert_eq!(error.to_string(), message);
    }
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "preview never writes"
    );
}

#[test]
fn codex_permissions_preview_apply_restore_reset_preserve_mcp_comments_and_other_keys() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CODEX_CONFIG).unwrap();
    let plan = codex_plan(&dir, false);
    let current = view(&plan).generation.unwrap();

    let preview = preview(
        &plan,
        vec![
            edit("approval_policy", Some("untrusted")),
            edit("sandbox_mode", Some("danger-full-access")),
        ],
    )
    .unwrap();
    assert!(!preview.unchanged);
    assert!(preview.preserves_comments && preview.preserves_unknown_fields);
    assert_eq!(
        preview
            .changes
            .iter()
            .map(|change| change.key.as_str())
            .collect::<Vec<_>>(),
        vec!["approval_policy", "sandbox_mode"]
    );
    assert_eq!(preview.changes[0].before.as_deref(), Some("on-request"));
    assert_eq!(preview.changes[0].after.as_deref(), Some("untrusted"));
    assert_eq!(
        preview.changes[0].effective_before.as_deref(),
        Some("on-request")
    );
    assert_eq!(
        preview.changes[0].effective_after.as_deref(),
        Some("untrusted")
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        CODEX_CONFIG,
        "preview never writes"
    );

    let applied = plan
        .write(
            &[
                edit("approval_policy", Some("untrusted")),
                edit("sandbox_mode", Some("danger-full-access")),
            ],
            false,
            &current,
        )
        .unwrap();
    assert!(!applied.unchanged);
    assert_eq!(applied.prior_generation.as_deref(), Some(current.as_str()));
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("approval_policy = \"untrusted\""), "{after}");
    assert!(
        after.contains("sandbox_mode = \"danger-full-access\""),
        "{after}"
    );
    assert!(after.contains("# Codex profile, kept by hand."), "{after}");
    assert!(after.contains("# base model"), "{after}");
    assert!(after.contains("# work profile"), "{after}");
    assert!(after.contains("custom_setting = true"), "{after}");
    assert!(after.contains("[mcp_servers.filesystem]"), "{after}");
    assert!(
        after.contains("command = \"mcp-fixture-cli\""),
        "mcp entry preserved: {after}"
    );
    assert!(
        after.contains("secret-mcp-env"),
        "mcp env preserved: {after}"
    );
    assert!(
        after.contains("approval_policy = \"never\""),
        "inactive profile untouched: {after}"
    );
    assert_eq!(
        value(&applied.config, "approval_policy")
            .effective
            .as_deref(),
        Some("untrusted")
    );
    assert_eq!(
        value(&applied.config, "approval_policy").effective_source,
        ConfigValueSource::HarnessProfile
    );
    assert_eq!(
        value(&applied.config, "sandbox_mode").effective.as_deref(),
        Some("danger-full-access")
    );
    assert_no_profile_secret(&applied.config);
    let after_write = applied.config.generation.unwrap();

    let restored = plan.restore(&after_write).unwrap();
    let restored_text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        restored_text, CODEX_CONFIG,
        "restore returns the exact prior bytes"
    );
    assert_eq!(
        value(&restored.config, "approval_policy")
            .profile
            .as_deref(),
        Some("on-request")
    );
    assert!(restored_text.contains("secret-mcp-env"));

    let reset = plan.reset(&restored.config.generation.unwrap()).unwrap();
    let reset_text = std::fs::read_to_string(&path).unwrap();
    for removed in [
        "model = \"gpt-6-astra\"",
        "model_reasoning_effort = \"medium\"",
        "approval_policy = \"on-request\"",
        "sandbox_mode = \"workspace-write\"",
    ] {
        assert!(
            !reset_text.contains(removed),
            "{removed} should be removed: {reset_text}"
        );
    }
    for kept in [
        "# Codex profile, kept by hand.",
        "custom_setting = true",
        "[mcp_servers.filesystem]",
        "command = \"mcp-fixture-cli\"",
        "secret-mcp-env",
        "# work profile",
        "approval_policy = \"never\"",
    ] {
        assert!(
            reset_text.contains(kept),
            "{kept} should be preserved: {reset_text}"
        );
    }
    assert!(
        reset
            .config
            .values
            .iter()
            .all(|value| value.profile.is_none())
    );
    assert_no_profile_secret(&reset.config);
}

#[test]
fn codex_active_profile_permissions_edit_goes_to_the_profile_and_removal_clears_both_layers() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        r#"# base and work profile
model = "gpt-6-astra"
profile = "work"
approval_policy = "on-request"
sandbox_mode = "workspace-write"

[profiles.work]
approval_policy = "never"
"#,
    )
    .unwrap();
    let plan = codex_plan(&dir, false);
    let current = view(&plan).generation.unwrap();
    assert_eq!(
        value(&view(&plan), "approval_policy").effective.as_deref(),
        Some("never")
    );
    let applied = plan
        .write(
            &[edit("approval_policy", Some("untrusted"))],
            false,
            &current,
        )
        .unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(
        after.contains("approval_policy = \"on-request\""),
        "base kept: {after}"
    );
    assert!(
        after.contains("approval_policy = \"untrusted\""),
        "profile edited: {after}"
    );
    assert_eq!(
        value(&applied.config, "approval_policy")
            .effective
            .as_deref(),
        Some("untrusted")
    );
    assert_eq!(
        value(&applied.config, "approval_policy")
            .profile_base
            .as_deref(),
        Some("on-request")
    );
    assert_eq!(
        value(&applied.config, "approval_policy").effective_source,
        ConfigValueSource::HarnessProfileNamed
    );

    let removed = plan
        .write(
            &[edit("approval_policy", None)],
            false,
            &applied.config.generation.unwrap(),
        )
        .unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(
        !after.contains("approval_policy"),
        "both layers cleared: {after}"
    );
    assert_eq!(value(&removed.config, "approval_policy").effective, None);
    assert_eq!(
        value(&removed.config, "approval_policy").effective_source,
        ConfigValueSource::ProviderDefault
    );
    assert!(after.contains("sandbox_mode = \"workspace-write\""));
}

#[test]
fn codex_shared_isolated_and_fallback_permission_edit_states() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CODEX_CONFIG).unwrap();
    let mut plan = codex_plan(&dir, false);
    plan.shared = true;
    plan.shared_warning =
        Some("This is the shared Codex config; edits affect other Codex connections.".into());
    let shared = view(&plan);
    assert!(shared.shared && !shared.read_only);
    assert!(shared.managed_keys.iter().all(|key| key.editable));
    preview(&plan, vec![edit("approval_policy", Some("never"))]).expect("shared base is editable");

    plan.shared = false;
    plan.shared_warning = None;
    plan.scope_note = Some("This connection has its own isolated Codex home.".into());
    let isolated = view(&plan);
    assert!(!isolated.shared && !isolated.read_only);
    assert!(isolated.managed_keys.iter().all(|key| key.editable));
    assert!(
        isolated
            .notes
            .iter()
            .any(|note| note.contains("isolated Codex home"))
    );

    plan.shared = true;
    plan.shared_warning = Some("an instance could not be isolated".into());
    plan.forced_read_only =
        Some("This connection's own Codex home could not be isolated; edits are refused.".into());
    let fallback = view(&plan);
    assert!(fallback.shared && fallback.read_only);
    assert!(fallback.managed_keys.iter().all(|key| !key.editable));
    let error = preview(&plan, vec![edit("approval_policy", Some("never"))]).unwrap_err();
    assert_eq!(error.status(), 409);
    assert_eq!(error.code(), "config_read_only");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), CODEX_CONFIG);
}

#[test]
fn claude_managed_keys_do_not_gain_codex_permission_keys() {
    let dir = TempDir::new();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, "{\"model\": \"sonnet\"}\n").unwrap();
    let plan = ProfilePlan {
        engine: "claude".into(),
        connection: None,
        kind: AdapterKind::ClaudeJson,
        path,
        orbyn_defaults: BTreeMap::new(),
        managed_policy: None,
        admin: None,
        shared: false,
        shared_warning: None,
        forced_read_only: None,
        scope_note: None,
        data_dir: dir.path().join("data"),
    };
    let view = view(&plan);
    assert_eq!(
        view.managed_keys
            .iter()
            .map(|key| key.key.as_str())
            .collect::<Vec<_>>(),
        vec!["model"]
    );
    let error = preview(&plan, vec![edit("approval_policy", Some("never"))]).unwrap_err();
    assert_eq!(error.status(), 400);
    assert_eq!(error.code(), "invalid_input");
    assert!(error.to_string().contains("approval_policy"));
}
