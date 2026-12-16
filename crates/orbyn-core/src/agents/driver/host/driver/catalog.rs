use std::path::Path;

use serde_json::{Value, json};

use super::*;
use crate::agents::driver::host::acp;
use crate::agents::driver::host::connection::{Connection, RequestError};
use crate::agents::driver::host::frames::ErrorKind;
use crate::agents::driver::host::outcome::HOST_STOPPED;
use crate::agents::driver::{ModelCatalog, ProbeDir, RunSpec};
use crate::agents::engines::probe::{fx_probe, kiro_probe};
use crate::error::{CoreError, Result};

pub(super) fn has_bundled_cursor_sdk(host_program: &Path) -> bool {
    let Some(host_dir) = host_program.parent() else {
        return false;
    };
    [
        "sdk/node_modules/@cursor/sdk",
        "../Resources/sdk/node_modules/@cursor/sdk",
        "../node_modules/@cursor/sdk",
    ]
    .iter()
    .any(|rel| host_dir.join(rel).exists())
}

pub(super) fn cursor_catalog(value: &Value) -> ModelCatalog {
    use orbyn_contracts::{ModelInfo, ModelOption, ModelOptionValue};

    let models = value
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let id = model.get("id").and_then(Value::as_str)?.to_owned();
            let variants = model.get("variants").and_then(Value::as_array);
            let mut default_variant = false;
            let mut default_params: Vec<(&str, &str)> = Vec::new();
            for variant in variants.into_iter().flatten() {
                if variant.get("isDefault").and_then(Value::as_bool) == Some(true) {
                    default_variant = true;
                    for param in variant
                        .get("params")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        if let (Some(pid), Some(pval)) = (
                            param.get("id").and_then(Value::as_str),
                            param.get("value").and_then(Value::as_str),
                        ) {
                            default_params.push((pid, pval));
                        }
                    }
                }
            }
            let options = match model.get("parameters").and_then(Value::as_array) {
                Some(parameters) => parameters
                    .iter()
                    .filter_map(|param| {
                        let param_id = param.get("id").and_then(Value::as_str)?.to_owned();
                        let param_label = param
                            .get("displayName")
                            .or_else(|| param.get("label"))
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .unwrap_or_else(|| param_id.clone());
                        let values: Vec<ModelOptionValue> = param
                            .get("values")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(|val| {
                                let val_id = val
                                    .get("value")
                                    .or_else(|| val.get("id"))
                                    .and_then(Value::as_str)?
                                    .to_owned();
                                let val_label = val
                                    .get("displayName")
                                    .or_else(|| val.get("label"))
                                    .and_then(Value::as_str)
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| val_id.clone());
                                let default = val.get("isDefault").and_then(Value::as_bool)
                                    == Some(true)
                                    || default_params
                                        .iter()
                                        .any(|(pid, pval)| *pid == param_id && *pval == val_id);
                                Some(ModelOptionValue {
                                    id: val_id,
                                    label: val_label,
                                    default,
                                    description: val
                                        .get("description")
                                        .and_then(Value::as_str)
                                        .map(str::to_owned),
                                })
                            })
                            .collect();
                        (!values.is_empty()).then_some(ModelOption {
                            id: param_id,
                            label: param_label,
                            values,
                        })
                    })
                    .collect(),
                None => acp::efforts_option(model),
            };
            let is_default =
                model.get("isDefault").and_then(Value::as_bool) == Some(true) || default_variant;
            Some(ModelInfo {
                label: model
                    .get("displayName")
                    .or_else(|| model.get("name"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| id.clone()),
                description: model
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                is_default,
                custom: false,
                options,
                input_modalities: Vec::new(),
                upgrade: None,
                id,
            })
        })
        .collect();
    ModelCatalog::engine(models)
}

pub(super) fn has_cursor_login_env() -> bool {
    std::env::var_os("CURSOR_API_KEY").is_some_and(|value| !value.is_empty())
        || !crate::host::child_env::inherited_login("cursor")
            .0
            .is_empty()
}

/// A request that failed, as the error `start_run` returns.
pub(in crate::agents::driver::host) fn refused(error: RequestError) -> CoreError {
    match error {
        RequestError::Closed => CoreError::EngineUnavailable(HOST_STOPPED.to_owned()),
        RequestError::Unsupported(kind) => {
            CoreError::EngineUnavailable(format!("The engine host does not offer {kind}."))
        }
        RequestError::Failed(error) => match error.effective_kind() {
            ErrorKind::SessionLost => CoreError::SessionLost,
            ErrorKind::Unsupported => CoreError::EngineUnavailable(
                "The engine host cannot restrict this run, so it was not started.".to_owned(),
            ),
            _ => CoreError::EngineUnavailable(
                error
                    .message_text()
                    .unwrap_or("The engine host refused the request.")
                    .to_owned(),
            ),
        },
    }
}

/// An `open` that failed, as the error `start_run` returns. ACP's mapping is one place
/// (`acp::open_failed`) so a later status hook is a one-line change.
pub(super) fn begin_failed(
    family: &str,
    resume: bool,
    engine_id: &str,
    error: RequestError,
) -> CoreError {
    if family == "cursor"
        && let RequestError::Failed(host_error) = &error
        && host_error.effective_kind() == ErrorKind::Auth
    {
        return CoreError::EngineUnavailable(
            "API key required. Save a Cursor API key under API key storage and try again."
                .to_owned(),
        );
    }
    if family != "acp" {
        return refused(error);
    }
    let failed = match &error {
        RequestError::Failed(error) => Some(error),
        _ => None,
    };
    if let Some(error) = failed {
        let kind = error.effective_kind();
        // A resume an agent does not implement is the same sentence the Rust driver gives.
        if resume && kind == ErrorKind::Unsupported {
            return CoreError::Unsupported("This agent cannot resume its saved session.".into());
        }
        return acp::open_failed(engine_id, kind, error.message_text());
    }
    refused(error)
}

pub(super) enum BeginError {
    Open(RequestError),
    Send(RequestError),
}

impl BeginError {
    pub(super) fn sdk_missing(&self) -> bool {
        match self {
            Self::Open(error) | Self::Send(error) => error.sdk_missing(),
        }
    }
}

/// A `send` that failed, as the error `start_run` returns.
pub(super) fn send_failed(family: &str, engine_id: &str, error: RequestError) -> CoreError {
    if let RequestError::Failed(host_error) = &error {
        match host_error.effective_kind() {
            ErrorKind::Unsupported => {
                return CoreError::Unsupported(
                    host_error
                        .message_text()
                        .unwrap_or("This provider does not support this request.")
                        .to_owned(),
                );
            }
            ErrorKind::InvalidRequest => {
                return CoreError::Invalid(
                    host_error
                        .message_text()
                        .unwrap_or("Invalid request.")
                        .to_owned(),
                );
            }
            _ => {}
        }
    }
    begin_failed(family, false, engine_id, error)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn begin(
    connection: &Arc<Connection>,
    family: &str,
    spec: &RunSpec,
    options: (Value, Value),
    confinement: Option<Value>,
    send_id: u64,
    message_id: &str,
    resume_at: Option<&str>,
) -> std::result::Result<(Value, Value), BeginError> {
    let operation = if spec.resume.is_some() {
        "resume"
    } else {
        "create"
    };
    let (open_options, send_options) = options;
    let mut open = json!({
        "operation": operation,
        "sessionId": spec.run_id,
        "cwd": spec.cwd,
        "options": open_options,
    });
    if let Some(resume) = &spec.resume {
        open["engineSessionId"] = json!(resume);
    }
    // Only a resume can rewind, and only the Claude family has this field. A create or
    // another family never carries a stale point.
    if operation == "resume"
        && let Some(resume_at) = resume_at
    {
        open["resumeAt"] = json!(resume_at);
    }
    if let Some(confinement) = confinement {
        open["confinement"] = confinement;
    }
    let opened = connection
        .request("open", open)
        .await
        .map_err(BeginError::Open)?;
    let raw_text = HostDriver::message(family, spec);
    let text = if family == "claude" && spec.kind == RunKind::Turn {
        crate::agents::driver::claude::args::apply_effort_prompt(raw_text, spec.effort.as_deref())
    } else {
        raw_text.to_owned()
    };
    let message = if crate::agents::driver::host::muse_opencode::supports_attachments(family)
        && !spec.attachments.is_empty()
    {
        let attachments: Vec<String> = spec
            .attachments
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        json!({
            "text": text,
            "attachments": attachments,
        })
    } else {
        json!(text)
    };
    let accepted = connection
        .request_accepting(
            send_id,
            "send",
            json!({
                "sessionId": spec.run_id,
                "message": message,
                "messageId": message_id,
                "options": send_options,
            }),
            send_id,
        )
        .await
        .map_err(BeginError::Send)?;
    Ok((opened, accepted))
}

/// Maps each engine-host family's advertised capabilities (`engine-host/src/families/*.mjs`)
/// onto `EngineCapabilities`.
pub(super) fn apply_host_family_capabilities(
    family: &str,
    capabilities: &mut orbyn_contracts::EngineCapabilities,
) {
    match family {
        "claude" => {
            capabilities.background_tasks = true;
            capabilities.stop_task = true;
            capabilities.steer = true;
            capabilities.fork = true;
            capabilities.revert = true;
        }
        "codex" => {
            capabilities.background_tasks = true;
            capabilities.stop_task = false;
            capabilities.steer = true;
            capabilities.fork = true;
            capabilities.revert = true;
        }
        "opencode" => {
            capabilities.background_tasks = true;
            capabilities.stop_task = true;
            capabilities.steer = true;
            capabilities.fork = true;
            capabilities.revert = false;
        }
        "pi" => {
            capabilities.background_tasks = false;
            capabilities.stop_task = false;
            capabilities.steer = true;
            capabilities.fork = true;
            capabilities.revert = true;
        }
        "cursor" => {
            capabilities.background_tasks = true;
            capabilities.stop_task = true;
            capabilities.steer = true;
            capabilities.fork = false;
            capabilities.revert = true;
        }
        "muse" | "acp" => {
            capabilities.background_tasks = false;
            capabilities.stop_task = false;
            capabilities.steer = true;
            capabilities.fork = false;
            capabilities.revert = false;
        }
        _ => {}
    }
}

impl HostDriver {
    pub(super) async fn acp_models(
        &self,
        agent: &acp::HostAcpAgent,
    ) -> Result<Option<ModelCatalog>> {
        if agent.id == "fx" {
            let program = agent.resolved()?.path.to_string_lossy().into_owned();
            if let Some(catalog) = fx_probe::probe_fx_models(&program).await? {
                return Ok(Some(catalog));
            }
        }
        if agent.id == "kiro" {
            let program = agent.resolved()?.path.to_string_lossy().into_owned();
            let args = if !agent.args.is_empty() {
                agent.args.clone()
            } else {
                agent.known.map_or_else(Vec::new, |k| {
                    k.args.iter().map(|a| (*a).to_owned()).collect()
                })
            };
            if let Some(catalog) = kiro_probe::probe_kiro_catalog(&program, &args).await {
                return Ok(Some(catalog));
            }
        }
        let engine = self.inner.descriptor().id;
        let connection = self
            .pool
            .acquire()
            .await
            .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
        // A live run's session answers for its own catalog; without one the host starts a
        // throwaway agent in a private folder, as the Rust driver's probe does.
        let _probe;
        let fields = match self.pool.open_session(&engine) {
            Some(session) => json!({ "sessionId": session }),
            None => {
                _probe = ProbeDir::new()?;
                agent.probe_fields(_probe.path())?
            }
        };
        match connection.request("models", fields).await {
            Ok(reply) => Ok(Some(acp::catalog(&reply))),
            Err(RequestError::Unsupported(_)) => Ok(None),
            Err(error) => Err(refused(error)),
        }
    }
}
