//! Option B 4-method Antigravity authentication, OAuth URL validation, and ACP logout.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::watch;

use super::profile::{
    AntigravityAuthConfig, AntigravityAuthMethod, AntigravityProfile, DEFAULT_INSTANCE_ID,
    build_acp_args, build_spawn_env, has_saved_token_file, resolve_instance_dirs,
};
use super::{acp_initialize_request, read_rpc_response, write_rpc_line};
use crate::credentials::{CredentialError, Credentials, SpawnSecret, Status};
use crate::error::{CoreError, Result};
use crate::store::Store;

pub const GEMINI_KEY_ENGINE: &str = "antigravity-gemini";
pub const VERTEX_KEY_ENGINE: &str = "antigravity-vertex";
pub const ANTIGRAVITY_AUTH_STDOUT_PREFIX: &str =
    "Open the following link to authenticate the ACP server: ";
pub const ANTIGRAVITY_CODE_REDIRECT_URI: &str = "https://antigravity.google/oauth-callback";
const MAX_AUTH_URL_LEN: usize = 16_384;
const MAX_STATE_LEN: usize = 512;
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OAuthRedirectKind {
    Loopback,
    Code,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AntigravityAuthorizationUrl {
    pub authorization_url: String,
    pub redirect_uri: String,
    pub state: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthFlowPhase {
    #[default]
    Idle,
    Starting,
    Waiting,
    Verifying,
    Succeeded,
    Failed,
    Cancelled,
}

/// Non-secret auth inspection result. Never holds any API key or OAuth token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AntigravityAuthStatus {
    pub instance_id: String,
    pub signed_in: bool,
    pub active_method: AntigravityAuthMethod,
    pub gcp_project: String,
    pub gcp_location: String,
    pub gemini_key_saved: bool,
    pub vertex_key_saved: bool,
    pub token_file_present: bool,
    pub phase: AuthFlowPhase,
    pub authorization_url: Option<String>,
    pub message: Option<String>,
}

/// Input to configure an Antigravity instance's auth method and optional keychain key.
#[derive(Clone, Default)]
pub struct ConfigureAntigravityAuth {
    pub method: AntigravityAuthMethod,
    pub gcp_project: String,
    pub gcp_location: String,
    pub api_key: Option<String>,
}

impl std::fmt::Debug for ConfigureAntigravityAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigureAntigravityAuth")
            .field("method", &self.method)
            .field("gcp_project", &self.gcp_project)
            .field("gcp_location", &self.gcp_location)
            .field("has_api_key", &self.api_key.is_some())
            .finish()
    }
}

#[derive(Clone, Debug, Default)]
pub struct AuthFlowSnapshot {
    pub phase: AuthFlowPhase,
    pub authorization_url: Option<String>,
    pub message: Option<String>,
}

/// Validates a Google OAuth authorization URL emitted by Antigravity.
pub fn parse_antigravity_authorization_url(
    raw_url: &str,
    kind: OAuthRedirectKind,
) -> Result<AntigravityAuthorizationUrl> {
    let invalid =
        || CoreError::Invalid("Antigravity returned an invalid Google sign-in URL.".into());
    if raw_url.is_empty()
        || raw_url.len() > MAX_AUTH_URL_LEN
        || raw_url.chars().any(char::is_whitespace)
    {
        return Err(invalid());
    }
    let parsed = reqwest::Url::parse(raw_url).map_err(|_| invalid())?;
    let expected_path = match kind {
        OAuthRedirectKind::Loopback => "/o/oauth2/v2/auth",
        OAuthRedirectKind::Code => "/o/oauth2/auth",
    };
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("accounts.google.com")
        || parsed.port().is_some()
        || parsed.path() != expected_path
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err(invalid());
    }
    let params = collect_query_params(&parsed);
    let state = single_param(&params, "state").ok_or_else(invalid)?;
    let redirect_uri = single_param(&params, "redirect_uri").ok_or_else(invalid)?;
    let response_type = single_param(&params, "response_type").ok_or_else(invalid)?;
    if response_type != "code"
        || state.is_empty()
        || state.len() > MAX_STATE_LEN
        || state.chars().any(char::is_whitespace)
    {
        return Err(invalid());
    }
    let valid_redirect = match kind {
        OAuthRedirectKind::Code => redirect_uri == ANTIGRAVITY_CODE_REDIRECT_URI,
        OAuthRedirectKind::Loopback => is_valid_loopback_redirect(redirect_uri),
    };
    if !valid_redirect {
        return Err(invalid());
    }
    Ok(AntigravityAuthorizationUrl {
        authorization_url: raw_url.to_owned(),
        redirect_uri: redirect_uri.to_owned(),
        state: state.to_owned(),
    })
}

fn collect_query_params(url: &reqwest::Url) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for (k, v) in url.query_pairs() {
        map.entry(k.into_owned()).or_default().push(v.into_owned());
    }
    map
}

fn single_param<'a>(params: &'a HashMap<String, Vec<String>>, name: &str) -> Option<&'a str> {
    params
        .get(name)
        .filter(|v| v.len() == 1)
        .map(|v| v[0].as_str())
}

fn is_valid_loopback_redirect(uri: &str) -> bool {
    let Some(port_str) = uri
        .strip_prefix("http://127.0.0.1:")
        .and_then(|r| r.strip_suffix('/'))
    else {
        return false;
    };
    !port_str.is_empty()
        && !port_str.starts_with('0')
        && port_str.len() <= 5
        && port_str.parse::<u16>().is_ok_and(|port| port >= 1024)
}

/// Parses a user's pasted code or redirect URL for `agy acp --login`.
pub fn parse_login_response(
    pending: &AntigravityAuthorizationUrl,
    response: &str,
) -> Option<String> {
    let value = response.trim();
    if !value.is_empty()
        && value.len() <= 2048
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'~' | b'-'))
    {
        return Some(value.to_owned());
    }
    if value.len() > MAX_AUTH_URL_LEN || value.chars().any(char::is_whitespace) {
        return None;
    }
    let url = reqwest::Url::parse(value).ok()?;
    let origin_path = format!("{}{}", url.origin().ascii_serialization(), url.path());
    if origin_path != pending.redirect_uri || !url.username().is_empty() || url.password().is_some()
    {
        return None;
    }
    let params = collect_query_params(&url);
    let state = single_param(&params, "state")?;
    let code = single_param(&params, "code")?;
    (state == pending.state && !code.is_empty()).then(|| value.to_owned())
}

pub fn extract_authorization_url_line(line: &str) -> Option<&str> {
    line.trim_end_matches(['\r', '\n'])
        .strip_prefix(ANTIGRAVITY_AUTH_STDOUT_PREFIX)
}

pub fn is_logout_prompt(text: &str, has_attachments: bool) -> bool {
    !has_attachments && text.trim() == "/logout"
}

fn config_setting_key(instance_id: &str) -> String {
    let effective = if instance_id.trim().is_empty() {
        DEFAULT_INSTANCE_ID
    } else {
        instance_id
    };
    format!("antigravity.auth.{effective}")
}

fn opt_in_setting_key(engine: &str) -> String {
    format!("engine_credentials.{engine}")
}

pub fn load_instance_auth_config(store: &Store, instance_id: &str) -> AntigravityAuthConfig {
    store
        .setting(&config_setting_key(instance_id))
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_else(AntigravityAuthConfig::personal)
}

pub fn save_instance_auth_config(
    data_dir: &Path,
    store: &Store,
    credentials: &Credentials,
    instance_id: &str,
    input: &ConfigureAntigravityAuth,
) -> Result<AntigravityAuthConfig> {
    let config = AntigravityAuthConfig {
        auth_method: input.method,
        gcp_project: input.gcp_project.trim().to_owned(),
        gcp_location: input.gcp_location.trim().to_owned(),
    };
    if let Some(api_key) = input.api_key.as_deref() {
        let engine = input.method.credential_engine().ok_or_else(|| {
            CoreError::Invalid(format!("{} does not use an API key.", input.method.label()))
        })?;
        store
            .set_setting(&opt_in_setting_key(engine), "1")
            .map_err(|err| CoreError::Internal(format!("save credential opt-in: {err}")))?;
        credentials
            .save(engine, true, api_key)
            .map_err(|err| CoreError::Invalid(err.to_string()))?;
    }
    let has_key = input
        .method
        .credential_engine()
        .is_some_and(|engine| is_key_saved(store, credentials, engine));
    config.validate(has_key)?;
    let serialized = serde_json::to_string(&config)
        .map_err(|err| CoreError::Internal(format!("serialize antigravity config: {err}")))?;
    store
        .set_setting(&config_setting_key(instance_id), &serialized)
        .map_err(|err| CoreError::Internal(format!("save antigravity config: {err}")))?;
    super::profile::prepare_profile(data_dir, instance_id, &config)?;
    Ok(config)
}

pub fn is_key_saved(store: &Store, credentials: &Credentials, engine: &str) -> bool {
    let opted_in = store
        .setting(&opt_in_setting_key(engine))
        .ok()
        .flatten()
        .as_deref()
        == Some("1");
    opted_in && credentials.status(engine, true) == Ok(Status::Saved)
}

pub fn take_spawn_secret(
    store: &Store,
    credentials: &Credentials,
    method: AntigravityAuthMethod,
) -> Result<Option<SpawnSecret>> {
    let Some(engine) = method.credential_engine() else {
        return Ok(None);
    };
    let opted_in = store
        .setting(&opt_in_setting_key(engine))
        .map_err(|err| CoreError::Internal(format!("read credential opt-in: {err}")))?
        .as_deref()
        == Some("1");
    if !opted_in {
        return Ok(None);
    }
    credentials
        .take_for_spawn(engine, true)
        .map_err(|err| CoreError::EngineUnavailable(err.to_string()))
}

pub fn inspect_auth_state(
    data_dir: &Path,
    store: &Store,
    credentials: &Credentials,
    instance_id: &str,
    flow: &AuthFlowSnapshot,
) -> AntigravityAuthStatus {
    let config = load_instance_auth_config(store, instance_id);
    let dirs = resolve_instance_dirs(data_dir, instance_id);
    let token_file_present =
        dirs.token_path.is_file() && std::fs::metadata(&dirs.token_path).is_ok_and(|m| m.len() > 0);
    let gemini_key_saved = is_key_saved(store, credentials, GEMINI_KEY_ENGINE);
    let vertex_key_saved = is_key_saved(store, credentials, VERTEX_KEY_ENGINE);
    let has_gcp = !config.gcp_project.is_empty() && !config.gcp_location.is_empty();
    let signed_in = match config.auth_method {
        AntigravityAuthMethod::OauthPersonal | AntigravityAuthMethod::OauthBusiness => {
            token_file_present
        }
        AntigravityAuthMethod::GeminiApiKey => gemini_key_saved,
        AntigravityAuthMethod::AgentPlatform => vertex_key_saved || has_gcp,
    };
    AntigravityAuthStatus {
        instance_id: if instance_id.trim().is_empty() {
            DEFAULT_INSTANCE_ID.to_owned()
        } else {
            instance_id.to_owned()
        },
        signed_in,
        active_method: config.auth_method,
        gcp_project: config.gcp_project,
        gcp_location: config.gcp_location,
        gemini_key_saved,
        vertex_key_saved,
        token_file_present,
        phase: flow.phase,
        authorization_url: flow.authorization_url.clone(),
        message: flow.message.clone(),
    }
}

pub fn clear_local_credentials(
    data_dir: &Path,
    store: &Store,
    credentials: &Credentials,
    instance_id: &str,
) -> Result<()> {
    let dirs = resolve_instance_dirs(data_dir, instance_id);
    for file in [dirs.token_path, dirs.acp_dir.join("oauth_creds.json")] {
        if file.exists() {
            std::fs::remove_file(&file)?;
        }
    }
    for engine in [GEMINI_KEY_ENGINE, VERTEX_KEY_ENGINE] {
        let _ = store.set_setting(&opt_in_setting_key(engine), "0");
        match credentials.remove(engine) {
            Ok(()) | Err(CredentialError::Unavailable | CredentialError::UnknownEngine) => {}
            Err(err) => return Err(CoreError::Internal(err.to_string())),
        }
    }
    Ok(())
}

/// Live `agy acp --login` subprocess session for `oauth-personal` / `oauth-business`.
pub struct AntigravityLoginSession {
    child: Mutex<Option<Child>>,
    stdin: tokio::sync::Mutex<Option<ChildStdin>>,
    pending_url: Arc<Mutex<Option<AntigravityAuthorizationUrl>>>,
    flow_tx: watch::Sender<AuthFlowSnapshot>,
    profile: AntigravityProfile,
}

impl AntigravityLoginSession {
    pub fn subscribe(&self) -> watch::Receiver<AuthFlowSnapshot> {
        self.flow_tx.subscribe()
    }

    pub fn snapshot(&self) -> AuthFlowSnapshot {
        self.flow_tx.borrow().clone()
    }

    pub async fn submit_code(&self, response: &str) -> Result<()> {
        let pending = self
            .pending_url
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| {
                CoreError::Invalid("Wait for the Google sign-in link before sending a code.".into())
            })?;
        let accepted = parse_login_response(&pending, response).ok_or_else(|| {
            CoreError::Invalid(
                "Paste the code from the Antigravity page, or that page's full URL.".into(),
            )
        })?;
        let mut guard = self.stdin.lock().await;
        let stdin = guard.as_mut().ok_or_else(|| {
            CoreError::EngineUnavailable("The Antigravity sign-in input is already closed.".into())
        })?;
        stdin.write_all(accepted.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        stdin.flush().await?;
        drop(guard);
        let _ = self.flow_tx.send(AuthFlowSnapshot {
            phase: AuthFlowPhase::Verifying,
            authorization_url: None,
            message: Some("Waiting for Google to finish sign-in.".into()),
        });
        Ok(())
    }

    pub async fn wait(&self) -> Result<()> {
        let mut child = self
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .ok_or_else(|| CoreError::Internal("login process already awaited".into()))?;
        let status = child.wait().await?;
        if status.success() && has_saved_token_file(&self.profile) {
            let _ = self.flow_tx.send(AuthFlowSnapshot {
                phase: AuthFlowPhase::Succeeded,
                authorization_url: None,
                message: Some("Signed in with Google.".into()),
            });
            return Ok(());
        }
        let _ = self.flow_tx.send(AuthFlowSnapshot {
            phase: AuthFlowPhase::Failed,
            authorization_url: None,
            message: Some("Google sign-in failed. Start sign-in again.".into()),
        });
        Err(CoreError::EngineUnavailable(
            "Antigravity sign-in did not complete.".into(),
        ))
    }

    pub fn cancel(&self) {
        if let Some(mut child) = self
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = child.start_kill();
        }
        let _ = self.flow_tx.send(AuthFlowSnapshot {
            phase: AuthFlowPhase::Cancelled,
            authorization_url: None,
            message: Some("Google sign-in was cancelled.".into()),
        });
    }
}

/// Starts `agy acp --login` in the isolated profile and captures its Google OAuth URL.
pub fn start_login_process(
    executable: &Path,
    profile: AntigravityProfile,
    method: AntigravityAuthMethod,
) -> Result<AntigravityLoginSession> {
    let mut args = build_acp_args(&profile.gemini_home, None);
    args.push("--login".into());
    let base_env: Vec<(String, String)> = std::env::vars().collect();
    let clean_env = build_spawn_env(&profile, &base_env, method, None);

    let mut cmd = Command::new(executable);
    crate::host::child_env::for_engine(cmd.as_std_mut());
    cmd.env_clear();
    cmd.envs(clean_env);
    cmd.args(&args)
        .current_dir(&profile.gemini_home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|err| {
        CoreError::EngineUnavailable(format!("Could not start Antigravity sign-in: {err}"))
    })?;
    let stdin = child.stdin.take();
    let (flow_tx, _) = watch::channel(AuthFlowSnapshot {
        phase: AuthFlowPhase::Starting,
        authorization_url: None,
        message: Some("Starting Google sign-in.".into()),
    });
    let pending_url = Arc::new(Mutex::new(None));
    if let Some(stdout) = child.stdout.take() {
        spawn_url_reader(stdout, pending_url.clone(), flow_tx.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        spawn_url_reader(stderr, pending_url.clone(), flow_tx.clone());
    }
    Ok(AntigravityLoginSession {
        child: Mutex::new(Some(child)),
        stdin: tokio::sync::Mutex::new(stdin),
        pending_url,
        flow_tx,
        profile,
    })
}

fn spawn_url_reader<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
    stream: R,
    pending_ref: Arc<Mutex<Option<AntigravityAuthorizationUrl>>>,
    tx: watch::Sender<AuthFlowSnapshot>,
) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(raw) = extract_authorization_url_line(&line)
                && let Ok(parsed) =
                    parse_antigravity_authorization_url(raw, OAuthRedirectKind::Code)
            {
                let url = parsed.authorization_url.clone();
                *pending_ref
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(parsed);
                let _ = tx.send(AuthFlowSnapshot {
                    phase: AuthFlowPhase::Waiting,
                    authorization_url: Some(url),
                    message: Some("Open the Google sign-in link, then paste the code here.".into()),
                });
            }
        }
    });
}

/// Runs ACP `initialize` + `logout` against an Antigravity executable in its isolated profile.
pub async fn acp_logout(
    executable: &Path,
    profile: &AntigravityProfile,
    method: AntigravityAuthMethod,
) -> Result<()> {
    let args = build_acp_args(&profile.gemini_home, None);
    let base_env: Vec<(String, String)> = std::env::vars().collect();
    let clean_env = build_spawn_env(profile, &base_env, method, None);

    let mut cmd = Command::new(executable);
    crate::host::child_env::for_engine(cmd.as_std_mut());
    cmd.env_clear();
    cmd.envs(clean_env);
    cmd.args(&args)
        .current_dir(&profile.gemini_home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|err| {
        CoreError::EngineUnavailable(format!("Could not start Antigravity for sign-out: {err}"))
    })?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| CoreError::Internal("antigravity stdin missing".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| CoreError::Internal("antigravity stdout missing".into()))?;
    let mut lines = BufReader::new(stdout).lines();

    let work = async {
        write_rpc_line(&mut stdin, &acp_initialize_request()).await?;
        let init = read_rpc_response(&mut lines, 1).await?;
        let supports_logout = init
            .pointer("/agentCapabilities/auth/logout")
            .is_some_and(|v| v.as_bool() == Some(true) || v.is_object())
            || init
                .pointer("/capabilities/auth/logout")
                .is_some_and(|v| v.as_bool() == Some(true) || v.is_object());
        if !supports_logout {
            return Err(CoreError::Unsupported(
                "This Antigravity version does not support sign-out.".into(),
            ));
        }
        write_rpc_line(
            &mut stdin,
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "logout", "params": {} }),
        )
        .await?;
        let _ = read_rpc_response(&mut lines, 2).await?;
        drop(stdin);
        let _ = child.wait().await;
        Ok::<(), CoreError>(())
    };
    tokio::time::timeout(LOGOUT_TIMEOUT, work)
        .await
        .map_err(|_| CoreError::EngineUnavailable("Antigravity sign-out timed out.".into()))?
}
