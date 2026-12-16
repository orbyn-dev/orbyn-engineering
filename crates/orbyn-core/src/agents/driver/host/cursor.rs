//! Cursor / Grok Build (`@cursor/sdk 1.5.5`) engine-host operations.
//!
//! Keeps Cursor-specific option mapping, limits parsing, checkpoint rewind (`rollback`),
//! background shell `stopTask`, `one_shot`, skills discovery, and Option B per-instance
//! browser sign-in isolated from the shared host driver.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{CursorAuthLoginStart, CursorAuthStatus, LimitWindow, PermissionMode};
use serde_json::{Map, Value, json};

use super::connection::{Connection, RequestError};
use super::frames::ErrorKind;
use super::outcome::HOST_STOPPED;
use super::pool::Pool;
use crate::agents::driver::{MCP_SERVER_NAME, RunSpec};
use crate::error::{CoreError, Result};

const AUTH_LOGIN_URL_TIMEOUT: Duration = Duration::from_secs(15);

/// Validates a per-instance identifier (1..=128 safe path chars, matching `cursorAuth.mjs`).
pub fn validate_instance_id(instance_id: Option<&str>) -> Result<Option<String>> {
    let Some(raw) = instance_id.map(str::trim).filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    if raw.len() > 128
        || raw == "."
        || raw == ".."
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(CoreError::Invalid(
            "instance_id must be 1 to 128 safe path characters.".into(),
        ));
    }
    Ok(Some(raw.to_owned()))
}

/// Returns true when `<auth_dir>/instances/<id|default>/auth.json` holds an unexpired Option B key.
pub fn has_saved_browser_auth(auth_dir: &Path, instance_id: Option<&str>) -> bool {
    let Ok(id) = validate_instance_id(instance_id) else {
        return false;
    };
    let path = auth_dir
        .join("instances")
        .join(id.as_deref().unwrap_or("default"))
        .join("auth.json");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return false;
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    if parsed.get("version").and_then(Value::as_u64) != Some(1) {
        return false;
    }
    if parsed
        .get("apiKey")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return false;
    }
    if let Some(expires_at_ms) = parsed.get("apiKeyExpiresAtMs").and_then(Value::as_u64) {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        if expires_at_ms <= now_ms {
            return false;
        }
    }
    true
}

/// Resolves `<auth_dir>/instances/<id|default>` without creating directories on disk.
pub fn instance_state_dir(auth_dir: &Path, instance_id: Option<&str>) -> Option<PathBuf> {
    let id = validate_instance_id(instance_id).ok()?;
    Some(
        auth_dir
            .join("instances")
            .join(id.as_deref().unwrap_or("default")),
    )
}

/// Ensures the per-instance Cursor auth state directory exists under `data_dir` with `0o700`.
pub fn ensure_state_dir(data_dir: &Path, instance_id: Option<&str>) -> Result<PathBuf> {
    let id = validate_instance_id(instance_id)?;
    let dir = data_dir
        .join("cursor-auth")
        .join("instances")
        .join(id.as_deref().unwrap_or("default"));
    std::fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

fn parse_bool_option(spec: &RunSpec, keys: &[&str]) -> Option<bool> {
    for key in keys {
        if let Some(value) = spec.options.get(*key) {
            match value.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => return Some(true),
                "false" | "0" | "no" => return Some(false),
                _ => {}
            }
        }
    }
    None
}

/// Builds `open` / `send` options for `@cursor/sdk 1.5.5`.
pub fn open_options(spec: &RunSpec, instance_id: Option<&str>, state_dir: Option<&Path>) -> Value {
    let mut options = Map::new();
    if let Some(model) = &spec.model {
        options.insert("model".into(), json!({ "id": model }));
    }
    let mode = match spec
        .options
        .get(crate::agents::selection::MODE)
        .map(String::as_str)
    {
        Some("plan") => "plan",
        _ => "agent",
    };
    options.insert("mode".into(), json!(mode));

    let full_access = matches!(
        spec.mode,
        PermissionMode::FullAccess | PermissionMode::NoApprovals
    );
    let runtime_mode = if full_access {
        "full-access"
    } else {
        "supervised"
    };
    let auto_review =
        parse_bool_option(spec, &["autoReview", "auto_review"]).unwrap_or(!full_access);
    let sandbox_enabled = if full_access {
        false
    } else if cfg!(windows) && auto_review {
        // Windows SDK has no filesystem sandbox; disable default only when autoReview gates runs.
        false
    } else {
        true
    };
    options.insert("runtimeMode".into(), json!(runtime_mode));
    options.insert("autoReview".into(), json!(auto_review));
    options.insert(
        "expandWorkspaceMcp".into(),
        json!(full_access && !auto_review && !sandbox_enabled),
    );
    options.insert(
        "local".into(),
        json!({ "sandboxOptions": { "enabled": sandbox_enabled } }),
    );
    if let Some(url) = &spec.mcp_url {
        options.insert(
            "mcpServers".into(),
            json!({ (MCP_SERVER_NAME): { "type": "http", "url": url } }),
        );
    }
    if let Some(id) = instance_id.filter(|id| !id.is_empty()) {
        options.insert("instanceId".into(), json!(id));
    }
    if let Some(dir) = state_dir {
        options.insert("stateDir".into(), json!(dir));
    }
    Value::Object(options)
}

async fn acquire(pool: &Arc<Pool>) -> Result<Arc<Connection>> {
    pool.acquire()
        .await
        .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))
}

fn str_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn instance_fields(instance_id: Option<&str>, state_dir: Option<&Path>) -> Map<String, Value> {
    let mut fields = Map::new();
    if let Some(id) = instance_id.filter(|id| !id.is_empty()) {
        fields.insert("instanceId".into(), json!(id));
    }
    if let Some(dir) = state_dir {
        fields.insert("stateDir".into(), json!(dir));
    }
    fields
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

/// Parses an `engine-host` `limits` reply into the normalized JSON shape expected by
/// `agents::usage::limits::limit_windows` and `EngineLimits`.
pub fn parse_limits_reply(reply: &Value) -> Result<Option<Value>> {
    let windows: Vec<LimitWindow> = reply
        .get("windows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.to_owned();
            let label = item
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_owned();
            let used_percent = item
                .get("usedPercent")
                .or_else(|| item.get("used_percent"))
                .and_then(Value::as_f64)?;
            let window_minutes = item
                .get("windowDurationMins")
                .or_else(|| item.get("window_minutes"))
                .and_then(Value::as_u64);
            let resets_at = item
                .get("resetsAt")
                .or_else(|| item.get("resets_at"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            Some(LimitWindow {
                id,
                label,
                used_percent: used_percent.clamp(0.0, 100.0),
                window_minutes,
                resets_at,
                kind: Some("monthly".into()),
                model_ids: None,
                provider_ids: None,
            })
        })
        .collect();

    if windows.is_empty() {
        return match reply.get("unavailable").and_then(Value::as_str) {
            Some("probeFailed") => Err(CoreError::EngineUnavailable(
                reply
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Cursor could not read usage limits.")
                    .to_owned(),
            )),
            _ => Ok(None),
        };
    }

    let mut out = Map::new();
    out.insert("windows".into(), serde_json::to_value(&windows)?);
    if let Some(cents) = reply
        .get("billedCents")
        .or_else(|| reply.get("billed_cents"))
        .and_then(Value::as_i64)
    {
        out.insert("billed_cents".into(), json!(cents));
    }
    if let Some(period) = reply.get("period").filter(|v| v.is_object()) {
        out.insert("period".into(), period.clone());
    }
    if let Some(checked_at) = reply
        .get("checkedAt")
        .or_else(|| reply.get("checked_at"))
        .and_then(Value::as_str)
    {
        out.insert("checked_at".into(), json!(checked_at));
    }
    if let Some(fp) = reply
        .get("credentialFingerprint")
        .or_else(|| reply.get("credential_fingerprint"))
        .and_then(Value::as_str)
        .and_then(|raw| crate::agents::usage::fingerprint::normalize_fingerprint("cursor", raw))
    {
        out.insert("credential_fingerprint".into(), json!(fp));
    }
    Ok(Some(Value::Object(out)))
}

/// Calls the `limits` RPC on the Cursor engine host.
pub(in crate::agents::driver::host) async fn limits(
    pool: &Arc<Pool>,
    instance_id: Option<&str>,
    state_dir: Option<&Path>,
) -> Result<Option<Value>> {
    let connection = acquire(pool).await?;
    let fields = Value::Object(instance_fields(instance_id, state_dir));
    match connection.request("limits", fields).await {
        Ok(reply) => parse_limits_reply(&reply),
        Err(RequestError::Unsupported(_)) => Ok(None),
        Err(error) => Err(map_error(error)),
    }
}

/// Resolves the per-instance `state_dir` from `driver.cursor_auth_dir` and calls `limits`.
pub(in crate::agents::driver::host) async fn limits_for(
    driver: &super::driver::HostDriver,
) -> Result<Option<Value>> {
    let dir = driver
        .cursor_auth_dir
        .as_deref()
        .and_then(|base| instance_state_dir(base, driver.instance_id.as_deref()));
    limits(&driver.pool, driver.instance_id.as_deref(), dir.as_deref()).await
}

async fn close_session(connection: &Connection, session_id: &str) {
    let _ = connection
        .request("closeSession", json!({ "sessionId": session_id }))
        .await;
}

/// Rewinds an idle Cursor session to `before_turn` via an ephemeral resumed host session.
pub(in crate::agents::driver::host) async fn revert_session(
    pool: &Arc<Pool>,
    cwd: &Path,
    session: &str,
    before_turn: &str,
    instance_id: Option<&str>,
    state_dir: Option<&Path>,
) -> Result<Option<String>> {
    let connection = acquire(pool).await?;
    let session_id = format!("cursor-rollback-{}", crate::util::new_id());
    let mut open_options = instance_fields(instance_id, state_dir);
    open_options.insert("autoReview".into(), json!(true));
    if cfg!(windows) {
        open_options.insert(
            "local".into(),
            json!({ "sandboxOptions": { "enabled": false } }),
        );
    }
    let open = json!({
        "operation": "resume",
        "sessionId": session_id,
        "engineSessionId": session,
        "cwd": cwd,
        "options": Value::Object(open_options),
    });
    if let Err(error) = connection.request("open", open).await {
        close_session(&connection, &session_id).await;
        return Err(map_error(error));
    }
    let reply = connection
        .request(
            "rollback",
            json!({ "sessionId": session_id, "toTurn": before_turn }),
        )
        .await;
    close_session(&connection, &session_id).await;
    let reply = reply.map_err(map_error)?;
    if !reply.get("ok").and_then(Value::as_bool).unwrap_or(false) {
        return Err(CoreError::EngineUnavailable(
            "Cursor refused to roll back the session.".into(),
        ));
    }
    Ok(None)
}

/// Stops a running Cursor background shell on `session_id`.
pub async fn stop_task(
    pool: &Arc<Pool>,
    session_id: &str,
    task_id: &str,
    wait: bool,
) -> Result<bool> {
    let connection = acquire(pool).await?;
    let reply = connection
        .request(
            "stopTask",
            json!({ "sessionId": session_id, "taskId": task_id, "wait": wait }),
        )
        .await
        .map_err(map_error)?;
    Ok(reply
        .get("stopped")
        .and_then(Value::as_bool)
        .unwrap_or(false))
}

/// Runs a single-turn `one_shot` text generation through the Cursor engine host.
pub(in crate::agents::driver::host) async fn one_shot(
    pool: &Arc<Pool>,
    prompt: &str,
    model: Option<&str>,
    cwd: Option<&Path>,
    instance_id: Option<&str>,
    state_dir: Option<&Path>,
) -> Result<String> {
    let connection = acquire(pool).await?;
    let mut fields = instance_fields(instance_id, state_dir);
    fields.insert("prompt".into(), json!(prompt));
    if let Some(model) = model.filter(|m| !m.is_empty()) {
        fields.insert("model".into(), json!(model));
    }
    if let Some(cwd) = cwd {
        fields.insert("cwd".into(), json!(cwd));
    }
    let reply = connection
        .request("one_shot", Value::Object(fields))
        .await
        .map_err(map_error)?;
    reply
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| CoreError::EngineUnavailable("Cursor one_shot returned no text.".into()))
}

/// Discovers Cursor skills from the workspace and user skill directories via `engine-host`.
pub async fn skills(pool: &Arc<Pool>, cwd: Option<&Path>) -> Result<Vec<Value>> {
    let connection = acquire(pool).await?;
    let mut fields = Map::new();
    if let Some(cwd) = cwd {
        fields.insert("cwd".into(), json!(cwd));
    }
    let reply = connection
        .request("skills", Value::Object(fields))
        .await
        .map_err(map_error)?;
    Ok(reply
        .get("skills")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

fn parse_auth_status(reply: &Value, fallback_instance_id: Option<&str>) -> CursorAuthStatus {
    CursorAuthStatus {
        status: str_field(reply, "status").unwrap_or_else(|| "logged_out".into()),
        source: str_field(reply, "source").unwrap_or_else(|| "none".into()),
        instance_id: str_field(reply, "instanceId")
            .or_else(|| fallback_instance_id.map(str::to_owned)),
        email: str_field(reply, "email"),
        backend_url: str_field(reply, "backendUrl"),
        api_key_expires_at_ms: reply.get("apiKeyExpiresAtMs").and_then(Value::as_u64),
        login_url: str_field(reply, "loginUrl"),
    }
}

/// Queries Option B per-instance Cursor auth status. Never returns API keys or tokens.
pub async fn auth_status(
    pool: &Arc<Pool>,
    instance_id: Option<&str>,
    state_dir: Option<&Path>,
) -> Result<CursorAuthStatus> {
    let connection = acquire(pool).await?;
    let reply = connection
        .request(
            "auth/status",
            Value::Object(instance_fields(instance_id, state_dir)),
        )
        .await
        .map_err(map_error)?;
    Ok(parse_auth_status(&reply, instance_id))
}

/// Starts a per-instance Cursor browser sign-in flow and returns as soon as the host
/// emits the `loginUrl` auth frame or completes immediately.
pub async fn auth_login(
    pool: &Arc<Pool>,
    instance_id: Option<&str>,
    state_dir: Option<&Path>,
    open_browser: bool,
) -> Result<CursorAuthLoginStart> {
    let connection = acquire(pool).await?;
    let req_id = connection.next_id();
    let mut auth_rx = connection.subscribe_auth();
    let mut fields = instance_fields(instance_id, state_dir);
    fields.insert("openBrowser".into(), json!(open_browser));
    let conn = connection.clone();
    let mut login_task = tokio::spawn(async move {
        conn.request_as(req_id, "auth/login", Value::Object(fields))
            .await
    });

    let deadline = tokio::time::sleep(AUTH_LOGIN_URL_TIMEOUT);
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            frame = auth_rx.recv() => {
                match frame {
                    Ok(auth) if auth.request_id == req_id && auth.event == "loginUrl" => {
                        return Ok(CursorAuthLoginStart {
                            status: "pending".into(),
                            instance_id: auth.instance_id.or_else(|| instance_id.map(str::to_owned)),
                            login_url: auth.url,
                            email: None,
                        });
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        return Err(CoreError::EngineUnavailable(HOST_STOPPED.to_owned()));
                    }
                }
            }
            done = &mut login_task => {
                let reply = done
                    .map_err(|_| CoreError::EngineUnavailable("Cursor login task failed.".into()))?
                    .map_err(map_error)?;
                return Ok(CursorAuthLoginStart {
                    status: str_field(&reply, "status").unwrap_or_else(|| "logged_in".into()),
                    instance_id: str_field(&reply, "instanceId").or_else(|| instance_id.map(str::to_owned)),
                    login_url: None,
                    email: str_field(&reply, "email"),
                });
            }
            () = &mut deadline => {
                let mut cancel_fields = instance_fields(instance_id, state_dir);
                cancel_fields.insert("requestId".into(), json!(req_id));
                let _ = tokio::time::timeout(
                    Duration::from_secs(2),
                    connection.request("auth/cancel", Value::Object(cancel_fields)),
                )
                .await;
                return Err(CoreError::EngineUnavailable(
                    "Timed out waiting for Cursor browser sign-in URL.".into(),
                ));
            }
        }
    }
}

/// Clears per-instance Cursor browser credentials on the host.
pub async fn auth_logout(
    pool: &Arc<Pool>,
    instance_id: Option<&str>,
    state_dir: Option<&Path>,
) -> Result<(String, bool)> {
    let connection = acquire(pool).await?;
    let reply = connection
        .request(
            "auth/logout",
            Value::Object(instance_fields(instance_id, state_dir)),
        )
        .await
        .map_err(map_error)?;
    let status = str_field(&reply, "status").unwrap_or_else(|| "logged_out".into());
    let cleared = reply
        .get("cleared")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    Ok((status, cleared))
}

/// Cancels an in-progress Cursor browser sign-in flow on the host.
pub async fn auth_cancel(
    pool: &Arc<Pool>,
    instance_id: Option<&str>,
    state_dir: Option<&Path>,
) -> Result<bool> {
    let connection = acquire(pool).await?;
    let reply = connection
        .request(
            "auth/cancel",
            Value::Object(instance_fields(instance_id, state_dir)),
        )
        .await
        .map_err(map_error)?;
    Ok(reply
        .get("cancelled")
        .and_then(Value::as_bool)
        .unwrap_or(false))
}
