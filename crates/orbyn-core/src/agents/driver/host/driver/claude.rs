//! Claude-specific engine host RPCs (MCP tool calls, OAuth/reconnect, history and
//! subagent transcript reads, auto-memory rollback, and Claude HostHub wrapping).

use std::path::Path;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::super::{HostHub, Slot};
use super::{EnginePath, HostDriver, PathSetting, RouterTokenLookup, refused};
use crate::agents::driver::host::connection::RequestError;
use crate::agents::driver::host::options;
use crate::agents::driver::{EngineDriver, InstanceEnv, RunSpec};
use crate::error::{CoreError, Result};

impl HostHub {
    /// Wraps the Claude driver through the host with its path setting and task-tools opt-in.
    pub fn wrap_claude(
        &self,
        inner: Arc<dyn EngineDriver>,
        program: String,
        path: PathSetting,
        claude_task_tools: bool,
    ) -> Arc<dyn EngineDriver> {
        for slot in &self.slots {
            if let Slot::Pool(pool) = slot
                && pool.family == "claude"
            {
                pool.mark_wrapped();
                let core = self.core.clone();
                let router_token: RouterTokenLookup =
                    Arc::new(move |instance_id: &str, endpoint: Option<&str>| {
                        let core = core.get()?.upgrade()?;
                        core.claude_router_token_for_spawn_bound(instance_id, endpoint)
                            .ok()
                            .flatten()
                    });
                return Arc::new(
                    HostDriver::new(inner, pool.clone(), program)
                        .with_path(path)
                        .with_claude_task_tools(claude_task_tools)
                        .with_claude_router_token(router_token),
                );
            }
        }
        inner
    }
}

impl HostDriver {
    fn routes_cli(&self) -> bool {
        self.pool.family == "claude" && (self.path)().is_ok_and(|path| path == EnginePath::Cli)
    }

    pub(super) async fn claude_forget_revert(&self, cwd: &Path, session: &str) {
        if self.routes_cli() {
            self.inner.forget_revert(cwd, session).await;
            return;
        }
        let engine = self.inner.descriptor().id;
        self.pool.forget_resume_at(&engine, session);
    }

    pub(super) async fn claude_oauth_start(&self, server: &str) -> Result<Value> {
        if self.pool.family != "claude" || self.routes_cli() {
            return self.inner.mcp_oauth_start(server).await;
        }
        self.claude_mcp_authenticate(server).await
    }

    pub(super) async fn claude_oauth_callback(
        &self,
        server: &str,
        callback_url: &str,
    ) -> Result<Value> {
        if self.pool.family != "claude" || self.routes_cli() {
            return self.inner.mcp_oauth_callback(server, callback_url).await;
        }
        self.claude_mcp_submit_oauth_callback(server, callback_url)
            .await
    }

    pub(super) async fn claude_oauth_reconnect(&self, server: &str) -> Result<Value> {
        if self.pool.family != "claude" || self.routes_cli() {
            return self.inner.mcp_oauth_reconnect(server).await;
        }
        self.claude_mcp_reconnect(server).await
    }

    /// Starts MCP server OAuth authentication on the active SDK host session.
    pub(super) async fn claude_mcp_authenticate(&self, server: &str) -> Result<Value> {
        let mut fields = Map::new();
        fields.insert("serverName".into(), json!(server));
        self.claude_oauth_request("mcpAuthenticate", fields).await
    }

    /// Submits an MCP server OAuth callback URL on the active SDK host session.
    pub(super) async fn claude_mcp_submit_oauth_callback(
        &self,
        server: &str,
        callback_url: &str,
    ) -> Result<Value> {
        let mut fields = Map::new();
        fields.insert("serverName".into(), json!(server));
        fields.insert("callbackUrl".into(), json!(callback_url));
        self.claude_oauth_request("mcpSubmitOAuthCallback", fields)
            .await
    }

    /// Reconnects an MCP server on the active SDK host session.
    pub(super) async fn claude_mcp_reconnect(&self, server: &str) -> Result<Value> {
        let mut fields = Map::new();
        fields.insert("serverName".into(), json!(server));
        self.claude_oauth_request("mcpReconnect", fields).await
    }

    async fn claude_oauth_request(
        &self,
        method: &'static str,
        mut fields: Map<String, Value>,
    ) -> Result<Value> {
        let engine = self.inner.descriptor().id;
        let session_id = self.pool.open_session(&engine).ok_or_else(|| {
            CoreError::Unsupported(
                "Start a Claude session before authenticating or reconnecting MCP servers.".into(),
            )
        })?;
        fields.insert("sessionId".into(), json!(session_id));
        let connection = self
            .pool
            .acquire()
            .await
            .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
        match connection.request(method, Value::Object(fields)).await {
            Ok(reply) => Ok(reply),
            Err(RequestError::Unsupported(kind)) => Err(CoreError::Unsupported(format!(
                "The engine host does not offer {kind}."
            ))),
            Err(error) => Err(refused(error)),
        }
    }

    /// Wraps a named Claude `ProviderInstance` in a `HostDriver` sharing this family's pool
    /// while carrying the instance's program, auto-compact window, `config_dir`, `base_url`,
    /// and the connection's environment and bound keychain secrets for its SDK child process.
    pub(super) fn claude_instance_with_env(
        &self,
        inner: Arc<dyn EngineDriver>,
        instance: &orbyn_contracts::ProviderInstance,
        env: InstanceEnv,
    ) -> Arc<dyn EngineDriver> {
        let program = instance
            .program
            .clone()
            .unwrap_or_else(|| self.program.clone());
        let auto_compact_window = instance
            .auto_compact_window
            .as_deref()
            .and_then(|window| window.parse().ok())
            .or(self.auto_compact_window);
        let mut driver = HostDriver::new(inner, self.pool.clone(), program)
            .with_path(self.path.clone())
            .with_claude_task_tools(self.claude_task_tools)
            .with_auto_compact_window(auto_compact_window)
            .with_claude_instance(
                Some(instance.id.clone()),
                instance.config_dir.clone(),
                instance.base_url.clone(),
            )
            .with_instance_env(env);
        if let Some(router_token) = &self.claude_router_token {
            driver = driver.with_claude_router_token(router_token.clone());
        }
        Arc::new(driver)
    }

    /// Builds Claude SDK `open` options with resolved `config_dir`, `base_url`, and
    /// unconfined-only keychain `router_token`.
    pub(super) fn claude_options(
        &self,
        spec: &RunSpec,
        claude_path: Option<&Path>,
        engine: &str,
    ) -> Value {
        let config_dir = crate::agents::driver::claude::account::env::resolve_config_dir(
            self.claude_config_dir.as_deref(),
        );
        let router_secret = if spec.confine.is_none()
            && self
                .claude_base_url
                .as_deref()
                .is_some_and(|url| !url.trim().is_empty())
        {
            self.claude_router_token.as_ref().and_then(|lookup| {
                lookup(
                    self.instance_id.as_deref().unwrap_or(engine),
                    self.claude_base_url.as_deref(),
                )
            })
        } else {
            None
        };
        options::claude_with(
            spec,
            claude_path,
            self.claude_task_tools,
            self.auto_compact_window,
            options::ClaudeAccountOptions {
                config_dir: config_dir.as_deref(),
                base_url: self.claude_base_url.as_deref(),
                router_token: router_secret.as_ref().map(|secret| secret.expose()),
                extra_env: &self.instance_env.plain,
                extra_secrets: &self.instance_env.secrets,
            },
        )
    }

    async fn claude_host_request(&self, method: &'static str, fields: Value) -> Result<Value> {
        let connection = self
            .pool
            .acquire()
            .await
            .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
        match connection.request(method, fields).await {
            Ok(reply) => Ok(reply),
            Err(RequestError::Unsupported(kind)) => Err(CoreError::Unsupported(format!(
                "The engine host does not offer {kind}."
            ))),
            Err(error) => Err(refused(error)),
        }
    }

    pub(super) async fn claude_mcp_call(
        &self,
        cwd: &Path,
        server: &str,
        tool: &str,
        arguments: &Value,
    ) -> Result<Value> {
        let mut fields = Map::new();
        fields.insert("cwd".into(), json!(cwd));
        fields.insert("server".into(), json!(server));
        fields.insert("tool".into(), json!(tool));
        fields.insert("arguments".into(), arguments.clone());
        let engine = self.inner.descriptor().id;
        if let Some(session_id) = self.pool.open_session(&engine).filter(|s| !s.is_empty()) {
            fields.insert("sessionId".into(), json!(session_id));
        }
        if let Some(claude_path) = self.engine_path()? {
            fields.insert("claudePath".into(), json!(claude_path));
        }
        self.claude_host_request("mcpCall", Value::Object(fields))
            .await
    }

    pub(super) async fn claude_mcp_tool_info(
        &self,
        cwd: &Path,
        server: &str,
        tool: &str,
    ) -> Result<Option<Value>> {
        let mut fields = Map::new();
        fields.insert("cwd".into(), json!(cwd));
        fields.insert("server".into(), json!(server));
        fields.insert("tool".into(), json!(tool));
        let engine = self.inner.descriptor().id;
        if let Some(session_id) = self.pool.open_session(&engine).filter(|s| !s.is_empty()) {
            fields.insert("sessionId".into(), json!(session_id));
        }
        if let Some(claude_path) = self.engine_path()? {
            fields.insert("claudePath".into(), json!(claude_path));
        }
        let reply = self
            .claude_host_request("mcpToolInfo", Value::Object(fields))
            .await?;
        Ok((!reply.is_null()).then_some(reply))
    }

    /// Reads the host session's transcript history via `readHistory`.
    pub async fn read_history(&self, session_id: &str) -> Result<Value> {
        self.claude_host_request("readHistory", json!({ "sessionId": session_id }))
            .await
    }

    /// Reads a subagent's messages via `readSubagent`.
    pub async fn read_subagent(
        &self,
        session_id: &str,
        agent_id: &str,
        limit: Option<u32>,
    ) -> Result<Value> {
        let mut fields = Map::new();
        fields.insert("sessionId".into(), json!(session_id));
        fields.insert("agentId".into(), json!(agent_id));
        if let Some(limit) = limit {
            fields.insert("limit".into(), json!(limit));
        }
        self.claude_host_request("readSubagent", Value::Object(fields))
            .await
    }

    /// Starts MCP server OAuth authentication via `mcpAuthenticate`.
    pub async fn mcp_authenticate(&self, session_id: &str, server: &str) -> Result<Value> {
        self.claude_host_request(
            "mcpAuthenticate",
            json!({ "sessionId": session_id, "serverName": server }),
        )
        .await
    }

    /// Submits an MCP server OAuth callback URL via `mcpSubmitOAuthCallback`.
    pub async fn mcp_submit_oauth_callback(
        &self,
        session_id: &str,
        server: &str,
        callback_url: &str,
    ) -> Result<Value> {
        self.claude_host_request(
            "mcpSubmitOAuthCallback",
            json!({
                "sessionId": session_id,
                "serverName": server,
                "callbackUrl": callback_url,
            }),
        )
        .await
    }

    /// Reconnects an MCP server on the host session via `mcpReconnect`.
    pub async fn mcp_reconnect(&self, session_id: &str, server: &str) -> Result<Value> {
        self.claude_host_request(
            "mcpReconnect",
            json!({ "sessionId": session_id, "serverName": server }),
        )
        .await
    }

    /// Rewinds a Claude SDK session to `before_turn`, respecting per-instance `claude_config_dir`
    /// for both transcript lookup and best-effort auto-memory rollback.
    pub(super) fn revert_claude_session(
        &self,
        cwd: &Path,
        session: &str,
        before_turn: &str,
    ) -> Result<Option<String>> {
        let engine = self.inner.descriptor().id;
        #[cfg(test)]
        if let Some(root) = self.history_root.as_deref() {
            let at = crate::agents::claude_history::resume_point_in(
                root,
                session,
                before_turn,
                Some(cwd),
            )?;
            self.pool.note_resume_at(&engine, session, &at)?;
            self.rollback_claude_auto_memory(Some(root), cwd, session, &at);
            return Ok(None);
        }
        let configured_projects = crate::agents::driver::claude::account::env::resolve_config_dir(
            self.claude_config_dir.as_deref(),
        )
        .map(|dir| dir.join("projects"));
        let at = match configured_projects.as_deref() {
            Some(root) => crate::agents::claude_history::resume_point_in(
                root,
                session,
                before_turn,
                Some(cwd),
            )?,
            None => crate::agents::claude_history::resume_point(session, before_turn, Some(cwd))?,
        };
        self.pool.note_resume_at(&engine, session, &at)?;
        self.rollback_claude_auto_memory(configured_projects.as_deref(), cwd, session, &at);
        Ok(None)
    }

    /// Best-effort rollback of Claude Code auto-memory files written after `cursor_uuid`.
    pub(super) fn rollback_claude_auto_memory(
        &self,
        explicit_root: Option<&Path>,
        cwd: &Path,
        session: &str,
        cursor_uuid: &str,
    ) {
        let resolved;
        let root = match explicit_root {
            Some(path) => path,
            None => {
                let Some(default_root) =
                    crate::agents::usage::history_root(crate::agents::usage::Engine::Claude)
                else {
                    return;
                };
                resolved = default_root;
                &resolved
            }
        };
        let _ = crate::agents::driver::claude::parity::memory_rollback::rollback_auto_memory(
            root,
            session,
            Some(cwd),
            cursor_uuid,
        );
    }
}
