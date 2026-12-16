//! Option B in-app ACP authentication and provider configuration.
//!
//! Probes an installed ACP Registry agent's `initialize` response for `authMethods`
//! (`agent`, `terminal`, `env_var`), `agentCapabilities.auth.logout`, and
//! `agentCapabilities.providers`. Handles write-only OS keychain storage for `env_var`
//! secrets (NEVER echoing values), `authenticate(methodId)` with URL elicitation,
//! validated `terminal` helper commands, `auth/logout` (with `logout` fallback), and
//! `providers/{list,set,disable}` JSON-RPC calls.

use std::time::Duration;

use orbyn_contracts::{CustomEngine, EngineTier};
use serde_json::{Value, json};
use tokio::sync::mpsc;

pub use super::auth_types::{
    AcpAuthEnvVar, AcpAuthLoginRequest, AcpAuthLoginResponse, AcpAuthLogoutResponse, AcpAuthMethod,
    AcpAuthMethodKind, AcpAuthStatus, AcpProviderDisableRequest, AcpProviderSetRequest,
};
use super::auth_types::{
    MAX_TERMINAL_ARGS, extract_url_elicitation, map_secret_error, normalize_agent_id,
    parse_init_capabilities, safe_terminal_word,
};
use crate::agents::driver::ProbeDir;
use crate::agents::driver::pipes::{resolve_engine, spawn_engine_with};
use crate::agents::driver::rpc::{Inbound, RpcClient};
use crate::agents::engines::start_issue::clear_start_issue;
use crate::app::Core;
use crate::error::{CoreError, Result};

const ACP_RPC_TIMEOUT: Duration = Duration::from_secs(20);
const ACP_AUTH_TIMEOUT: Duration = Duration::from_secs(30);
const METHOD_NOT_FOUND: i64 = -32601;

struct AcpSession {
    _dir: ProbeDir,
    _child: crate::host::process::ManagedChild,
    rpc: RpcClient,
    inbound: mpsc::Receiver<Inbound>,
    init: Value,
}

impl Core {
    fn installed_acp_engine(&self, id: &str) -> Result<(String, CustomEngine)> {
        let (agent_id, target_engine_id) = normalize_agent_id(id)?;
        let engine = self
            .store
            .list_custom_engines()?
            .into_iter()
            .find(|engine| engine.id == target_engine_id && engine.tier == EngineTier::Acp)
            .ok_or_else(|| CoreError::NotFound("agent".into()))?;
        Ok((agent_id, engine))
    }

    async fn open_acp_session(&self, engine: &CustomEngine) -> Result<AcpSession> {
        let command = resolve_engine(&engine.target)?;
        let dir = ProbeDir::new()?;
        let secrets = self.take_instance_secrets_for_spawn(&engine.id);
        let env: Vec<(&str, &str)> = secrets
            .iter()
            .map(|(k, v)| (k.as_str(), v.expose()))
            .collect();
        let args: Vec<std::ffi::OsString> =
            engine.args.iter().map(std::ffi::OsString::from).collect();
        let crate::agents::driver::pipes::EngineProcess {
            child,
            stdin,
            stdout,
            ..
        } = spawn_engine_with(&command, &args, dir.path(), &env)?;
        let (rpc, inbound) = RpcClient::start(stdin, stdout, true);
        let init_params = json!({
            "protocolVersion": 1,
            "clientCapabilities": {
                "auth": { "url": true },
                "elicitation": { "url": true }
            },
            "clientInfo": {
                "name": "orbyn",
                "title": "Orbyn",
                "version": env!("CARGO_PKG_VERSION")
            }
        });
        let init = rpc
            .call_detailed("initialize", init_params, ACP_RPC_TIMEOUT)
            .await
            .map_err(|err| err.error)?;
        Ok(AcpSession {
            _dir: dir,
            _child: child,
            rpc,
            inbound,
            init,
        })
    }

    /// Probes an installed ACP Registry agent's auth methods, logout/provider capabilities,
    /// and saved keychain secret key names (NEVER secret values).
    pub async fn acp_agent_auth_status(&self, id: &str) -> Result<AcpAuthStatus> {
        let (agent_id, engine) = self.installed_acp_engine(id)?;
        let session = self.open_acp_session(&engine).await?;
        let (methods, can_logout, can_configure_providers) = parse_init_capabilities(&session.init);
        let saved_secret_keys = self
            .instance_secret_keys(&engine.id)
            .map(|status| status.keys)
            .unwrap_or_default();
        Ok(AcpAuthStatus {
            agent_id,
            methods,
            can_logout,
            can_configure_providers,
            saved_secret_keys,
        })
    }

    /// Runs Option B in-app auth login for an installed ACP agent (`env_var`, `agent`, or `terminal`).
    pub async fn acp_agent_auth_login(
        &self,
        id: &str,
        req: AcpAuthLoginRequest,
    ) -> Result<AcpAuthLoginResponse> {
        let (agent_id, engine) = self.installed_acp_engine(id)?;
        match req {
            AcpAuthLoginRequest::EnvVar { vars, .. } => {
                if vars.is_empty() {
                    return Err(CoreError::Invalid(
                        "At least one environment variable must be provided.".into(),
                    ));
                }
                for (key, value) in &vars {
                    self.save_instance_secret(&engine.id, key, value)
                        .map_err(map_secret_error)?;
                }
                clear_start_issue(&engine.id);
                self.engines.invalidate().await;
                let saved_secret_keys = self
                    .instance_secret_keys(&engine.id)
                    .map(|status| status.keys)
                    .unwrap_or_default();
                Ok(AcpAuthLoginResponse {
                    agent_id,
                    status: "saved".into(),
                    auth_url: None,
                    message: None,
                    command: None,
                    args: Vec::new(),
                    saved_secret_keys,
                })
            }
            AcpAuthLoginRequest::Agent { method_id } => {
                let method_id = method_id.trim();
                if method_id.is_empty() || method_id.len() > 128 {
                    return Err(CoreError::Invalid("Invalid auth method id.".into()));
                }
                let mut session = self.open_acp_session(&engine).await?;
                let call = session.rpc.call_detailed(
                    "authenticate",
                    json!({ "methodId": method_id, "acceptUrlAuth": true }),
                    ACP_AUTH_TIMEOUT,
                );
                tokio::pin!(call);
                let mut inbound_open = true;
                loop {
                    tokio::select! {
                        reply = &mut call => {
                            let value = reply.map_err(|err| err.error)?;
                            if let Some((url, message)) = extract_url_elicitation(&value) {
                                return Ok(AcpAuthLoginResponse {
                                    agent_id,
                                    status: "url_required".into(),
                                    auth_url: Some(url),
                                    message,
                                    command: None,
                                    args: Vec::new(),
                                    saved_secret_keys: Vec::new(),
                                });
                            }
                            clear_start_issue(&engine.id);
                            self.engines.invalidate().await;
                            return Ok(AcpAuthLoginResponse {
                                agent_id,
                                status: "authenticated".into(),
                                auth_url: None,
                                message: None,
                                command: None,
                                args: Vec::new(),
                                saved_secret_keys: Vec::new(),
                            });
                        }
                        inbound = session.inbound.recv(), if inbound_open => {
                            let Some(msg) = inbound else {
                                inbound_open = false;
                                continue;
                            };
                            match msg {
                                Inbound::Request { id, params, .. } => {
                                    if let Some((url, message)) = extract_url_elicitation(&params) {
                                        let _ = session.rpc.respond(id, json!({ "action": "accept" })).await;
                                        return Ok(AcpAuthLoginResponse {
                                            agent_id,
                                            status: "url_required".into(),
                                            auth_url: Some(url),
                                            message,
                                            command: None,
                                            args: Vec::new(),
                                            saved_secret_keys: Vec::new(),
                                        });
                                    }
                                    let _ = session
                                        .rpc
                                        .respond_error(id, METHOD_NOT_FOUND, "Unsupported client request.")
                                        .await;
                                }
                                Inbound::Notification { params, .. } => {
                                    if let Some((url, message)) = extract_url_elicitation(&params) {
                                        return Ok(AcpAuthLoginResponse {
                                            agent_id,
                                            status: "url_required".into(),
                                            auth_url: Some(url),
                                            message,
                                            command: None,
                                            args: Vec::new(),
                                            saved_secret_keys: Vec::new(),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
            AcpAuthLoginRequest::Terminal { method_id } => {
                let session = self.open_acp_session(&engine).await?;
                let (methods, _, _) = parse_init_capabilities(&session.init);
                let method = methods
                    .into_iter()
                    .find(|m| {
                        m.kind == AcpAuthMethodKind::Terminal
                            && method_id.as_deref().is_none_or(|wanted| m.id == wanted)
                    })
                    .ok_or_else(|| {
                        CoreError::Unsupported(
                            "This agent does not advertise a terminal sign-in method.".into(),
                        )
                    })?;
                if method.args.len() > MAX_TERMINAL_ARGS
                    || !method.args.iter().all(|w| safe_terminal_word(w))
                {
                    return Err(CoreError::Unsupported(
                        "The agent's terminal sign-in arguments are not safe to run.".into(),
                    ));
                }
                let mut args = engine.args.clone();
                args.extend(method.args);
                Ok(AcpAuthLoginResponse {
                    agent_id,
                    status: "terminal_required".into(),
                    auth_url: None,
                    message: method.description,
                    command: Some(engine.target),
                    args,
                    saved_secret_keys: Vec::new(),
                })
            }
        }
    }

    /// Logs out of an installed ACP agent (calling `auth/logout` with `logout` fallback)
    /// and clears all saved keychain secrets for `acp-<id>`.
    pub async fn acp_agent_auth_logout(&self, id: &str) -> Result<AcpAuthLogoutResponse> {
        let (agent_id, engine) = self.installed_acp_engine(id)?;
        if let Ok(session) = self.open_acp_session(&engine).await {
            let (_, can_logout, _) = parse_init_capabilities(&session.init);
            if can_logout {
                let res = session
                    .rpc
                    .call_detailed("auth/logout", json!({}), ACP_RPC_TIMEOUT)
                    .await;
                if let Err(err) = res
                    && err.code == Some(METHOD_NOT_FOUND)
                {
                    let _ = session
                        .rpc
                        .call_detailed("logout", json!({}), ACP_RPC_TIMEOUT)
                        .await;
                }
            }
        }
        let existing_keys = self
            .instance_secret_keys(&engine.id)
            .map(|status| status.keys)
            .unwrap_or_default();
        let mut cleared_keys = Vec::new();
        for key in existing_keys {
            if self.remove_instance_secret(&engine.id, &key).is_ok() {
                cleared_keys.push(key);
            }
        }
        clear_start_issue(&engine.id);
        self.engines.invalidate().await;
        Ok(AcpAuthLogoutResponse {
            agent_id,
            logged_out: true,
            cleared_keys,
        })
    }

    /// Lists configurable providers reported by an installed ACP agent via `providers/list`.
    pub async fn acp_agent_providers_list(&self, id: &str) -> Result<Value> {
        let (_, engine) = self.installed_acp_engine(id)?;
        let session = self.open_acp_session(&engine).await?;
        session
            .rpc
            .call_detailed("providers/list", json!({}), ACP_RPC_TIMEOUT)
            .await
            .map_err(|err| err.error)
    }

    /// Configures a provider on an installed ACP agent via `providers/set`.
    pub async fn acp_agent_providers_set(
        &self,
        id: &str,
        req: AcpProviderSetRequest,
    ) -> Result<Value> {
        let provider_id = req.provider_id.trim();
        if provider_id.is_empty() || provider_id.len() > 128 {
            return Err(CoreError::Invalid("Invalid provider id.".into()));
        }
        let (_, engine) = self.installed_acp_engine(id)?;
        let session = self.open_acp_session(&engine).await?;
        let mut params = match req.config {
            Value::Object(map) => map,
            Value::Null => serde_json::Map::new(),
            other => {
                let mut map = serde_json::Map::new();
                map.insert("config".into(), other);
                map
            }
        };
        params.insert("providerId".into(), Value::String(provider_id.to_owned()));
        session
            .rpc
            .call_detailed("providers/set", Value::Object(params), ACP_RPC_TIMEOUT)
            .await
            .map_err(|_| {
                CoreError::EngineUnavailable("The agent could not save provider settings.".into())
            })
    }

    /// Disables a provider on an installed ACP agent via `providers/disable`.
    pub async fn acp_agent_providers_disable(
        &self,
        id: &str,
        req: AcpProviderDisableRequest,
    ) -> Result<Value> {
        let provider_id = req.provider_id.trim();
        if provider_id.is_empty() || provider_id.len() > 128 {
            return Err(CoreError::Invalid("Invalid provider id.".into()));
        }
        let (_, engine) = self.installed_acp_engine(id)?;
        let session = self.open_acp_session(&engine).await?;
        session
            .rpc
            .call_detailed(
                "providers/disable",
                json!({ "providerId": provider_id }),
                ACP_RPC_TIMEOUT,
            )
            .await
            .map_err(|err| err.error)
    }
}
