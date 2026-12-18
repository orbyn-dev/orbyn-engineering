//! Round-27 Codex permission locks and structured values: admin/MDM/legacy locks, unreadable
//! admin, and structured/granular permission values preserved but never edited.

use std::collections::BTreeMap;

use orbyn_contracts::{ConfigEdit, ProviderConfigPreviewRequest, ProviderConfigView};

use super::super::*;
use crate::testing::TempDir;

fn edit(key: &str, value: Option<&str>) -> ConfigEdit {
    ConfigEdit {
        key: key.to_owned(),
        value: value.map(str::to_owned),
    }
}

fn codex_plan(dir: &TempDir, admin: bool) -> ProfilePlan {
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

fn view(plan: &ProfilePlan) -> ProviderConfigView {
    plan.preview(&ProviderConfigPreviewRequest {
        edits: Vec::new(),
        reset: false,
        mcp_edits: Vec::new(),
    })
    .unwrap()
    .config
}

fn value<'a>(view: &'a ProviderConfigView, key: &str) -> &'a ConfigValue {
    view.values
        .iter()
        .find(|value| value.key == key)
        .unwrap_or_else(|| panic!("no value for {key}"))
}

fn key<'a>(view: &'a ProviderConfigView, name: &str) -> &'a ConfigManagedKey {
    view.managed_keys
        .iter()
        .find(|key| key.key == name)
        .unwrap_or_else(|| panic!("no managed key for {name}"))
}

fn preview(plan: &ProfilePlan, edits: Vec<ConfigEdit>) -> Result<ProviderConfigPreview> {
    plan.preview(&ProviderConfigPreviewRequest {
        edits,
        reset: false,
        mcp_edits: Vec::new(),
    })
}

const CODEX_CONFIG: &str = r#"# Codex profile, kept by hand.
model = "gpt-6-astra" # base model
model_reasoning_effort = "medium"
approval_policy = "on-request"
sandbox_mode = "workspace-write"
custom_setting = true

[mcp_servers.filesystem]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"]
env = { API_KEY = "secret-mcp-env" }

# work profile
[profiles.work]
approval_policy = "never"
"#;

#[test]
fn codex_admin_policy_locks_permissions_and_unreadable_admin_refuses_edits() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CODEX_CONFIG).unwrap();
    let plan = codex_plan(&dir, true);

    // A readable admin file owns MCP/permission policy even without direct policy values.
    std::fs::write(
        dir.path().join("codex-requirements.toml"),
        "allowed_approval_policies = [\"never\"]\nallowed_sandbox_modes = [\"read-only\"]\n",
    )
    .unwrap();
    let locked = view(&plan);
    for name in ["approval_policy", "sandbox_mode"] {
        assert!(
            !key(&locked, name).editable,
            "{name} locked by admin policy"
        );
        assert_eq!(
            value(&locked, name).locked_by.as_deref(),
            Some("Codex admin requirements")
        );
        assert_eq!(
            value(&locked, name).locked_value.as_deref(),
            Some("Managed by admin policy")
        );
    }
    assert!(key(&locked, "model").editable && key(&locked, "model_reasoning_effort").editable);
    assert!(
        locked
            .notes
            .iter()
            .any(|note| note.contains("owns MCP and permission policy"))
    );
    let current = locked.generation.clone().unwrap();
    for (name, value) in [("approval_policy", "never"), ("sandbox_mode", "read-only")] {
        let error = preview(&plan, vec![edit(name, Some(value))]).unwrap_err();
        assert_eq!(error.status(), 409);
        assert_eq!(error.code(), "config_locked");
        assert_eq!(
            error.to_string(),
            format!("Codex admin requirements lock `{name}`. Orbyn cannot change it here.")
        );
        let write = plan
            .write(&[edit(name, Some(value))], false, &current)
            .unwrap_err();
        assert_eq!(write.code(), "config_locked");
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), CODEX_CONFIG);
    // Model/effort keep their existing admin behavior: editable when not directly locked.
    plan.preview(&ProviderConfigPreviewRequest {
        edits: vec![edit("model", Some("gpt-6-max"))],
        reset: false,
        mcp_edits: Vec::new(),
    })
    .expect("model stays editable when admin sets no direct model lock");

    // A direct admin policy value is surfaced as the locked value.
    std::fs::write(
        dir.path().join("codex-requirements.toml"),
        "approval_policy = \"never\"\n",
    )
    .unwrap();
    let direct = view(&plan);
    assert_eq!(
        value(&direct, "approval_policy").locked_value.as_deref(),
        Some("never")
    );
    assert_eq!(
        value(&direct, "approval_policy").effective.as_deref(),
        Some("never")
    );
    assert_eq!(
        value(&direct, "sandbox_mode").locked_value.as_deref(),
        Some("Managed by admin policy")
    );

    // Legacy managed_config.toml is also an admin layer: permission keys stay read-only.
    std::fs::remove_file(dir.path().join("codex-requirements.toml")).unwrap();
    std::fs::write(
        dir.path().join("codex-managed-config.toml"),
        "sandbox_mode = \"read-only\"\n",
    )
    .unwrap();
    let legacy = view(&plan);
    assert!(!key(&legacy, "approval_policy").editable);
    assert!(!key(&legacy, "sandbox_mode").editable);
    assert_eq!(
        value(&legacy, "sandbox_mode").locked_value.as_deref(),
        Some("read-only")
    );

    // Unreadable admin: every edit is refused with locks unknown and nothing is written.
    std::fs::remove_file(dir.path().join("codex-managed-config.toml")).unwrap();
    std::fs::write(dir.path().join("codex-requirements.toml"), "[not toml").unwrap();
    let unknown = view(&plan);
    assert!(unknown.locks_unknown && unknown.read_only);
    assert!(unknown.managed_keys.iter().all(|key| !key.editable));
    let error = preview(&plan, vec![edit("approval_policy", Some("never"))]).unwrap_err();
    assert_eq!(error.code(), "config_locks_unknown");
    assert!(error.to_string().contains("Nothing was changed"), "{error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), CODEX_CONFIG);

    // Removing the admin file makes the permission keys editable again.
    std::fs::remove_file(dir.path().join("codex-requirements.toml")).unwrap();
    let user = view(&plan);
    assert!(!user.locks_unknown && !user.read_only);
    assert!(user.managed_keys.iter().all(|key| key.editable));
}

#[test]
fn codex_structured_permission_value_is_preserved_and_not_editable() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    let original = r#"# granular approval kept by Codex
model = "gpt-6-astra"
approval_policy = { granular = { sandbox_approval = true } }
sandbox_mode = "workspace-write"
custom_setting = true
"#;
    std::fs::write(&path, original).unwrap();
    let plan = codex_plan(&dir, false);
    let current = view(&plan);
    assert!(!current.read_only);
    assert!(!key(&current, "approval_policy").editable);
    assert_eq!(
        value(&current, "approval_policy").locked_by.as_deref(),
        Some("Codex config.toml")
    );
    assert_eq!(
        value(&current, "approval_policy").locked_value.as_deref(),
        Some("Structured value")
    );
    assert!(key(&current, "sandbox_mode").editable);
    let error = preview(&plan, vec![edit("approval_policy", Some("never"))]).unwrap_err();
    assert_eq!(error.status(), 409);
    assert_eq!(error.code(), "config_structured_value");
    assert_eq!(
        error.to_string(),
        "The Codex profile sets `approval_policy` to a structured value Orbyn cannot edit. Edit it in the provider's own configuration."
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

    // Other keys stay editable; writing one preserves the structured value untouched.
    let applied = plan
        .write(
            &[
                edit("sandbox_mode", Some("read-only")),
                edit("model", Some("gpt-6-max")),
            ],
            false,
            &current.generation.unwrap(),
        )
        .unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(
        after.contains("approval_policy = { granular = { sandbox_approval = true } }"),
        "{after}"
    );
    assert!(after.contains("sandbox_mode = \"read-only\""), "{after}");
    assert!(after.contains("model = \"gpt-6-max\""), "{after}");
    assert!(after.contains("custom_setting = true"), "{after}");

    // Reset clears editable managed keys but never removes the structured permission value.
    let reset = plan.reset(&applied.config.generation.unwrap()).unwrap();
    let reset_text = std::fs::read_to_string(&path).unwrap();
    assert!(
        reset_text.contains("approval_policy = { granular = { sandbox_approval = true } }"),
        "{reset_text}"
    );
    assert!(!reset_text.contains("sandbox_mode"), "{reset_text}");
    assert!(
        !reset_text.contains("model = \"gpt-6-max\""),
        "{reset_text}"
    );
    assert!(reset_text.contains("custom_setting = true"), "{reset_text}");
    assert!(
        reset
            .config
            .values
            .iter()
            .all(|value| value.key != "model" || value.profile.is_none())
    );
    assert!(
        !reset
            .config
            .managed_keys
            .iter()
            .find(|key| key.key == "approval_policy")
            .unwrap()
            .editable
    );
}
