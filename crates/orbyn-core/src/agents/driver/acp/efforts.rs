//! ACP effort selection and per-model probing.
//!
//! Only a value the agent advertises and accepts is offered; an unadvertised or rejected value is
//! refused (or reported by the engine), never silently substituted. OpenCode's ACP server
//! advertises one generic effort list for every model, so the probe asks the throwaway session
//! which values the chosen model actually accepts and keeps only those in its catalog.

use orbyn_contracts::{ModelInfo, ModelOption, ModelOptionValue};
use serde_json::{Value, json};

use super::handshake::{StartFailure, open_raw};
use super::models::{config_options, config_values, parse_session_options, select_model};
use super::{CALL_TIMEOUT, CONFIG_PREFIX, MAX_PROBED_MODELS};
use crate::agents::driver::rpc::RpcClient;
use crate::agents::driver::{EngineDriver, ProbeDir};
use crate::agents::selection::EFFORT;
use crate::error::{CoreError, Result};
use crate::host::process::{ManagedChild, ResolvedCommand};

pub(super) struct ProbeSession {
    // Drop order: close rpc stdin, kill child, then remove temp dir.
    pub(super) rpc: RpcClient,
    pub(super) id: String,
    pub(super) session: Value,
    pub(super) init: Value,
    _child: ManagedChild,
    _dir: ProbeDir,
}

pub(super) async fn open_probe_session(
    driver: &super::AcpDriver,
    command: &ResolvedCommand,
    family: &str,
) -> std::result::Result<ProbeSession, StartFailure> {
    let args: Vec<std::ffi::OsString> = driver
        .engine
        .args
        .iter()
        .map(std::ffi::OsString::from)
        .collect();
    let dir = ProbeDir::new().map_err(StartFailure::core)?;
    let owned = driver.base_env();
    let env: Vec<(&str, &str)> = owned
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let process = super::spawn::spawn_confined_for(
        family,
        command,
        &args,
        dir.path(),
        &env,
        None,
        driver.secret_source.as_ref(),
    )
    .map_err(StartFailure::core)?;
    let (rpc, _inbound) = RpcClient::start(process.stdin, process.stdout, true);
    let (id, session, init) = open_raw(&rpc, dir.path(), &driver.sign_in_slot()).await?;
    Ok(ProbeSession {
        rpc,
        id,
        session,
        init,
        _child: process.child,
        _dir: dir,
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

/// Only the value the agent currently advertises is sent. An effort it does not offer is
/// refused, never mapped onto another level (for example "xhigh" becoming "max").
fn resolve_effort_value(option: &Value, effort: &str) -> Result<String> {
    let offered: Vec<&str> = config_values(option)
        .into_iter()
        .filter_map(|entry| entry.get("value").and_then(Value::as_str))
        .collect();
    if offered.is_empty() || offered.contains(&effort) {
        return Ok(effort.to_owned());
    }
    Err(CoreError::UnsupportedOption(format!(
        "This agent no longer offers {effort} for {EFFORT}."
    )))
}

pub(super) async fn select_effort(
    rpc: &RpcClient,
    id: &str,
    session: &Value,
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
    let resolved = resolve_effort_value(option, effort)?;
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

/// Some agents list what a model offers only once it is chosen, so a probe chooses each
/// in turn, in a session nobody will use, and keeps what differs from the session's own
/// options. One that refuses is left with those.
pub(super) async fn probe_model_options(
    rpc: &RpcClient,
    id: &str,
    session: &Value,
    baseline: &[ModelOption],
    models: &mut [ModelInfo],
    family: &str,
) {
    // OpenCode advertises one generic effort list for every model and rejects the values a model
    // does not support; probe which ones this model actually accepts so the catalog offers only
    // executable variants. Other ACP agents keep their advertised/meta effort options as before.
    let probe_efforts = family == "opencode";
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
            parse_session_options(&reply, family)
                .into_iter()
                .filter(|option| !baseline.contains(option)),
        );
        if probe_efforts && let Some(effort) = baseline.iter().find(|option| option.id == EFFORT) {
            options.retain(|option| option.id != EFFORT);
            if let Some(probed) = probe_accepted_efforts(rpc, id, &reply, effort).await {
                options.push(probed);
            }
        }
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

/// Probes which of the session's advertised effort values the chosen model actually accepts.
/// OpenCode advertises generic effort levels and rejects the ones a model does not have
/// (`effort not found`); offering those would be a variant the engine cannot execute. Every call
/// runs in the throwaway probe session and sends no prompt.
async fn probe_accepted_efforts(
    rpc: &RpcClient,
    id: &str,
    session: &Value,
    baseline: &ModelOption,
) -> Option<ModelOption> {
    let raw = effort_config(session)?;
    let config_id = raw.get("id").and_then(Value::as_str)?;
    let mut accepted: Vec<ModelOptionValue> = Vec::new();
    for value in &baseline.values {
        let params = json!({ "sessionId": id, "configId": config_id, "value": value.id });
        if rpc
            .call("session/set_config_option", params, CALL_TIMEOUT)
            .await
            .is_ok()
        {
            accepted.push(ModelOptionValue {
                id: value.id.clone(),
                label: value.label.clone(),
                default: false,
                description: value.description.clone(),
            });
        }
    }
    if accepted.is_empty() {
        return None;
    }
    // Put the advertised default back so the next model probe starts from the same state.
    let default_id = baseline
        .values
        .iter()
        .find(|value| value.default)
        .map(|value| value.id.as_str());
    if let Some(default_id) = default_id
        && accepted.iter().any(|value| value.id == default_id)
    {
        let params = json!({ "sessionId": id, "configId": config_id, "value": default_id });
        let _ = rpc
            .call("session/set_config_option", params, CALL_TIMEOUT)
            .await;
    }
    for value in &mut accepted {
        value.default = Some(value.id.as_str()) == default_id;
    }
    Some(ModelOption {
        id: EFFORT.to_owned(),
        label: baseline.label.clone(),
        values: accepted,
    })
}

/// Probes one selected model's accepted effort values in a throwaway ACP session, for a model
/// the catalog-wide probe did not reach (for example a selected model beyond the 24-model cap).
/// Only the OpenCode family maps its session effort config to the canonical variant; other
/// families return `Ok(None)` because their catalog options are already complete.
pub(super) async fn probe_model_effort(
    driver: &super::AcpDriver,
    model: &str,
) -> Result<Option<ModelOption>> {
    if driver.family() != "opencode" {
        return Ok(None);
    }
    let command = driver.resolve()?;
    let probe = open_probe_session(driver, &command, "opencode")
        .await
        .map_err(|failure| *failure.error)?;
    let found = probe_one_model(&probe.rpc, &probe.id, &probe.session, model).await;
    delete_probe_session(&probe.rpc, &probe.init, &probe.id).await;
    found
}

async fn probe_one_model(
    rpc: &RpcClient,
    id: &str,
    session: &Value,
    model: &str,
) -> Result<Option<ModelOption>> {
    let reply = select_model(rpc, id, session, model).await?;
    let options = parse_session_options(&reply, "opencode");
    let Some(effort) = options.iter().find(|option| option.id == EFFORT) else {
        return Ok(None);
    };
    Ok(probe_accepted_efforts(rpc, id, &reply, effort).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effort_option_lookup_accepts_advertised_values_and_refuses_others() {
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
        assert_eq!(resolve_effort_value(option, "medium").unwrap(), "medium");
        assert_eq!(resolve_effort_value(option, "max").unwrap(), "max");
        for unadvertised in ["none", "minimal", "xhigh", "turbo"] {
            assert!(
                matches!(
                    resolve_effort_value(option, unadvertised),
                    Err(CoreError::UnsupportedOption(_))
                ),
                "{unadvertised} must be refused, not silently substituted"
            );
        }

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
        assert_eq!(resolve_effort_value(cat_option, "high").unwrap(), "high");
        assert!(matches!(
            resolve_effort_value(cat_option, "xhigh"),
            Err(CoreError::UnsupportedOption(_))
        ));
    }

    #[test]
    fn a_deepseek_effort_config_is_exposed_as_the_canonical_effort_offer() {
        let session = json!({
            "configOptions": [{
                "id": "reasoning_effort", "name": "Reasoning Effort", "type": "select",
                "currentValue": "medium",
                "options": [
                    { "value": "off", "name": "Off" },
                    { "value": "medium", "name": "Medium" },
                    { "value": "max", "name": "Max" }
                ]
            }]
        });
        let deepseek = parse_session_options(&session, "deepseek");
        assert_eq!(deepseek.len(), 1, "{deepseek:?}");
        assert_eq!(deepseek[0].id, EFFORT);
        assert_eq!(deepseek[0].label, "Reasoning Effort");
        assert_eq!(deepseek[0].values.len(), 3);
        assert!(
            deepseek[0]
                .values
                .iter()
                .any(|value| value.id == "medium" && value.default)
        );
        // Other ACP families keep the opaque config id for their general options list.
        let generic = parse_session_options(&session, "");
        assert_eq!(generic[0].id, "config:reasoning_effort");
    }

    #[test]
    fn an_open_code_effort_config_is_canonical_only_for_the_opencode_family() {
        let session = json!({
            "configOptions": [{
                "id": "effort", "name": "Effort", "category": "thought_level", "type": "select",
                "currentValue": "default",
                "options": [
                    { "value": "low", "name": "Low" },
                    { "value": "high", "name": "High" },
                    { "value": "default", "name": "Default" }
                ]
            }]
        });
        let opencode = parse_session_options(&session, "opencode");
        assert_eq!(opencode.len(), 1);
        assert_eq!(opencode[0].id, EFFORT);
        assert_eq!(opencode[0].label, "Effort");
        assert!(opencode[0].values[2].default);
        let other = parse_session_options(&session, "fx");
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].id, "config:effort");
    }
}
