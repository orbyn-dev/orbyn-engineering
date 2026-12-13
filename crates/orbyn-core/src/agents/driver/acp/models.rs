use orbyn_contracts::{ModelInfo, ModelOption, ModelOptionValue};
use serde_json::{Value, json};

use super::events::field;
use super::{CALL_TIMEOUT, CONFIG_PREFIX, MAX_PROBED_MODELS};
use crate::agents::driver::rpc::RpcClient;
use crate::agents::selection::{EFFORT, MODE};
use crate::error::{CoreError, Result};

/// A value the session no longer lists fails the turn. Running under something else
/// could mean running under a looser mode than the one chosen.
pub(super) fn require_offered(session: &Value, option: &str, value: &str) -> Result<()> {
    let offered = parse_session_options(session);
    match offered.iter().find(|known| known.id == option) {
        Some(known) if known.values.iter().any(|choice| choice.id == value) => Ok(()),
        _ => Err(CoreError::UnsupportedOption(format!(
            "This agent no longer offers {value} for {option}."
        ))),
    }
}

/// Sets the model through whichever route this session lists it on. Returns the
/// session state to read later steps from, which a config reply replaces.
pub(super) async fn select_model(
    rpc: &RpcClient,
    id: &str,
    session: &Value,
    model: &str,
) -> Result<Value> {
    if let Some(config) = model_config(session) {
        let config_id = config.get("id").and_then(Value::as_str).unwrap_or_default();
        let params = json!({ "sessionId": id, "configId": config_id, "value": model });
        let reply = rpc
            .call("session/set_config_option", params, CALL_TIMEOUT)
            .await?;
        return Ok(if reply.get("configOptions").is_some() {
            reply
        } else {
            session.clone()
        });
    }
    let listed = parse_models(session);
    if !listed.is_empty() && !listed.iter().any(|known| known.id == model) {
        return Err(CoreError::UnsupportedOption(format!(
            "This agent no longer offers {model}."
        )));
    }
    let params = json!({ "sessionId": id, "modelId": model });
    match rpc.call("session/set_model", params, CALL_TIMEOUT).await {
        Ok(reply) if reply.get("configOptions").is_some() => {
            let mut next = session.clone();
            next["configOptions"] = reply["configOptions"].clone();
            Ok(next)
        }
        Ok(_) => Ok(session.clone()),
        Err(error) => Err(CoreError::EngineUnavailable(format!(
            "This agent did not take the model {model}: {error}"
        ))),
    }
}

fn config_options(session: &Value) -> impl Iterator<Item = &Value> {
    session
        .get("configOptions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// The config option that picks the model, for an agent that lists models there. An agent can
/// file more than one option under the model category (fx lists its provider there too), so the
/// one with the id `model` wins, and the first otherwise.
fn model_config(session: &Value) -> Option<&Value> {
    let mut in_category = config_options(session)
        .filter(|option| option.get("category").and_then(Value::as_str) == Some("model"))
        .peekable();
    let first = in_category.peek().copied();
    in_category
        .find(|option| option.get("id").and_then(Value::as_str) == Some("model"))
        .or(first)
        .or_else(|| {
            config_options(session)
                .find(|option| option.get("id").and_then(Value::as_str) == Some("model"))
        })
}

fn is_select_config(option: &Value) -> bool {
    option
        .get("type")
        .and_then(Value::as_str)
        .is_none_or(|kind| kind == "select")
        && option.get("id").and_then(Value::as_str).is_some()
}

fn effort_config(session: &Value) -> Option<&Value> {
    let selects = || config_options(session).filter(|option| is_select_config(option));
    selects()
        .find(|option| option.get("id").and_then(Value::as_str) == Some("reasoning_effort"))
        .or_else(|| {
            selects().find(|option| {
                matches!(
                    option.get("category").and_then(Value::as_str),
                    Some("thought_level" | "reasoning" | "reasoning_effort" | "thinking")
                )
            })
        })
}

fn resolve_effort_value(option: &Value, family: &str, effort: &str) -> Result<String> {
    let offered: Vec<&str> = config_values(option)
        .into_iter()
        .filter_map(|entry| entry.get("value").and_then(Value::as_str))
        .collect();
    if offered.is_empty() || offered.contains(&effort) {
        return Ok(effort.to_owned());
    }
    if family == "deepseek" {
        let aliases: &[&str] = match effort {
            "none" => &["off", "none"],
            "minimal" => &["low", "minimal"],
            "xhigh" => &["xhigh", "max", "high"],
            "max" => &["max", "xhigh", "high"],
            _ => &[],
        };
        if let Some(alias) = aliases
            .iter()
            .copied()
            .find(|alias| offered.contains(alias))
        {
            return Ok(alias.to_owned());
        }
    }
    Err(CoreError::UnsupportedOption(format!(
        "This agent no longer offers {effort} for {EFFORT}."
    )))
}

pub(super) async fn select_effort(
    rpc: &RpcClient,
    id: &str,
    session: &Value,
    family: &str,
    effort: &str,
    explicit_options: &std::collections::BTreeMap<String, String>,
) -> Result<Value> {
    let Some(option) = effort_config(session) else {
        return Ok(session.clone());
    };
    let Some(config_id) = option.get("id").and_then(Value::as_str) else {
        return Ok(session.clone());
    };
    if explicit_options.contains_key(&format!("{CONFIG_PREFIX}{config_id}")) {
        return Ok(session.clone());
    }
    let resolved = resolve_effort_value(option, family, effort)?;
    let params = json!({ "sessionId": id, "configId": config_id, "value": resolved });
    let reply = rpc
        .call("session/set_config_option", params, CALL_TIMEOUT)
        .await?;
    Ok(if reply.get("configOptions").is_some() {
        reply
    } else {
        session.clone()
    })
}

/// A config option's choices. They can be flat or sorted into named groups.
fn config_values(option: &Value) -> Vec<&Value> {
    option
        .get("options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(
            |entry| match entry.get("options").and_then(Value::as_array) {
                Some(grouped) => grouped.iter().collect(),
                None => vec![entry],
            },
        )
        .collect()
}

/// Kiro starts a session with autopilot `on`, so its tools run without asking. Policy stays in the core,
/// so the session is opened with Kiro's supervised value whenever the agent offers it; an agent that starts
/// on and offers no supervised value cannot be made safe, so the session is refused.
pub(super) async fn enforce_kiro_autopilot(
    rpc: &RpcClient,
    session_id: &str,
    session: &Value,
    engine: &str,
) -> Result<()> {
    if engine != super::KIRO_ENGINE_ID {
        return Ok(());
    }
    let Some(option) = config_options(session).find(|option| {
        option.get("id").and_then(Value::as_str) == Some(super::KIRO_AUTOPILOT_CONFIG_ID)
    }) else {
        // Nothing to write: the session may be unsupervised, so say so in the log rather than silently pass.
        tracing::warn!(
            "Kiro offers no autopilot option, so this session cannot be made supervised"
        );
        return Ok(());
    };
    let current = option.get("currentValue").and_then(Value::as_str);
    if option.get("type").and_then(Value::as_str) != Some("select") {
        tracing::warn!(
            ?current,
            "Kiro's autopilot option is not a select, so this session cannot be made supervised"
        );
        return Ok(());
    }
    if current == Some(super::KIRO_AUTOPILOT_OFF) {
        tracing::debug!("Kiro's autopilot is already its supervised value");
        return Ok(());
    }
    let supervised = config_values(option)
        .into_iter()
        .filter_map(|value| value.get("value").and_then(Value::as_str))
        .any(|value| value == super::KIRO_AUTOPILOT_OFF);
    if !supervised {
        if current == Some("on") {
            return Err(CoreError::EngineUnavailable(
                "Kiro offers autopilot without its supervised value.".into(),
            ));
        }
        tracing::debug!(
            ?current,
            "Kiro's autopilot has no supervised value to write, so this session cannot be made supervised"
        );
        return Ok(());
    }
    let params = json!({
        "sessionId": session_id,
        "configId": super::KIRO_AUTOPILOT_CONFIG_ID,
        "value": super::KIRO_AUTOPILOT_OFF,
    });
    rpc.call("session/set_config_option", params, CALL_TIMEOUT)
        .await?;
    Ok(())
}

/// What a session offers beyond the model: its modes and its other config options.
pub(super) fn parse_session_options(session: &Value) -> Vec<ModelOption> {
    let mut options = Vec::new();
    let current_mode = session
        .pointer("/modes/currentModeId")
        .and_then(Value::as_str);
    let modes: Vec<ModelOptionValue> = session
        .pointer("/modes/availableModes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|mode| {
            let id = mode.get("id")?.as_str()?;
            Some(choice(mode, "name", id, current_mode == Some(id)))
        })
        .collect();
    if !modes.is_empty() {
        options.push(ModelOption {
            id: MODE.to_owned(),
            label: "Mode".to_owned(),
            values: modes,
        });
    }
    let model_id =
        model_config(session).and_then(|config| config.get("id").and_then(Value::as_str));
    for option in config_options(session) {
        let category = option.get("category").and_then(Value::as_str);
        let Some(id) = option.get("id").and_then(Value::as_str) else {
            continue;
        };
        if Some(id) == model_id || category == Some(MODE) {
            continue;
        }
        let current = option.get("currentValue").and_then(Value::as_str);
        let values: Vec<ModelOptionValue> = config_values(option)
            .into_iter()
            .filter_map(|entry| {
                let value = entry.get("value")?.as_str()?;
                Some(choice(entry, "name", value, current == Some(value)))
            })
            .collect();
        if values.is_empty() {
            continue;
        }
        options.push(ModelOption {
            id: format!("{CONFIG_PREFIX}{id}"),
            label: field(option, "name"),
            values,
        });
    }
    options
}

fn choice(entry: &Value, name_key: &str, id: &str, default: bool) -> ModelOptionValue {
    ModelOptionValue {
        id: id.to_owned(),
        label: entry
            .get(name_key)
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_owned(),
        default,
        description: entry
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }
}

/// Some agents list what a model offers only once it is chosen, so a probe chooses each
/// in turn, in a session nobody will use, and keeps what differs from the session's own
/// options. One that refuses is left with those.
pub(super) async fn probe_model_options(
    rpc: &RpcClient,
    id: &str,
    session: &Value,
    baseline: &[ModelOption],
    models: &mut [ModelInfo],
) {
    let mut state = session.clone();
    for model in models.iter_mut().take(MAX_PROBED_MODELS) {
        let Ok(reply) = select_model(rpc, id, &state, &model.id).await else {
            continue;
        };
        let mut options: Vec<ModelOption> = model
            .options
            .iter()
            .filter(|option| option.id == EFFORT)
            .cloned()
            .collect();
        options.extend(
            parse_session_options(&reply)
                .into_iter()
                .filter(|option| !baseline.contains(option)),
        );
        model.options = options;
        state = reply;
    }
}

/// Removes the session a probe opened, so an agent that keeps sessions does not show
/// it among real work. An agent may offer neither call, and a failure here is only a
/// leftover in a temp folder that is about to go.
pub(super) async fn delete_probe_session(rpc: &RpcClient, init: &Value, id: &str) {
    let offered = |name: &str| {
        init.pointer("/agentCapabilities/sessionCapabilities")
            .and_then(|capabilities| capabilities.get(name))
            .is_some_and(|capability| !capability.is_null())
    };
    let method = if offered("delete") {
        "session/delete"
    } else if offered("close") {
        "session/close"
    } else {
        return;
    };
    let params = json!({ "sessionId": id });
    if let Err(error) = rpc.call(method, params, CALL_TIMEOUT).await {
        tracing::debug!(%error, "could not remove a probe session");
    }
}

/// Reads per-model reasoning effort levels from `_meta.reasoningEfforts` unless
/// `_meta.supportsReasoningEffort` is `false`.
fn parse_meta_efforts(meta: Option<&Value>) -> Vec<ModelOption> {
    let Some(meta) = meta.filter(|value| value.is_object()) else {
        return Vec::new();
    };
    if meta.get("supportsReasoningEffort").and_then(Value::as_bool) == Some(false) {
        return Vec::new();
    }
    let Some(levels) = meta.get("reasoningEfforts").and_then(Value::as_array) else {
        return Vec::new();
    };
    let default_effort = meta
        .get("reasoningEffort")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let values: Vec<ModelOptionValue> = levels
        .iter()
        .filter_map(|level| {
            let level = level.as_object()?;
            let value = level
                .get("value")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())?;
            let label = level
                .get("label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .unwrap_or(value);
            Some(ModelOptionValue {
                id: value.to_owned(),
                label: label.to_owned(),
                default: default_effort == Some(value),
                description: None,
            })
        })
        .collect();
    if values.is_empty() {
        return Vec::new();
    }
    vec![ModelOption {
        id: EFFORT.to_owned(),
        label: "Effort".to_owned(),
        values,
    }]
}

/// Reads the models a session reply lists, marking the agent's current one. An
/// agent can list them as a config option instead of a `models` block.
pub(super) fn parse_models(session: &Value) -> Vec<ModelInfo> {
    let available_models = session
        .pointer("/models/availableModels")
        .and_then(Value::as_array);
    if let Some(config) = model_config(session) {
        let current = config.get("currentValue").and_then(Value::as_str);
        return config_values(config)
            .into_iter()
            .filter_map(|entry| {
                let id = entry.get("value")?.as_str()?;
                let picked = choice(entry, "name", id, current == Some(id));
                let meta = entry.get("_meta").or_else(|| {
                    available_models.and_then(|models| {
                        models
                            .iter()
                            .find(|model| model.get("modelId").and_then(Value::as_str) == Some(id))
                            .and_then(|model| model.get("_meta"))
                    })
                });
                Some(ModelInfo {
                    id: picked.id,
                    label: picked.label,
                    description: picked.description,
                    is_default: picked.default,
                    custom: false,
                    options: parse_meta_efforts(meta),
                    input_modalities: Vec::new(),
                    upgrade: None,
                })
            })
            .collect();
    }
    let current = session
        .pointer("/models/currentModelId")
        .and_then(Value::as_str);
    available_models
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let id = model.get("modelId")?.as_str()?.to_owned();
            Some(ModelInfo {
                label: model
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_owned(),
                description: model
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                is_default: current == Some(id.as_str()),
                custom: false,
                options: parse_meta_efforts(model.get("_meta")),
                input_modalities: Vec::new(),
                upgrade: None,
                id,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meta_reasoning_efforts_and_supports_reasoning_effort_false() {
        let session = json!({
            "configOptions": [{
                "id": "model",
                "name": "Model",
                "category": "model",
                "type": "select",
                "currentValue": "m1",
                "options": [
                    { "value": "m1", "name": "M1" },
                    { "value": "m2", "name": "M2" },
                    { "value": "m3", "name": "M3", "_meta": {
                        "reasoningEfforts": [
                            { "value": "minimal", "label": "Minimal" },
                            { "value": "high", "label": "" },
                            { "value": "", "label": "Ignored" }
                        ],
                        "reasoningEffort": "minimal"
                    }}
                ]
            }],
            "models": {
                "availableModels": [
                    { "modelId": "m1", "name": "M1", "_meta": {
                        "reasoningEfforts": [
                            { "value": "low", "label": "Low" },
                            { "value": "medium", "label": "Medium" }
                        ],
                        "reasoningEffort": "medium"
                    }},
                    { "modelId": "m2", "name": "M2", "_meta": {
                        "supportsReasoningEffort": false,
                        "reasoningEfforts": [{ "value": "high", "label": "High" }]
                    }}
                ]
            }
        });

        let models = parse_models(&session);
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].options.len(), 1);
        assert_eq!(models[0].options[0].id, EFFORT);
        assert_eq!(models[0].options[0].values.len(), 2);
        assert_eq!(models[0].options[0].values[0].id, "low");
        assert!(!models[0].options[0].values[0].default);
        assert_eq!(models[0].options[0].values[1].id, "medium");
        assert!(models[0].options[0].values[1].default);

        // `supportsReasoningEffort: false` suppresses effort options even if `reasoningEfforts` is present.
        assert!(models[1].options.is_empty());

        // `_meta` directly on the config option entry works too, and empty `label` falls back to `value`.
        assert_eq!(models[2].options.len(), 1);
        assert_eq!(models[2].options[0].values.len(), 2);
        assert_eq!(models[2].options[0].values[0].id, "minimal");
        assert!(models[2].options[0].values[0].default);
        assert_eq!(models[2].options[0].values[1].id, "high");
        assert_eq!(models[2].options[0].values[1].label, "high");

        // Also test the `models.availableModels`-only shape.
        let model_state_only = json!({
            "models": {
                "currentModelId": "a",
                "availableModels": [
                    { "modelId": "a", "name": "A", "_meta": {
                        "reasoningEfforts": [{ "value": "low", "label": "Low" }],
                        "reasoningEffort": "low"
                    }},
                    { "modelId": "b", "name": "B", "_meta": { "supportsReasoningEffort": false } }
                ]
            }
        });
        let models = parse_models(&model_state_only);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].options[0].id, EFFORT);
        assert_eq!(models[0].options[0].values[0].id, "low");
        assert!(models[0].options[0].values[0].default);
        assert!(models[1].options.is_empty());
    }

    #[test]
    fn model_config_falls_back_to_id_model_without_category() {
        let session = json!({
            "configOptions": [
                {
                    "id": "model",
                    "name": "Model",
                    "type": "select",
                    "currentValue": "deepseek-chat",
                    "options": [
                        { "value": "deepseek-chat", "name": "DeepSeek Chat" },
                        { "value": "deepseek-reasoner", "name": "DeepSeek Reasoner" }
                    ]
                },
                {
                    "id": "reasoning_effort",
                    "name": "Reasoning Effort",
                    "type": "select",
                    "currentValue": "medium",
                    "options": [
                        { "value": "off", "name": "Off" },
                        { "value": "medium", "name": "Medium" },
                        { "value": "max", "name": "Max" }
                    ]
                }
            ]
        });
        let config = model_config(&session).expect("model config fallback");
        assert_eq!(config.get("id").and_then(Value::as_str), Some("model"));
        let models = parse_models(&session);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "deepseek-chat");
        assert!(models[0].is_default);
        assert_eq!(models[1].id, "deepseek-reasoner");
        assert!(!models[1].is_default);
        let options = parse_session_options(&session);
        assert!(options.iter().all(|o| o.id != "config:model"));
        assert!(options.iter().any(|o| o.id == "config:reasoning_effort"));
    }

    #[test]
    fn effort_option_lookup_alias_resolution_and_unlisted_rejection() {
        let deepseek_session = json!({
            "configOptions": [
                {
                    "id": "reasoning_effort",
                    "type": "select",
                    "options": [
                        { "value": "off", "name": "Off" },
                        { "value": "low", "name": "Low" },
                        { "value": "medium", "name": "Medium" },
                        { "value": "high", "name": "High" },
                        { "value": "max", "name": "Max" }
                    ]
                }
            ]
        });
        let option = effort_config(&deepseek_session).expect("reasoning_effort option");
        assert_eq!(
            option.get("id").and_then(Value::as_str),
            Some("reasoning_effort")
        );
        assert_eq!(
            resolve_effort_value(option, "deepseek", "medium").unwrap(),
            "medium"
        );
        assert_eq!(
            resolve_effort_value(option, "deepseek", "none").unwrap(),
            "off"
        );
        assert_eq!(
            resolve_effort_value(option, "deepseek", "minimal").unwrap(),
            "low"
        );
        assert_eq!(
            resolve_effort_value(option, "deepseek", "xhigh").unwrap(),
            "max"
        );
        assert_eq!(
            resolve_effort_value(option, "deepseek", "max").unwrap(),
            "max"
        );
        assert!(matches!(
            resolve_effort_value(option, "deepseek", "turbo"),
            Err(CoreError::UnsupportedOption(_))
        ));

        let category_session = json!({
            "configOptions": [
                {
                    "id": "thinking",
                    "category": "thought_level",
                    "options": [{ "value": "low" }, { "value": "high" }]
                }
            ]
        });
        let cat_option = effort_config(&category_session).expect("thought_level option");
        assert_eq!(
            cat_option.get("id").and_then(Value::as_str),
            Some("thinking")
        );
        assert_eq!(
            resolve_effort_value(cat_option, "other", "high").unwrap(),
            "high"
        );
        assert!(matches!(
            resolve_effort_value(cat_option, "other", "xhigh"),
            Err(CoreError::UnsupportedOption(_))
        ));
    }
}
