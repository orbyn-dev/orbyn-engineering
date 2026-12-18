use futures_util::StreamExt;
use orbyn_contracts::{EngineAgent, ModelInfo, ModelOption, ModelOptionValue};
use serde_json::Value;
use tokio::io::AsyncRead;
use tokio_util::codec::{FramedRead, LinesCodec};

use super::events::text_of;
use super::{DOCUMENTED_EFFORTS, MAX_INITIALIZE_BYTES};
use crate::agents::driver::{ModelCatalog, effort_option};
use crate::agents::selection::FAST_MODE;
use crate::error::{CoreError, Result};

pub(super) fn probe_failed() -> CoreError {
    CoreError::EngineUnavailable("Claude Code did not report a usable control response.".into())
}

/// Read only the matching success body. Never return a CLI error payload or log
/// frames: initialization and usage replies may also carry account information.
pub(super) async fn read_control<R: AsyncRead + Unpin>(
    stream: &mut FramedRead<R, LinesCodec>,
    id: &str,
) -> Result<Value> {
    let mut seen = 0;
    while let Some(line) = stream.next().await {
        let line = line.map_err(|_| probe_failed())?;
        seen += line.len() + 1;
        if seen > MAX_INITIALIZE_BYTES {
            return Err(probe_failed());
        }
        let Ok(frame) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if frame.get("type").and_then(Value::as_str) != Some("control_response") {
            continue;
        }
        let Some(reply) = frame.get("response") else {
            continue;
        };
        if reply.get("request_id").and_then(Value::as_str) != Some(id) {
            continue;
        }
        if reply.get("subtype").and_then(Value::as_str) != Some("success") {
            return Err(probe_failed());
        }
        return reply
            .get("response")
            .filter(|body| body.is_object())
            .cloned()
            .ok_or_else(probe_failed);
    }
    Err(probe_failed())
}

/// Turns an `initialize` response into a catalog. Each model's effort list is its
/// own, and a model that reports no effort support gets no effort option.
pub fn parse_capabilities(response: &Value) -> ModelCatalog {
    let list = |key: &str| response.get(key).and_then(Value::as_array);
    let reported = list("models").into_iter().flatten();
    let mut models: Vec<ModelInfo> = reported.filter_map(parse_claude_model).collect();
    if !models.iter().any(|model| model.is_default)
        && let Some(first) = models.first_mut()
    {
        first.is_default = true;
    }
    ModelCatalog {
        models,
        commands: list("commands")
            .into_iter()
            .flatten()
            .filter_map(|command| {
                Some((
                    text_of(command, "name")?,
                    text_of(command, "description").unwrap_or_default(),
                ))
            })
            .collect(),
        agents: list("agents")
            .into_iter()
            .flatten()
            .filter_map(|agent| {
                Some(EngineAgent {
                    name: text_of(agent, "name")?,
                    description: text_of(agent, "description").unwrap_or_default(),
                    model: text_of(agent, "model"),
                })
            })
            .collect(),
        output_styles: list("available_output_styles")
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        output_style: text_of(response, "output_style"),
        ..ModelCatalog::engine(Vec::new())
    }
}

fn parse_claude_model(model: &Value) -> Option<ModelInfo> {
    let id = text_of(model, "value")?;
    let flag = |key: &str| model.get(key).and_then(Value::as_bool) == Some(true);
    let mut options = Vec::new();
    let levels: Vec<&str> = model
        .get("supportedEffortLevels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if flag("supportsEffort") && !levels.is_empty() {
        options.push(effort_option(levels, None));
    }
    if flag("supportsFastMode") {
        options.push(fast_option());
    }
    Some(ModelInfo {
        label: text_of(model, "displayName").unwrap_or_else(|| id.clone()),
        description: text_of(model, "description"),
        is_default: id == "default",
        custom: false,
        options,
        input_modalities: Vec::new(),
        context_window: None,
        supports_tools: None,
        upgrade: None,
        id,
    })
}

fn fast_option() -> ModelOption {
    let value = |id: &str, label: &str, default: bool| ModelOptionValue {
        id: id.to_owned(),
        label: label.to_owned(),
        default,
        description: None,
    };
    ModelOption {
        id: FAST_MODE.to_owned(),
        label: "Speed".to_owned(),
        values: vec![value("off", "Standard", true), value("on", "Fast", false)],
    }
}

/// Native effort levels for the Claude 5.5 / 5.2 stand-in models. Prompt-only
/// modifiers such as `ultrathink` are prompt text, not native effort settings.
const EXTENDED_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max", "ultracode"];

/// The aliases and current models the CLI's docs name, for when it cannot be asked.
/// An alias tracks the vendor's latest, and any full model name also works as a custom model.
pub(super) fn documented_catalog(reason: String) -> ModelCatalog {
    let alias =
        |id: &str, label: &str, description: &str, is_default: bool, supports_effort: bool| {
            ModelInfo {
                id: id.to_owned(),
                label: label.to_owned(),
                description: Some(description.to_owned()),
                is_default,
                custom: false,
                options: if supports_effort {
                    vec![effort_option(DOCUMENTED_EFFORTS.iter().copied(), None)]
                } else {
                    Vec::new()
                },
                input_modalities: Vec::new(),
                context_window: None,
                supports_tools: None,
                upgrade: None,
            }
        };
    let current =
        |id: &str, label: &str, description: &str, supports_effort: bool, supports_fast: bool| {
            let mut options = Vec::new();
            if supports_effort {
                options.push(effort_option(EXTENDED_EFFORTS.iter().copied(), None));
            }
            if supports_fast {
                options.push(fast_option());
            }
            ModelInfo {
                id: id.to_owned(),
                label: label.to_owned(),
                description: Some(description.to_owned()),
                is_default: false,
                custom: false,
                options,
                input_modalities: Vec::new(),
                context_window: None,
                supports_tools: None,
                upgrade: None,
            }
        };
    ModelCatalog {
        source: "documented",
        fallback: Some(reason),
        models: vec![
            alias(
                "default",
                "Default",
                "What Claude Code picks for your plan",
                true,
                true,
            ),
            current(
                "claude-opus-5-5",
                "Claude Opus 5.5",
                "Claude Opus 5.5 with a 1M context window",
                true,
                true,
            ),
            current(
                "claude-sonnet-5-5",
                "Claude Sonnet 5.5",
                "Claude Sonnet 5.5 with a 1M context window",
                true,
                false,
            ),
            current(
                "claude-fable-5-2",
                "Claude Fable 5.2",
                "Claude Fable 5.2 with a 1M context window",
                true,
                true,
            ),
            current(
                "claude-haiku-5-5",
                "Claude Haiku 5.5",
                "Claude Haiku 5.5 with a 1M context window",
                false,
                false,
            ),
            alias("sonnet", "Sonnet", "The latest Sonnet", false, true),
            alias("opus", "Opus", "The latest Opus", false, true),
            alias("fable", "Fable", "The latest Fable", false, true),
            alias("haiku", "Haiku", "The latest Haiku", false, false),
            alias(
                "sonnet[1m]",
                "Sonnet (1M context)",
                "Sonnet with a 1M context window",
                false,
                true,
            ),
            alias(
                "opus[1m]",
                "Opus (1M context)",
                "Opus with a 1M context window",
                false,
                true,
            ),
            alias(
                "opusplan",
                "Opus for planning",
                "Opus in plan mode, Sonnet otherwise",
                false,
                true,
            ),
        ],
        ..ModelCatalog::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documented_catalog_includes_claude_5_5_and_5_2_models_and_fable_alias() {
        let catalog = documented_catalog("offline".into());
        let ids: Vec<&str> = catalog.models.iter().map(|m| m.id.as_str()).collect();
        for expected in [
            "default",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-fable-5-2",
            "claude-haiku-5-5",
            "opus",
            "sonnet",
            "fable",
            "haiku",
            "sonnet[1m]",
            "opus[1m]",
            "opusplan",
        ] {
            assert!(ids.contains(&expected), "missing {expected} in {ids:?}");
        }

        let find = |id: &str| catalog.models.iter().find(|m| m.id == id).unwrap();
        for id in ["claude-opus-5-5", "claude-sonnet-5-5", "claude-fable-5-2"] {
            let model = find(id);
            assert!(
                model
                    .description
                    .as_deref()
                    .is_some_and(|d| d.contains("1M")),
                "{id} should mention 1M context"
            );
            let effort = model.options.iter().find(|o| o.id == "effort").unwrap();
            let levels: Vec<&str> = effort.values.iter().map(|v| v.id.as_str()).collect();
            for level in ["low", "medium", "high", "xhigh", "max", "ultracode"] {
                assert!(levels.contains(&level), "{id} missing effort {level}");
            }
            assert!(
                !levels.contains(&"ultrathink"),
                "{id} must not list the prompt modifier ultrathink as a native effort setting"
            );
        }
        for haiku_id in ["claude-haiku-5-5", "haiku"] {
            let haiku = find(haiku_id);
            assert!(
                !haiku.options.iter().any(|o| o.id == "effort"),
                "{haiku_id} must not advertise unsupported effort levels in the offline fallback"
            );
        }

        assert!(
            find("claude-opus-5-5")
                .options
                .iter()
                .any(|o| o.id == FAST_MODE)
        );
        assert!(
            find("claude-fable-5-2")
                .options
                .iter()
                .any(|o| o.id == FAST_MODE)
        );
        assert!(
            !find("claude-sonnet-5-5")
                .options
                .iter()
                .any(|o| o.id == FAST_MODE)
        );
        assert!(
            !find("claude-haiku-5-5")
                .options
                .iter()
                .any(|o| o.id == FAST_MODE)
        );
    }
}
