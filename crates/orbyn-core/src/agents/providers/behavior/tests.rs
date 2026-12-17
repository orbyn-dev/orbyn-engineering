use super::*;

use orbyn_contracts::{
    AppliesTiming, BehaviorOption, EngineControlMatrixEntry, ReadbackSupport, SavedUnavailable,
    SelectionLayer,
};
use serde_json::json;

fn catalog() -> EngineModels {
    serde_json::from_value(json!({
        "engine": "codex",
        "source": "engine",
        "models": [
            {
                "id": "m1", "label": "M1", "description": null, "is_default": true, "custom": false,
                "options": [
                    {"id":"effort","label":"Effort","values":[
                        {"id":"off","label":"Off","default":false},
                        {"id":"low","label":"Low","default":false},
                        {"id":"high","label":"High","default":true}]},
                    {"id":"service_tier","label":"Service tier","values":[
                        {"id":"default","label":"Standard","default":true},
                        {"id":"priority","label":"Priority","default":false}]}
                ]
            },
            {
                "id": "m2", "label": "M2", "description": null, "is_default": false, "custom": false,
                "options": [
                    {"id":"effort","label":"Effort","values":[
                        {"id":"low","label":"Low","default":true},
                        {"id":"medium","label":"Medium","default":false}]}
                ]
            }
        ],
        "error": null,
        "checked_at": "2026-12-16T00:00:00Z"
    }))
    .unwrap()
}

fn capability(readback: ReadbackSupport) -> EngineControlMatrixEntry {
    serde_json::from_value(json!({
        "engine": "codex",
        "tested_version": "0.166.0",
        "reasoning": {
            "kind": "enumeration", "option_id": "effort", "label": "Effort",
            "values": [
                {"id":"off","label":"Off","default":false},
                {"id":"low","label":"Low","default":false},
                {"id":"high","label":"High","default":true}
            ],
            "default": "high"
        },
        "service_tier": {
            "kind": "enumeration", "option_id": "service_tier", "label": "Service tier",
            "values": [
                {"id":"default","label":"Standard","default":true},
                {"id":"priority","label":"Priority","default":false}
            ],
            "default": "default"
        },
        "readback": readback,
        "billing": "subscription",
        "missing": [],
        "unverified": false
    }))
    .unwrap()
}

fn target() -> Target {
    Target {
        requested_engine: "codex".into(),
        connection: None,
        effective: "codex".into(),
        family: "codex".into(),
        provider: "codex".into(),
    }
}

fn record(model: &str, effort: Option<&str>) -> SelectionRecord {
    SelectionRecord {
        version: 2,
        provider: "codex".into(),
        model: model.into(),
        effort: effort.map(|id| SelectionValue {
            id: id.into(),
            label: None,
        }),
        options: BTreeMap::new(),
        identity: None,
        legacy_original: None,
    }
}

fn with_options(model: &str, effort: Option<&str>, options: &[(&str, &str)]) -> SelectionRecord {
    let mut record = record(model, effort);
    record.options = options
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    record
}

fn option<'a>(rows: &'a [BehaviorOption], id: &str) -> &'a BehaviorOption {
    rows.iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("no option {id}"))
}

#[test]
fn precedence_chain_picks_the_highest_layer_and_reports_every_layer() {
    let catalog = catalog();
    let account = record("m1", Some("low"));
    let role = record("m2", Some("medium"));
    let pinned = record("m2", Some("low"));
    let resolved = resolve_layers(
        &target(),
        &catalog,
        Some(&account),
        Some(&role),
        None,
        Some(&pinned),
        false,
        false,
        ReadbackSupport::Confirmed,
    );
    assert_eq!(resolved.layer, SelectionLayer::PinnedAssignment);
    assert_eq!(resolved.selected.model, "m2");
    assert_eq!(
        resolved.selected.effort.as_ref().map(|e| e.id.as_str()),
        Some("low")
    );
    assert_eq!(resolved.applies, AppliesTiming::Now);
    let applied: Vec<SelectionLayer> = resolved
        .layers
        .iter()
        .filter(|layer| layer.applied)
        .map(|layer| layer.layer)
        .collect();
    assert_eq!(applied, vec![SelectionLayer::PinnedAssignment]);
    assert!(
        resolved
            .layers
            .iter()
            .any(|layer| layer.layer == SelectionLayer::TurnOverride && !layer.applied)
    );
    assert!(
        resolved
            .layers
            .iter()
            .any(|layer| layer.layer == SelectionLayer::ProjectRole && !layer.applied)
    );
    assert!(
        resolved
            .layers
            .iter()
            .any(|layer| layer.layer == SelectionLayer::AccountDefault && !layer.applied)
    );

    let turn = record("m1", Some("off"));
    let resolved = resolve_layers(
        &target(),
        &catalog,
        Some(&account),
        Some(&role),
        Some(&turn),
        Some(&pinned),
        true,
        false,
        ReadbackSupport::Confirmed,
    );
    assert_eq!(resolved.layer, SelectionLayer::TurnOverride);
    assert_eq!(resolved.selected.model, "m1");
    assert_eq!(
        resolved.selected.effort.as_ref().map(|e| e.id.as_str()),
        Some("off")
    );
    assert_eq!(
        resolved.applies,
        AppliesTiming::NextTurn,
        "a running turn takes the override next"
    );

    // A role default for another provider is skipped, not applied.
    let mut foreign = record("m2", Some("low"));
    foreign.provider = "claude".into();
    let resolved = resolve_layers(
        &target(),
        &catalog,
        Some(&account),
        Some(&foreign),
        None,
        None,
        false,
        false,
        ReadbackSupport::Confirmed,
    );
    assert_eq!(resolved.layer, SelectionLayer::AccountDefault);
    let role_layer = resolved
        .layers
        .iter()
        .find(|layer| layer.layer == SelectionLayer::ProjectRole)
        .unwrap();
    assert!(!role_layer.applied);
    assert!(
        role_layer
            .note
            .as_deref()
            .unwrap()
            .contains("another provider")
    );

    // With no explicit layer, the harness default applies.
    let resolved = resolve_layers(
        &target(),
        &catalog,
        None,
        None,
        None,
        None,
        false,
        false,
        ReadbackSupport::Confirmed,
    );
    assert_eq!(resolved.layer, SelectionLayer::HarnessDefault);
    assert_eq!(resolved.selected.model, "m1");
    assert_eq!(
        resolved.selected.effort.as_ref().map(|e| e.id.as_str()),
        Some("high")
    );
    assert_eq!(resolved.applies, AppliesTiming::NextTurn);
}

#[test]
fn a_model_switch_invalidates_lower_effort_and_explicit_off_is_distinct_from_default() {
    let catalog = catalog();
    let account = record("m1", Some("high"));
    let switched = record("m2", None);
    let resolved = resolve_layers(
        &target(),
        &catalog,
        Some(&account),
        None,
        Some(&switched),
        None,
        false,
        false,
        ReadbackSupport::Confirmed,
    );
    assert_eq!(resolved.selected.model, "m2");
    assert_eq!(
        resolved.selected.effort, None,
        "a model switch never inherits the old effort"
    );
    assert_eq!(
        resolved.requested.effort, None,
        "Default is an absent effort"
    );
    assert_eq!(
        resolved.sent.effort, None,
        "the engine does not keep a turn's overrides here"
    );
    // An engine that keeps overrides fills its own default instead of the old effort.
    let kept = resolve_layers(
        &target(),
        &catalog,
        Some(&account),
        None,
        Some(&switched),
        None,
        false,
        true,
        ReadbackSupport::Confirmed,
    );
    assert_eq!(kept.requested.effort, None);
    assert_eq!(
        kept.sent.effort.as_deref(),
        Some("low"),
        "m2's own default, not m1's high"
    );
    // Explicit Off stays explicit; Default stays absent.
    let off = resolve_layers(
        &target(),
        &catalog,
        Some(&account),
        None,
        Some(&record("m1", Some("off"))),
        None,
        false,
        false,
        ReadbackSupport::Confirmed,
    );
    assert_eq!(
        off.selected.effort.as_ref().map(|e| e.id.as_str()),
        Some("off")
    );
    assert_eq!(off.requested.effort.as_deref(), Some("off"));
    let default = resolve_layers(
        &target(),
        &catalog,
        Some(&record("m1", None)),
        None,
        None,
        None,
        false,
        false,
        ReadbackSupport::Confirmed,
    );
    assert_eq!(default.selected.effort, None);
    assert_eq!(default.requested.effort, None);
}

#[test]
fn an_unavailable_saved_choice_is_preserved_and_replacement_requested_without_fallback() {
    let catalog = catalog();
    let account = record("gone-model", Some("high"));
    let resolved = resolve_layers(
        &target(),
        &catalog,
        Some(&account),
        None,
        None,
        None,
        false,
        false,
        ReadbackSupport::Confirmed,
    );
    assert_eq!(
        resolved.layer,
        SelectionLayer::AccountDefault,
        "no silent fall through to the harness default"
    );
    assert_eq!(resolved.selected.model, "gone-model");
    assert!(resolved.replacement_required);
    assert_eq!(
        resolved.unavailable,
        vec![SavedUnavailable {
            option: "model".into(),
            value: "gone-model".into(),
        }]
    );
    assert!(
        !resolved
            .layers
            .iter()
            .any(|layer| layer.layer == SelectionLayer::HarnessDefault && layer.applied)
    );
    assert!(
        resolved
            .notes
            .iter()
            .any(|note| note.contains("replacement"))
    );

    // A saved effort the model no longer offers is preserved the same way.
    let account = record("m1", Some("ultra"));
    let resolved = resolve_layers(
        &target(),
        &catalog,
        Some(&account),
        None,
        None,
        None,
        false,
        false,
        ReadbackSupport::Confirmed,
    );
    assert_eq!(
        resolved.selected.effort.as_ref().map(|e| e.id.as_str()),
        Some("ultra")
    );
    assert!(resolved.replacement_required);
    assert_eq!(
        resolved.unavailable,
        vec![SavedUnavailable {
            option: "effort".into(),
            value: "ultra".into(),
        }]
    );

    // A non-authoritative list never claims a saved choice is unavailable.
    let mut stand_in = catalog.clone();
    stand_in.fallback = true;
    let resolved = resolve_layers(
        &target(),
        &stand_in,
        Some(&record("gone-model", Some("high"))),
        None,
        None,
        None,
        false,
        false,
        ReadbackSupport::Confirmed,
    );
    assert!(!resolved.replacement_required);
    assert!(resolved.unavailable.is_empty());
}

#[test]
fn options_report_requested_sent_confirmed_and_invalid_saved_from_the_last_turn() {
    let catalog = catalog();
    let account = with_options("m1", Some("high"), &[("service_tier", "priority")]);
    let last = ModelSelection {
        model: Some("m1".into()),
        effort: Some("high".into()),
        options: [("service_tier".to_owned(), "priority".to_owned())]
            .into_iter()
            .collect(),
    };
    let rows = build_options(
        &catalog,
        &capability(ReadbackSupport::Confirmed),
        Some(&account),
        Some(&last),
        &[],
        Some("m1"),
    );
    let model = option(&rows, "model");
    assert_eq!(model.requested.as_deref(), Some("m1"));
    assert_eq!(model.offered, vec!["m1".to_owned(), "m2".to_owned()]);
    assert_eq!(model.default.as_deref(), Some("m1"));
    assert_eq!(
        model.sent,
        Some(json!({ "option_id": "model", "value": "m1" }))
    );
    assert_eq!(model.confirmed.as_deref(), Some("m1"));
    assert_eq!(model.readback, ReadbackSupport::Confirmed);
    assert_eq!(model.applies, AppliesTiming::NextTurn);
    let effort = option(&rows, "effort");
    assert_eq!(effort.requested.as_deref(), Some("high"));
    assert_eq!(
        effort.sent,
        Some(json!({ "option_id": "effort", "value": "high" }))
    );
    assert_eq!(effort.confirmed.as_deref(), Some("high"));
    assert_eq!(
        effort.offered,
        vec!["off".to_owned(), "low".to_owned(), "high".to_owned()]
    );
    assert_eq!(effort.default.as_deref(), Some("high"));
    let tier = option(&rows, "service_tier");
    assert_eq!(tier.requested.as_deref(), Some("priority"));
    assert_eq!(
        tier.sent,
        Some(json!({ "option_id": "service_tier", "value": "priority" }))
    );
    assert_eq!(tier.confirmed.as_deref(), Some("priority"));

    // Before any turn ran there is nothing sent or confirmed.
    let rows = build_options(
        &catalog,
        &capability(ReadbackSupport::Confirmed),
        Some(&account),
        None,
        &[],
        Some("m1"),
    );
    assert!(option(&rows, "model").sent.is_none());
    assert!(option(&rows, "model").confirmed.is_none());
    assert!(option(&rows, "effort").sent.is_none());
    assert!(option(&rows, "effort").confirmed.is_none());

    // An engine that cannot report says unconfirmed; an invalid saved value stays visible.
    let rows = build_options(
        &catalog,
        &capability(ReadbackSupport::Unconfirmed),
        Some(&account),
        Some(&ModelSelection {
            model: Some("m1".into()),
            effort: None,
            options: BTreeMap::new(),
        }),
        &[SavedUnavailable {
            option: "effort".into(),
            value: "ultra".into(),
        }],
        Some("m1"),
    );
    let effort = option(&rows, "effort");
    assert_eq!(effort.sent, Some(json!("default")));
    assert_eq!(effort.confirmed.as_deref(), Some("unconfirmed"));
    assert_eq!(effort.invalid_saved.as_deref(), Some("ultra"));
    let rows = build_options(
        &catalog,
        &capability(ReadbackSupport::Unconfirmed),
        None,
        None,
        &[SavedUnavailable {
            option: "model".into(),
            value: "gone".into(),
        }],
        None,
    );
    assert_eq!(
        option(&rows, "model").invalid_saved.as_deref(),
        Some("gone")
    );
}

#[test]
fn the_generation_token_follows_the_saved_record() {
    assert_eq!(record_generation(None), "none");
    let first = record_generation(Some(&record("m1", Some("high"))));
    let same = record_generation(Some(&record("m1", Some("high"))));
    let changed = record_generation(Some(&record("m2", Some("high"))));
    assert!(first.starts_with("sha256:"));
    assert_eq!(first, same);
    assert_ne!(first, changed);
}
