//! Claude CLI control sessions for MCP App calls and MCP OAuth/reconnect.
//!
//! These requests use the CLI's own `-p --input-format stream-json --output-format stream-json`
//! control channel, never the SDK host pool. Short operations spawn one process; an OAuth
//! start keeps its CLI process alive until the callback or reconnect settles the flow.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::ChildStdin;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::codec::{FramedRead, LinesCodec};

use super::protocol::elicitation::{answer_elicitation, elicitation_reply};
use super::{ClaudeDriver, ElicitationAsk};
use crate::agents::driver::ProbeDir;
use crate::agents::driver::pipes::{EngineProcess, StderrTail, resolve_engine, spawn_engine_with};
use crate::error::{CoreError, Result};
use crate::host::process::ManagedChild;
use crate::util::write_private;

const CONTROL_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_CONTROL_LINE_BYTES: usize = 4 * 1024 * 1024;
const CONTROL_PREFIX: &str = "orbyn-mcp-";
const AUTH_TTL: Duration = Duration::from_secs(10 * 60);

struct CliControl {
    child: ManagedChild,
    stdin: ChildStdin,
    stderr: StderrTail,
    stream: FramedRead<tokio::process::ChildStdout, LinesCodec>,
    next_id: u64,
    ask: Option<Arc<dyn ElicitationAsk>>,
    _dir: ProbeDir,
}

impl CliControl {
    async fn start(driver: &ClaudeDriver, cwd: Option<&Path>) -> Result<Self> {
        let command = resolve_engine(&driver.program)?;
        let dir = ProbeDir::new()?;
        let settings = dir.path().join("settings.json");
        write_private(&settings, br#"{"disableAllHooks":true}"#)?;
        let args: Vec<OsString> = vec![
            "-p".into(),
            "--input-format".into(),
            "stream-json".into(),
            "--output-format".into(),
            "stream-json".into(),
            "--verbose".into(),
            "--no-session-persistence".into(),
            "--no-chrome".into(),
            "--permission-mode".into(),
            "default".into(),
            "--settings".into(),
            settings.into_os_string(),
        ];
        let env = driver.control_env();
        let env_refs: Vec<(&str, &str)> = env
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        let run_cwd;
        let cwd = match cwd {
            Some(cwd) => cwd,
            None => {
                run_cwd = dir.path().to_path_buf();
                &run_cwd
            }
        };
        let process = spawn_engine_with(&command, &args, cwd, &env_refs)?;
        let EngineProcess {
            child,
            stdin,
            stdout,
            stderr,
        } = process;
        let mut client = Self {
            child,
            stdin,
            stderr,
            stream: FramedRead::new(
                stdout,
                LinesCodec::new_with_max_length(MAX_CONTROL_LINE_BYTES),
            ),
            next_id: 1,
            ask: driver.control_ask.clone(),
            _dir: dir,
        };
        client
            .request(json!({ "subtype": "initialize" }), CONTROL_TIMEOUT)
            .await?;
        Ok(client)
    }

    async fn request(&mut self, request: Value, timeout: Duration) -> Result<Value> {
        let id = format!("{CONTROL_PREFIX}{}", self.next_id);
        self.next_id += 1;
        let frame = json!({
            "type": "control_request",
            "request_id": id.clone(),
            "request": request,
        })
        .to_string();
        let ask = self.ask.clone();
        let stdin = &mut self.stdin;
        let stream = &mut self.stream;
        let work = async move {
            write_control_line(stdin, &frame).await?;
            loop {
                let Some(line) = stream.next().await else {
                    return Err(CoreError::EngineUnavailable(
                        "Claude exited before answering the control request.".into(),
                    ));
                };
                let line = line.map_err(|_| {
                    CoreError::EngineUnavailable(
                        "Claude sent an unreadable control response.".into(),
                    )
                })?;
                let Ok(frame) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                match frame.get("type").and_then(Value::as_str) {
                    Some("control_request") => {
                        if frame.pointer("/request/subtype").and_then(Value::as_str)
                            != Some("elicitation")
                        {
                            continue;
                        }
                        let Some(request_id) = frame.get("request_id").and_then(Value::as_str)
                        else {
                            continue;
                        };
                        let request = frame.get("request").cloned().unwrap_or(Value::Null);
                        let response = match &ask {
                            Some(ask) => answer_elicitation(&request, ask.as_ref()).await,
                            None => json!({ "action": "cancel" }),
                        };
                        let reply = elicitation_reply(request_id, &response);
                        write_control_line(stdin, &reply).await?;
                    }
                    Some("control_response") => {
                        let Some(reply) = frame.get("response") else {
                            continue;
                        };
                        if reply.get("request_id").and_then(Value::as_str) != Some(id.as_str()) {
                            continue;
                        }
                        if reply.get("subtype").and_then(Value::as_str) == Some("success") {
                            return Ok(reply.get("response").cloned().unwrap_or(Value::Null));
                        }
                        let error = reply
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("Claude refused the request.");
                        return Err(refused(error));
                    }
                    _ => {}
                }
            }
        };
        tokio::time::timeout(timeout, work).await.map_err(|_| {
            CoreError::EngineUnavailable(
                "Claude did not answer the control request in time.".into(),
            )
        })?
    }

    async fn shutdown(mut self) {
        let _ = self.stdin.shutdown().await;
        drop(self.stdin);
        let exited = matches!(
            tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await,
            Ok(Ok(_))
        );
        if !exited {
            self.child.terminate();
            let _ = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
            let _ = self.stderr.drained().await;
        }
    }
}

async fn write_control_line(stdin: &mut ChildStdin, frame: &str) -> tokio::io::Result<()> {
    stdin.write_all(frame.as_bytes()).await?;
    stdin.write_all(b"\n").await?;
    stdin.flush().await
}

fn refused(error: &str) -> CoreError {
    let text: String = error
        .chars()
        .filter(|c| !c.is_control())
        .take(400)
        .collect();
    let text = text.trim();
    if text.is_empty() {
        CoreError::EngineUnavailable("Claude refused the request.".into())
    } else {
        CoreError::EngineUnavailable(format!("Claude refused the request: {text}"))
    }
}

async fn control_call(
    driver: &ClaudeDriver,
    cwd: Option<&Path>,
    request: Value,
    timeout: Duration,
) -> Result<Value> {
    let mut client = CliControl::start(driver, cwd).await?;
    let result = client.request(request, timeout).await;
    client.shutdown().await;
    result
}

/// Names one tool on the render's own server. A foreign `mcp__` name is refused
/// rather than trusted, so an app page cannot reach another server through its gate.
fn app_tool_name(server: &str, tool: &str) -> Result<String> {
    let tool = tool.trim();
    let own_prefix = format!("mcp__{server}__");
    let local = match tool.strip_prefix(&own_prefix) {
        Some(local) => local,
        None if tool.starts_with("mcp__") => {
            return Err(CoreError::Invalid(
                "An app can call only its own server's tools.".into(),
            ));
        }
        None => tool,
    };
    if local.is_empty() {
        return Err(CoreError::Invalid(
            "An app's tool call needs a tool name.".into(),
        ));
    }
    Ok(format!("mcp__{server}__{local}"))
}

struct AuthClient {
    client: CliControl,
    created: Instant,
}

static AUTH_CLIENTS: LazyLock<AsyncMutex<HashMap<String, AuthClient>>> =
    LazyLock::new(|| AsyncMutex::new(HashMap::new()));

async fn take_auth(driver: &ClaudeDriver) -> Option<CliControl> {
    let key = driver.control_key();
    let entry = {
        let mut clients = AUTH_CLIENTS.lock().await;
        clients.remove(&key)
    }?;
    if entry.created.elapsed() >= AUTH_TTL {
        entry.client.shutdown().await;
        return None;
    }
    Some(entry.client)
}

async fn store_auth(driver: &ClaudeDriver, client: CliControl) {
    let key = driver.control_key();
    let mut clients = AUTH_CLIENTS.lock().await;
    let old = clients.insert(
        key,
        AuthClient {
            client,
            created: Instant::now(),
        },
    );
    drop(clients);
    if let Some(old) = old {
        old.client.shutdown().await;
    }
}

fn parse_mcp_tool_info(reply: &Value, server: &str, tool: &str) -> Result<Option<Value>> {
    let unavailable = |message: &str| CoreError::EngineUnavailable(message.to_owned());
    let servers = reply
        .get("mcpServers")
        .and_then(Value::as_array)
        .ok_or_else(|| unavailable("The app's server could not be asked for its tool list."))?;
    let entry = servers
        .iter()
        .find(|entry| entry.get("name").and_then(Value::as_str) == Some(server))
        .ok_or_else(|| unavailable("The app's server is not available."))?;
    if entry.get("status").and_then(Value::as_str) != Some("connected") {
        return Err(unavailable("The app's server cannot list its tools."));
    }
    let tools = entry
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| unavailable("The app's server did not say which tools it has."))?;
    let Some(found) = tools
        .iter()
        .find(|found| found.get("name").and_then(Value::as_str) == Some(tool))
    else {
        return Ok(None);
    };
    let mut descriptor = serde_json::Map::new();
    descriptor.insert("name".into(), json!(tool));
    if let Some(description) = found.get("description").and_then(Value::as_str) {
        descriptor.insert("description".into(), json!(description));
    }
    let input_schema = found
        .get("inputSchema")
        .filter(|schema| schema.is_object())
        .cloned()
        .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
    descriptor.insert("inputSchema".into(), input_schema);
    if let Some(meta) = found.get("_meta") {
        descriptor.insert("uiMeta".into(), meta.clone());
    }
    Ok(Some(Value::Object(descriptor)))
}

impl ClaudeDriver {
    pub(super) fn control_key(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.instance_id(),
            self.program,
            self.config_dir.as_deref().unwrap_or(""),
            self.base_url.as_deref().unwrap_or("")
        )
    }

    pub(super) async fn mcp_app_call(
        &self,
        cwd: &Path,
        server: &str,
        tool: &str,
        arguments: &Value,
    ) -> Result<Value> {
        let qualified = app_tool_name(server, tool)?;
        control_call(
            self,
            Some(cwd),
            json!({
                "subtype": "mcp_call",
                "tool": qualified,
                "arguments": arguments,
                "result_not_for_model": true,
            }),
            Duration::from_secs(40),
        )
        .await
    }

    pub(super) async fn mcp_app_info(
        &self,
        cwd: &Path,
        server: &str,
        tool: &str,
    ) -> Result<Option<Value>> {
        let reply = control_call(
            self,
            Some(cwd),
            json!({ "subtype": "mcp_status" }),
            Duration::from_secs(40),
        )
        .await?;
        parse_mcp_tool_info(&reply, server, tool)
    }

    pub(super) async fn oauth_start(&self, server: &str) -> Result<Value> {
        if let Some(existing) = take_auth(self).await {
            existing.shutdown().await;
        }
        let mut client = CliControl::start(self, None).await?;
        let reply = match client
            .request(
                json!({ "subtype": "mcp_authenticate", "serverName": server }),
                CONTROL_TIMEOUT,
            )
            .await
        {
            Ok(reply) => reply,
            Err(error) => {
                client.shutdown().await;
                return Err(error);
            }
        };
        let auth_url = reply
            .get("authUrl")
            .or_else(|| reply.get("auth_url"))
            .and_then(Value::as_str)
            .is_some_and(|url| !url.trim().is_empty());
        let requires_user_action = reply
            .get("requiresUserAction")
            .or_else(|| reply.get("requires_user_action"))
            .and_then(Value::as_bool)
            .unwrap_or(auth_url);
        if requires_user_action || auth_url {
            store_auth(self, client).await;
        } else {
            client.shutdown().await;
        }
        Ok(reply)
    }

    pub(super) async fn oauth_callback(&self, server: &str, callback_url: &str) -> Result<Value> {
        let mut client = match take_auth(self).await {
            Some(client) => client,
            None => CliControl::start(self, None).await?,
        };
        let result = async {
            client
                .request(
                    json!({
                        "subtype": "mcp_oauth_callback_url",
                        "serverName": server,
                        "callbackUrl": callback_url,
                    }),
                    CONTROL_TIMEOUT,
                )
                .await?;
            client
                .request(
                    json!({ "subtype": "mcp_reconnect", "serverName": server }),
                    CONTROL_TIMEOUT,
                )
                .await?;
            Ok::<_, CoreError>(json!({ "connected": true }))
        }
        .await;
        match result {
            Ok(reply) => {
                client.shutdown().await;
                Ok(reply)
            }
            Err(error) => {
                store_auth(self, client).await;
                Err(error)
            }
        }
    }

    pub(super) async fn oauth_reconnect(&self, server: &str) -> Result<Value> {
        let mut client = match take_auth(self).await {
            Some(client) => client,
            None => CliControl::start(self, None).await?,
        };
        let result = client
            .request(
                json!({ "subtype": "mcp_reconnect", "serverName": server }),
                CONTROL_TIMEOUT,
            )
            .await;
        client.shutdown().await;
        result.map(|_| json!({ "reconnected": true }))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::testing::TempDir;

    #[tokio::test]
    async fn take_auth_shuts_down_expired_client_gracefully_outside_lock() {
        let dir = TempDir::new();
        let marker = dir.path().join("graceful-shutdown");
        let script = dir.path().join("fake-claude-control.sh");
        let body = format!(
            "#!/bin/sh\n\
while IFS= read -r line; do\n\
  case \"$line\" in\n\
    *'\"subtype\":\"initialize\"'*) printf '%s\\n' '{{\"type\":\"control_response\",\"response\":{{\"subtype\":\"success\",\"request_id\":\"orbyn-mcp-1\",\"response\":{{}}}}}}';;\n\
  esac\n\
done\n\
printf 'eof' > \"{}\"\n",
            marker.display()
        );
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let driver = ClaudeDriver::new(
            script.to_string_lossy().into_owned(),
            Duration::from_secs(5),
        );
        let client = CliControl::start(&driver, None).await.unwrap();
        let key = driver.control_key();
        {
            let mut clients = AUTH_CLIENTS.lock().await;
            clients.insert(
                key,
                AuthClient {
                    client,
                    created: Instant::now()
                        .checked_sub(AUTH_TTL + Duration::from_secs(1))
                        .expect("subtract AUTH_TTL"),
                },
            );
        }

        assert!(take_auth(&driver).await.is_none());
        assert_eq!(
            std::fs::read_to_string(&marker).unwrap_or_default(),
            "eof",
            "expired AuthClient must be shut down gracefully via CliControl::shutdown"
        );
    }
}
