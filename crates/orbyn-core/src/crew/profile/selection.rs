//! Migrates the legacy six-label Crew effort selection into the versioned selection record.
//! A legacy label is migrated only when the exact provider and model advertise one unique
//! effort value for it. Otherwise the original label is retained, never remapped.

use orbyn_contracts::{
    BotEffort, EngineModels, ModelInfo, ModelOption, ModelSelectionIdentity,
    SELECTION_RECORD_VERSION, SelectionRecord, SelectionValue,
};

/// The legacy six-label display value for a Crew effort.
pub fn legacy_label(effort: BotEffort) -> &'static str {
    match effort {
        BotEffort::Default => "Default",
        BotEffort::Low => "Low",
        BotEffort::Medium => "Medium",
        BotEffort::High => "High",
        BotEffort::ExtraHigh => "Extra high",
        BotEffort::Max => "Max",
    }
}

/// Unambiguous legacy provider labels (and ids) for an engine.
fn provider_matches(provider: &str, engine: &str) -> bool {
    let provider = provider.trim().to_ascii_lowercase();
    let engine = engine.trim().to_ascii_lowercase();
    if provider == engine {
        return true;
    }
    matches!(
        (provider.as_str(), engine.as_str()),
        ("claude sdk", "claude")
            | ("deepseek harness", "deepseek")
            | ("dsh", "deepseek")
            | ("agy", "antigravity")
            | ("gemini cli", "gemini")
    )
}

fn is_default_sentinel(model: &str) -> bool {
    matches!(
        model.trim().to_ascii_lowercase().as_str(),
        "" | "default" | "antigravity-default"
    )
}

/// Whether an option is a reasoning/effort control rather than a mode, tier or other option.
fn is_effort_option(option: &ModelOption) -> bool {
    let id = option.id.to_ascii_lowercase();
    let label = option.label.to_ascii_lowercase();
    id == "effort"
        || id.contains("effort")
        || id.contains("thinking")
        || id.contains("thought")
        || id.contains("reasoning")
        || label.contains("effort")
        || label.contains("thinking")
        || label.contains("thought")
        || label.contains("reasoning")
}

/// The legacy display label an advertised option id corresponds to, if any. Off and Minimal
/// have no legacy label and map to nothing; they are never invented from Default.
fn legacy_of_option_id(id: &str) -> Option<&'static str> {
    match id.trim().to_ascii_lowercase().as_str() {
        "low" => Some("Low"),
        "medium" => Some("Medium"),
        "high" => Some("High"),
        "xhigh" | "extra_high" | "extra high" | "extra-high" => Some("Extra high"),
        "max" => Some("Max"),
        _ => None,
    }
}

/// The unique exact-model effort match for a legacy label, or `None` when there is none or
/// more than one.
fn unique_effort_value(
    model: Option<&ModelInfo>,
    catalog: &EngineModels,
    legacy: &str,
) -> Option<SelectionValue> {
    let mut seen: Vec<&str> = Vec::new();
    let mut matches: Vec<SelectionValue> = Vec::new();
    let options = model
        .into_iter()
        .flat_map(|model| model.options.iter())
        .chain(catalog.options.iter())
        .filter(|option| is_effort_option(option));
    for option in options {
        for value in &option.values {
            if seen.contains(&value.id.as_str()) {
                continue;
            }
            seen.push(value.id.as_str());
            if legacy_of_option_id(&value.id) == Some(legacy) {
                matches.push(SelectionValue {
                    id: value.id.clone(),
                    label: Some(value.label.clone()),
                });
            }
        }
    }
    (matches.len() == 1).then(|| matches.remove(0))
}

/// Migrate one legacy Crew selection to the versioned record. `Default` removes an explicit
/// effort (the engine default applies). Any other label migrates only when the exact provider
/// and model advertise exactly one effort value for it; otherwise `legacy_original` keeps the
/// label and `effort` stays empty so the person replaces it before a run.
pub fn migrate_legacy_selection(
    provider: &str,
    model: &str,
    effort: BotEffort,
    catalog: &EngineModels,
) -> SelectionRecord {
    let exact_provider = provider_matches(provider, &catalog.engine);
    let model_id = model.trim();
    let exact_model = exact_provider
        .then(|| {
            (!is_default_sentinel(model_id))
                .then(|| {
                    catalog
                        .models
                        .iter()
                        .find(|candidate| candidate.id == model_id)
                })
                .flatten()
        })
        .flatten();
    let mut legacy_original = None;
    let migrated = if effort == BotEffort::Default {
        None
    } else {
        let label = legacy_label(effort);
        match unique_effort_value(exact_model, catalog, label) {
            Some(value) => Some(value),
            None => {
                legacy_original = Some(label.to_owned());
                None
            }
        }
    };
    SelectionRecord {
        version: SELECTION_RECORD_VERSION,
        provider: if exact_provider {
            catalog.engine.clone()
        } else {
            provider.trim().to_owned()
        },
        model: model_id.to_owned(),
        effort: migrated,
        options: Default::default(),
        identity: Some(ModelSelectionIdentity {
            model: model_id.to_owned(),
            runtime_version: None,
            host: None,
            profile: None,
            connection: None,
            backend: None,
            config_generation: 0,
        }),
        legacy_original,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

    #[test]
    fn a_unique_exact_model_match_migrates_to_the_engine_id() {
        let codex = catalog(
            "codex",
            "gpt-5.3-codex",
            &[
                ("low", "Low"),
                ("medium", "Medium"),
                ("high", "High"),
                ("xhigh", "Extra High"),
                ("max", "Max"),
            ],
        );
        let record =
            migrate_legacy_selection("Codex", "gpt-5.3-codex", BotEffort::ExtraHigh, &codex);
        assert_eq!(record.version, SELECTION_RECORD_VERSION);
        assert_eq!(record.provider, "codex");
        assert_eq!(record.model, "gpt-5.3-codex");
        assert_eq!(
            record.effort,
            Some(SelectionValue {
                id: "xhigh".into(),
                label: Some("Extra High".into())
            })
        );
        assert_eq!(record.legacy_original, None);
        assert_eq!(record.identity.unwrap().model, "gpt-5.3-codex");
    }

    #[test]
    fn the_migrated_value_keeps_the_opaque_id_the_model_advertised() {
        let engine = catalog(
            "codex",
            "m",
            &[("extra_high", "Extra high"), ("max", "Max")],
        );
        let record = migrate_legacy_selection("codex", "m", BotEffort::ExtraHigh, &engine);
        assert_eq!(record.effort.unwrap().id, "extra_high");
        assert_eq!(record.legacy_original, None);
    }

    #[test]
    fn an_unmatched_label_is_retained_and_never_remapped() {
        // DeepSeek offers max but the legacy label was Extra high: no xhigh -> max substitution.
        let deepseek = catalog(
            "deepseek",
            "deepseek-reasoner",
            &[
                ("off", "Off"),
                ("low", "Low"),
                ("medium", "Medium"),
                ("high", "High"),
                ("max", "Max"),
            ],
        );
        let record = migrate_legacy_selection(
            "DeepSeek",
            "deepseek-reasoner",
            BotEffort::ExtraHigh,
            &deepseek,
        );
        assert_eq!(record.effort, None);
        assert_eq!(record.legacy_original.as_deref(), Some("Extra high"));

        // A model the catalog does not list, or a provider mismatch, is not matched either.
        let unknown =
            migrate_legacy_selection("Codex", "unknown-model", BotEffort::High, &deepseek);
        assert_eq!(unknown.effort, None);
        assert_eq!(unknown.legacy_original.as_deref(), Some("High"));
        let other_provider =
            migrate_legacy_selection("Claude SDK", "deepseek-reasoner", BotEffort::Low, &deepseek);
        assert_eq!(other_provider.effort, None);
        assert_eq!(other_provider.legacy_original.as_deref(), Some("Low"));

        // Default model sentinel is not an exact model match.
        let default_model =
            migrate_legacy_selection("Codex", "default", BotEffort::High, &deepseek);
        assert_eq!(default_model.effort, None);
        assert_eq!(default_model.legacy_original.as_deref(), Some("High"));
    }

    #[test]
    fn two_matching_values_are_ambiguous_and_keep_the_original() {
        let engine = catalog(
            "codex",
            "m",
            &[("xhigh", "Extra High"), ("extra_high", "Extra high")],
        );
        let record = migrate_legacy_selection("codex", "m", BotEffort::ExtraHigh, &engine);
        assert_eq!(record.effort, None);
        assert_eq!(record.legacy_original.as_deref(), Some("Extra high"));
    }

    #[test]
    fn default_migrates_to_no_explicit_effort_even_without_a_model_match() {
        let empty = serde_json::from_value::<EngineModels>(json!({
            "engine": "codex", "source": "none", "models": [], "error": null, "checked_at": ""
        }))
        .unwrap();
        let record = migrate_legacy_selection("Codex", "default", BotEffort::Default, &empty);
        assert_eq!(record.version, SELECTION_RECORD_VERSION);
        assert_eq!(record.effort, None);
        assert_eq!(record.legacy_original, None);
    }

    #[test]
    fn off_and_minimal_are_never_invented_from_a_legacy_label() {
        let pi = catalog(
            "pi",
            "p/m",
            &[("off", "Off"), ("minimal", "Minimal"), ("low", "Low")],
        );
        // Legacy Low matches the advertised low; Default does not become Off.
        let low = migrate_legacy_selection("Pi", "p/m", BotEffort::Low, &pi);
        assert_eq!(low.effort.unwrap().id, "low");
        let default = migrate_legacy_selection("Pi", "p/m", BotEffort::Default, &pi);
        assert_eq!(default.effort, None);
        assert_eq!(default.legacy_original, None);
        // Medium has no advertised value here, so it stays an ambiguous original.
        let medium = migrate_legacy_selection("Pi", "p/m", BotEffort::Medium, &pi);
        assert_eq!(medium.effort, None);
        assert_eq!(medium.legacy_original.as_deref(), Some("Medium"));
    }
}
