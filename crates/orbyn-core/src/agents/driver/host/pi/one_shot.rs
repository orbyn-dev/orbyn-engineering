//! Pi host option mapping (`runtimeMode`, `serviceTier`) and tool-free `one_shot`
//! text generation (`pi --mode rpc --no-session --offline --no-extensions --no-tools`).

use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::PermissionMode;
use serde_json::{Map, Value, json};

use crate::agents::driver::host::connection::RequestError;
use crate::agents::driver::host::frames::ErrorKind;
use crate::agents::driver::host::outcome::HOST_STOPPED;
use crate::agents::driver::host::pool::Pool;
use crate::agents::driver::{ProbeDir, RunSpec};
use crate::error::{CoreError, Result};

/// Maps Orbyn's permission mode to Pi's host `runtimeMode` (`supervised` / `auto-edits` / `full-access`).
pub(in crate::agents::driver::host) fn runtime_mode(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Supervised | PermissionMode::Auto => "supervised",
        PermissionMode::AutoEdits => "auto-edits",
        PermissionMode::FullAccess | PermissionMode::NoApprovals => "full-access",
    }
}

/// Optional `serviceTier` selection forwarded to Pi (`serviceTier` or `service_tier`).
pub(in crate::agents::driver::host) fn service_tier(spec: &RunSpec) -> Option<&str> {
    spec.options
        .get("serviceTier")
        .or_else(|| spec.options.get("service_tier"))
        .map(String::as_str)
        .map(str::trim)
        .filter(|tier| !tier.is_empty())
}

fn map_error(error: RequestError) -> CoreError {
    match error {
        RequestError::Closed => CoreError::EngineUnavailable(HOST_STOPPED.to_owned()),
        RequestError::Unsupported(kind) => {
            CoreError::Unsupported(format!("The engine host does not offer {kind}."))
        }
        RequestError::Failed(error) => match error.effective_kind() {
            ErrorKind::SessionLost => CoreError::SessionLost,
            ErrorKind::Unsupported => CoreError::Unsupported(
                error
                    .message_text()
                    .unwrap_or("The engine host does not support this request.")
                    .to_owned(),
            ),
            ErrorKind::InvalidRequest => CoreError::Invalid(
                error
                    .message_text()
                    .unwrap_or("The engine host refused the request.")
                    .to_owned(),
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

/// Runs a single-turn, tool-free `one_shot` text generation through the Pi engine host.
#[allow(clippy::too_many_arguments)]
pub(in crate::agents::driver::host) async fn one_shot(
    pool: &Arc<Pool>,
    program: &str,
    args: &[String],
    prompt: &str,
    model: Option<&str>,
    effort: Option<&str>,
    cwd: Option<&Path>,
    env: &std::collections::BTreeMap<String, String>,
) -> Result<String> {
    if !args.is_empty() {
        crate::agents::engines::pi_args::check(args)?;
    }
    let connection = pool
        .acquire()
        .await
        .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
    let probe;
    let effective_cwd = match cwd {
        Some(dir) => dir,
        None => {
            probe = ProbeDir::new()?;
            probe.path()
        }
    };
    let mut fields = Map::new();
    fields.insert("prompt".into(), json!(prompt));
    fields.insert("piPath".into(), json!(program));
    fields.insert("cwd".into(), json!(effective_cwd));
    if !args.is_empty() {
        fields.insert("args".into(), json!(args));
    }
    if let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) {
        fields.insert("model".into(), json!(model));
    }
    if let Some(effort) = effort.map(str::trim).filter(|e| !e.is_empty()) {
        fields.insert("effort".into(), json!(effort));
    }
    super::super::options::insert_env_options(&mut fields, env.clone());
    let reply = connection
        .request("one_shot", Value::Object(fields))
        .await
        .map_err(map_error)?;
    reply
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| CoreError::EngineUnavailable("Pi one_shot returned no text.".into()))
}
