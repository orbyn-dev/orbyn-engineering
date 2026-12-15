//! Isolated engine-host RPC helpers for the Muse and OpenCode families.
//!
//! Kept outside `driver/engine_driver.rs` so family-specific RPC shapes (`models`, `usage`,
//! `limits`, `oneShot`, and attachment support) stay modular and easy to test.

use serde_json::{Value, json};

use super::acp;
use super::connection::RequestError;
use super::driver::{HostDriver, refused};
use crate::agents::driver::{ModelCatalog, ProbeDir};
use crate::error::{CoreError, Result};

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
    let fields = json!({
        "cwd": probe.path(),
        "musePath": driver.program,
    });
    match connection.request("models", fields).await {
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
    match connection.request("usage", json!({})).await {
        Ok(reply) => Ok(reply
            .get("limits")
            .filter(|limits| !limits.is_null())
            .cloned()),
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
    match connection.request("limits", fields).await {
        Ok(reply) => {
            if reply.is_null() {
                Ok(None)
            } else if let Some(limits) = reply.get("limits") {
                Ok((!limits.is_null()).then(|| limits.clone()))
            } else {
                Ok(Some(reply))
            }
        }
        Err(RequestError::Unsupported(_)) => Ok(None),
        Err(error) => Err(refused(error)),
    }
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
