//! Pure resolution and readback: the precedence chain, a saved choice no longer offered, and
//! the requested/sent/confirmed rows built from the last actual turn. Kept apart from the
//! service so the chain can be tested against synthetic catalogs.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{
    AppliesTiming, BehaviorOption, EngineControlMatrixEntry, EngineModels, ModelOption,
    ModelSelection, ReadbackSupport, ReasoningControlKind, SavedUnavailable, SelectionLayer,
    SelectionLayerState, SelectionRecord, SelectionResolution, SelectionValue,
};
use serde_json::{Value, json};

use super::{
    EFFORT, SERVICE_TIER, Target, default_model, find_option, has_any, identity, is_authoritative,
    picked, record_to_selection,
};
use crate::agents::providers::defaults;

fn default_harness(catalog: &EngineModels, target: &Target) -> SelectionRecord {
    let model = default_model(catalog).unwrap_or_default();
    let effort = find_option(
        catalog,
        (!model.is_empty()).then_some(model.as_str()),
        EFFORT,
    )
    .or_else(|| catalog.options.iter().find(|option| option.id == EFFORT))
    .and_then(|option| {
        option
            .values
            .iter()
            .find(|value| value.default)
            .map(|value| SelectionValue {
                id: value.id.clone(),
                label: Some(value.label.clone()),
            })
    });
    SelectionRecord {
        version: orbyn_contracts::SELECTION_RECORD_VERSION,
        provider: target.provider.clone(),
        model: model.clone(),
        effort,
        options: BTreeMap::new(),
        identity: Some(identity(target, &model)),
        legacy_original: None,
    }
}

fn normalize_selected(
    mut record: SelectionRecord,
    target: &Target,
    harness: &SelectionRecord,
) -> SelectionRecord {
    let empty = !has_any(&record);
    if empty {
        record = harness.clone();
    }
    record.model = record.model.trim().to_owned();
    if record.provider.trim().is_empty() {
        record.provider = target.provider.clone();
    }
    if record.identity.is_none() {
        record.identity = Some(identity(target, &record.model));
    }
    record
}

/// One saved choice the engine no longer offers. An authoritative list is required to claim
/// anything is unavailable; a stand-in or failed list never marks a choice unavailable.
fn unavailable_for(catalog: &EngineModels, record: &SelectionRecord) -> Vec<SavedUnavailable> {
    let mut unavailable = Vec::new();
    if !is_authoritative(catalog) {
        return unavailable;
    }
    let selection = record_to_selection(record);
    let model = match picked::explicit_model(selection.model.as_deref()) {
        Some(id) => catalog.models.iter().find(|model| model.id == id),
        None => catalog
            .models
            .iter()
            .find(|model| model.is_default)
            .or_else(|| catalog.models.first()),
    };
    if let Some(id) = picked::explicit_model(selection.model.as_deref())
        && model.is_none()
    {
        unavailable.push(SavedUnavailable {
            option: "model".to_owned(),
            value: id.to_owned(),
        });
        return unavailable;
    }
    let find = |id: &str| {
        model
            .into_iter()
            .flat_map(|model| &model.options)
            .chain(&catalog.options)
            .find(|option| option.id == id)
    };
    if let Some(effort) = selection.effort.as_deref() {
        let offered =
            find(EFFORT).is_some_and(|option| option.values.iter().any(|value| value.id == effort));
        if !offered {
            unavailable.push(SavedUnavailable {
                option: EFFORT.to_owned(),
                value: effort.to_owned(),
            });
        }
    }
    for (id, value) in &selection.options {
        let offered =
            find(id).is_some_and(|option| option.values.iter().any(|known| known.id == *value));
        if !offered {
            unavailable.push(SavedUnavailable {
                option: id.clone(),
                value: value.clone(),
            });
        }
    }
    unavailable
}

/// Resolves the precedence chain. It is pure so the chain and its readback are testable
/// against synthetic catalogs: an explicit layer supplies its own model, effort and options;
/// a higher layer replaces all of them, so a model switch never inherits a lower effort.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_layers(
    target: &Target,
    catalog: &EngineModels,
    account_default: Option<&SelectionRecord>,
    role_default: Option<&SelectionRecord>,
    turn_override: Option<&SelectionRecord>,
    pinned: Option<&SelectionRecord>,
    running: bool,
    keeps_overrides: bool,
    readback: ReadbackSupport,
) -> SelectionResolution {
    let harness = default_harness(catalog, target);
    let candidates: [(SelectionLayer, Option<&SelectionRecord>, &str); 4] = [
        (SelectionLayer::TurnOverride, turn_override, "turn override"),
        (
            SelectionLayer::PinnedAssignment,
            pinned,
            "pinned assignment",
        ),
        (
            SelectionLayer::ProjectRole,
            role_default,
            "project role default",
        ),
        (
            SelectionLayer::AccountDefault,
            account_default,
            "account default",
        ),
    ];
    let mut layers = Vec::with_capacity(5);
    let mut chosen: Option<(SelectionLayer, SelectionRecord)> = None;
    for (layer, record, label) in candidates {
        let mut note = None;
        let mut applied = false;
        let selection = match record {
            None => {
                note = Some(format!("no {label} is set"));
                None
            }
            Some(record) if !has_any(record) => {
                note = Some(format!("the {label} sets nothing"));
                None
            }
            Some(record)
                if !defaults::provider_matches(record, &target.effective, &target.family) =>
            {
                note = Some(format!("the {label} names another provider"));
                Some(record.clone())
            }
            Some(record) => {
                if chosen.is_none() {
                    chosen = Some((layer, record.clone()));
                    applied = true;
                } else {
                    note = Some(format!("a higher layer takes precedence over the {label}"));
                }
                Some(record.clone())
            }
        };
        layers.push(SelectionLayerState {
            layer,
            selection,
            applied,
            note,
        });
    }
    let harness_applied = chosen.is_none();
    layers.push(SelectionLayerState {
        layer: SelectionLayer::HarnessDefault,
        selection: Some(harness.clone()),
        applied: harness_applied,
        note: (!harness_applied)
            .then(|| "a higher layer takes precedence over the harness default".to_owned()),
    });
    let (layer, selected_raw) =
        chosen.unwrap_or_else(|| (SelectionLayer::HarnessDefault, harness.clone()));
    let selected = normalize_selected(selected_raw, target, &harness);
    let requested = record_to_selection(&selected);
    let sent = if keeps_overrides {
        picked::with_defaults(catalog, &requested)
    } else {
        requested.clone()
    };
    let unavailable = unavailable_for(catalog, &selected);
    let applies = match layer {
        SelectionLayer::TurnOverride | SelectionLayer::PinnedAssignment => {
            if running {
                AppliesTiming::NextTurn
            } else {
                AppliesTiming::Now
            }
        }
        _ => AppliesTiming::NextTurn,
    };
    let mut notes = Vec::new();
    for bad in &unavailable {
        notes.push(format!(
            "The saved {} `{}` is not offered; choose a replacement before sending.",
            bad.option, bad.value
        ));
    }
    SelectionResolution {
        provider: target.provider.clone(),
        account: target.connection.clone(),
        layer,
        selected,
        requested,
        sent,
        confirmed: None,
        readback,
        applies,
        replacement_required: !unavailable.is_empty(),
        unavailable,
        layers,
        notes,
    }
}

fn sent_for(last: Option<&ModelSelection>, option_id: &str, reasoning: bool) -> Option<Value> {
    let last = last?;
    let value = if option_id == "model" {
        last.model
            .as_ref()
            .map(|value| json!({ "option_id": "model", "value": value }))
            .unwrap_or_else(|| json!("default"))
    } else if reasoning && let Some(effort) = &last.effort {
        json!({ "option_id": "effort", "value": effort })
    } else if let Some(value) = last.options.get(option_id) {
        json!({ "option_id": option_id, "value": value })
    } else {
        json!("default")
    };
    Some(value)
}

fn confirmed_for(
    last: Option<&ModelSelection>,
    readback: ReadbackSupport,
    sent: &Option<Value>,
) -> Option<String> {
    last?;
    match readback {
        ReadbackSupport::None => None,
        ReadbackSupport::Unconfirmed => Some("unconfirmed".to_owned()),
        ReadbackSupport::Confirmed => Some(match sent {
            Some(Value::String(text)) => text.clone(),
            Some(value) => value
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or("default")
                .to_owned(),
            None => "default".to_owned(),
        }),
    }
}

/// One behavior row for a control: requested account default, offered values, default, the
/// last turn's sent and confirmed values, readback support and any invalid saved value.
pub(super) fn build_options(
    catalog: &EngineModels,
    capability: &EngineControlMatrixEntry,
    account_default: Option<&SelectionRecord>,
    last: Option<&ModelSelection>,
    unavailable: &[SavedUnavailable],
    effective_model: Option<&str>,
) -> Vec<BehaviorOption> {
    let readback = capability.readback;
    let applies = AppliesTiming::NextTurn;
    let invalid = |option: &str| -> Option<String> {
        unavailable
            .iter()
            .find(|bad| bad.option == option || (option == EFFORT && bad.option == EFFORT))
            .map(|bad| bad.value.clone())
    };
    let mut rows = Vec::new();
    let saved_model = account_default
        .map(|record| record.model.trim())
        .filter(|model| !model.is_empty())
        .map(str::to_owned);
    let model_sent = sent_for(last, "model", false);
    rows.push(BehaviorOption {
        id: "model".to_owned(),
        label: "Model".to_owned(),
        requested: saved_model,
        offered: catalog
            .models
            .iter()
            .map(|model| model.id.clone())
            .collect(),
        default: default_model(catalog),
        confirmed: confirmed_for(last, readback, &model_sent),
        sent: model_sent,
        readback,
        applies,
        invalid_saved: invalid("model"),
    });
    let reasoning = &capability.reasoning;
    if reasoning.kind != ReasoningControlKind::None {
        let option_id = reasoning
            .option_id
            .clone()
            .unwrap_or_else(|| EFFORT.to_owned());
        let catalog_option = find_option(catalog, effective_model, &option_id)
            .or_else(|| find_option(catalog, effective_model, EFFORT));
        let mut offered: Vec<String> = reasoning
            .values
            .iter()
            .map(|value| value.id.clone())
            .collect();
        if offered.is_empty()
            && let Some(option) = catalog_option
        {
            offered = option.values.iter().map(|value| value.id.clone()).collect();
        }
        let default = reasoning.default.clone().or_else(|| {
            catalog_option.and_then(|option| {
                option
                    .values
                    .iter()
                    .find(|value| value.default)
                    .map(|value| value.id.clone())
            })
        });
        let sent = sent_for(last, &option_id, true);
        let requested = account_default.and_then(|record| {
            record
                .effort
                .as_ref()
                .map(|effort| effort.id.clone())
                .filter(|id| !id.is_empty())
        });
        rows.push(BehaviorOption {
            id: option_id.clone(),
            label: if reasoning.label.trim().is_empty() {
                "Reasoning".to_owned()
            } else {
                reasoning.label.clone()
            },
            requested,
            offered,
            default,
            confirmed: confirmed_for(last, readback, &sent),
            sent,
            readback,
            applies,
            invalid_saved: invalid(EFFORT).or_else(|| invalid(&option_id)),
        });
    }
    let mut covered: BTreeSet<String> = ["model".to_owned(), EFFORT.to_owned()]
        .into_iter()
        .collect();
    if let Some(option_id) = capability.reasoning.option_id.clone() {
        covered.insert(option_id);
    }
    if let Some(tier) = &capability.service_tier {
        let option_id = tier
            .option_id
            .clone()
            .unwrap_or_else(|| SERVICE_TIER.to_owned());
        let catalog_option = find_option(catalog, effective_model, &option_id);
        let mut offered: Vec<String> = tier.values.iter().map(|value| value.id.clone()).collect();
        if offered.is_empty()
            && let Some(option) = catalog_option
        {
            offered = option.values.iter().map(|value| value.id.clone()).collect();
        }
        let default = tier.default.clone().or_else(|| {
            catalog_option.and_then(|option| {
                option
                    .values
                    .iter()
                    .find(|value| value.default)
                    .map(|value| value.id.clone())
            })
        });
        let sent = sent_for(last, &option_id, false);
        rows.push(BehaviorOption {
            id: option_id.clone(),
            label: if tier.label.trim().is_empty() {
                "Service tier".to_owned()
            } else {
                tier.label.clone()
            },
            requested: account_default.and_then(|record| record.options.get(&option_id).cloned()),
            offered,
            default,
            confirmed: confirmed_for(last, readback, &sent),
            sent,
            readback,
            applies,
            invalid_saved: invalid(&option_id),
        });
        covered.insert(option_id);
    }
    let mut candidates: Vec<&ModelOption> = Vec::new();
    if let Some(model) =
        effective_model.and_then(|id| catalog.models.iter().find(|model| model.id == id))
    {
        candidates.extend(model.options.iter());
    }
    candidates.extend(catalog.options.iter());
    let mut seen = BTreeSet::new();
    for option in candidates {
        if covered.contains(&option.id) || !seen.insert(option.id.clone()) {
            continue;
        }
        let sent = sent_for(last, &option.id, false);
        rows.push(BehaviorOption {
            id: option.id.clone(),
            label: option.label.clone(),
            requested: account_default.and_then(|record| record.options.get(&option.id).cloned()),
            offered: option.values.iter().map(|value| value.id.clone()).collect(),
            default: option
                .values
                .iter()
                .find(|value| value.default)
                .map(|value| value.id.clone()),
            confirmed: confirmed_for(last, readback, &sent),
            sent,
            readback,
            applies,
            invalid_saved: invalid(&option.id),
        });
    }
    rows
}
