use super::*;

use crate::testing::TempDir;
use orbyn_contracts::{ConfigEdit, ProviderConfigPreviewRequest};

pub(super) fn edit(key: &str, value: Option<&str>) -> ConfigEdit {
    ConfigEdit {
        key: key.to_owned(),
        value: value.map(str::to_owned),
    }
}

const CODEX_FILE: &str = "model = \"gpt-6-astra\"\nmodel_reasoning_effort = \"medium\"\n";

fn codex_plan(dir: &TempDir) -> ProfilePlan {
    ProfilePlan {
        engine: "codex".into(),
        connection: None,
        kind: AdapterKind::CodexToml,
        path: dir.path().join("config.toml"),
        orbyn_defaults: BTreeMap::new(),
        managed_policy: None,
        admin: Some(
            ConfigPaths {
                provider_home: Some(dir.path().to_owned()),
            }
            .codex_admin_paths(),
        ),
        shared: true,
        shared_warning: Some(codex_admin::SHARED_BASE_WARNING.to_owned()),
        forced_read_only: None,
        scope_note: None,
        data_dir: dir.path().join("data"),
    }
}

pub(super) fn config_view(plan: &ProfilePlan) -> ProviderConfigView {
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

#[test]
fn an_admin_direct_lock_refuses_only_that_key_with_its_source() {
    let dir = TempDir::new();
    std::fs::write(dir.path().join("config.toml"), CODEX_FILE).unwrap();
    std::fs::write(
        dir.path().join("codex-requirements.toml"),
        "model = \"admin-model\"\n",
    )
    .unwrap();
    let plan = codex_plan(&dir);
    let view = config_view(&plan);
    assert!(!view.locks_unknown);
    assert!(!view.read_only);
    assert_eq!(
        value(&view, "model").locked_by.as_deref(),
        Some("Codex admin requirements")
    );
    assert_eq!(
        value(&view, "model").locked_value.as_deref(),
        Some("admin-model")
    );
    assert_eq!(
        value(&view, "model").effective.as_deref(),
        Some("admin-model")
    );
    assert_eq!(
        value(&view, "model").effective_source,
        ConfigValueSource::ManagedPolicy
    );
    assert!(!view.managed_keys[0].editable);
    assert!(
        view.managed_keys[1].editable,
        "the other managed key stays editable"
    );
    assert!(
        view.notes
            .iter()
            .any(|note| note.contains("Cloud-managed or macOS MDM"))
    );

    let before = std::fs::read(dir.path().join("config.toml")).unwrap();
    let error = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: vec![edit("model", Some("other-model"))],
            reset: false,
            mcp_edits: Vec::new(),
        })
        .unwrap_err();
    assert_eq!(error.code(), "config_locked");
    assert!(
        error
            .to_string()
            .contains("Codex admin requirements lock `model`"),
        "{error}"
    );
    assert_eq!(
        std::fs::read(dir.path().join("config.toml")).unwrap(),
        before
    );
    plan.preview(&ProviderConfigPreviewRequest {
        edits: vec![edit("model_reasoning_effort", Some("high"))],
        reset: false,
        mcp_edits: Vec::new(),
    })
    .expect("the unlocked key is editable");
}

#[test]
fn unreadable_admin_requirements_lock_every_edit_until_readable() {
    let dir = TempDir::new();
    std::fs::write(dir.path().join("config.toml"), CODEX_FILE).unwrap();
    std::fs::write(dir.path().join("codex-requirements.toml"), "[not toml").unwrap();
    let plan = codex_plan(&dir);
    let view = config_view(&plan);
    assert!(view.locks_unknown);
    assert!(view.read_only);
    assert!(
        view.read_only_reason
            .as_deref()
            .unwrap()
            .contains("could not be read")
    );
    assert!(view.managed_keys.iter().all(|key| !key.editable));
    let before = std::fs::read(dir.path().join("config.toml")).unwrap();
    let request = ProviderConfigPreviewRequest {
        edits: vec![edit("model", Some("other-model"))],
        reset: false,
        mcp_edits: Vec::new(),
    };
    let error = plan.preview(&request).unwrap_err();
    assert_eq!(error.code(), "config_locks_unknown");
    assert!(
        error.to_string().contains("Codex admin requirements"),
        "{error}"
    );
    assert!(error.to_string().contains("Nothing was changed"), "{error}");
    let write = plan
        .write(&request.edits, false, &view.generation.unwrap())
        .unwrap_err();
    assert_eq!(write.code(), "config_locks_unknown");
    assert_eq!(
        std::fs::read(dir.path().join("config.toml")).unwrap(),
        before
    );

    std::fs::remove_file(dir.path().join("codex-requirements.toml")).unwrap();
    let readable = config_view(&plan);
    assert!(!readable.locks_unknown && !readable.read_only);
    assert!(readable.managed_keys.iter().all(|key| key.editable));
}

#[test]
fn documented_new_thread_defaults_are_notes_not_locks() {
    let dir = TempDir::new();
    std::fs::write(dir.path().join("config.toml"), CODEX_FILE).unwrap();
    std::fs::write(
        dir.path().join("codex-requirements.toml"),
        "[models.new_thread]\nmodel = \"gpt-6.2-sol\"\nmodel_reasoning_effort = \"high\"\n",
    )
    .unwrap();
    let plan = codex_plan(&dir);
    let view = config_view(&plan);
    assert!(!view.read_only && !view.locks_unknown);
    assert!(value(&view, "model").locked_value.is_none());
    // Admin new-thread defaults do not lock model/effort, but a local admin file still owns
    // MCP/permission policy, so the two permission keys stay read-only.
    assert!(view.managed_keys[0].editable && view.managed_keys[1].editable);
    assert!(!view.managed_keys[2].editable && !view.managed_keys[3].editable);
    assert!(
        view.notes
            .iter()
            .any(|note| note.contains("gpt-6.2-sol") && note.contains("stay editable")),
        "admin new-thread defaults are surfaced without claiming a lock: {:?}",
        view.notes
    );
    plan.preview(&ProviderConfigPreviewRequest {
        edits: vec![edit("model", Some("gpt-6-astra"))],
        reset: false,
        mcp_edits: Vec::new(),
    })
    .expect("explicit profile values override the admin new-thread default");
    let error = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: vec![edit("approval_policy", Some("never"))],
            reset: false,
            mcp_edits: Vec::new(),
        })
        .unwrap_err();
    assert_eq!(error.code(), "config_locked");
    assert!(
        error
            .to_string()
            .contains("Codex admin requirements lock `approval_policy`")
    );
}

#[test]
fn shared_base_isolated_instance_and_shared_fallback_are_reported() {
    let dir = TempDir::new();
    std::fs::write(dir.path().join("config.toml"), CODEX_FILE).unwrap();
    let mut plan = codex_plan(&dir);
    let base = config_view(&plan);
    assert!(base.shared);
    assert!(
        base.shared_warning
            .as_deref()
            .unwrap()
            .contains("shared Codex config")
    );
    assert!(!base.read_only);
    assert!(base.managed_keys.iter().all(|key| key.editable));

    plan.shared = false;
    plan.shared_warning = None;
    plan.scope_note = Some(codex_admin::ISOLATED_NOTE.to_owned());
    let isolated = config_view(&plan);
    assert!(!isolated.shared);
    assert!(isolated.shared_warning.is_none());
    assert!(
        isolated
            .notes
            .iter()
            .any(|note| note.contains("own isolated Codex home"))
    );
    assert!(isolated.managed_keys.iter().all(|key| key.editable));

    plan.shared = true;
    plan.shared_warning = Some(codex_admin::SHARED_FALLBACK_REASON.to_owned());
    plan.forced_read_only = Some(codex_admin::SHARED_FALLBACK_REASON.to_owned());
    plan.scope_note = None;
    let fallback = config_view(&plan);
    assert!(fallback.shared && fallback.read_only);
    assert!(
        fallback
            .shared_warning
            .as_deref()
            .unwrap()
            .contains("could not be isolated")
    );
    assert!(fallback.managed_keys.iter().all(|key| !key.editable));
    let before = std::fs::read(dir.path().join("config.toml")).unwrap();
    let error = plan
        .preview(&ProviderConfigPreviewRequest {
            edits: vec![edit("model", Some("other-model"))],
            reset: false,
            mcp_edits: Vec::new(),
        })
        .unwrap_err();
    assert_eq!(error.code(), "config_read_only");
    assert!(
        error
            .to_string()
            .contains("own Codex home could not be isolated"),
        "{error}"
    );
    assert_eq!(
        std::fs::read(dir.path().join("config.toml")).unwrap(),
        before
    );
}
