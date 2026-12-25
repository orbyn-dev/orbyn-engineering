use std::path::Path;

use orbyn_contracts::{ModelInfo, ModelOption, ModelOptionValue};
use serde_json::Value;

use super::text;
use crate::agents::driver::effort_option;
use crate::agents::selection::{CYBER_ACCESS, SERVICE_TIER, STANDARD_TIER};

const PREFERRED_DEFAULT_MODELS: [&str; 4] =
    ["gpt-6.3-astra", "gpt-6-astra", "gpt-6.1-sol", "gpt-6-luna"];

const ULTRAFAST_DESCRIPTION: &str = "Even faster, more expensive";

/// Normalizes provider-prefixed OpenAI Codex slugs (e.g. `openai.gpt-6.3-astra`).
pub(super) fn codex_model_family(slug: &str) -> &str {
    slug.strip_prefix("openai.")
        .filter(|rest| rest.starts_with("gpt-"))
        .unwrap_or(slug)
}

/// Minimum Codex CLI version required to discover a known model.
#[cfg(test)]
pub(super) fn min_cli_version(slug: &str) -> Option<&'static str> {
    match codex_model_family(slug) {
        "gpt-6.3-astra" => Some("0.177.3"),
        "gpt-6.1-sol" | "gpt-6-astra" => Some("0.153.0"),
        "gpt-6-luna" => Some("0.155.0"),
        _ => None,
    }
}

fn known_label(slug: &str) -> Option<&'static str> {
    match codex_model_family(slug) {
        "gpt-6.3-astra" => Some("GPT-6.3 Astra"),
        "gpt-6.1-sol" => Some("GPT-6.1 Sol"),
        "gpt-6-astra" => Some("GPT-6 Astra"),
        "gpt-6-luna" => Some("GPT-6 Luna"),
        "gpt-daybreak-blue-latest" => Some("GPT-Daybreak Blue"),
        "gpt-daybreak-red-latest" => Some("GPT-Daybreak Red"),
        _ => None,
    }
}

/// Reads one `model/list` entry. Hidden models stay out of the picker.
pub(super) fn parse_model(value: &Value) -> Option<ModelInfo> {
    if value.get("hidden").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let id = text(value, "model").or_else(|| text(value, "id"))?;
    // The upstream model schema names each model's default effort; never override it here.
    let default_effort = text(value, "defaultReasoningEffort");
    let reported = value
        .get("supportedReasoningEfforts")
        .and_then(Value::as_array);
    let valid_reported: Vec<&Value> = reported
        .into_iter()
        .flatten()
        .filter(|option| {
            option
                .get("reasoningEffort")
                .and_then(Value::as_str)
                .is_some()
        })
        .collect();
    let mut effort = effort_option(
        valid_reported
            .iter()
            .filter_map(|option| option.get("reasoningEffort")?.as_str()),
        default_effort.as_deref(),
    );
    for (choice, option) in effort.values.iter_mut().zip(valid_reported) {
        choice.description = text(option, "description").filter(|text| !text.is_empty());
    }
    let mut options = Vec::new();
    if !effort.values.is_empty() {
        options.push(effort);
    }
    options.extend(tier_option(value));
    options.extend(cyber_access_option(value));
    let label = text(value, "displayName")
        .filter(|name| !name.is_empty() && name != &id)
        .or_else(|| known_label(&id).map(str::to_owned))
        .unwrap_or_else(|| id.clone());
    Some(ModelInfo {
        label,
        description: text(value, "description"),
        is_default: value.get("isDefault").and_then(Value::as_bool) == Some(true),
        custom: false,
        options,
        input_modalities: value
            .get("inputModalities")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        context_window: None,
        supports_tools: None,
        upgrade: text(value, "upgrade"),
        id,
    })
}

/// Prefers `gpt-6.3-astra`, `gpt-6-astra`, `gpt-6.1-sol`, or `gpt-6-luna` as default
/// when none of those is already marked default.
pub(super) fn apply_preferred_default(models: &mut [ModelInfo]) {
    let has_preferred_default = models.iter().any(|model| {
        !model.custom
            && model.is_default
            && PREFERRED_DEFAULT_MODELS.contains(&codex_model_family(&model.id))
    });
    if has_preferred_default {
        return;
    }
    let Some(winner) = PREFERRED_DEFAULT_MODELS.iter().find_map(|preferred| {
        models
            .iter()
            .position(|model| !model.custom && codex_model_family(&model.id) == *preferred)
    }) else {
        return;
    };
    for (index, model) in models.iter_mut().enumerate() {
        model.is_default = index == winner;
    }
}

/// Service tiers, or the older speed tier list from a CLI that has no `serviceTiers`.
/// Standard is always offered, and a model with neither has no such choice at all.
fn tier_option(value: &Value) -> Option<ModelOption> {
    let list = |key: &str| value.get(key).and_then(Value::as_array);
    let mut tiers: Vec<ModelOptionValue> = list("serviceTiers")
        .into_iter()
        .flatten()
        .filter_map(|tier| {
            let id = text(tier, "id")?;
            let label = text(tier, "name")
                .filter(|name| !name.is_empty() && name != &id)
                .unwrap_or_else(|| tier_label(&id).to_owned());
            let description = text(tier, "description")
                .filter(|text| !text.is_empty())
                .or_else(|| (id == "ultrafast").then(|| ULTRAFAST_DESCRIPTION.to_owned()));
            Some(ModelOptionValue {
                label,
                default: false,
                description,
                id,
            })
        })
        .collect();
    if tiers.is_empty() {
        tiers = list("additionalSpeedTiers")
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|id| ModelOptionValue {
                id: id.to_owned(),
                label: tier_label(id).to_owned(),
                default: false,
                description: (id == "ultrafast").then(|| ULTRAFAST_DESCRIPTION.to_owned()),
            })
            .collect();
    }
    if tiers.is_empty() {
        return None;
    }
    let default = text(value, "defaultServiceTier")
        .filter(|id| tiers.iter().any(|tier| tier.id == *id))
        .unwrap_or_else(|| STANDARD_TIER.to_owned());
    tiers.insert(
        0,
        ModelOptionValue {
            id: STANDARD_TIER.to_owned(),
            label: "Standard".to_owned(),
            default: false,
            description: None,
        },
    );
    for tier in &mut tiers {
        tier.default = tier.id == default;
    }
    Some(ModelOption {
        id: SERVICE_TIER.to_owned(),
        label: "Speed".to_owned(),
        values: tiers,
    })
}

fn tier_label(id: &str) -> &str {
    match id {
        "fast" => "Fast",
        "ultrafast" => "Ultrafast",
        other => other,
    }
}

fn cyber_access_option(value: &Value) -> Option<ModelOption> {
    let programs = value
        .pointer("/availableAccessPrograms/cyber")
        .and_then(Value::as_array)?;
    let mut extras = Vec::new();
    for raw in programs.iter().filter_map(Value::as_str) {
        if raw.is_empty() || raw == "standard" || extras.iter().any(|seen| seen == raw) {
            continue;
        }
        extras.push(raw.to_owned());
    }
    if extras.is_empty() {
        return None;
    }
    let mut values = vec![ModelOptionValue {
        id: "standard".to_owned(),
        label: "Standard".to_owned(),
        default: true,
        description: None,
    }];
    for id in extras {
        let label = match id.as_str() {
            "daybreakBlue" => "Daybreak Blue",
            "daybreakRed" => "Daybreak Red",
            other => other,
        }
        .to_owned();
        values.push(ModelOptionValue {
            id,
            label,
            default: false,
            description: None,
        });
    }
    Some(ModelOption {
        id: CYBER_ACCESS.to_owned(),
        label: "Cyber Access".to_owned(),
        values,
    })
}

/// Applies `daybreak` / availability config to each model's `CYBER_ACCESS` option.
pub(super) fn apply_cyber_access_config(
    models: &mut [ModelInfo],
    daybreak_enabled: Option<bool>,
    cyber_unavailable: bool,
) {
    if cyber_unavailable {
        for model in models {
            model.options.retain(|option| option.id != CYBER_ACCESS);
        }
        return;
    }
    if daybreak_enabled != Some(true) {
        return;
    }
    for model in models.iter_mut().filter(|model| !model.custom) {
        let Some(option) = model
            .options
            .iter_mut()
            .find(|option| option.id == CYBER_ACCESS)
        else {
            continue;
        };
        let Some(preferred) = ["daybreakBlue", "daybreakRed"]
            .into_iter()
            .find(|program| option.values.iter().any(|value| value.id == *program))
        else {
            continue;
        };
        for value in &mut option.values {
            value.default = value.id == preferred;
        }
    }
}

/// Reads top-level `daybreak = true|false` from `<home>/config.toml`
/// (or `$CODEX_HOME/config.toml`, falling back to `~/.codex/config.toml`).
pub(super) fn read_daybreak_config_toml(codex_home: Option<&Path>) -> Option<bool> {
    let home = codex_home
        .map(Path::to_path_buf)
        .or_else(|| {
            std::env::var_os("CODEX_HOME")
                .filter(|value| !value.is_empty())
                .map(std::path::PathBuf::from)
        })
        .or_else(|| crate::util::home_dir().map(|home| home.join(".codex")))?;
    let content = std::fs::read_to_string(home.join("config.toml")).ok()?;
    parse_top_level_daybreak(&content)
}

fn parse_top_level_daybreak(content: &str) -> Option<bool> {
    let mut found = None;
    for line in content.lines() {
        let code = line.split('#').next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        if code.starts_with('[') {
            break;
        }
        if let Some((key, value)) = code.split_once('=')
            && key.trim() == "daybreak"
        {
            match value.trim() {
                "true" => found = Some(true),
                "false" => found = Some(false),
                _ => {}
            }
        }
    }
    found
}

/// The tier in the person's Codex config becomes the default wherever a model
/// offers it. Config says `fast` for what a catalog can call `priority`.
pub(super) fn apply_configured_tier(models: &mut [ModelInfo], configured: &str) {
    let options = models.iter_mut().flat_map(|model| &mut model.options);
    for option in options.filter(|option| option.id == SERVICE_TIER) {
        let found = option
            .values
            .iter()
            .find(|value| value.id == configured)
            .or_else(|| {
                let alias = (configured == "fast").then_some("priority")?;
                option.values.iter().find(|value| value.id == alias)
            })
            .map(|value| value.id.clone());
        if let Some(found) = found {
            for value in &mut option.values {
                value.default = value.id == found;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn model_family_min_version_and_labels_work() {
        assert_eq!(codex_model_family("openai.gpt-6.3-astra"), "gpt-6.3-astra");
        assert_eq!(codex_model_family("gpt-6-luna"), "gpt-6-luna");
        assert_eq!(min_cli_version("openai.gpt-6.3-astra"), Some("0.177.3"));
        assert_eq!(min_cli_version("gpt-6.1-sol"), Some("0.153.0"));
        assert_eq!(min_cli_version("gpt-6-astra"), Some("0.153.0"));
        assert_eq!(min_cli_version("gpt-6-luna"), Some("0.155.0"));
        assert_eq!(min_cli_version("gpt-daybreak-blue-latest"), None);

        let astra = parse_model(&json!({
            "model": "gpt-6-astra",
            "defaultReasoningEffort": "low",
            "supportedReasoningEfforts": [
                { "reasoningEffort": "low" },
                { "reasoningEffort": "medium" },
                { "reasoningEffort": "persistent" }
            ],
            "serviceTiers": [{ "id": "ultrafast" }],
            "availableAccessPrograms": { "cyber": ["daybreakBlue", "standard", "daybreakRed"] }
        }))
        .unwrap();
        assert_eq!(astra.label, "GPT-6 Astra");
        let effort = astra.options.iter().find(|o| o.id == "effort").unwrap();
        assert!(
            effort
                .values
                .iter()
                .find(|v| v.id == "low")
                .unwrap()
                .default,
            "the reported defaultReasoningEffort is used, not a hard-coded gpt-6-astra override"
        );
        assert!(
            !effort
                .values
                .iter()
                .find(|v| v.id == "medium")
                .unwrap()
                .default
        );
        assert_eq!(
            effort
                .values
                .iter()
                .find(|v| v.id == "persistent")
                .unwrap()
                .label,
            "Persistent"
        );
        let tier = astra.options.iter().find(|o| o.id == SERVICE_TIER).unwrap();
        let ultrafast = tier.values.iter().find(|v| v.id == "ultrafast").unwrap();
        assert_eq!(ultrafast.label, "Ultrafast");
        assert_eq!(
            ultrafast.description.as_deref(),
            Some(ULTRAFAST_DESCRIPTION)
        );
        let cyber = astra.options.iter().find(|o| o.id == CYBER_ACCESS).unwrap();
        assert_eq!(
            cyber
                .values
                .iter()
                .map(|v| (v.id.as_str(), v.label.as_str(), v.default))
                .collect::<Vec<_>>(),
            [
                ("standard", "Standard", true),
                ("daybreakBlue", "Daybreak Blue", false),
                ("daybreakRed", "Daybreak Red", false),
            ]
        );
    }

    #[test]
    fn preferred_default_and_cyber_config_and_toml_work() {
        let mut models = vec![
            parse_model(&json!({ "model": "gpt-5.4", "isDefault": true })).unwrap(),
            parse_model(&json!({
                "model": "gpt-6-luna",
                "availableAccessPrograms": { "cyber": ["standard", "daybreakRed"] }
            }))
            .unwrap(),
            parse_model(&json!({
                "model": "gpt-6.3-astra",
                "availableAccessPrograms": { "cyber": ["standard", "daybreakBlue", "daybreakRed"] }
            }))
            .unwrap(),
        ];
        apply_preferred_default(&mut models);
        assert!(!models[0].is_default);
        assert!(models[2].is_default);

        // Preserves explicit default when one of the preferred models is already default.
        models[2].is_default = false;
        models[1].is_default = true;
        apply_preferred_default(&mut models);
        assert!(models[1].is_default);
        assert!(!models[2].is_default);

        apply_cyber_access_config(&mut models, Some(true), false);
        let luna_cyber = models[1]
            .options
            .iter()
            .find(|o| o.id == CYBER_ACCESS)
            .unwrap();
        assert!(
            luna_cyber
                .values
                .iter()
                .find(|v| v.id == "daybreakRed")
                .unwrap()
                .default
        );
        let astra_cyber = models[2]
            .options
            .iter()
            .find(|o| o.id == CYBER_ACCESS)
            .unwrap();
        assert!(
            astra_cyber
                .values
                .iter()
                .find(|v| v.id == "daybreakBlue")
                .unwrap()
                .default
        );

        apply_cyber_access_config(&mut models, Some(true), true);
        assert!(
            models
                .iter()
                .all(|m| m.options.iter().all(|o| o.id != CYBER_ACCESS))
        );

        let dir = crate::testing::TempDir::new();
        std::fs::write(
            dir.path().join("config.toml"),
            "# daybreak = false\ndaybreak = true # active\n[features]\ndaybreak = false\n",
        )
        .unwrap();
        assert_eq!(read_daybreak_config_toml(Some(dir.path())), Some(true));
    }

    #[test]
    fn parse_model_aligns_effort_descriptions_and_omits_single_standard_cyber_picker() {
        let model = parse_model(&json!({
            "model": "gpt-test",
            "supportedReasoningEfforts": [
                { "description": "malformed entry missing reasoningEffort" },
                { "reasoningEffort": "low", "description": "Fast responses" },
                { "reasoningEffort": 42, "description": "non-string effort" },
                { "reasoningEffort": "high", "description": "Deep reasoning" }
            ],
            "availableAccessPrograms": { "cyber": ["standard", "", null] }
        }))
        .unwrap();

        let effort = model.options.iter().find(|o| o.id == "effort").unwrap();
        let pairs: Vec<(&str, Option<&str>)> = effort
            .values
            .iter()
            .map(|v| (v.id.as_str(), v.description.as_deref()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("low", Some("Fast responses")),
                ("high", Some("Deep reasoning")),
            ]
        );
        assert!(
            model.options.iter().all(|o| o.id != CYBER_ACCESS),
            "cyber_access_option must not emit a 1-option Standard-only picker"
        );
    }
}
