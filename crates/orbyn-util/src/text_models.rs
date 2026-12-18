//! Pure one-shot text-generation model selection over already-read preferences and catalogs.

use orbyn_contracts::{ModelInfo, PreferenceView, TextModelReason};
use serde_json::Value;

/// Families engines use for their small models, preferred in this order.
const SMALL_MODELS: &[&str] = &["haiku", "luna", "mini", "flash", "small"];

/// A model and why it was picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextModel {
    pub model: String,
    pub reason: TextModelReason,
}

fn named<'a>(map: &'a Value, engine: &str) -> Option<&'a str> {
    map.get(engine)
        .and_then(Value::as_str)
        .filter(|model| !model.is_empty())
}

fn offered(models: &[ModelInfo], model: &str) -> bool {
    models.iter().any(|known| known.id == model)
}

/// The small model in a list, if one is recognisable by name. A provider-qualified
/// id (one containing `/`) is skipped: a catalog that spans providers, such as
/// OpenCode's, names models the person may never have signed in to, so none of them
/// is this engine's small model.
fn smallest(models: &[ModelInfo]) -> Option<String> {
    SMALL_MODELS.iter().find_map(|family| {
        models
            .iter()
            .filter(|model| !model.id.contains('/'))
            .find(|model| model.id.to_lowercase().contains(family))
            .map(|model| model.id.clone())
    })
}

/// Merges global `text_generation_models` with any project-scoped override from `project_views`.
pub fn effective_text_model_map(global: Value, project_views: &[PreferenceView]) -> Value {
    let own = project_views
        .iter()
        .find(|view| view.key == "text_generation_models" && view.source == "project")
        .map_or_else(
            || Value::Object(Default::default()),
            |view| view.value.clone(),
        );
    let mut effective = global.as_object().cloned().unwrap_or_default();
    if let Some(own) = own.as_object() {
        effective.extend(
            own.iter()
                .map(|(engine, model)| (engine.clone(), model.clone())),
        );
    }
    Value::Object(effective)
}

/// The resolver, over already-read values: the engine's own map entry, then the
/// legacy name, then its small model, then the thread's model. Only names the engine
/// lists are used; the thread's own model is the last resort and is not checked.
/// Provider-qualified ids are never picked as the small model, so a multi-provider
/// catalog falls through to the thread's model unless the person chose one.
pub fn choose(
    engine: &str,
    per_engine: &Value,
    legacy: &str,
    models: &[ModelInfo],
    thread_model: Option<&str>,
) -> Option<TextModel> {
    if let Some(model) = named(per_engine, engine).filter(|model| offered(models, model)) {
        return Some(TextModel {
            model: model.to_owned(),
            reason: TextModelReason::Chosen,
        });
    }
    let legacy = (!legacy.trim().is_empty()).then_some(legacy);
    if let Some(model) = legacy.filter(|model| offered(models, model)) {
        return Some(TextModel {
            model: model.to_owned(),
            reason: TextModelReason::Legacy,
        });
    }
    if let Some(model) = smallest(models) {
        return Some(TextModel {
            model,
            reason: TextModelReason::Small,
        });
    }
    thread_model
        .filter(|model| !model.trim().is_empty())
        .map(|model| TextModel {
            model: model.to_owned(),
            reason: TextModelReason::Thread,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn model(id: &str) -> ModelInfo {
        ModelInfo {
            id: id.to_owned(),
            label: id.to_owned(),
            description: None,
            is_default: false,
            custom: false,
            options: Vec::new(),
            input_modalities: Vec::new(),
            context_window: None,
            supports_tools: None,
            upgrade: None,
        }
    }

    #[test]
    fn prefers_chosen_then_legacy_then_small_then_thread() {
        let models = vec![model("opus"), model("haiku-3"), model("legacy-m")];
        assert_eq!(
            choose(
                "claude",
                &json!({"claude": "opus"}),
                "legacy-m",
                &models,
                Some("thread-m")
            ),
            Some(TextModel {
                model: "opus".into(),
                reason: TextModelReason::Chosen,
            })
        );
        assert_eq!(
            choose("claude", &json!({}), "legacy-m", &models, Some("thread-m")),
            Some(TextModel {
                model: "legacy-m".into(),
                reason: TextModelReason::Legacy,
            })
        );
        assert_eq!(
            choose("claude", &json!({}), "", &models, Some("thread-m")),
            Some(TextModel {
                model: "haiku-3".into(),
                reason: TextModelReason::Small,
            })
        );
        assert_eq!(
            choose(
                "claude",
                &json!({}),
                "",
                &[model("provider/haiku")],
                Some("thread-m")
            ),
            Some(TextModel {
                model: "thread-m".into(),
                reason: TextModelReason::Thread,
            })
        );
    }
}
