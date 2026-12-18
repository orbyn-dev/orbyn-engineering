//! Validation, legacy-mirror and stored-record resolution tests for the per-bot selection
//! routes. Migration and the primary resolver tests live in `selection_tests.rs`.

use super::*;
use crate::crew::profile::selection::{
    migrate_legacy_selection, no_catalog, resolve_bot_selection,
};
use orbyn_contracts::{ModelSelectionIdentity, SelectionValue};
use serde_json::json;

fn catalog(engine: &str, model: &str, values: &[(&str, &str)]) -> EngineModels {
    serde_json::from_value(json!({
            "engine": engine,
            "source": "engine",
            "models": [{
                "id": model, "label": model, "description": null, "is_default": true, "custom": false,
                "options": [{
                    "id": "effort", "label": "Effort",
                    "values": values.iter().map(|(id, label)| json!({ "id": id, "label": label, "default": false })).collect::<Vec<_>>(),
                }],
            }],
            "error": null,
            "checked_at": "2026-12-16T00:00:00Z",
        }))
        .unwrap()
}

fn bot(id: &str, provider: &str, model: &str, effort: BotEffort) -> CrewBotConfig {
    CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
        id: id.into(),
        name: id.into(),
        role: Default::default(),
        face_shape: Default::default(),
        face_color: String::new(),
        provider: provider.into(),
        model: model.into(),
        effort,
        worktree_isolated: false,
        enabled: true,
    }
}

fn stored_record(
    provider: &str,
    model: &str,
    effort: (&str, &str),
    runtime: &str,
) -> SelectionRecord {
    let mut record =
        migrate_legacy_selection(provider, model, BotEffort::Default, &no_catalog(provider));
    record.effort = Some(SelectionValue {
        id: effort.0.into(),
        label: Some(effort.1.into()),
    });
    record.identity = Some(ModelSelectionIdentity {
        model: model.into(),
        runtime_version: Some(runtime.into()),
        host: Some("local".into()),
        profile: None,
        connection: None,
        backend: None,
        config_generation: 3,
    });
    record
}

/// DeepSeek's session advertises its effort config at the engine level (`reasoning_effort`),
/// exposed by the ACP catalog as the canonical `effort` offer rather than a model option.
fn deepseek_catalog() -> EngineModels {
    serde_json::from_value(json!({
        "engine": "deepseek",
        "source": "engine",
        "models": [{
            "id": "deepseek-reasoner", "label": "DeepSeek Reasoner", "description": null,
            "is_default": true, "custom": false, "options": []
        }],
        "options": [{
            "id": "effort", "label": "Reasoning effort",
            "values": [
                { "id": "off", "label": "Off", "default": false },
                { "id": "low", "label": "Low", "default": false },
                { "id": "medium", "label": "Medium", "default": true },
                { "id": "high", "label": "High", "default": false },
                { "id": "max", "label": "Max", "default": false }
            ]
        }],
        "error": null,
        "checked_at": "2026-12-16T00:00:00Z"
    }))
    .unwrap()
}

fn catalog_with_options() -> EngineModels {
    serde_json::from_value(json!({
        "engine": "alpha",
        "source": "engine",
        "models": [
            {
                "id": "alpha-big", "label": "Alpha Big", "description": null, "is_default": true,
                "custom": false,
                "options": [
                    { "id": "effort", "label": "Effort", "values": [
                        { "id": "low", "label": "Low", "default": false },
                        { "id": "high", "label": "High", "default": false }
                    ]},
                    { "id": "service_tier", "label": "Speed", "values": [
                        { "id": "default", "label": "Standard", "default": true },
                        { "id": "priority", "label": "Priority", "default": false }
                    ]}
                ]
            },
            {
                "id": "alpha-small", "label": "Alpha Small", "description": null, "is_default": false,
                "custom": false,
                "options": [
                    { "id": "effort", "label": "Effort", "values": [
                        { "id": "low", "label": "Low", "default": true }
                    ]}
                ]
            }
        ],
        "error": null,
        "checked_at": "2026-12-16T00:00:00Z"
    }))
    .unwrap()
}

fn selection(model: &str, effort: Option<&str>, options: &[(&str, &str)]) -> SelectionRecord {
    SelectionRecord {
        version: SELECTION_RECORD_VERSION,
        provider: " Alpha ".into(),
        model: model.into(),
        effort: effort.map(|id| SelectionValue {
            id: id.into(),
            label: Some(id.to_ascii_uppercase()),
        }),
        options: options
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
        identity: Some(ModelSelectionIdentity {
            model: "stale".into(),
            runtime_version: None,
            host: None,
            profile: None,
            connection: None,
            backend: None,
            config_generation: 0,
        }),
        legacy_original: None,
    }
}

#[test]
fn validation_normalizes_a_supported_record_and_keeps_identity_model_in_step() {
    let catalog = catalog_with_options();
    let record = validate_selection_record(
        &selection(" alpha-big ", Some("high"), &[("service_tier", "priority")]),
        &catalog,
    )
    .expect("a supported selection");
    assert_eq!(record.provider, "Alpha");
    assert_eq!(record.model, "alpha-big");
    assert_eq!(
        record.effort.as_ref().map(|value| value.id.as_str()),
        Some("high")
    );
    assert_eq!(
        record.options.get("service_tier").map(String::as_str),
        Some("priority")
    );
    assert_eq!(
        record.identity.as_ref().map(|id| id.model.as_str()),
        Some("alpha-big")
    );
}

#[test]
fn deepseek_engine_wide_effort_round_trips_through_v2_validation_and_migration() {
    let catalog = deepseek_catalog();
    let migrated =
        migrate_legacy_selection("DeepSeek", "deepseek-reasoner", BotEffort::High, &catalog);
    assert_eq!(
        migrated.effort.as_ref().map(|value| value.id.as_str()),
        Some("high")
    );
    assert_eq!(migrated.legacy_original, None);

    // The engine-level effort offer is a real v2 effort for validation (no model-level option).
    let saved =
        validate_selection_record(&migrated, &catalog).expect("DeepSeek effort saved as v2");
    assert_eq!(
        saved.effort.as_ref().map(|value| value.id.as_str()),
        Some("high")
    );
    assert_eq!(saved.provider, "deepseek");

    // An unoffered value is refused with the engine's offered levels, never remapped.
    let mut bad = migrated.clone();
    bad.effort = Some(SelectionValue {
        id: "xhigh".into(),
        label: None,
    });
    let error = validate_selection_record(&bad, &catalog).expect_err("unoffered DeepSeek effort");
    assert_eq!(error.code(), "unsupported_option");
    let message = error.to_string();
    assert!(
        message.contains("does not offer effort 'xhigh'"),
        "{message}"
    );
    assert!(message.contains("off, low, medium, high, max"), "{message}");
}

#[test]
fn validation_refuses_an_unoffered_model_and_names_the_offered_models() {
    let catalog = catalog_with_options();
    let error = validate_selection_record(&selection("ghost-model", None, &[]), &catalog)
        .expect_err("an unoffered model");
    assert_eq!(error.code(), "unsupported_option");
    assert_eq!(error.status(), 422);
    let message = error.to_string();
    assert!(message.contains("ghost-model"), "{message}");
    assert!(message.contains("alpha-big, alpha-small"), "{message}");
}

#[test]
fn validation_refuses_an_unoffered_effort_or_option_with_the_offered_values() {
    let catalog = catalog_with_options();
    let effort = validate_selection_record(&selection("alpha-big", Some("max"), &[]), &catalog)
        .expect_err("an unoffered effort");
    assert_eq!(effort.code(), "unsupported_option");
    let message = effort.to_string();
    assert!(message.contains("does not offer effort 'max'"), "{message}");
    assert!(message.contains("low, high"), "{message}");

    let option = validate_selection_record(
        &selection("alpha-big", None, &[("service_tier", "ultra")]),
        &catalog,
    )
    .expect_err("an unoffered option value");
    assert_eq!(option.code(), "unsupported_option");
    let message = option.to_string();
    assert!(
        message.contains("does not offer ultra for service_tier"),
        "{message}"
    );
    assert!(message.contains("default, priority"), "{message}");

    let unknown = validate_selection_record(
        &selection("alpha-big", None, &[("temperature", "hot")]),
        &catalog,
    )
    .expect_err("an unknown option");
    assert_eq!(unknown.code(), "unsupported_option");
    let message = unknown.to_string();
    assert!(message.contains("has no temperature setting"), "{message}");
    assert!(message.contains("effort, service_tier"), "{message}");
}

#[test]
fn validation_requires_version_two_a_provider_and_clean_ids() {
    let catalog = catalog_with_options();
    let mut wrong_version = selection("alpha-big", None, &[]);
    wrong_version.version = 1;
    let error = validate_selection_record(&wrong_version, &catalog).expect_err("version");
    assert_eq!(error.code(), "invalid_input");
    assert!(error.to_string().contains("version must be 2"));

    let mut no_provider = selection("alpha-big", None, &[]);
    no_provider.provider = "  ".into();
    let error = validate_selection_record(&no_provider, &catalog).expect_err("provider");
    assert_eq!(error.code(), "invalid_input");

    let mut no_effort = selection("alpha-big", None, &[]);
    no_effort.effort = Some(SelectionValue {
        id: " ".into(),
        label: None,
    });
    let error = validate_selection_record(&no_effort, &catalog).expect_err("effort id");
    assert_eq!(error.code(), "invalid_input");

    let mut effort_in_options = selection("alpha-big", None, &[]);
    effort_in_options
        .options
        .insert("effort".into(), "high".into());
    let error =
        validate_selection_record(&effort_in_options, &catalog).expect_err("effort in options");
    assert_eq!(error.code(), "invalid_input");
}

#[test]
fn a_non_authoritative_catalog_does_not_claim_a_value_is_unsupported() {
    let stand_in: EngineModels = serde_json::from_value(json!({
        "engine": "alpha", "source": "none", "models": [], "error": null, "checked_at": ""
    }))
    .unwrap();
    let record = validate_selection_record(
        &selection("ghost-model", Some("high"), &[("service_tier", "priority")]),
        &stand_in,
    )
    .expect("no authoritative list to refuse against");
    assert_eq!(record.model, "ghost-model");
    assert_eq!(
        record.effort.as_ref().map(|value| value.id.as_str()),
        Some("high")
    );
}

#[test]
fn an_off_or_named_variant_effort_survives_beside_a_legacy_default_placeholder() {
    // Pi Off has no legacy label; the legacy field mirrors Default while the v2 record keeps Off.
    let pi = catalog(
        "pi",
        "p/m",
        &[("off", "Off"), ("minimal", "Minimal"), ("low", "Low")],
    );
    let pi_bot = bot("build", "Pi", "p/m", BotEffort::Default);
    let stored = stored_record("pi", "p/m", ("off", "Off"), "0.1.0");
    let resolved = resolve_bot_selection(&pi_bot, Some(&stored), Some(&pi));
    assert!(
        resolved.from_stored,
        "Off is kept from the record, not dropped"
    );
    assert_eq!(resolved.effort.as_deref(), Some("off"));
    assert!(!resolved.ambiguous);

    // OpenCode named variants have no legacy label either.
    let opencode = catalog("opencode", "m", &[("team-review", "Team Review")]);
    let variant = stored_record("opencode", "m", ("team-review", "Team Review"), "2.2.5");
    let resolved = resolve_bot_selection(
        &bot("build", "OpenCode", "m", BotEffort::Default),
        Some(&variant),
        Some(&opencode),
    );
    assert!(resolved.from_stored);
    assert_eq!(resolved.effort.as_deref(), Some("team-review"));
}

#[test]
fn a_legacy_default_edit_still_wins_for_a_six_label_record() {
    let engine = catalog("codex", "m", &[("low", "Low"), ("high", "High")]);
    let stored = stored_record("codex", "m", ("high", "High"), "0.166.0");
    let reset = bot("build", "Codex", "m", BotEffort::Default);
    let resolved = resolve_bot_selection(&reset, Some(&stored), Some(&engine));
    assert!(
        !resolved.from_stored,
        "resetting High to Default is a legacy edit"
    );
    assert_eq!(resolved.effort, None);
    assert!(!resolved.ambiguous);
}

#[test]
fn a_stored_effort_the_model_no_longer_offers_is_kept_visible_and_blocks_a_send() {
    let pi = catalog("pi", "p/m", &[("low", "Low")]);
    let stored = stored_record("pi", "p/m", ("off", "Off"), "0.1.0");
    let resolved = resolve_bot_selection(
        &bot("build", "Pi", "p/m", BotEffort::Default),
        Some(&stored),
        Some(&pi),
    );
    assert!(resolved.from_stored);
    assert!(resolved.ambiguous, "the stored Off is no longer offered");
    assert_eq!(resolved.effort, None, "an unoffered effort is never sent");
    assert_eq!(resolved.record.legacy_original.as_deref(), Some("Off"));
}

#[test]
fn legacy_mirror_maps_every_label_and_keeps_unmatched_originals() {
    let high = stored_record("codex", "m", ("high", "High"), "0.166.0");
    assert_eq!(legacy_effort_for(&high), BotEffort::High);
    let xhigh = stored_record("codex", "m", ("xhigh", "Extra High"), "0.166.0");
    assert_eq!(legacy_effort_for(&xhigh), BotEffort::ExtraHigh);
    let off = stored_record("pi", "m", ("off", "Off"), "0.1.0");
    assert_eq!(legacy_effort_for(&off), BotEffort::Default);
    let variant = stored_record("opencode", "m", ("team-review", "Team Review"), "2.2.5");
    assert_eq!(legacy_effort_for(&variant), BotEffort::Default);
    let mut original = stored_record("codex", "m", ("high", "High"), "0.166.0");
    original.legacy_original = Some("Extra high".into());
    assert_eq!(legacy_effort_for(&original), BotEffort::ExtraHigh);
}
#[test]
fn validation_refuses_a_client_supplied_legacy_original() {
    let catalog = catalog_with_options();
    let mut record = selection("alpha-big", Some("low"), &[]);
    record.legacy_original = Some("High".into());
    let error = validate_selection_record(&record, &catalog).expect_err("client legacy_original");
    assert_eq!(error.code(), "invalid_input");
    assert!(error.to_string().contains("legacy_original"));
}

#[test]
fn validation_rebuilds_identity_from_the_service() {
    let catalog = catalog_with_options();
    let mut record = selection("alpha-big", Some("high"), &[]);
    record.identity = Some(ModelSelectionIdentity {
        model: "spoofed".into(),
        runtime_version: Some("9.9.9".into()),
        host: Some("elsewhere".into()),
        profile: Some("other".into()),
        connection: Some("other".into()),
        backend: Some("other".into()),
        config_generation: 99,
    });
    let checked = validate_selection_record(&record, &catalog).expect("valid selection");
    let identity = checked.identity.expect("server identity");
    assert_eq!(identity.model, "alpha-big");
    assert_eq!(identity.runtime_version, None);
    assert_eq!(identity.host, None);
    assert_eq!(identity.profile, None);
    assert_eq!(identity.connection, None);
    assert_eq!(identity.backend, None);
    assert_eq!(identity.config_generation, 0);
}

#[test]
fn a_default_model_may_carry_controls_when_the_authoritative_list_verifies_them() {
    let catalog = catalog_with_options();
    let checked = validate_selection_record(
        &selection("default", Some("high"), &[("service_tier", "priority")]),
        &catalog,
    )
    .expect("default model + its own offered controls");
    assert_eq!(checked.model, "default");
    assert_eq!(
        checked.effort.as_ref().map(|value| value.id.as_str()),
        Some("high")
    );
    assert_eq!(
        checked.options.get("service_tier").map(String::as_str),
        Some("priority")
    );

    let unoffered = validate_selection_record(&selection("default", Some("max"), &[]), &catalog)
        .expect_err("default model does not offer max");
    assert_eq!(unoffered.code(), "unsupported_option");
    assert!(
        unoffered
            .to_string()
            .contains("does not offer effort 'max'")
    );
}

#[test]
fn a_default_model_cannot_carry_unverifiable_controls_without_an_authoritative_list() {
    let stand_in: EngineModels = serde_json::from_value(json!({
        "engine": "alpha", "source": "none", "models": [], "error": null, "checked_at": ""
    }))
    .unwrap();
    let error = validate_selection_record(&selection("default", Some("low"), &[]), &stand_in)
        .expect_err("cannot verify controls without a list");
    assert_eq!(error.code(), "unsupported_option");
    assert!(error.to_string().contains("Choose an explicit model"));
    // A default model with no controls still saves without a list.
    validate_selection_record(&selection("default", None, &[]), &stand_in).expect("plain default");
}
