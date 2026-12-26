//! Option B Antigravity (`agy`) per-instance profile isolation, 4-method auth,
//! and managed runtime fallback.

pub mod auth;
pub mod profile;
pub mod runtime;
mod runtime_install;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_install_cleanup;
#[cfg(test)]
mod tests_runtime;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use orbyn_contracts::CustomEngine;

use auth::{
    AntigravityAuthStatus, AntigravityLoginSession, AuthFlowPhase, AuthFlowSnapshot,
    ConfigureAntigravityAuth,
};
use profile::{AntigravityAuthMethod, AntigravityProfile};
use runtime::AntigravityExecutable;

use crate::credentials::Credentials;
use crate::error::Result;
use crate::store::Store;

/// Prepared launch metadata for an Antigravity instance.
pub struct PreparedAntigravityLaunch {
    pub profile: AntigravityProfile,
    pub auth_method: AntigravityAuthMethod,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl std::fmt::Debug for PreparedAntigravityLaunch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let keys: Vec<&str> = self.env.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("PreparedAntigravityLaunch")
            .field("gemini_home", &self.profile.gemini_home)
            .field("auth_method", &self.auth_method)
            .field("args", &self.args)
            .field("env_keys", &keys)
            .finish()
    }
}

/// Prepared non-secret launch metadata for `EngineManager::custom_driver_for`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AntigravityLaunch {
    pub env: Vec<(String, String)>,
    pub secret_auth_method: Option<AntigravityAuthMethod>,
}

/// Owns per-instance Antigravity profiles, Option B auth, and managed runtime installation.
pub struct AntigravityManager {
    data_dir: PathBuf,
    store: Arc<Store>,
    credentials: Mutex<Credentials>,
    http: reqwest::Client,
    flows: Mutex<HashMap<String, AuthFlowSnapshot>>,
}

impl std::fmt::Debug for AntigravityManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AntigravityManager")
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

impl AntigravityManager {
    pub fn new(
        data_dir: PathBuf,
        store: Arc<Store>,
        credentials: Credentials,
        http: reqwest::Client,
    ) -> Self {
        Self {
            data_dir,
            store,
            credentials: Mutex::new(credentials),
            http,
            flows: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn set_credentials(&self, credentials: Credentials) {
        *self
            .credentials
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = credentials;
    }

    fn credentials(&self) -> Credentials {
        self.credentials
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn auth_status(&self, instance_id: &str) -> AntigravityAuthStatus {
        let flow = self
            .flows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(effective_instance_id(instance_id))
            .cloned()
            .unwrap_or_default();
        auth::inspect_auth_state(
            &self.data_dir,
            &self.store,
            &self.credentials(),
            instance_id,
            &flow,
        )
    }

    pub fn configure_auth(
        &self,
        instance_id: &str,
        input: &ConfigureAntigravityAuth,
    ) -> Result<AntigravityAuthStatus> {
        auth::save_instance_auth_config(
            &self.data_dir,
            &self.store,
            &self.credentials(),
            instance_id,
            input,
        )?;
        self.set_flow_snapshot(
            instance_id,
            AuthFlowSnapshot {
                phase: AuthFlowPhase::Idle,
                authorization_url: None,
                message: None,
            },
        );
        Ok(self.auth_status(instance_id))
    }

    pub async fn start_login(
        &self,
        instance_id: &str,
        custom_path: Option<&str>,
    ) -> Result<AntigravityLoginSession> {
        let config = auth::load_instance_auth_config(&self.store, instance_id);
        let profile = profile::prepare_profile(&self.data_dir, instance_id, &config)?;
        let exe = runtime::resolve_executable(Some(&self.data_dir), custom_path).await?;
        let session = auth::start_login_process(&exe.executable_path, profile, config.auth_method)?;
        let snapshot = session.snapshot();
        self.set_flow_snapshot(instance_id, snapshot);
        Ok(session)
    }

    pub async fn logout(
        &self,
        instance_id: &str,
        custom_path: Option<&str>,
    ) -> Result<AntigravityAuthStatus> {
        let config = auth::load_instance_auth_config(&self.store, instance_id);
        let profile = profile::prepare_profile(&self.data_dir, instance_id, &config)?;
        if let Ok(exe) = runtime::resolve_executable(Some(&self.data_dir), custom_path).await {
            let _ = auth::acp_logout(&exe.executable_path, &profile, config.auth_method).await;
        }
        auth::clear_local_credentials(
            &self.data_dir,
            &self.store,
            &self.credentials(),
            instance_id,
        )?;
        self.set_flow_snapshot(
            instance_id,
            AuthFlowSnapshot {
                phase: AuthFlowPhase::Idle,
                authorization_url: None,
                message: Some("Signed out of Antigravity.".into()),
            },
        );
        Ok(self.auth_status(instance_id))
    }

    pub async fn resolve_binary(&self, custom_path: Option<&str>) -> Result<AntigravityExecutable> {
        runtime::resolve_executable(Some(&self.data_dir), custom_path).await
    }

    pub async fn install_managed(&self) -> Result<AntigravityExecutable> {
        let asset = runtime::fetch_latest_manifest(&self.http).await?;
        runtime::install_asset(&self.data_dir, &self.http, &asset).await
    }

    pub fn remove_managed(&self) -> Result<()> {
        runtime::remove_managed(&self.data_dir)
    }

    pub fn prepare_launch(&self, instance_id: &str) -> Result<PreparedAntigravityLaunch> {
        let config = auth::load_instance_auth_config(&self.store, instance_id);
        let profile = profile::prepare_profile(&self.data_dir, instance_id, &config)?;
        let secret = auth::take_spawn_secret(&self.store, &self.credentials(), config.auth_method)?;
        let base_env: Vec<(String, String)> = std::env::vars().collect();
        let env =
            profile::build_spawn_env(&profile, &base_env, config.auth_method, secret.as_ref());
        let args = profile::build_acp_args(&profile.gemini_home, None);
        Ok(PreparedAntigravityLaunch {
            profile,
            auth_method: config.auth_method,
            args,
            env,
        })
    }

    fn set_flow_snapshot(&self, instance_id: &str, snapshot: AuthFlowSnapshot) {
        self.flows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(effective_instance_id(instance_id).to_owned(), snapshot);
    }
}

pub(super) fn effective_instance_id(instance_id: &str) -> &str {
    let trimmed = instance_id.trim();
    if trimmed.is_empty() {
        profile::DEFAULT_INSTANCE_ID
    } else {
        trimmed
    }
}

/// Wires Antigravity managed binary fallback, isolated `GEMINI_HOME` args, and non-secret spawn
/// env for `EngineManager::custom_driver_for`. Never reads or returns API keys.
pub(crate) fn prepare_engine_launch(
    data_dir: &Path,
    store: &Store,
    engine: &mut CustomEngine,
) -> Result<AntigravityLaunch> {
    let managed_active = runtime::managed_root_dir(data_dir).join("active.json");
    let resolved_path = crate::host::process::resolve(&engine.target);
    let use_managed = match resolved_path {
        None => true,
        Some(ref resolved) if managed_active.exists() => {
            runtime::probe_version_blocking(&resolved.path)
                .as_deref()
                .is_some_and(|v| !runtime::is_compatible_version(v))
        }
        Some(_) => false,
    };
    if use_managed && let Ok(Some(managed)) = runtime::resolve_managed(data_dir) {
        engine.target = managed.executable_path.to_string_lossy().into_owned();
        if !engine.args.iter().any(|arg| arg == "acp") {
            engine.args.insert(0, "acp".to_owned());
        }
    }

    let config = auth::load_instance_auth_config(store, &engine.id);
    let profile = profile::prepare_profile(data_dir, &engine.id, &config)?;
    if crate::agents::engines::known::is_agy_cli(&engine.target)
        && !engine.args.iter().any(|arg| arg == "--gemini-dir")
    {
        engine.args.push("--gemini-dir".into());
        engine
            .args
            .push(profile.gemini_home.to_string_lossy().into_owned());
        engine.args.push("--app-data-dir".into());
        engine.args.push(profile::ACP_APP_DATA_DIR.into());
    }

    let mut env = vec![
        (
            "GEMINI_HOME".to_owned(),
            profile.gemini_home.to_string_lossy().into_owned(),
        ),
        ("AGY_ACP_FORCE_FILE_STORAGE".to_owned(), "1".to_owned()),
        ("AGY_CLI_DISABLE_AUTO_UPDATE".to_owned(), "true".to_owned()),
        ("PYTHONUNBUFFERED".to_owned(), "1".to_owned()),
        ("ELECTRON_RUN_AS_NODE".to_owned(), "1".to_owned()),
    ];
    if config.auth_method == AntigravityAuthMethod::OauthPersonal {
        let ssh = std::env::var("SSH_CONNECTION")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| profile::DEFAULT_SSH_CONNECTION.to_owned());
        env.push(("SSH_CONNECTION".to_owned(), ssh));
    }
    if std::env::var_os("SSL_CERT_FILE").is_none()
        && std::env::var_os("SSL_CERT_DIR").is_none()
        && let Some(ca) = &profile.ca_bundle_path
    {
        env.push((
            "SSL_CERT_FILE".to_owned(),
            ca.to_string_lossy().into_owned(),
        ));
    }
    Ok(AntigravityLaunch {
        env,
        secret_auth_method: config
            .auth_method
            .credential_engine()
            .map(|_| config.auth_method),
    })
}

pub(super) fn acp_initialize_request() -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": 2,
            "info": { "name": "orbyn", "version": env!("CARGO_PKG_VERSION") },
            "capabilities": { "auth": { "terminal": {} } },
            "clientInfo": { "name": "orbyn", "version": env!("CARGO_PKG_VERSION") },
            "clientCapabilities": {
                "fs": { "readTextFile": false, "writeTextFile": false },
                "terminal": false
            }
        }
    })
}

pub(super) async fn write_rpc_line(
    stdin: &mut tokio::process::ChildStdin,
    payload: &serde_json::Value,
) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let text = serde_json::to_string(payload)
        .map_err(|err| crate::error::CoreError::Internal(format!("encode rpc: {err}")))?;
    stdin.write_all(text.as_bytes()).await?;
    stdin.write_all(b"\n").await?;
    stdin.flush().await?;
    Ok(())
}

pub(super) async fn read_rpc_response(
    lines: &mut tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    expected_id: u64,
) -> Result<serde_json::Value> {
    while let Some(line) = lines.next_line().await? {
        let Ok(msg) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if msg.get("id").and_then(serde_json::Value::as_u64) != Some(expected_id) {
            continue;
        }
        if let Some(err) = msg.get("error") {
            let detail = err
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Antigravity rejected request.");
            return Err(crate::error::CoreError::EngineUnavailable(
                detail.to_owned(),
            ));
        }
        return Ok(msg
            .get("result")
            .cloned()
            .unwrap_or(serde_json::Value::Null));
    }
    Err(crate::error::CoreError::EngineUnavailable(
        "Antigravity exited before answering.".into(),
    ))
}

/// Validates an Antigravity ACP `initialize` result payload.
pub fn validate_initialize_response(
    init: &serde_json::Value,
    expected_version: &str,
) -> Result<()> {
    use serde_json::Value;
    let invalid = || {
        crate::error::CoreError::EngineUnavailable(
            "The downloaded runtime did not identify as the expected Google Antigravity release."
                .into(),
        )
    };
    if !matches!(
        init.get("protocolVersion").and_then(Value::as_u64),
        Some(1 | 2)
    ) {
        return Err(invalid());
    }
    let info = init.get("agentInfo").or_else(|| init.get("info"));
    if info.and_then(|v| v.get("name")).and_then(Value::as_str) != Some("Antigravity ACP Server")
        || info.and_then(|v| v.get("version")).and_then(Value::as_str) != Some(expected_version)
    {
        return Err(invalid());
    }
    let caps = init
        .get("agentCapabilities")
        .or_else(|| init.get("capabilities"));
    let load_ok = caps
        .and_then(|c| c.get("loadSession"))
        .and_then(Value::as_bool)
        == Some(true);
    let resume_ok = caps
        .and_then(|c| c.get("sessionCapabilities"))
        .and_then(|s| s.get("resume"))
        .is_some_and(|v| v.is_object() || v.as_bool() == Some(true));
    let logout_ok = caps
        .and_then(|c| c.get("auth"))
        .and_then(|a| a.get("logout"))
        .is_some_and(|v| v.as_bool() == Some(true) || v.is_object());
    let oauth_ok = init
        .get("authMethods")
        .and_then(Value::as_array)
        .is_some_and(|ms| {
            ms.iter()
                .any(|m| m.get("id").and_then(Value::as_str) == Some("oauth-personal"))
        });
    if !load_ok || !resume_ok || !logout_ok || !oauth_ok {
        return Err(invalid());
    }
    Ok(())
}

/// Builds an Antigravity subprocess command with profile isolation applied first and
/// `host::child_env::for_engine` applied last so Orbyn account, vault, and session secrets
/// are always scrubbed and never re-injected by `build_spawn_env`.
pub(super) fn build_isolated_command(
    executable: &Path,
    profile: &AntigravityProfile,
    method: AntigravityAuthMethod,
    args: &[String],
) -> tokio::process::Command {
    let base_env: Vec<(String, String)> = std::env::vars().collect();
    let clean_env = profile::build_spawn_env(profile, &base_env, method, None);

    let mut cmd = tokio::process::Command::new(executable);
    cmd.env_clear();
    cmd.envs(clean_env);
    crate::host::child_env::for_engine(cmd.as_std_mut());
    cmd.args(args)
        .current_dir(&profile.gemini_home)
        .kill_on_drop(true);
    cmd
}

/// Spawns a candidate executable in an isolated temp profile and validates ACP `initialize`.
pub async fn validate_acp_executable(executable: &Path, expected_version: &str) -> Result<()> {
    use std::process::Stdio;
    use tokio::io::AsyncBufReadExt;

    let temp = profile::ScopedDir::create_in(&std::env::temp_dir(), "orbyn-antigravity-validate-")?;
    let profile_dir = temp.0.join("profile");
    let acp_dir = profile_dir.join(profile::ACP_APP_DATA_DIR);
    let dirs = profile::AntigravityInstanceDirs {
        profile: profile_dir.clone(),
        acp_dir: acp_dir.clone(),
        settings_path: acp_dir.join("settings.json"),
        token_path: acp_dir.join("acp_token.json"),
        runtime_temp: temp.0.join("tmp"),
    };
    let prof = profile::prepare_profile_at(
        &dirs,
        &profile::AntigravityAuthConfig::personal(),
        profile::resolve_ca_bundle(),
    )?;
    let args = profile::build_acp_args(&prof.gemini_home, None);

    let mut cmd = build_isolated_command(
        executable,
        &prof,
        AntigravityAuthMethod::OauthPersonal,
        &args,
    );
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|err| {
        crate::error::CoreError::EngineUnavailable(format!(
            "Could not start downloaded Antigravity binary: {err}"
        ))
    })?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| crate::error::CoreError::Internal("validation stdin missing".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| crate::error::CoreError::Internal("validation stdout missing".into()))?;
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    let result = tokio::time::timeout(std::time::Duration::from_secs(90), async {
        write_rpc_line(&mut stdin, &acp_initialize_request()).await?;
        let init = read_rpc_response(&mut lines, 1).await?;
        validate_initialize_response(&init, expected_version)
    })
    .await
    .map_err(|_| {
        crate::error::CoreError::EngineUnavailable(
            "Antigravity runtime verification timed out.".into(),
        )
    })?;
    drop(stdin);
    let _ = child.kill().await;
    result
}
