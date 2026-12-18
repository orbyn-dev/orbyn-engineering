use std::path::Path;

use orbyn_contracts::EngineStartIssueKind;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::efforts::select_effort;
use super::models::{enforce_kiro_autopilot, require_offered, select_model};
use super::replay::{RestoreFailure, resume_without_replay};
use super::sessions;
use super::sign_in::{SignInSlot, known_sign_in};
use super::{AUTH_REQUIRED, CALL_TIMEOUT, CONFIG_PREFIX, MCP_SERVER_NAME, antigravity};
use crate::agents::driver::RunSpec;
use crate::agents::driver::rpc::{Inbound, RpcCallError, RpcClient};
use crate::agents::engines::start_issue::{clear_start_issue, note_start_issue};
use crate::agents::selection::MODE;
use crate::error::CoreError;

/// JSON-RPC's invalid-request code. fx 0.0.18 answers its handshake with it, and this sentence, when it has no
/// sign-in (https://fx.sh/docs/using-fx/acp); no other -32600 is a sign-in.
const INVALID_REQUEST: i64 = -32600;
const FX_NEEDS_SIGN_IN: &str = "fx needs access to Vercel AI Gateway.";
/// The longest reason the core puts in a failed-start message.
const MAX_REASON_CHARS: usize = 160;

/// A start that failed, in the core's words. The agent's message is never kept: a status
/// note is shown to the person and must not carry an engine's raw output.
pub(super) struct StartFailure {
    pub(super) error: Box<CoreError>,
    /// The agent answered with ACP's auth-required code, or fx's sign-in sentence under -32600.
    pub(super) auth_required: bool,
    reason: String,
}

impl StartFailure {
    /// A failure the RPC layer reported, with a stage the core wrote. The code is the
    /// only thing read from the agent.
    pub(super) fn agent(error: RpcCallError, reason: &'static str) -> Self {
        let RpcCallError { code, error } = error;
        let classified = match &error {
            CoreError::EngineUnavailable(text) => {
                super::antigravity::classify_rpc_error(code, text)
            }
            _ => None,
        };
        let auth_required = code == Some(AUTH_REQUIRED)
            || matches!(
                classified,
                Some(super::antigravity::ErrorKind::AuthNoBrowser(_))
            )
            || (code == Some(INVALID_REQUEST)
                && matches!(&error, CoreError::EngineUnavailable(text) if text.starts_with(FX_NEEDS_SIGN_IN)));
        let (error, reason) = match classified {
            Some(super::antigravity::ErrorKind::AuthNoBrowser(msg))
            | Some(super::antigravity::ErrorKind::SubscriptionRequired(msg)) => {
                (CoreError::EngineUnavailable(msg.clone()), msg)
            }
            None => (error, reason.to_owned()),
        };
        Self {
            error: Box::new(error),
            auth_required,
            reason,
        }
    }

    /// A failure this driver or the core produced. Only call this with an error whose
    /// text the core wrote, never with an agent's message.
    pub(super) fn core(error: CoreError) -> Self {
        let reason = short_reason(&error);
        Self {
            error: Box::new(error),
            auth_required: false,
            reason,
        }
    }

    /// A core failure with a stage the core wrote, for an error whose own text may quote
    /// the agent.
    pub(super) fn core_at(error: CoreError, reason: &'static str) -> Self {
        Self {
            error: Box::new(error),
            auth_required: false,
            reason: reason.to_owned(),
        }
    }

    pub(super) fn restore(failure: RestoreFailure) -> Self {
        Self {
            error: failure.error,
            auth_required: failure.auth_required,
            reason: "the agent did not reopen the session".to_owned(),
        }
    }
}

/// The core's own short words for a failure.
fn short_reason(error: &CoreError) -> String {
    let words = match error {
        CoreError::NotFound(text)
        | CoreError::Invalid(text)
        | CoreError::Unsupported(text)
        | CoreError::EngineUnavailable(text)
        | CoreError::UnsupportedOption(text) => text.clone(),
        CoreError::SessionLost => "the engine no longer has this session".to_owned(),
        other => other.public_message(),
    };
    let line = words.lines().next().unwrap_or_default().trim();
    let short: String = line.chars().take(MAX_REASON_CHARS).collect();
    if short.is_empty() {
        "the agent did not answer".to_owned()
    } else {
        short
    }
}

/// Writes the core's sentence for a start failure, keyed by the engine id the sign-in
/// capture uses. An agent's own words never reach it.
pub(super) fn note_start_failure(id: &str, name: &str, failure: &StartFailure) {
    let (kind, message) = if failure.auth_required {
        (
            EngineStartIssueKind::SignedOut,
            match known_sign_in(id) {
                Some(command) => format!("{name} isn't signed in. Run {command}, then try again."),
                None => {
                    format!("{name} isn't signed in. Sign in with its own app, then try again.")
                }
            },
        )
    } else {
        let reason = failure.reason.trim_end_matches('.').trim();
        let reason = if reason.is_empty() {
            "the agent did not answer"
        } else {
            reason
        };
        let mut chars = reason.chars();
        let reason: String = chars
            .next()
            .map(|first| first.to_uppercase().chain(chars).collect())
            .unwrap_or_default();
        (
            EngineStartIssueKind::Failed,
            format!("Couldn't run {name}. {reason}."),
        )
    };
    note_start_issue(id, kind, &message);
}

/// Which engine a spawned run belongs to, for its start issue.
pub(super) struct StartNotes {
    pub(super) id: String,
    pub(super) name: String,
}

impl StartNotes {
    /// The handshake and session opened: nothing is wrong with this engine's start.
    pub(super) fn started(&self) {
        clear_start_issue(&self.id);
    }

    pub(super) fn failed(&self, failure: &StartFailure) {
        note_start_failure(&self.id, &self.name, failure);
    }
}

/// An ACP session opened by `open_session`, carrying the normalized `initialize` payload.
pub(super) struct OpenedSession {
    pub(super) id: String,
    pub(super) persistent: bool,
    pub(super) agent: (String, String),
    pub(super) v2_wire: bool,
    pub(super) init: Value,
}

pub(super) async fn open_session(
    rpc: &RpcClient,
    inbound: &mut mpsc::Receiver<Inbound>,
    spec: &RunSpec,
    slot: &SignInSlot,
    family: &str,
) -> std::result::Result<OpenedSession, StartFailure> {
    if spec
        .resume
        .as_deref()
        .is_some_and(|id| id.is_empty() || id.chars().count() > 1024)
    {
        return Err(StartFailure::core(CoreError::Invalid(
            "Invalid ACP session identity.".into(),
        )));
    }
    let init = initialize(rpc).await?;
    slot.record(&init);
    let caps = sessions::capabilities(&init);
    let persistent = caps.can_load || caps.can_resume;
    let (id, mut session) = if let Some(id) = &spec.resume {
        let method = if caps.can_resume {
            "session/resume"
        } else if caps.can_load {
            "session/load"
        } else {
            return Err(StartFailure::core(CoreError::Unsupported(
                "This agent cannot resume its saved session.".into(),
            )));
        };
        let params = json!({"sessionId":id,"cwd":spec.cwd,"additionalDirectories":[],"mcpServers":mcp_servers_for(family,&init,spec.mcp_url.as_deref(),&spec.run_dir)});
        let session = resume_without_replay(rpc, inbound, method, params, id)
            .await
            .map_err(StartFailure::restore)?;
        (id.clone(), session)
    } else {
        let mut params = json!({"cwd":spec.cwd,"mcpServers":mcp_servers_for(family,&init,spec.mcp_url.as_deref(),&spec.run_dir)});
        if super::antigravity::is_antigravity(family)
            && let Some(meta) = super::antigravity::session_meta(&init, spec.mcp_url.is_some())
        {
            params["_meta"] = meta;
        }
        let session = rpc
            .call_detailed("session/new", params, CALL_TIMEOUT)
            .await
            .map_err(|error| StartFailure::agent(error, "the agent did not open a session"))?;
        let id = session
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.chars().count() <= 1024)
            .map(str::to_owned)
            .ok_or_else(|| {
                StartFailure::core(CoreError::EngineUnavailable(
                    "The agent returned no session id.".into(),
                ))
            })?;
        (id, session)
    };
    // Mode first: an agent can change what it offers per mode and per model, so each
    // step reads the reply of the one before it, and the prompt waits for them all.
    if super::antigravity::is_antigravity(family) {
        if let Some(mode) = super::antigravity::resolve_wire_mode(
            &session,
            spec.mode,
            spec.options.get(MODE).map(String::as_str),
        ) {
            if !matches!(mode.as_str(), "default" | "auto") {
                require_offered(&session, MODE, &mode).map_err(|error| {
                    StartFailure::core_at(error, "the agent did not accept the mode")
                })?;
            }
            let params = json!({ "sessionId": id, "modeId": mode });
            rpc.call_detailed("session/set_mode", params, CALL_TIMEOUT)
                .await
                .map_err(|error| StartFailure::agent(error, "the agent did not accept the mode"))?;
        }
    } else if let Some(mode) = spec.options.get(MODE) {
        require_offered(&session, MODE, mode)
            .map_err(|error| StartFailure::core_at(error, "the agent did not accept the mode"))?;
        let params = json!({ "sessionId": id, "modeId": mode });
        rpc.call_detailed("session/set_mode", params, CALL_TIMEOUT)
            .await
            .map_err(|error| StartFailure::agent(error, "the agent did not accept the mode"))?;
    }
    if let Some(model) = crate::agents::selection::explicit_model(spec.model.as_deref()) {
        session = select_model(rpc, &id, &session, model)
            .await
            .map_err(|error| StartFailure::core_at(error, "the agent did not accept the model"))?;
    }
    if let Some(effort) = spec
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && crate::agents::engines::known::effort_launch(family).is_none()
    {
        session = select_effort(rpc, &id, &session, effort, &spec.options)
            .await
            .map_err(|error| StartFailure::core_at(error, "the agent did not accept the effort"))?;
    }
    for (option, value) in &spec.options {
        let Some(config) = option.strip_prefix(CONFIG_PREFIX) else {
            continue;
        };
        require_offered(&session, option, value)
            .map_err(|error| StartFailure::core_at(error, "the agent did not accept an option"))?;
        let params = json!({ "sessionId": id, "configId": config, "value": value });
        let reply = rpc
            .call_detailed("session/set_config_option", params, CALL_TIMEOUT)
            .await
            .map_err(|error| StartFailure::agent(error, "the agent did not accept an option"))?;
        if reply.get("configOptions").is_some() {
            session = reply;
        }
    }
    enforce_kiro_autopilot(rpc, &id, &session, family)
        .await
        .map_err(|error| {
            StartFailure::core_at(error, "the agent did not take the supervised setting")
        })?;
    Ok(OpenedSession {
        id,
        persistent,
        agent: agent_info(&init),
        v2_wire: sessions::is_v2_wire(&init),
        init,
    })
}

/// Initializes and opens a session, returning its id and the agent's whole reply.
pub(super) async fn open_raw(
    rpc: &RpcClient,
    cwd: &Path,
    mcp_url: Option<&str>,
    run_dir: &Path,
    slot: &SignInSlot,
) -> std::result::Result<(String, Value, Value), StartFailure> {
    let init = initialize(rpc).await?;
    slot.record(&init);
    let servers = mcp_servers(&init, mcp_url, run_dir);
    let session = rpc
        .call_detailed(
            "session/new",
            json!({ "cwd": cwd, "mcpServers": servers }),
            CALL_TIMEOUT,
        )
        .await
        .map_err(|error| StartFailure::agent(error, "the agent did not open a session"))?;
    let id = session
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            StartFailure::core(CoreError::EngineUnavailable(
                "The agent returned no session id.".into(),
            ))
        })?;
    Ok((id, session, init))
}

/// What the agent calls itself and its version, from `initialize`.
fn agent_info(init: &Value) -> (String, String) {
    let text = |key: &str| {
        init.pointer(&format!("/agentInfo/{key}"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    (text("name"), text("version"))
}

/// "OpenCode (/opt/homebrew/bin/opencode 1.15.10)": which program, and which version of it, ran.
pub(super) fn agent_label_for((name, version): &(String, String), path: &str) -> String {
    let name = if name.is_empty() { "The agent" } else { name };
    let version = if version.is_empty() {
        String::new()
    } else {
        format!(" {version}")
    };
    format!("{name} ({path}{version})")
}

async fn initialize(rpc: &RpcClient) -> std::result::Result<Value, StartFailure> {
    let v2 = sessions::v2_enabled();
    let mut refused = false;
    let first = match rpc
        .call_detailed("initialize", sessions::offer(v2), CALL_TIMEOUT)
        .await
    {
        Ok(init) => sessions::accept_version(init, v2).map_err(|error| {
            refused = true;
            StartFailure::core(error)
        }),
        Err(error) => {
            // Only an answer that refused the offer is worth a second try: a closed pipe or a
            // timeout would fail again.
            refused = error.code.is_some();
            Err(StartFailure::agent(
                error,
                "the agent did not answer its handshake",
            ))
        }
    };
    match first {
        Ok(init) => {
            tracing::debug!(version = ?init.get("protocolVersion"), "ACP handshake");
            Ok(init)
        }
        Err(failure) if !v2 || !refused => Err(failure),
        Err(_) => {
            // An agent that errors on an offer of version 2 (an unknown field or version) gets
            // the plain version 1 handshake once, as it did before version 2 was offered.
            tracing::info!("the agent refused ACP version 2; trying version 1");
            let init = rpc
                .call_detailed("initialize", sessions::initialize_params_v1(), CALL_TIMEOUT)
                .await
                .map_err(|error| {
                    StartFailure::agent(error, "the agent did not answer its handshake")
                })?;
            sessions::accept_version(init, v2).map_err(StartFailure::core)
        }
    }
}

pub(super) fn mcp_servers(init: &Value, url: Option<&str>, run_dir: &Path) -> Value {
    mcp_servers_for("", init, url, run_dir)
}

pub(super) fn mcp_servers_for(
    family: &str,
    init: &Value,
    url: Option<&str>,
    run_dir: &Path,
) -> Value {
    servers_for_family(
        family,
        init,
        url,
        run_dir,
        crate::agents::acp_mcp_bridge::bridge_program,
    )
}

#[cfg(test)]
pub(super) fn servers_for(
    init: &Value,
    url: Option<&str>,
    run_dir: &Path,
    bridge: impl FnOnce() -> Option<std::path::PathBuf>,
) -> Value {
    servers_for_family("", init, url, run_dir, bridge)
}

/// HTTP when the agent says it supports it (or Antigravity, which accepts unadvertised HTTP).
/// Otherwise stdio, which ACP requires of every agent, through the sibling `orbyn` bridge;
/// none when that program is absent or the endpoint cannot be left in `run_dir`. The bridge
/// is given that file's path, never the endpoint, so the token is in no process's arguments or environment.
pub(super) fn servers_for_family(
    family: &str,
    init: &Value,
    url: Option<&str>,
    run_dir: &Path,
    bridge: impl FnOnce() -> Option<std::path::PathBuf>,
) -> Value {
    let Some(url) = url else {
        return json!([]);
    };
    let http = antigravity::is_antigravity(family)
        || init
            .pointer("/agentCapabilities/mcpCapabilities/http")
            .and_then(Value::as_bool)
            == Some(true);
    if http {
        return json!([{"type":"http","name":MCP_SERVER_NAME,"url":url,"headers":[]}]);
    }
    let Some(program) = bridge() else {
        return json!([]);
    };
    match crate::agents::acp_mcp_bridge::write_endpoint(run_dir, url) {
        Ok(file) => json!([crate::agents::acp_mcp_bridge::stdio_server(&program, &file)]),
        Err(error) => {
            tracing::warn!(%error, "the MCP endpoint could not be left for the stdio bridge");
            json!([])
        }
    }
}
