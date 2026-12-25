use super::*;

use crate::testing::TempDir;
use orbyn_contracts::{ConfigEdit, ProviderConfigPreviewRequest};

fn edit(key: &str, value: Option<&str>) -> ConfigEdit {
    ConfigEdit {
        key: key.to_owned(),
        value: value.map(str::to_owned),
    }
}

pub(super) fn codex_plan(dir: &TempDir, orbyn_defaults: &[(&str, &str)]) -> ProfilePlan {
    ProfilePlan {
        engine: "codex".into(),
        connection: None,
        kind: AdapterKind::CodexToml,
        path: dir.path().join("config.toml"),
        orbyn_defaults: orbyn_defaults
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
        managed_policy: None,
        admin: None,
        shared: false,
        shared_warning: None,
        forced_read_only: None,
        scope_note: None,
        data_dir: dir.path().join("data"),
    }
}

pub(super) fn claude_plan(dir: &TempDir) -> ProfilePlan {
    ProfilePlan {
        engine: "claude".into(),
        connection: None,
        kind: AdapterKind::ClaudeJson,
        path: dir.path().join("settings.json"),
        orbyn_defaults: BTreeMap::new(),
        managed_policy: Some(dir.path().join("managed-settings.json")),
        admin: None,
        shared: false,
        shared_warning: None,
        forced_read_only: None,
        scope_note: None,
        data_dir: dir.path().join("data"),
    }
}

fn generation(plan: &ProfilePlan) -> String {
    let preview = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: Vec::new(),
            reset: false,
            mcp_edits: Vec::new(),
        })
        .unwrap();
    preview.config.generation.expect("supported generation")
}

fn value<'a>(view: &'a ProviderConfigView, key: &str) -> &'a ConfigValue {
    view.values
        .iter()
        .find(|value| value.key == key)
        .unwrap_or_else(|| panic!("no value for {key}"))
}

const CODEX_FILE: &str = "# Codex profile, kept by hand.\n\
model = \"gpt-6-astra\" # base model\n\
model_reasoning_effort = \"medium\" # effort line\n\
profile = \"work\"\n\
custom_setting = true\n\
\n[model_providers.acme]\nbase_url = \"https://api.example.com/v1\"\n\n[profiles.work]\n# work profile\nmodel = \"gpt-6-mini\"\n";

#[test]
fn codex_view_resolves_policy_profile_base_and_orbyn_defaults_with_overrides() {
    let dir = TempDir::new();
    std::fs::write(dir.path().join("config.toml"), CODEX_FILE).unwrap();
    let plan = codex_plan(
        &dir,
        &[("model", "orbyn-model"), ("model_reasoning_effort", "high")],
    );
    let view = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: Vec::new(),
            reset: false,
            mcp_edits: Vec::new(),
        })
        .unwrap()
        .config;
    assert!(view.supported);
    assert_eq!(view.format.as_deref(), Some("toml"));
    assert_eq!(view.active_profile.as_deref(), Some("work"));
    assert!(view.exists);
    assert_eq!(
        view.preserved_fields, 3,
        "custom_setting, model_providers and the profiles table"
    );
    let model = value(&view, "model");
    assert_eq!(model.effective.as_deref(), Some("orbyn-model"));
    assert_eq!(model.effective_source, ConfigValueSource::OrbynDefault);
    assert_eq!(model.orbyn_default.as_deref(), Some("orbyn-model"));
    assert_eq!(model.profile.as_deref(), Some("gpt-6-mini"));
    assert_eq!(model.profile_base.as_deref(), Some("gpt-6-astra"));
    let shadow_sources: Vec<(ConfigValueSource, Option<&str>)> = model
        .overridden
        .iter()
        .map(|shadow| (shadow.source, shadow.source_detail.as_deref()))
        .collect();
    assert_eq!(
        shadow_sources,
        vec![
            (ConfigValueSource::HarnessProfileNamed, Some("work")),
            (ConfigValueSource::HarnessProfile, None),
        ]
    );
    let effort = value(&view, "model_reasoning_effort");
    assert_eq!(effort.effective.as_deref(), Some("high"));
    assert_eq!(effort.effective_source, ConfigValueSource::OrbynDefault);
    assert_eq!(effort.profile.as_deref(), Some("medium"));
    assert!(!view.locks_unknown);
    assert_eq!(view.applies, AppliesTiming::Restart);
    let serialized = serde_json::to_string(&view).unwrap();
    assert!(
        !serialized.contains("custom_setting"),
        "unknown values stay out of the view"
    );
    assert!(
        !serialized.contains("api.example.com"),
        "unknown tables stay out of the view"
    );
}

#[test]
fn codex_preview_writes_nothing_and_write_preserves_comments_and_unknown_fields() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CODEX_FILE).unwrap();
    let plan = codex_plan(&dir, &[]);
    let before = std::fs::read_to_string(&path).unwrap();
    let expected = generation(&plan);
    let preview = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: vec![
                edit("model", Some("gpt-6-max")),
                edit("model_reasoning_effort", Some("high")),
            ],
            reset: false,
            mcp_edits: Vec::new(),
        })
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        before,
        "preview writes nothing"
    );
    assert!(preview.preserves_comments && preview.preserves_unknown_fields);
    assert_eq!(preview.changes.len(), 2);
    let model_change = preview
        .changes
        .iter()
        .find(|change| change.key == "model")
        .unwrap();
    assert_eq!(model_change.before.as_deref(), Some("gpt-6-mini"));
    assert_eq!(model_change.after.as_deref(), Some("gpt-6-max"));
    assert_eq!(model_change.effective_after.as_deref(), Some("gpt-6-max"));
    let result = plan
        .write(
            &[
                edit("model", Some("gpt-6-max")),
                edit("model_reasoning_effort", Some("high")),
            ],
            false,
            &expected,
        )
        .unwrap();
    assert!(!result.unchanged);
    assert_eq!(result.prior_generation.as_deref(), Some(expected.as_str()));
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("# Codex profile, kept by hand."), "{after}");
    assert!(after.contains("# work profile"), "{after}");
    assert!(after.contains("custom_setting = true"), "{after}");
    assert!(after.contains("https://api.example.com/v1"), "{after}");
    assert!(
        after.contains("# base model"),
        "base inline comment kept: {after}"
    );
    assert!(
        after.contains("model_reasoning_effort = \"high\" # effort line"),
        "inline comment kept: {after}"
    );
    // The active profile sets model, so the edit landed there; base stays as written.
    assert!(after.contains("model = \"gpt-6-astra\""), "{after}");
    assert!(after.contains("model = \"gpt-6-max\""), "{after}");
    let view = result.config;
    assert_eq!(
        value(&view, "model").effective.as_deref(),
        Some("gpt-6-max")
    );
    assert_eq!(
        value(&view, "model_reasoning_effort").effective.as_deref(),
        Some("high")
    );
    assert_ne!(view.generation.as_deref(), Some(expected.as_str()));
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn codex_write_detects_a_changed_file_and_leaves_it_untouched() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CODEX_FILE).unwrap();
    let plan = codex_plan(&dir, &[]);
    let stale = generation(&plan);
    let edited = format!("{CODEX_FILE}\n# edited elsewhere\n");
    std::fs::write(&path, &edited).unwrap();
    let error = plan
        .write(&[edit("model", Some("gpt-6-max"))], false, &stale)
        .unwrap_err();
    assert_eq!(error.code(), "config_conflict");
    assert_eq!(error.status(), 409);
    let message = error.to_string();
    assert!(message.contains("Nothing was written"), "{message}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);
}

#[test]
fn reset_removes_managed_keys_and_keeps_comments_unknown_fields_and_orbyn_default() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CODEX_FILE).unwrap();
    let plan = codex_plan(&dir, &[("model", "orbyn-model")]);
    let current = generation(&plan);
    let result = plan.reset(&current).unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("# Codex profile, kept by hand."), "{after}");
    assert!(after.contains("custom_setting = true"), "{after}");
    assert!(after.contains("[model_providers.acme]"), "{after}");
    assert!(
        after.contains("# work profile"),
        "profile comment kept: {after}"
    );
    assert!(
        after.contains("# base model"),
        "removed value inline comment kept: {after}"
    );
    assert!(
        !after.contains("gpt-6-astra"),
        "base model removed: {after}"
    );
    assert!(
        !after.contains("gpt-6-mini"),
        "profile model removed: {after}"
    );
    assert!(
        !after.contains("model_reasoning_effort"),
        "effort removed: {after}"
    );
    assert!(
        after.contains("profile = \"work\""),
        "profile choice kept: {after}"
    );
    let model = value(&result.config, "model");
    assert_eq!(model.effective.as_deref(), Some("orbyn-model"));
    assert_eq!(model.effective_source, ConfigValueSource::OrbynDefault);
    assert_eq!(model.profile, None);
    assert_eq!(model.effective, model.orbyn_default);
    let reset_changes: Vec<&str> = result
        .changes
        .iter()
        .map(|change| change.key.as_str())
        .collect();
    assert_eq!(reset_changes, vec!["model", "model_reasoning_effort"]);
}

#[test]
fn a_missing_profile_can_be_created_from_a_new_generation() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    let plan = codex_plan(&dir, &[]);
    let preview = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: Vec::new(),
            reset: false,
            mcp_edits: Vec::new(),
        })
        .unwrap();
    assert!(!preview.config.exists);
    assert_eq!(preview.config.generation.as_deref(), Some("absent"));
    let result = plan
        .write(&[edit("model", Some("gpt-6-mini"))], false, "absent")
        .unwrap();
    assert!(path.exists());
    assert_eq!(
        value(&result.config, "model").effective.as_deref(),
        Some("gpt-6-mini")
    );
    assert!(result.config.exists);
}

#[test]
fn edits_are_validated_before_anything_is_written() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CODEX_FILE).unwrap();
    let before = std::fs::read_to_string(&path).unwrap();
    let plan = codex_plan(&dir, &[]);
    let current = generation(&plan);
    let cases: Vec<(Vec<ConfigEdit>, &str)> = vec![
        (vec![edit("model_provider", Some("acme"))], "does not edit"),
        (
            vec![edit("model_reasoning_effort", Some("High"))],
            "lowercase level",
        ),
        (vec![edit("model", Some("   "))], "is empty"),
        (vec![edit("model", Some("a\u{0}b"))], "control character"),
        (
            vec![edit("model", Some("a")), edit("model", Some("b"))],
            "listed twice",
        ),
    ];
    for (edits, expected) in cases {
        let error = plan
            .preview(&ProviderConfigPreviewRequest {
                edits: edits.clone(),
                reset: false,
                mcp_edits: Vec::new(),
            })
            .unwrap_err();
        assert_eq!(error.code(), "invalid_input", "{error}");
        assert!(error.to_string().contains(expected), "{error}");
        let error = plan.write(&edits, false, &current).unwrap_err();
        assert_eq!(error.code(), "invalid_input", "{error}");
    }
    let error = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: vec![edit("model", None)],
            reset: true,
            mcp_edits: Vec::new(),
        })
        .unwrap_err();
    assert_eq!(error.code(), "invalid_input");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn claude_view_and_write_preserve_unknown_fields_and_never_echo_secret_values() {
    let dir = TempDir::new();
    let path = dir.path().join("settings.json");
    let original = serde_json::json!({
        "model": "claude-sonnet-4",
        "env": { "ANTHROPIC_API_KEY": "sk-ant-very-secret-value" },
        "permissions": { "allow": ["Bash(ls)"] },
        "$schema": "https://example.com/schema.json"
    });
    std::fs::write(&path, serde_json::to_string_pretty(&original).unwrap()).unwrap();
    let plan = claude_plan(&dir);
    let preview = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: Vec::new(),
            reset: false,
            mcp_edits: Vec::new(),
        })
        .unwrap();
    assert_eq!(preview.config.preserved_fields, 3);
    let serialized = serde_json::to_string(&preview).unwrap();
    assert!(!serialized.contains("sk-ant-very-secret-value"));
    assert!(
        !serialized.contains("permissions"),
        "unknown keys stay out of the view"
    );
    assert!(!preview.preserves_comments, "JSON has no comments");
    assert!(preview.preserves_unknown_fields);
    let current = preview.config.generation.unwrap();
    let result = plan
        .write(&[edit("model", Some("claude-opus-4"))], false, &current)
        .unwrap();
    assert_eq!(
        value(&result.config, "model").effective.as_deref(),
        Some("claude-opus-4")
    );
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(written["model"], "claude-opus-4");
    assert_eq!(
        written["env"]["ANTHROPIC_API_KEY"],
        "sk-ant-very-secret-value"
    );
    assert_eq!(written["permissions"]["allow"][0], "Bash(ls)");
    assert_eq!(written["$schema"], "https://example.com/schema.json");
}

#[test]
fn claude_managed_policy_locks_values_and_an_unreadable_policy_refuses_edits() {
    let dir = TempDir::new();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, serde_json::json!({ "model": "sonnet" }).to_string()).unwrap();
    std::fs::write(
        dir.path().join("managed-settings.json"),
        serde_json::json!({ "model": "managed-model" }).to_string(),
    )
    .unwrap();
    let plan = claude_plan(&dir);
    let preview = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: Vec::new(),
            reset: false,
            mcp_edits: Vec::new(),
        })
        .unwrap();
    let model = value(&preview.config, "model");
    assert_eq!(model.effective.as_deref(), Some("managed-model"));
    assert_eq!(model.effective_source, ConfigValueSource::ManagedPolicy);
    assert_eq!(model.locked_value.as_deref(), Some("managed-model"));
    assert_eq!(
        model.locked_by.as_deref(),
        Some("Claude managed policy settings")
    );
    assert_eq!(model.profile.as_deref(), Some("sonnet"));
    assert_eq!(model.overridden.len(), 1);
    assert_eq!(
        model.overridden[0].source,
        ConfigValueSource::HarnessProfile
    );
    assert!(!preview.config.managed_keys[0].editable);
    let current = preview.config.generation.clone().unwrap();
    let error = plan
        .write(&[edit("model", Some("other"))], false, &current)
        .unwrap_err();
    assert_eq!(error.code(), "config_locked");
    assert_eq!(error.status(), 409);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        serde_json::json!({ "model": "sonnet" }).to_string()
    );
    // A policy file that cannot be read leaves locks unknown: edits are refused, not guessed.
    std::fs::write(dir.path().join("managed-settings.json"), "{not json").unwrap();
    let view = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: Vec::new(),
            reset: false,
            mcp_edits: Vec::new(),
        })
        .unwrap()
        .config;
    assert!(view.locks_unknown);
    assert!(!view.managed_keys[0].editable);
    let error = plan
        .write(&[edit("model", Some("other"))], false, &current)
        .unwrap_err();
    assert_eq!(error.code(), "config_locks_unknown");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        serde_json::json!({ "model": "sonnet" }).to_string()
    );
}

#[test]
fn an_unreadable_profile_is_reported_as_not_editable_rather_than_guessed() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "this is not = [valid toml").unwrap();
    let plan = codex_plan(&dir, &[]);
    let error = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: Vec::new(),
            reset: false,
            mcp_edits: Vec::new(),
        })
        .unwrap_err();
    assert_eq!(error.code(), "unsupported");
    assert!(error.to_string().contains("not valid TOML"), "{error}");
    assert!(
        !error.to_string().contains("this is not"),
        "file text is never echoed"
    );
    let error = plan
        .write(&[edit("model", Some("x"))], false, "absent")
        .unwrap_err();
    assert_eq!(error.code(), "unsupported");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "this is not = [valid toml"
    );
}

#[test]
fn an_unchanged_edit_rewrites_nothing_and_reports_the_same_generation() {
    let dir = TempDir::new();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, CODEX_FILE).unwrap();
    let plan = codex_plan(&dir, &[]);
    let current = generation(&plan);
    let result = plan
        .write(&[edit("model", Some("gpt-6-mini"))], false, &current)
        .unwrap();
    assert!(result.unchanged);
    assert!(result.changes.is_empty());
    assert!(result.prior_generation.is_none());
    assert_eq!(result.config.generation.as_deref(), Some(current.as_str()));
}
