//! Short-lived, bounded ACP management. IO is owned by the operation future:
//! no background reader, writer, prompt, new-session, or authentication task.
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use orbyn_contracts::{
    AcpNativeSession, AcpNativeSessionPage, AcpSessionCapabilities, CustomEngine,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::time::Instant;

use super::{UpdateMapper, spawn_confined_for};
use crate::agents::driver::host::SecretSource;
use crate::agents::driver::{EngineEvent, NativeSessionReplay, ProbeDir};
use crate::error::{CoreError, Result};
use crate::host::process::{ManagedChild, ResolvedCommand};

pub(super) const MAX_BYTES: usize = 4 * 1024 * 1024;
pub(super) const MAX_MESSAGES: usize = 4096;
const OPERATION_TIMEOUT: Duration = Duration::from_secs(60);

pub(super) fn capabilities(init: &Value) -> AcpSessionCapabilities {
    let offered = |name: &str| {
        init.pointer("/agentCapabilities/sessionCapabilities")
            .and_then(|caps| caps.get(name))
            .is_some_and(Value::is_object)
    };
    AcpSessionCapabilities {
        can_list: offered("list"),
        can_load: init
            .pointer("/agentCapabilities/loadSession")
            .and_then(Value::as_bool)
            == Some(true),
        can_resume: offered("resume"),
        can_delete: offered("delete"),
    }
}

/// Version 2 negotiation is on by default (`ORBYN_ACP_V2=0` or `=false` opts out): Orbyn
/// offers version 2 alongside version 1's fields and falls back to plain version 1 if refused.
pub(super) fn v2_enabled() -> bool {
    v2_enabled_for(std::env::var("ORBYN_ACP_V2").ok().as_deref())
}

pub(super) fn v2_enabled_for(flag: Option<&str>) -> bool {
    !matches!(flag, Some("0" | "false"))
}

/// The `initialize` params for the current setting.
pub(super) fn offer(v2: bool) -> Value {
    if v2 {
        initialize_params()
    } else {
        initialize_params_v1()
    }
}

/// What Orbyn sends to `initialize` with version 2 on: version 2's fields (`info`, `capabilities`) beside
/// version 1's (`clientInfo`, `clientCapabilities`), the way the engine host does. An
/// agent that speaks only version 1 answers 1 and reads the fields it knows, which are
/// all optional there; a version 2 agent reads `info` and `capabilities`.
pub(super) fn initialize_params() -> Value {
    let client = json!({"name":"orbyn","version":env!("CARGO_PKG_VERSION")});
    json!({"protocolVersion":2,"info":client,"capabilities":{"auth":{"terminal":{}},"elicitation":{"form":{}}},
        "clientInfo":client,
        "clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false,
            "auth":{"terminal":true},"elicitation":{"form":{}}}})
}

/// Whether an `initialize` failure is the agent's own refusal (an error reply or a version
/// Orbyn does not speak), as opposed to a closed pipe or a timeout, which a retry would repeat.
fn refused_offer(error: &CoreError) -> bool {
    matches!(error, CoreError::Unsupported(_))
        || matches!(error, CoreError::EngineUnavailable(text) if text == "The agent rejected initialize.")
}

/// The plain version 1 handshake, sent once more to an agent that refused the offer of 2.
pub(super) fn initialize_params_v1() -> Value {
    json!({"protocolVersion":1,"clientInfo":{"name":"orbyn","version":env!("CARGO_PKG_VERSION")},
        "clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false,
            "auth":{"terminal":true}}})
}

/// An agent answers with the version it will use: 1, 2, or a newer one Orbyn does not
/// speak. A version 1 reply, and a 2 in version 1's shape (`agentInfo`, `agentCapabilities`,
/// as Kiro answers), pass unchanged. A reply in version 2's own shape, with `info`, is
/// rewritten to version 1's shape, so the rest of the driver reads one form. The
/// mapping follows the engine host's `normalizeInitialize`.
pub(super) fn accept_version(init: Value, v2: bool) -> Result<Value> {
    match init.get("protocolVersion").and_then(Value::as_u64) {
        Some(1) => Ok(init),
        Some(2) if init.get("info").is_none() => Ok(init),
        Some(2) if v2 => Ok(from_v2(&init)),
        Some(2) => Err(CoreError::Unsupported(
            "This agent speaks only ACP version 2, which Orbyn does not run yet.".into(),
        )),
        _ if v2 => Err(CoreError::Unsupported(
            "This agent does not speak ACP version 1 or 2.".into(),
        )),
        _ => Err(CoreError::Unsupported(
            "This agent does not speak ACP version 1.".into(),
        )),
    }
}

/// Set on a reply that `from_v2` rewrote, so the rest of the driver knows the agent speaks
/// version 2's own wire (a version 2 label in version 1's shape, as Kiro answers, is not marked).
const V2_WIRE: &str = "orbynV2";

/// Whether the agent answered in version 2's own shape.
pub(super) fn is_v2_wire(init: &Value) -> bool {
    init.get(V2_WIRE) == Some(&Value::Bool(true))
}

/// Version 2 ends a turn with an idle `state_update` notification, not with the
/// `session/prompt` reply (which only says the prompt was accepted). Its `stopReason` and
/// `usage` are the ones version 1 put in that reply. Reference: T3 Code (MIT, T3 Tools Inc.),
/// `packages/effect-acp/src/_generated/schema.gen.ts` (`SessionUpdate`, `PromptResponse`).
pub(super) fn is_idle_update(update: &Value) -> bool {
    update.get("sessionUpdate").and_then(Value::as_str) == Some("state_update")
        && update.get("state").and_then(Value::as_str) == Some("idle")
}

/// How a saved session is reopened to read its history.
pub(super) struct LoadCall {
    pub(super) method: &'static str,
    pub(super) params: Value,
    /// Whether the agent replays the history as `session/update` notifications.
    pub(super) replays: bool,
}

/// Version 1 reopens a session with `session/load` (history replayed) or, without it,
/// `session/resume` (nothing replayed). Version 2 removed `session/load`: `session/resume`
/// takes `replayFrom`, and `{"type":"start"}` replays the whole conversation first.
/// Reference: T3 Code (MIT, T3 Tools Inc.), `packages/effect-acp/src/_generated/schema.gen.ts`
/// (`ResumeSessionRequest`, `ReplayFrom`).
pub(super) fn load_call(
    caps: &AcpSessionCapabilities,
    v2_wire: bool,
    id: &str,
    cwd: &Path,
) -> LoadCall {
    let mut params =
        json!({"sessionId": id, "cwd": cwd, "mcpServers": [], "additionalDirectories": []});
    if v2_wire {
        params["replayFrom"] = json!({"type": "start"});
        return LoadCall {
            method: "session/resume",
            params,
            replays: true,
        };
    }
    let method = if caps.can_load {
        "session/load"
    } else {
        "session/resume"
    };
    LoadCall {
        method,
        params,
        replays: caps.can_load,
    }
}

fn from_v2(init: &Value) -> Value {
    let session = init
        .pointer("/capabilities/session")
        .filter(|session| session.is_object());
    let offered = |group: &str, name: &str| {
        session
            .and_then(|session| session.pointer(&format!("/{group}/{name}")))
            .is_some_and(|value| !value.is_null())
    };
    let has = |name: &str| {
        session
            .and_then(|session| session.get(name))
            .is_some_and(|value| !value.is_null())
    };
    let mut sessions = serde_json::Map::new();
    if session.is_some() {
        for name in ["list", "resume", "close"] {
            sessions.insert(name.into(), json!({}));
        }
        for name in ["delete", "fork", "additionalDirectories"] {
            if has(name) {
                sessions.insert(name.into(), json!({}));
            }
        }
    }
    let mut capabilities = json!({
        "loadSession": session.is_some(),
        "promptCapabilities": {
            "image": offered("prompt", "image"),
            "audio": offered("prompt", "audio"),
            "embeddedContext": offered("prompt", "embeddedContext"),
        },
        "mcpCapabilities": {
            "stdio": offered("mcp", "stdio"),
            "http": offered("mcp", "http"),
            "acp": offered("mcp", "acp"),
        },
        "sessionCapabilities": sessions,
    });
    if let Some(meta) = init.pointer("/capabilities/_meta") {
        capabilities["_meta"] = meta.clone();
    }
    let methods: Vec<Value> = init
        .get("authMethods")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|method| {
            let id = method
                .get("methodId")
                .or_else(|| method.get("id"))
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())?;
            let mut method = method.clone();
            method["id"] = json!(id);
            Some(method)
        })
        .collect();
    json!({
        "protocolVersion": 2,
        V2_WIRE: true,
        "agentInfo": init.get("info").cloned().unwrap_or(Value::Null),
        "agentCapabilities": capabilities,
        "authMethods": methods,
    })
}

fn bounded(value: &str, max: usize) -> bool {
    value.chars().count() <= max
}
fn required_text(value: &Value, field: &str, max: usize) -> Result<String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && bounded(s, max))
        .map(str::to_owned)
        .ok_or_else(|| {
            CoreError::EngineUnavailable(format!("The agent returned an invalid {field}."))
        })
}
fn optional_text(value: &Value, field: &str, max: usize) -> Result<Option<String>> {
    match value.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if bounded(s, max) => Ok(Some(s.clone())),
        _ => Err(CoreError::EngineUnavailable(format!(
            "The agent returned an invalid {field}."
        ))),
    }
}

pub(super) fn parse_page(
    reply: &Value,
    caps: AcpSessionCapabilities,
) -> Result<AcpNativeSessionPage> {
    let rows = reply
        .get("sessions")
        .and_then(Value::as_array)
        .filter(|rows| rows.len() <= 256)
        .ok_or_else(|| {
            CoreError::EngineUnavailable("The agent returned an invalid session page.".into())
        })?;
    let mut sessions = Vec::with_capacity(rows.len());
    for row in rows {
        let cwd = required_text(row, "cwd", 4096)?;
        if !Path::new(&cwd).is_absolute() {
            return Err(CoreError::EngineUnavailable(
                "The agent returned a relative session folder.".into(),
            ));
        }
        let mut additional_directories = Vec::new();
        match row.get("additionalDirectories") {
            None => {}
            Some(Value::Array(paths)) if paths.len() <= 32 => {
                for path in paths {
                    let path = path
                        .as_str()
                        .filter(|s| bounded(s, 4096) && Path::new(s).is_absolute())
                        .ok_or_else(|| {
                            CoreError::EngineUnavailable(
                                "The agent returned an invalid additional folder.".into(),
                            )
                        })?;
                    additional_directories.push(path.to_owned());
                }
            }
            _ => {
                return Err(CoreError::EngineUnavailable(
                    "The agent returned invalid additional folders.".into(),
                ));
            }
        }
        sessions.push(AcpNativeSession {
            session_id: required_text(row, "sessionId", 1024)?,
            cwd,
            additional_directories,
            title: optional_text(row, "title", 1024)?,
            updated_at: optional_text(row, "updatedAt", 128)?,
            imported_thread_id: None,
        });
    }
    Ok(AcpNativeSessionPage {
        sessions,
        next_cursor: optional_text(reply, "nextCursor", 2048)?,
        can_load: caps.can_load,
        can_resume: caps.can_resume,
        can_delete: caps.can_delete,
    })
}

pub(super) enum Operation<'a> {
    Capabilities,
    List {
        cwd: &'a Path,
        cursor: Option<&'a str>,
    },
    Load {
        cwd: &'a Path,
        id: &'a str,
    },
    Delete {
        id: &'a str,
    },
}
pub(super) enum Output {
    Capabilities(AcpSessionCapabilities),
    Page(AcpNativeSessionPage),
    Replay(NativeSessionReplay),
    Deleted,
}

struct Connection {
    child: ManagedChild,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    deadline: Instant,
    bytes: usize,
    messages: usize,
    next_id: u64,
}

impl Connection {
    fn start(
        command: &ResolvedCommand,
        engine: &CustomEngine,
        env: &[(&str, &str)],
        family: &str,
        dir: &Path,
        secret: Option<&SecretSource>,
    ) -> Result<Self> {
        let args: Vec<OsString> = engine.args.iter().map(OsString::from).collect();
        let process = spawn_confined_for(family, command, &args, dir, env, None, secret)?;
        Ok(Self {
            child: process.child,
            stdin: process.stdin,
            stdout: BufReader::new(process.stdout),
            deadline: Instant::now() + OPERATION_TIMEOUT,
            bytes: 0,
            messages: 0,
            next_id: 1,
        })
    }
    async fn send(&mut self, value: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&value)?;
        if bytes.len() > MAX_BYTES {
            return Err(CoreError::Invalid("The ACP request is too large.".into()));
        }
        bytes.push(b'\n');
        tokio::time::timeout_at(self.deadline, async {
            self.stdin.write_all(&bytes).await?;
            self.stdin.flush().await
        })
        .await
        .map_err(|_| CoreError::EngineUnavailable("The ACP operation timed out.".into()))??;
        Ok(())
    }
    async fn receive(&mut self) -> Result<Value> {
        let mut line = Vec::new();
        loop {
            let available = tokio::time::timeout_at(self.deadline, self.stdout.fill_buf())
                .await
                .map_err(|_| {
                    CoreError::EngineUnavailable("The ACP operation timed out.".into())
                })??;
            if available.is_empty() {
                return Err(CoreError::EngineUnavailable(
                    "The agent closed before answering.".into(),
                ));
            }
            let count = available
                .iter()
                .position(|b| *b == b'\n')
                .map_or(available.len(), |at| at + 1);
            if self.bytes.checked_add(count).is_none_or(|n| n > MAX_BYTES) {
                return Err(CoreError::EngineUnavailable(
                    "The ACP operation exceeded its output limit.".into(),
                ));
            }
            let complete = available[count - 1] == b'\n';
            line.extend_from_slice(&available[..count]);
            self.bytes += count;
            self.stdout.consume(count);
            if complete {
                break;
            }
        }
        self.messages += 1;
        if self.messages > MAX_MESSAGES {
            return Err(CoreError::EngineUnavailable(
                "The ACP operation returned too many messages.".into(),
            ));
        }
        serde_json::from_slice(&line).map_err(|_| {
            CoreError::EngineUnavailable("The agent returned invalid ACP JSON.".into())
        })
    }
    async fn call(
        &mut self,
        method: &str,
        params: Value,
        mut replay: Option<&mut UpdateMapper>,
        session: Option<&str>,
    ) -> Result<(Value, Vec<orbyn_contracts::AgUiEvent>)> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        let mut events = Vec::new();
        loop {
            let msg = self.receive().await?;
            if msg.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
                return Err(CoreError::EngineUnavailable(
                    "The agent returned an invalid ACP envelope.".into(),
                ));
            }
            if let Some(method) = msg.get("method").and_then(Value::as_str) {
                if let Some(request_id) = msg.get("id") {
                    let reply = if method == "session/request_permission" {
                        json!({"jsonrpc":"2.0","id":request_id,"result":{"outcome":{"outcome":"cancelled"}}})
                    } else {
                        json!({"jsonrpc":"2.0","id":request_id,"error":{"code":-32601,"message":"This operation does not serve client methods."}})
                    };
                    self.send(reply).await?;
                } else if method == "session/update" {
                    let params = msg.get("params").unwrap_or(&Value::Null);
                    if params.get("sessionId").and_then(Value::as_str) != session {
                        return Err(CoreError::EngineUnavailable(
                            "The agent replayed another session.".into(),
                        ));
                    }
                    if let Some(mapper) = replay.as_deref_mut() {
                        for event in mapper.on_update(params.get("update").unwrap_or(&Value::Null))
                        {
                            if let EngineEvent::Agui(event) = event {
                                events.push(event);
                            }
                        }
                    }
                }
                continue;
            }
            if msg.get("id").and_then(Value::as_u64) != Some(id) {
                return Err(CoreError::EngineUnavailable(
                    "The agent returned an unexpected response.".into(),
                ));
            }
            if let Some(error) = msg.get("error") {
                return Err(
                    if error.get("code").and_then(Value::as_i64) == Some(-32601) {
                        CoreError::Unsupported(format!("The agent does not support {method}."))
                    } else if matches!(method, "session/load" | "session/resume")
                        && error.get("code").and_then(Value::as_i64) == Some(-32002)
                    {
                        CoreError::SessionLost
                    } else {
                        CoreError::EngineUnavailable(format!("The agent rejected {method}."))
                    },
                );
            }
            let result = msg
                .get("result")
                .filter(|v| v.is_object())
                .cloned()
                .ok_or_else(|| {
                    CoreError::EngineUnavailable("The agent returned an invalid ACP result.".into())
                })?;
            return Ok((result, events));
        }
    }
    async fn close(&mut self) {
        self.child.terminate();
        let _ = tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await;
    }
}

pub(super) async fn perform(
    command: ResolvedCommand,
    engine: &CustomEngine,
    env: &[(&str, &str)],
    family: &str,
    secret: Option<&SecretSource>,
    op: Operation<'_>,
) -> Result<Output> {
    match &op {
        Operation::List { cwd, cursor }
            if !cwd.is_absolute()
                || !bounded(&cwd.to_string_lossy(), 4096)
                || cursor.is_some_and(|c| !bounded(c, 2048)) =>
        {
            return Err(CoreError::Invalid("Invalid ACP session query.".into()));
        }
        Operation::Load { cwd, id }
            if !cwd.is_absolute()
                || !bounded(&cwd.to_string_lossy(), 4096)
                || id.is_empty()
                || !bounded(id, 1024) =>
        {
            return Err(CoreError::Invalid("Invalid ACP session identity.".into()));
        }
        Operation::Delete { id } if id.is_empty() || !bounded(id, 1024) => {
            return Err(CoreError::Invalid("Invalid ACP session identity.".into()));
        }
        _ => {}
    }
    let dir = ProbeDir::new()?;
    let mut connection = Connection::start(&command, engine, env, family, dir.path(), secret)?;
    let result = async {
        let v2 = v2_enabled();
        let init = connection.call("initialize", offer(v2), None, None).await;
        let first = init.and_then(|(v, _)| accept_version(v, v2));
        let init = match first {
            Ok(init) => {
                tracing::debug!(version = ?init.get("protocolVersion"), "ACP handshake");
                init
            }
            Err(error) if !v2 || !refused_offer(&error) => return Err(error),
            Err(error) => {
                tracing::info!(%error, "the agent refused ACP version 2; trying version 1");
                let (init, _) = connection
                    .call("initialize", initialize_params_v1(), None, None)
                    .await?;
                accept_version(init, v2)?
            }
        };
        let caps = capabilities(&init);
        let v2_wire = is_v2_wire(&init);
        match op {
            Operation::Capabilities => Ok(Output::Capabilities(caps)),
            Operation::List { cwd, cursor } if caps.can_list => {
                let mut params = json!({"cwd": cwd});
                if let Some(cursor) = cursor {
                    params["cursor"] = json!(cursor);
                }
                let (reply, _) = connection.call("session/list", params, None, None).await?;
                Ok(Output::Page(parse_page(&reply, caps)?))
            }
            Operation::Load { cwd, id } if caps.can_load || caps.can_resume => {
                let mut mapper = UpdateMapper::historical();
                let call = load_call(&caps, v2_wire, id, cwd);
                let (_, mut events) = connection
                    .call(call.method, call.params, Some(&mut mapper), Some(id))
                    .await?;
                events.extend(mapper.close().into_iter().filter_map(|e| match e {
                    EngineEvent::Agui(ev) => Some(ev),
                    _ => None,
                }));
                if !call.replays && !events.is_empty() {
                    return Err(CoreError::EngineUnavailable(
                        "The agent replayed history while resuming.".into(),
                    ));
                }
                Ok(Output::Replay(NativeSessionReplay { events }))
            }
            Operation::Delete { id } if caps.can_delete => {
                connection
                    .call("session/delete", json!({"sessionId": id}), None, None)
                    .await?;
                Ok(Output::Deleted)
            }
            _ => Err(CoreError::Unsupported(
                "This agent does not support this native session operation.".into(),
            )),
        }
    }
    .await;
    connection.close().await;
    result
}

#[cfg(test)]
mod tests;
