//! Read-only Kiro CLI probes: `whoami`, `--list-models`, and `_kiro/config/template`
//! agent discovery. None of these open a session or load workspace config.

use std::ffi::OsString;
use std::time::Duration;

use orbyn_contracts::{AuthState, EngineAgent, ModelInfo, ModelOption, ModelOptionValue};
use serde::Deserialize;
use serde_json::{Value, json};

use super::probe::capture;
use crate::agents::driver::pipes::spawn_engine_with;
use crate::agents::driver::rpc::RpcClient;
use crate::agents::driver::{ModelCatalog, ProbeDir};
use crate::agents::selection::EFFORT;
use crate::host::process::{ResolvedCommand, resolve};

const KIRO_PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const KIRO_API_KEY_ENV: &str = "KIRO_API_KEY";
const KIRO_API_KEY_LABEL: &str = "Kiro API key";
const KIRO_FALLBACK_DEFAULT_MODEL: &str = "auto";
const KIRO_AGENT_CONFIG_ID: &str = "mode";
const KIRO_AGENT_OPTION_ID: &str = "config:mode";

const CLAUDE_EFFORT_LEVELS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const CLAUDE_4_6_EFFORT_LEVELS: &[&str] = &["low", "medium", "high", "max"];
const GPT_5_6_EFFORT_LEVELS: &[&str] = &["none", "low", "medium", "high", "xhigh", "max"];
const KIMI_K3_EFFORT_LEVELS: &[&str] = &["low", "high", "max"];

/// Reasoning levels per Kiro model id and its default level, since
/// `kiro-cli chat --list-models` names none. Unlisted models carry no effort option.
const KIRO_MODEL_EFFORT: &[(&str, &[&str], &str)] = &[
    ("claude-fable-5.1", CLAUDE_EFFORT_LEVELS, "high"),
    ("claude-opus-5.5", CLAUDE_EFFORT_LEVELS, "medium"),
    ("claude-opus-5", CLAUDE_EFFORT_LEVELS, "high"),
    ("claude-opus-4.8", CLAUDE_EFFORT_LEVELS, "high"),
    ("claude-opus-4.7", CLAUDE_EFFORT_LEVELS, "xhigh"),
    ("claude-opus-4.6", CLAUDE_4_6_EFFORT_LEVELS, "high"),
    ("claude-sonnet-5.5", CLAUDE_EFFORT_LEVELS, "high"),
    ("claude-sonnet-5", CLAUDE_EFFORT_LEVELS, "high"),
    ("claude-sonnet-4.6", CLAUDE_4_6_EFFORT_LEVELS, "high"),
    ("gpt-5.6-sol", GPT_5_6_EFFORT_LEVELS, "high"),
    ("gpt-5.6-terra", GPT_5_6_EFFORT_LEVELS, "high"),
    ("gpt-5.6-luna", GPT_5_6_EFFORT_LEVELS, "high"),
    ("kimi-k3", KIMI_K3_EFFORT_LEVELS, "max"),
];

pub(crate) fn has_kiro_api_key() -> bool {
    std::env::var(KIRO_API_KEY_ENV).is_ok_and(|value| !value.trim().is_empty())
}

fn sanitize_account_label(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty() && trimmed.len() <= 254 && !trimmed.chars().any(char::is_control))
        .then(|| trimmed.to_owned())
}

fn api_key_logged_in() -> (AuthState, Option<String>) {
    (AuthState::LoggedIn, Some(KIRO_API_KEY_LABEL.to_owned()))
}

pub(crate) fn parse_kiro_whoami(status: i32, text: &str) -> (AuthState, Option<String>) {
    parse_kiro_whoami_with(status, text, has_kiro_api_key())
}

/// Parses `kiro-cli whoami --format json`. Only the first line is decoded as JSON,
/// because an AWS IAM Identity Center login appends a plain-text `Profile:` block.
pub(crate) fn parse_kiro_whoami_with(
    status: i32,
    text: &str,
    has_api_key: bool,
) -> (AuthState, Option<String>) {
    let first_line = text.trim_start().split('\n').next().unwrap_or("").trim();

    if let Ok(value) = serde_json::from_str::<Value>(first_line) {
        let email = value
            .get("email")
            .and_then(Value::as_str)
            .and_then(sanitize_account_label);
        let is_api_key = value.get("accountType").and_then(Value::as_str) == Some("ApiKey");

        match value.get("account") {
            Some(Value::Null) | Some(Value::Bool(false)) => {
                return if has_api_key {
                    api_key_logged_in()
                } else {
                    (AuthState::LoggedOut, None)
                };
            }
            Some(Value::String(raw)) => {
                return if is_api_key {
                    api_key_logged_in()
                } else {
                    match sanitize_account_label(raw) {
                        Some(label) => (AuthState::LoggedIn, email.or(Some(label))),
                        None if has_api_key => api_key_logged_in(),
                        None => (AuthState::LoggedOut, None),
                    }
                };
            }
            Some(Value::Object(obj)) => {
                if is_api_key {
                    return api_key_logged_in();
                }
                let label = email.or_else(|| {
                    ["email", "label", "name", "username", "accountId", "id"]
                        .iter()
                        .find_map(|key| {
                            obj.get(*key)
                                .and_then(Value::as_str)
                                .and_then(sanitize_account_label)
                        })
                });
                return (
                    AuthState::LoggedIn,
                    label.or_else(|| has_api_key.then(|| KIRO_API_KEY_LABEL.to_owned())),
                );
            }
            Some(Value::Bool(true)) | Some(Value::Number(_)) | Some(Value::Array(_)) => {
                return if is_api_key {
                    api_key_logged_in()
                } else {
                    (
                        AuthState::LoggedIn,
                        email.or_else(|| has_api_key.then(|| KIRO_API_KEY_LABEL.to_owned())),
                    )
                };
            }
            None => {
                return if is_api_key || has_api_key {
                    api_key_logged_in()
                } else if status == 0 || email.is_some() {
                    (AuthState::LoggedIn, email)
                } else {
                    (AuthState::LoggedOut, None)
                };
            }
        }
    }

    if has_api_key {
        return api_key_logged_in();
    }
    if status != 0 {
        if text.contains("\"account\":null") {
            return (AuthState::LoggedOut, None);
        }
        let lower = text.to_ascii_lowercase();
        if lower.contains("not logged in")
            || lower.contains("logged out")
            || lower.contains("not authenticated")
            || lower.contains("sign in")
        {
            return (AuthState::LoggedOut, None);
        }
    }
    (AuthState::Unknown, None)
}

/// Passive login check for Kiro via `kiro-cli whoami --format json`.
pub(crate) async fn probe_kiro_auth(program: &str) -> (AuthState, Option<String>) {
    let fallback = || {
        if has_kiro_api_key() {
            api_key_logged_in()
        } else {
            (AuthState::Unknown, None)
        }
    };
    let Some(command) = resolve(program) else {
        return fallback();
    };
    match capture(
        &command,
        &["whoami", "--format", "json"],
        KIRO_PROBE_TIMEOUT,
    )
    .await
    {
        Some(output) => {
            let text = if output.stdout.trim().is_empty() {
                output.stderr
            } else {
                output.stdout
            };
            parse_kiro_whoami(output.status, &text)
        }
        None => fallback(),
    }
}

fn effort_label(level: &str) -> &str {
    match level {
        "none" => "None",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra High",
        "max" => "Max",
        other => other,
    }
}

pub(crate) fn kiro_effort_option(model_id: &str) -> Option<ModelOption> {
    let &(_, levels, default_level) = KIRO_MODEL_EFFORT
        .iter()
        .find(|(id, _, _)| *id == model_id)?;
    Some(ModelOption {
        id: EFFORT.to_owned(),
        label: "Effort".to_owned(),
        values: levels
            .iter()
            .map(|level| ModelOptionValue {
                id: (*level).to_owned(),
                label: effort_label(level).to_owned(),
                default: *level == default_level,
                description: None,
            })
            .collect(),
    })
}

#[derive(Deserialize)]
struct KiroModelList {
    models: Vec<KiroModelEntry>,
    default_model: Option<String>,
}

#[derive(Deserialize)]
struct KiroModelEntry {
    model_id: String,
    model_name: Option<String>,
}

/// Parses `kiro-cli chat --list-models --format json` and attaches per-model effort options.
pub(crate) fn parse_kiro_model_list(stdout: &str) -> Option<Vec<ModelInfo>> {
    let list: KiroModelList = serde_json::from_str(stdout.trim()).ok()?;
    let default_id = list
        .default_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(KIRO_FALLBACK_DEFAULT_MODEL);

    let models: Vec<ModelInfo> = list
        .models
        .into_iter()
        .filter_map(|entry| {
            let id = entry.model_id.trim();
            if id.is_empty() {
                return None;
            }
            let label = entry
                .model_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(id);
            Some(ModelInfo {
                id: id.to_owned(),
                label: label.to_owned(),
                description: None,
                is_default: id == default_id,
                custom: false,
                options: kiro_effort_option(id).into_iter().collect(),
                input_modalities: Vec::new(),
                context_window: None,
                supports_tools: None,
                upgrade: None,
            })
        })
        .collect();

    (!models.is_empty()).then_some(models)
}

/// Parses `_kiro/config/template` `configOptions` for Kiro's `mode` (agent) select.
/// Returns `None` when fewer than 2 agents are offered.
pub(crate) fn parse_kiro_config_template(
    template: &Value,
) -> Option<(ModelOption, Vec<EngineAgent>)> {
    let mode = template
        .get("configOptions")
        .and_then(Value::as_array)?
        .iter()
        .find(|option| {
            option.get("id").and_then(Value::as_str) == Some(KIRO_AGENT_CONFIG_ID)
                && option
                    .get("type")
                    .and_then(Value::as_str)
                    .is_none_or(|kind| kind == "select")
        })?;

    let default_agent = mode
        .get("currentValue")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut values = Vec::new();
    let mut agents = Vec::new();
    for entry in mode
        .get("options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(id) = entry
            .get("value")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let label = entry
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        let description = entry
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        values.push(ModelOptionValue {
            id: id.to_owned(),
            label: label.to_owned(),
            default: default_agent == Some(id),
            description: description.clone(),
        });
        agents.push(EngineAgent {
            name: id.to_owned(),
            description: description.unwrap_or_default(),
            model: None,
        });
    }

    if values.len() < 2 {
        return None;
    }

    let option = ModelOption {
        id: KIRO_AGENT_OPTION_ID.to_owned(),
        label: "Agent".to_owned(),
        values,
    };
    Some((option, agents))
}

async fn probe_kiro_models(command: &ResolvedCommand) -> Option<Vec<ModelInfo>> {
    let output = capture(
        command,
        &["chat", "--list-models", "--format", "json"],
        KIRO_PROBE_TIMEOUT,
    )
    .await?;
    if output.status != 0 {
        return None;
    }
    parse_kiro_model_list(&output.stdout)
}

async fn probe_kiro_agents(
    command: &ResolvedCommand,
    acp_args: &[String],
) -> Option<(ModelOption, Vec<EngineAgent>)> {
    let dir = ProbeDir::new().ok()?;
    let args: Vec<OsString> = acp_args.iter().map(OsString::from).collect();
    let process = spawn_engine_with(command, &args, dir.path(), &[]).ok()?;
    let _child = process.child;
    let (rpc, _inbound) = RpcClient::start(process.stdin, process.stdout, true);

    let init_params = json!({
        "protocolVersion": 1,
        "clientInfo": {
            "name": "orbyn",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "clientCapabilities": {
            "fs": { "readTextFile": false, "writeTextFile": false },
            "terminal": false,
        },
    });

    let template = tokio::time::timeout(KIRO_PROBE_TIMEOUT, async {
        rpc.call("initialize", init_params, KIRO_PROBE_TIMEOUT)
            .await
            .ok()?;
        rpc.call("_kiro/config/template", json!({}), KIRO_PROBE_TIMEOUT)
            .await
            .ok()
    })
    .await
    .ok()??;

    parse_kiro_config_template(&template)
}

/// Probes Kiro's models and agents without opening a session.
/// Gated on `probe_kiro_auth` returning `LoggedIn` so a signed-out CLI never launches
/// a browser login flow during `--list-models`.
pub(crate) async fn probe_kiro_catalog(program: &str, acp_args: &[String]) -> Option<ModelCatalog> {
    let (auth, _) = probe_kiro_auth(program).await;
    if auth != AuthState::LoggedIn {
        return None;
    }
    let command = resolve(program)?;
    let (models, agents) = tokio::join!(
        probe_kiro_models(&command),
        probe_kiro_agents(&command, acp_args),
    );
    let models = models?;
    let mut catalog = ModelCatalog::engine(models);
    if let Some((agent_option, agent_list)) = agents {
        catalog.options.push(agent_option);
        catalog.agents = agent_list;
    }
    Some(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoami_ignores_identity_center_profile_block() {
        let output = concat!(
            r#"{"accountType":"IamIdentityCenter","email":"dev@corp.example"}"#,
            "\nProfile: prod-sso\nRegion: us-east-1\n"
        );
        assert_eq!(
            parse_kiro_whoami_with(0, output, false),
            (AuthState::LoggedIn, Some("dev@corp.example".into()))
        );

        let no_email = concat!(r#"{"accountType":"BuilderId"}"#, "\r\nProfile: default\r\n");
        assert_eq!(
            parse_kiro_whoami_with(0, no_email, false),
            (AuthState::LoggedIn, None)
        );
    }

    #[test]
    fn whoami_handles_api_key_and_signed_out_states() {
        assert_eq!(
            parse_kiro_whoami_with(0, r#"{"accountType":"ApiKey"}"#, false),
            (AuthState::LoggedIn, Some("Kiro API key".into()))
        );
        assert_eq!(
            parse_kiro_whoami_with(0, r#"{"account":null}"#, true),
            (AuthState::LoggedIn, Some("Kiro API key".into()))
        );
        assert_eq!(
            parse_kiro_whoami_with(1, r#"{"account":null}"#, false),
            (AuthState::LoggedOut, None)
        );
        assert_eq!(
            parse_kiro_whoami_with(0, r#"{"account":null}"#, false),
            (AuthState::LoggedOut, None)
        );
        assert_eq!(
            parse_kiro_whoami_with(0, r#"{"account":"builder@example.com"}"#, false),
            (AuthState::LoggedIn, Some("builder@example.com".into()))
        );
        assert_eq!(
            parse_kiro_whoami_with(
                0,
                r#"{"account":{"id":"acct-1"},"email":"dev@example.com"}"#,
                false
            ),
            (AuthState::LoggedIn, Some("dev@example.com".into()))
        );
        assert_eq!(
            parse_kiro_whoami_with(1, "not logged in", false),
            (AuthState::LoggedOut, None)
        );
        assert_eq!(
            parse_kiro_whoami_with(1, "unknown error", false),
            (AuthState::Unknown, None)
        );
    }

    #[test]
    fn parses_list_models_and_attaches_kiro_effort_table() {
        let json = r#"{
            "default_model": "auto",
            "models": [
                { "model_id": "auto", "model_name": "Auto" },
                { "model_id": "claude-opus-4.7", "model_name": "Claude Opus 4.7" },
                { "model_id": "claude-sonnet-4.6", "model_name": "Claude Sonnet 4.6" },
                { "model_id": "gpt-5.6-sol" },
                { "model_id": "kimi-k3", "model_name": "Kimi K3" }
            ]
        }"#;
        let models = parse_kiro_model_list(json).expect("valid model list");
        assert_eq!(models.len(), 5);
        assert!(models[0].is_default && models[0].options.is_empty());

        fn ids(vals: &[ModelOptionValue]) -> Vec<&str> {
            vals.iter().map(|v| v.id.as_str()).collect()
        }
        let opus_vals = &models[1].options[0].values;
        assert_eq!(
            ids(opus_vals),
            vec!["low", "medium", "high", "xhigh", "max"]
        );
        assert!(
            opus_vals
                .iter()
                .any(|v| v.id == "xhigh" && v.default && v.label == "Extra High")
        );
        assert_eq!(
            ids(&models[2].options[0].values),
            vec!["low", "medium", "high", "max"]
        );
        assert_eq!(models[3].label, "gpt-5.6-sol");
        assert_eq!(models[3].options[0].values[0].id, "none");
        let kimi_vals = &models[4].options[0].values;
        assert_eq!(ids(kimi_vals), vec!["low", "high", "max"]);
        assert!(kimi_vals.iter().any(|v| v.id == "max" && v.default));

        for (id, _, _) in KIRO_MODEL_EFFORT {
            let opt = kiro_effort_option(id).expect("model in KIRO_MODEL_EFFORT");
            assert_eq!(opt.id, EFFORT);
            assert_eq!(opt.values.iter().filter(|v| v.default).count(), 1);
        }
        assert_eq!(KIRO_MODEL_EFFORT.len(), 13);
        assert!(kiro_effort_option("auto").is_none());
    }

    #[test]
    fn parses_config_template_agents_only_when_two_or_more() {
        let single = json!({
            "configOptions": [{
                "id": "mode",
                "type": "select",
                "currentValue": "default",
                "options": [
                    { "value": "default", "name": "Default", "description": "Built-in agent" }
                ]
            }]
        });
        assert!(parse_kiro_config_template(&single).is_none());

        let multi = json!({
            "configOptions": [
                {
                    "id": "autopilot",
                    "type": "select",
                    "currentValue": "on",
                    "options": [{ "value": "on", "name": "On" }, { "value": "off", "name": "Off" }]
                },
                {
                    "id": "mode",
                    "type": "select",
                    "currentValue": "reviewer",
                    "options": [
                        { "value": "default", "name": "Default", "description": "General agent" },
                        { "value": "reviewer", "name": "Reviewer", "description": "Code review agent" },
                        { "value": "  ", "name": "Ignored blank" }
                    ]
                }
            ]
        });
        let (option, agents) =
            parse_kiro_config_template(&multi).expect("two valid agents produce picker");
        assert_eq!(option.id, KIRO_AGENT_OPTION_ID);
        assert_eq!(option.label, "Agent");
        assert_eq!(option.values.len(), 2);
        assert!(!option.values[0].default && option.values[1].default);
        assert_eq!(
            option.values[1].description.as_deref(),
            Some("Code review agent")
        );
        assert_eq!(agents.len(), 2);
        assert_eq!(agents[0].name, "default");
        assert_eq!(agents[1].name, "reviewer");
        assert_eq!(agents[1].description, "Code review agent");
    }
}
