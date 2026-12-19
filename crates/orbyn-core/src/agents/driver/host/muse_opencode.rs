//! Isolated engine-host RPC helpers for the Muse and OpenCode families.
//!
//! Kept outside `driver/engine_driver.rs` so family-specific RPC shapes (`models`, `usage`,
//! `limits`, `oneShot`, and attachment support) stay modular and easy to test.

use orbyn_contracts::{LimitWindow, ModelInfo, ModelOption, ModelOptionValue};
use serde_json::{Map, Value, json};

use super::acp;
use super::connection::RequestError;
use super::driver::{HostDriver, refused};
use crate::agents::driver::{ModelCatalog, ProbeDir};
use crate::agents::selection::EFFORT;
use crate::error::{CoreError, Result};

fn non_empty_str<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn string_list(value: Option<&Value>) -> Option<Vec<String>> {
    let items: Vec<String> = value?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .collect();
    (!items.is_empty()).then_some(items)
}

fn infer_window_kind(id: &str, window_minutes: Option<u64>) -> String {
    if window_minutes.is_some_and(|mins| mins >= 43_200) || id.contains("monthly") {
        "monthly".to_owned()
    } else if window_minutes.is_some_and(|mins| mins >= 10_080) || id.contains("weekly") {
        "weekly".to_owned()
    } else if window_minutes.is_some() || id.contains("rolling") || id.contains("session") {
        "session".to_owned()
    } else {
        "other".to_owned()
    }
}

/// Normalizes camelCase or snake_case host `limits` / `usage` replies into snake_case `LimitWindow` JSON.
pub(crate) fn normalize_host_limits(family: &str, reply: &Value) -> Result<Option<Value>> {
    if reply.is_null() {
        return Ok(None);
    }
    if reply.get("unavailable").and_then(Value::as_str) == Some("probeFailed") {
        let message = non_empty_str(reply, &["message"])
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{family} could not read usage limits."));
        return Err(CoreError::EngineUnavailable(message));
    }

    let windows: Vec<LimitWindow> = reply
        .get("windows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = non_empty_str(item, &["id"])?.to_owned();
            let label = non_empty_str(item, &["label"]).unwrap_or(&id).to_owned();
            let used_percent = item
                .get("usedPercent")
                .or_else(|| item.get("used_percent"))
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite())?
                .clamp(0.0, 100.0);
            let window_minutes = item
                .get("windowDurationMins")
                .or_else(|| item.get("windowMinutes"))
                .or_else(|| item.get("window_minutes"))
                .and_then(Value::as_u64);
            let resets_at = non_empty_str(item, &["resetsAt", "resets_at"]).map(str::to_owned);
            let kind = non_empty_str(item, &["kind"])
                .map(str::to_owned)
                .or_else(|| Some(infer_window_kind(&id, window_minutes)));
            let model_ids = string_list(item.get("modelIds").or_else(|| item.get("model_ids")));
            let provider_ids =
                string_list(item.get("providerIds").or_else(|| item.get("provider_ids")));
            Some(LimitWindow {
                id,
                label,
                used_percent,
                window_minutes,
                resets_at,
                kind,
                model_ids,
                provider_ids,
            })
        })
        .collect();

    if windows.is_empty() {
        return Ok(None);
    }

    let mut out = Map::new();
    out.insert("windows".into(), serde_json::to_value(&windows)?);
    if let Some(plan) = non_empty_str(reply, &["planType", "plan", "authLabel"]) {
        out.insert("planType".into(), json!(plan));
    }
    if let Some(fp) = non_empty_str(reply, &["credential_fingerprint", "credentialFingerprint"])
        .and_then(|raw| crate::agents::usage::fingerprint::normalize_fingerprint(family, raw))
    {
        out.insert("credential_fingerprint".into(), json!(fp));
    }
    if let Some(zero_spend_cap) = reply
        .get("zero_spend_cap")
        .or_else(|| reply.get("zeroSpendCap"))
        .and_then(Value::as_bool)
    {
        out.insert("zero_spend_cap".into(), json!(zero_spend_cap));
    }
    if let Some(billed_cents) = reply
        .get("billed_cents")
        .or_else(|| reply.get("billedCents"))
        .and_then(Value::as_i64)
    {
        out.insert("billed_cents".into(), json!(billed_cents));
    }
    if let Some(checked_at) = non_empty_str(reply, &["checkedAt", "checked_at"]) {
        out.insert("checked_at".into(), json!(checked_at));
    }
    Ok(Some(Value::Object(out)))
}

/// Whether `family` accepts file attachments in its host `send` payload.
pub(super) fn supports_attachments(family: &str) -> bool {
    matches!(family, "pi" | "cursor" | "muse")
}

/// Lists Muse's model catalog through the engine host using a throwaway probe folder.
pub(super) async fn muse_models(driver: &HostDriver) -> Result<Option<ModelCatalog>> {
    let connection = driver
        .pool
        .acquire()
        .await
        .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
    let probe = ProbeDir::new()?;
    let mut fields = Map::new();
    fields.insert("cwd".into(), json!(probe.path()));
    fields.insert("musePath".into(), json!(driver.program));
    super::options::insert_host_env(&mut fields, &driver.instance_env);
    match connection.request("models", Value::Object(fields)).await {
        Ok(reply) => Ok(Some(acp::catalog(&reply))),
        Err(RequestError::Unsupported(_)) => Ok(None),
        Err(error) => Err(refused(error)),
    }
}

/// Reads Muse's account-wide subscription limits through the engine host `"usage"` RPC.
pub(super) async fn muse_limits(driver: &HostDriver) -> Result<Option<Value>> {
    let connection = driver
        .pool
        .acquire()
        .await
        .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
    let mut fields = Map::new();
    super::options::insert_host_env(&mut fields, &driver.instance_env);
    match connection.request("usage", Value::Object(fields)).await {
        Ok(reply) => match reply.get("limits") {
            Some(limits) if !limits.is_null() => normalize_host_limits("muse", limits),
            Some(_) if reply.get("unavailable").is_some() => normalize_host_limits("muse", &reply),
            Some(_) => Ok(None),
            None => normalize_host_limits("muse", &reply),
        },
        Err(RequestError::Unsupported(_)) => Ok(None),
        Err(error) => Err(refused(error)),
    }
}

/// Reads OpenCode's subscription/provider limits through the engine host `"limits"` RPC.
pub(super) async fn opencode_limits(driver: &HostDriver) -> Result<Option<Value>> {
    let connection = driver
        .pool
        .acquire()
        .await
        .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
    let mut fields = json!({});
    if !driver.program.is_empty() {
        fields["opencodePath"] = json!(&driver.program);
    }
    if let Some(object) = fields.as_object_mut() {
        super::options::insert_env_options(
            object,
            super::options::filtered_opencode_host_env(&driver.instance_env),
        );
    }
    match connection.request("limits", fields).await {
        Ok(reply) => {
            if reply.is_null() {
                Ok(None)
            } else if let Some(limits) = reply.get("limits") {
                if !limits.is_null() {
                    normalize_host_limits("opencode", limits)
                } else if reply.get("unavailable").is_some() {
                    normalize_host_limits("opencode", &reply)
                } else {
                    Ok(None)
                }
            } else {
                normalize_host_limits("opencode", &reply)
            }
        }
        Err(RequestError::Unsupported(_)) => Ok(None),
        Err(error) => Err(refused(error)),
    }
}

/// Reads OpenCode's context window through the host `"usage"` RPC: the run's `runDone`
/// usage has no context figure, while the host computes `context.maxTokens` for the
/// session's model. Best effort: an unsupported, slow or failed lookup leaves the window
/// unknown and never fails the run.
pub(super) async fn opencode_context_window(
    connection: &super::connection::Connection,
    session: &str,
) -> Option<u64> {
    let reply = tokio::time::timeout(
        std::time::Duration::from_millis(1500),
        connection.request("usage", json!({ "sessionId": session })),
    )
    .await
    .ok()?
    .ok()?;
    reply
        .pointer("/context/maxTokens")
        .and_then(Value::as_u64)
        .filter(|&window| window > 0)
}

/// Runs a single-turn text completion through the engine host `"oneShot"` RPC for families
/// that support it (`"muse"` and `"opencode"`).
pub(super) async fn host_one_shot(
    driver: &HostDriver,
    prompt: &str,
    model: Option<&str>,
) -> Result<String> {
    let connection = driver
        .pool
        .acquire()
        .await
        .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
    let probe = ProbeDir::new()?;
    let mut fields = json!({
        "cwd": probe.path(),
        "prompt": prompt,
    });
    if let Some(model) = model {
        fields["model"] = json!(model);
    }
    if !driver.program.is_empty() {
        match driver.pool.family.as_str() {
            "muse" => fields["musePath"] = json!(&driver.program),
            "opencode" => fields["opencodePath"] = json!(&driver.program),
            _ => {}
        }
    }
    if let Some(object) = fields.as_object_mut() {
        match driver.pool.family.as_str() {
            "opencode" => super::options::insert_env_options(
                object,
                super::options::filtered_opencode_host_env(&driver.instance_env),
            ),
            _ => super::options::insert_host_env(object, &driver.instance_env),
        }
    }
    match connection.request("oneShot", fields).await {
        Ok(reply) => {
            let text = reply
                .get("text")
                .and_then(Value::as_str)
                .or_else(|| reply.as_str())
                .ok_or_else(|| {
                    CoreError::EngineUnavailable(
                        "The engine host returned an unexpected one-shot reply.".into(),
                    )
                })?;
            Ok(text.trim().to_owned())
        }
        Err(RequestError::Unsupported(_)) => Err(CoreError::Unsupported(
            "This engine cannot answer a one-off request.".into(),
        )),
        Err(error) => Err(refused(error)),
    }
}

/// OpenCode's native host catalog: per-model real `limit.context`, `capabilities.tools` and
/// `capabilities.input`, with `provider/id` ids and the model's variant ids as effort values.
/// Only fields the host actually reported are set; the rest stay absent.
pub(crate) fn opencode_catalog(reply: &Value) -> Vec<ModelInfo> {
    let entries = reply
        .as_array()
        .or_else(|| reply.get("models").and_then(Value::as_array))
        .into_iter()
        .flatten();
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for model in entries {
        let Some(id) = non_empty_str(model, &["id"]) else {
            continue;
        };
        let provider = non_empty_str(model, &["providerID", "providerId"]);
        let full = provider.map_or_else(|| id.to_owned(), |provider| format!("{provider}/{id}"));
        if !seen.insert(full.clone()) {
            continue;
        }
        let efforts: Vec<ModelOptionValue> = model
            .get("efforts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|effort| {
                let id = effort
                    .as_str()
                    .or_else(|| effort.get("id").and_then(Value::as_str))?
                    .trim();
                if id.is_empty() {
                    return None;
                }
                Some(ModelOptionValue {
                    id: id.to_owned(),
                    label: effort
                        .get("label")
                        .and_then(Value::as_str)
                        .unwrap_or(id)
                        .to_owned(),
                    default: effort.get("isDefault").and_then(Value::as_bool) == Some(true),
                    description: None,
                })
            })
            .collect();
        let options = if efforts.is_empty() {
            Vec::new()
        } else {
            vec![ModelOption {
                id: EFFORT.to_owned(),
                label: "Effort".to_owned(),
                values: efforts,
            }]
        };
        let capabilities = model.get("capabilities");
        let input_modalities = capabilities
            .and_then(|capabilities| capabilities.get("input"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let context_window = model
            .get("limit")
            .and_then(|limit| limit.get("context"))
            .and_then(Value::as_u64)
            .filter(|window| *window > 0);
        let supports_tools = capabilities
            .and_then(|capabilities| capabilities.get("tools"))
            .and_then(Value::as_bool);
        let label = non_empty_str(model, &["name"]).map_or_else(|| full.clone(), str::to_owned);
        let is_default = model
            .get("default")
            .or_else(|| model.get("isDefault"))
            .and_then(Value::as_bool)
            == Some(true);
        out.push(ModelInfo {
            id: full,
            label,
            description: None,
            is_default,
            custom: false,
            options,
            input_modalities,
            context_window,
            supports_tools,
            upgrade: None,
        });
    }
    out
}

/// Lists OpenCode's native host models with their reported limits and capabilities. A host
/// that does not offer `models` returns `None` so the caller keeps the existing ACP list.
pub(super) async fn opencode_models(driver: &HostDriver) -> Result<Option<ModelCatalog>> {
    let connection = driver
        .pool
        .acquire()
        .await
        .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
    let probe = ProbeDir::new()?;
    let mut fields = json!({ "cwd": probe.path() });
    if !driver.program.is_empty() {
        fields["opencodePath"] = json!(&driver.program);
    }
    if let Some(object) = fields.as_object_mut() {
        super::options::insert_env_options(
            object,
            super::options::filtered_opencode_host_env(&driver.instance_env),
        );
    }
    match connection.request("models", fields).await {
        Ok(reply) => {
            let models = opencode_catalog(&reply);
            Ok((!models.is_empty()).then(|| ModelCatalog::engine(models)))
        }
        Err(RequestError::Unsupported(_)) => Ok(None),
        Err(error) => Err(refused(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opencode_native_models_map_reported_context_tools_input_and_efforts_only() {
        let models = opencode_catalog(&json!([{
            "id": "big-pickle",
            "providerID": "opencode",
            "name": "Big Pickle",
            "efforts": ["low", "high"],
            "capabilities": { "tools": true, "input": ["text", "image"] },
            "limit": { "context": 1048576, "output": 524288 },
            "default": true,
        }, {
            "id": "bare",
            "providerID": "p",
            "name": "Bare",
            "efforts": [],
        }]));
        assert_eq!(models.len(), 2);
        let first = &models[0];
        assert_eq!(first.id, "opencode/big-pickle");
        assert_eq!(first.label, "Big Pickle");
        assert!(first.is_default);
        assert_eq!(first.context_window, Some(1_048_576));
        assert_eq!(first.supports_tools, Some(true));
        assert_eq!(first.input_modalities, ["text", "image"]);
        assert_eq!(first.options[0].id, EFFORT);
        assert_eq!(
            first.options[0]
                .values
                .iter()
                .map(|value| value.id.as_str())
                .collect::<Vec<_>>(),
            ["low", "high"]
        );
        let bare = &models[1];
        assert_eq!(bare.id, "p/bare");
        assert_eq!(
            bare.context_window, None,
            "unreported context stays absent, never guessed"
        );
        assert_eq!(
            bare.supports_tools, None,
            "unreported tool capability stays absent"
        );
        assert!(bare.input_modalities.is_empty());
        assert!(!bare.is_default);
    }

    #[test]
    fn host_models_map_reported_context_tools_and_input_and_leave_absent_elsewhere() {
        let catalog = acp::catalog(&json!({ "models": [
            { "id": "reported", "name": "Reported", "contextWindow": 200000, "supportsTools": true, "inputModalities": ["text"] },
            { "id": "bare", "name": "Bare" }
        ] }));
        assert_eq!(catalog.models[0].context_window, Some(200_000));
        assert_eq!(catalog.models[0].supports_tools, Some(true));
        assert_eq!(catalog.models[0].input_modalities, ["text"]);
        assert_eq!(catalog.models[1].context_window, None);
        assert_eq!(
            catalog.models[1].supports_tools, None,
            "absence is not a no"
        );
    }

    #[test]
    fn normalize_host_limits_handles_opencode_and_muse_shapes() {
        let opencode = normalize_host_limits(
            "opencode",
            &json!({
                "plan": "go",
                "credentialFingerprint": "raw-token-marker",
                "zeroSpendCap": true,
                "billedCents": 1200,
                "windows": [{
                    "id": "go_rolling",
                    "usedPercent": 42.5,
                    "windowMinutes": 300,
                    "resetsAt": "2027-01-15T08:00:00Z",
                    "modelIds": ["openai/gpt-5"],
                    "providerIds": ["openai"]
                }]
            }),
        )
        .unwrap()
        .unwrap();
        assert_eq!(opencode["planType"], "go");
        assert_eq!(opencode["zero_spend_cap"], true);
        assert_eq!(opencode["billed_cents"], 1200);
        assert!(
            opencode["credential_fingerprint"]
                .as_str()
                .unwrap()
                .starts_with("opencode:fp:")
        );
        assert!(!opencode.to_string().contains("raw-token-marker"));
        assert_eq!(opencode["windows"][0]["label"], "go_rolling");
        assert_eq!(opencode["windows"][0]["used_percent"], 42.5);
        assert_eq!(opencode["windows"][0]["window_minutes"], 300);
        assert_eq!(opencode["windows"][0]["kind"], "session");
        assert_eq!(opencode["windows"][0]["model_ids"], json!(["openai/gpt-5"]));
        assert_eq!(opencode["windows"][0]["provider_ids"], json!(["openai"]));

        let muse = normalize_host_limits(
            "muse",
            &json!({
                "authLabel": "tier-1",
                "windows": [
                    { "id": "session", "kind": "session", "label": "Session", "usedPercent": 15.0, "windowDurationMins": 300, "resetsAt": "2027-01-15T08:00:00Z" },
                    { "id": "weekly", "kind": "weekly", "label": "Weekly", "usedPercent": 110.0, "windowDurationMins": 10080 }
                ]
            }),
        )
        .unwrap()
        .unwrap();
        assert_eq!(muse["planType"], "tier-1");
        assert_eq!(muse["windows"][0]["kind"], "session");
        assert_eq!(muse["windows"][1]["used_percent"], 100.0);

        let err = normalize_host_limits(
            "opencode",
            &json!({ "unavailable": "probeFailed", "message": "boom" }),
        )
        .unwrap_err();
        assert!(matches!(err, CoreError::EngineUnavailable(msg) if msg == "boom"));
        assert!(
            normalize_host_limits(
                "opencode",
                &json!({ "unavailable": "unsupported", "windows": [] })
            )
            .unwrap()
            .is_none()
        );
    }
}
