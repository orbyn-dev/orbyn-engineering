use orbyn_contracts::{BotEffort, EngineModels, ModelOption};

use crate::agents::selection::{EFFORT, explicit_model, is_default_model_sentinel};
use crate::store::Store;

/// Returns true when `catalog` is a non-fallback, error-free model list reported directly by
/// the engine (`source == "engine"`).
pub(super) fn is_authoritative_catalog(catalog: &EngineModels) -> bool {
    catalog.source == "engine"
        && !catalog.fallback
        && catalog.error.is_none()
        && !catalog.models.is_empty()
}

/// Maps a [`BotEffort`] to the engine wire override string, omitting overrides for `Default`.
pub(crate) fn bot_effort_wire(effort: BotEffort) -> Option<&'static str> {
    match effort {
        BotEffort::Default => None,
        BotEffort::Low => Some("low"),
        BotEffort::Medium => Some("medium"),
        BotEffort::High => Some("high"),
        BotEffort::ExtraHigh => Some("xhigh"),
        BotEffort::Max => Some("max"),
    }
}

/// Parses an engine effort wire value (or accepted alias) into a [`BotEffort`].
pub(super) fn bot_effort_from_wire(id: &str) -> Option<BotEffort> {
    match id.trim().to_ascii_lowercase().as_str() {
        "" | "default" => Some(BotEffort::Default),
        "low" => Some(BotEffort::Low),
        "medium" => Some(BotEffort::Medium),
        "high" => Some(BotEffort::High),
        "xhigh" | "extra_high" | "extra high" => Some(BotEffort::ExtraHigh),
        "max" => Some(BotEffort::Max),
        _ => None,
    }
}

fn effort_option_for_model<'a>(
    catalog: &'a EngineModels,
    model_id: &str,
) -> Option<&'a ModelOption> {
    let model = match explicit_model(Some(model_id)) {
        Some(id) => catalog.models.iter().find(|model| model.id == id),
        None => catalog
            .models
            .iter()
            .find(|model| model.is_default)
            .or_else(|| catalog.models.first()),
    };
    model
        .into_iter()
        .flat_map(|model| &model.options)
        .chain(&catalog.options)
        .find(|option| option.id == EFFORT)
}

/// Resolves a proposed bot's `effort` against an optional engine catalog without silently
/// overriding custom models or non-authoritative catalogs.
pub(super) fn resolve_proposed_bot_effort(
    preferred: BotEffort,
    catalog: Option<&EngineModels>,
    model_id: &str,
) -> BotEffort {
    let Some(cat) = catalog.filter(|c| is_authoritative_catalog(c)) else {
        return preferred;
    };
    let is_custom_unlisted =
        explicit_model(Some(model_id)).is_some_and(|id| !cat.models.iter().any(|m| m.id == id));
    let Some(opt) = effort_option_for_model(cat, model_id) else {
        return if is_custom_unlisted {
            preferred
        } else {
            BotEffort::Default
        };
    };
    if preferred == BotEffort::Default {
        return BotEffort::Default;
    }
    if let Some(wire) = bot_effort_wire(preferred)
        && opt.values.iter().any(|v| v.id == wire)
    {
        return preferred;
    }
    if is_custom_unlisted {
        return BotEffort::Default;
    }
    opt.values
        .iter()
        .find(|v| v.default)
        .and_then(|v| bot_effort_from_wire(&v.id))
        .unwrap_or(BotEffort::Default)
}

/// Picks the engine's real default model ID from an authoritative catalog, falling back to
/// `"default"` when no authoritative catalog is available.
pub(super) fn default_model_id(catalog: Option<&EngineModels>) -> String {
    catalog
        .filter(|c| is_authoritative_catalog(c))
        .and_then(|c| {
            c.models
                .iter()
                .find(|m| m.is_default)
                .or_else(|| c.models.first())
        })
        .map(|m| m.id.clone())
        .unwrap_or_else(|| "default".to_owned())
}

/// Result of resolving a configured bot model string against an engine's catalog and custom
/// models list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ResolvedBotModel {
    Default,
    ExactId(String),
    MatchedLabel(String),
    Unrecognized { configured: String },
}

/// Resolves `raw` against `custom_models` and an optional `catalog` without silently swapping
/// to a different model.
pub(crate) fn resolve_bot_model(
    raw: &str,
    catalog: Option<&EngineModels>,
    custom_models: &[String],
) -> ResolvedBotModel {
    let trimmed = raw.trim();
    if trimmed.is_empty() || is_default_model_sentinel(trimmed) {
        return ResolvedBotModel::Default;
    }
    if custom_models.iter().any(|id| id == trimmed) {
        return ResolvedBotModel::ExactId(trimmed.to_owned());
    }
    let Some(cat) = catalog.filter(|c| is_authoritative_catalog(c)) else {
        return ResolvedBotModel::ExactId(trimmed.to_owned());
    };
    if cat.models.iter().any(|m| m.id == trimmed) {
        return ResolvedBotModel::ExactId(trimmed.to_owned());
    }
    let matches: Vec<_> = cat
        .models
        .iter()
        .filter(|m| m.label.trim().eq_ignore_ascii_case(trimmed))
        .collect();
    if matches.len() == 1 {
        ResolvedBotModel::MatchedLabel(matches[0].id.clone())
    } else {
        ResolvedBotModel::Unrecognized {
            configured: trimmed.to_owned(),
        }
    }
}

/// Returns the user-configured `custom_models` IDs for `engine` from stored preferences.
pub(crate) fn custom_models_for_engine(store: &Store, engine: &str) -> Vec<String> {
    crate::settings::preferences::stored_preference(store, "custom_models", None)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|item| item["engine"] == engine)
        .filter_map(|item| item["id"].as_str().map(str::to_owned))
        .collect()
}
