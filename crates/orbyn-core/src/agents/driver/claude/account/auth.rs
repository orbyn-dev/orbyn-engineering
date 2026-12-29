//! Option B in-app Claude Code sign-in (`claude auth login`), status, and logout.
//!
//! Spawns the unmodified `claude` CLI and never reads or stores Claude OAuth tokens.
//! On local Unix, a `0700` temporary `BROWSER` helper captures the localhost callback URL.
//! On remote sessions or Windows, `BROWSER=true` causes the CLI to print the claude.ai URL
//! and accept a one-time code on stdin (never logged).

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

use super::env::apply_instance_env;
use crate::error::{CoreError, Result};

const AUTH_CMD_TIMEOUT: Duration = Duration::from_secs(30);
const URL_CAPTURE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_URL_LENGTH: usize = 16_384;
const MAX_CODE_LENGTH: usize = 4_096;

/// Snapshot of an in-progress or completed Claude sign-in flow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AuthFlowStatus {
    pub flow_id: String,
    /// `"waiting_browser" | "waiting_code" | "verifying" | "signed_in" | "failed"`
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub accepts_code: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

struct AuthFlow {
    flow_id: String,
    engine_id: String,
    state: String,
    url: Option<String>,
    accepts_code: bool,
    code_submitted: bool,
    cancelled: bool,
    error: Option<String>,
    stdin_tx: Option<mpsc::Sender<String>>,
    cancel_tx: Option<oneshot::Sender<()>>,
    temp_dir: PathBuf,
}

impl AuthFlow {
    fn snapshot(&self) -> AuthFlowStatus {
        AuthFlowStatus {
            flow_id: self.flow_id.clone(),
            state: self.state.clone(),
            url: self.url.clone(),
            accepts_code: self.accepts_code,
            error: self.error.clone(),
        }
    }
}

/// Validates a sign-in method (`claudeai`, `console`, or `sso`).
pub fn validate_method(method: &str) -> Result<&'static str> {
    match method.trim() {
        "claudeai" => Ok("claudeai"),
        "console" => Ok("console"),
        "sso" => Ok("sso"),
        _ => Err(CoreError::Invalid(
            "Sign-in method must be claudeai, console, or sso.".into(),
        )),
    }
}

/// Validates a sign-in URL captured from the `claude auth login` CLI.
///
/// Requires `https://`, no whitespace/control chars, no userinfo, length `<= 16_384`,
/// and host matching `claude.ai`, `claude.com`, or `anthropic.com` (or their subdomains).
pub fn validate_sign_in_url(raw: &str) -> Option<String> {
    let text = raw.trim();
    if text.is_empty()
        || text.len() > MAX_URL_LENGTH
        || text.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url = reqwest::Url::parse(text).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let allowed = ["claude.ai", "claude.com", "anthropic.com"]
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")));
    allowed.then(|| text.to_owned())
}

/// Validates a one-time authorization code pasted by the user. Never includes the code in errors.
pub fn validate_code(raw: &str) -> Result<String> {
    let code = raw.trim();
    if code.is_empty()
        || code.len() > MAX_CODE_LENGTH
        || code.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(CoreError::Invalid(
            "Paste the code that claude.ai shows, then try again.".into(),
        ));
    }
    Ok(code.to_owned())
}

#[cfg(unix)]
fn quote_shell_arg(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn create_temp_login_dir() -> Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("orbyn-claude-login-{}", ulid::Ulid::generate()));
    std::fs::create_dir_all(&dir)
        .map_err(|_| CoreError::Internal("Could not prepare Claude Code sign-in.".into()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|_| {
            CoreError::Internal("Could not secure Claude Code sign-in folder.".into())
        })?;
    }
    Ok(dir)
}

#[cfg(unix)]
fn write_browser_helper(dir: &std::path::Path, captured_path: &std::path::Path) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let helper = dir.join("browser");
    let partial = dir.join("url.partial");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$1\" > {} && mv {} {}\n",
        quote_shell_arg(&partial.to_string_lossy()),
        quote_shell_arg(&partial.to_string_lossy()),
        quote_shell_arg(&captured_path.to_string_lossy()),
    );
    std::fs::write(&helper, script)
        .map_err(|_| CoreError::Internal("Could not prepare Claude Code sign-in.".into()))?;
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700))
        .map_err(|_| CoreError::Internal("Could not prepare Claude Code sign-in.".into()))?;
    Ok(helper)
}

fn claude_command(
    binary: &str,
    config_dir: Option<&str>,
    unavailable_msg: &str,
) -> Result<Command> {
    let resolved = crate::host::process::resolve(binary)
        .ok_or_else(|| CoreError::EngineUnavailable(unavailable_msg.into()))?;
    let mut cmd = Command::new(&resolved.program);
    cmd.args(&resolved.prefix);
    crate::host::child_env::for_engine(cmd.as_std_mut());
    apply_instance_env(cmd.as_std_mut(), config_dir, None, None);
    Ok(cmd)
}

fn prune_finished_flows(flows: &mut HashMap<String, AuthFlow>) {
    if flows.len() <= 32 {
        return;
    }
    let mut finished: Vec<String> = flows
        .iter()
        .filter(|(_, f)| matches!(f.state.as_str(), "signed_in" | "failed"))
        .map(|(id, _)| id.clone())
        .collect();
    finished.sort();
    let excess = flows.len().saturating_sub(32);
    for id in finished.into_iter().take(excess) {
        flows.remove(&id);
    }
}

/// Manages active and recent `claude auth login` flows in memory.
#[derive(Clone, Default)]
pub struct ClaudeAuthManager {
    flows: Arc<Mutex<HashMap<String, AuthFlow>>>,
}

impl ClaudeAuthManager {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, AuthFlow>> {
        self.flows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Starts `claude auth login --<method>` and waits until the sign-in URL is captured.
    pub async fn start_login(
        &self,
        engine_id: &str,
        binary: &str,
        method: &str,
        config_dir: Option<&str>,
        remote: bool,
    ) -> Result<AuthFlowStatus> {
        let method = validate_method(method)?;
        let mut cmd = claude_command(binary, config_dir, "Could not start Claude Code sign-in.")?;
        let temp_dir = create_temp_login_dir()?;
        let captured_path = temp_dir.join("url");
        let use_opened_url = !remote && cfg!(unix);

        #[cfg(unix)]
        if use_opened_url {
            let helper = write_browser_helper(&temp_dir, &captured_path)?;
            cmd.env("BROWSER", &helper);
        } else {
            cmd.env("BROWSER", "true");
        }
        #[cfg(not(unix))]
        {
            cmd.env("BROWSER", "true");
        }

        cmd.args(["auth", "login", &format!("--{method}")])
            .current_dir(&temp_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|_| {
            let _ = std::fs::remove_dir_all(&temp_dir);
            CoreError::EngineUnavailable("Could not start Claude Code sign-in.".into())
        })?;

        let child_stdin = child.stdin.take();
        let child_stdout = child.stdout.take();
        let (stdin_tx, mut stdin_rx) = mpsc::channel::<String>(2);
        if let Some(mut stdin) = child_stdin {
            tokio::spawn(async move {
                while let Some(line) = stdin_rx.recv().await {
                    if stdin.write_all(line.as_bytes()).await.is_err() {
                        break;
                    }
                    let _ = stdin.flush().await;
                }
            });
        }

        let (url_tx, url_rx) = oneshot::channel::<String>();
        let url_tx = Arc::new(Mutex::new(Some(url_tx)));

        if let Some(stdout) = child_stdout {
            let url_tx_stdout = Arc::clone(&url_tx);
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(valid) = validate_sign_in_url(&line)
                        && let Some(tx) = url_tx_stdout
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .take()
                    {
                        let _ = tx.send(valid);
                    }
                }
            });
        }

        if use_opened_url {
            let watch_path = captured_path.clone();
            let url_tx_file = Arc::clone(&url_tx);
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_millis(50));
                let deadline = tokio::time::Instant::now() + URL_CAPTURE_TIMEOUT;
                while tokio::time::Instant::now() < deadline {
                    ticker.tick().await;
                    if let Ok(text) = tokio::fs::read_to_string(&watch_path).await
                        && let Some(valid) = validate_sign_in_url(&text)
                    {
                        if let Some(tx) = url_tx_file
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .take()
                        {
                            let _ = tx.send(valid);
                        }
                        break;
                    }
                    if url_tx_file
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .is_none()
                    {
                        break;
                    }
                }
            });
        }

        let captured_url = tokio::select! {
            res = tokio::time::timeout(URL_CAPTURE_TIMEOUT, url_rx) => {
                match res {
                    Ok(Ok(url)) => url,
                    _ => {
                        let _ = child.kill().await;
                        let _ = std::fs::remove_dir_all(&temp_dir);
                        return Err(CoreError::EngineUnavailable(
                            "Claude Code did not provide a sign-in link in time.".into(),
                        ));
                    }
                }
            }
            _ = child.wait() => {
                let _ = std::fs::remove_dir_all(&temp_dir);
                return Err(CoreError::EngineUnavailable(
                    "Claude Code stopped before it showed a sign-in link.".into(),
                ));
            }
        };

        let flow_id = ulid::Ulid::generate().to_string();
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
        let initial_state = if use_opened_url {
            "waiting_browser"
        } else {
            "waiting_code"
        };
        let flow = AuthFlow {
            flow_id: flow_id.clone(),
            engine_id: engine_id.to_owned(),
            state: initial_state.to_owned(),
            url: Some(captured_url),
            accepts_code: !use_opened_url,
            code_submitted: false,
            cancelled: false,
            error: None,
            stdin_tx: (!use_opened_url).then_some(stdin_tx),
            cancel_tx: Some(cancel_tx),
            temp_dir: temp_dir.clone(),
        };
        let snapshot = flow.snapshot();
        {
            let mut guard = self.lock();
            guard.insert(flow_id.clone(), flow);
            prune_finished_flows(&mut guard);
        }

        let flows = Arc::clone(&self.flows);
        let binary_owned = binary.to_owned();
        let config_dir_owned = config_dir.map(str::to_owned);
        tokio::spawn(async move {
            let outcome = tokio::select! {
                _ = cancel_rx => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    Err("Sign-in cancelled.".to_owned())
                }
                status = child.wait() => {
                    match status {
                        Ok(exit) if exit.success() => Ok(()),
                        _ => Err("Claude Code could not finish sign-in. Start sign-in again.".to_owned()),
                    }
                }
            };
            let _ = std::fs::remove_dir_all(&temp_dir);
            let final_state = match outcome {
                Ok(()) => {
                    let cancelled = {
                        let mut guard = flows
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        match guard.get_mut(&flow_id) {
                            Some(entry) if !entry.cancelled => {
                                entry.state = "verifying".into();
                                false
                            }
                            _ => true,
                        }
                    };
                    if cancelled {
                        return;
                    }
                    let logged_in = auth_status(&binary_owned, config_dir_owned.as_deref())
                        .await
                        .ok()
                        .and_then(|v| v.get("loggedIn").and_then(Value::as_bool))
                        .unwrap_or(false);
                    if logged_in {
                        ("signed_in".to_owned(), None)
                    } else {
                        (
                            "failed".to_owned(),
                            Some(
                                "Claude Code did not report a signed-in account. Start sign-in again."
                                    .to_owned(),
                            ),
                        )
                    }
                }
                Err(message) => ("failed".to_owned(), Some(message)),
            };
            let mut guard = flows
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(entry) = guard.get_mut(&flow_id) {
                if entry.cancelled {
                    return;
                }
                entry.state = final_state.0;
                entry.error = final_state.1;
                entry.stdin_tx = None;
                entry.cancel_tx = None;
            }
            prune_finished_flows(&mut guard);
        });

        Ok(snapshot)
    }

    /// Submits a one-time authorization code to an active flow (once-only, never logged).
    pub async fn submit_code(&self, engine_id: &str, flow_id: &str, raw_code: &str) -> Result<()> {
        let code = validate_code(raw_code)?;
        let tx = {
            let mut guard = self.lock();
            let flow = guard
                .get_mut(flow_id)
                .filter(|f| f.engine_id == engine_id)
                .ok_or_else(|| CoreError::NotFound("Sign-in flow not found.".into()))?;
            if !flow.accepts_code {
                return Err(CoreError::Invalid(
                    "This sign-in flow completes in your browser and does not take a code.".into(),
                ));
            }
            if flow.code_submitted {
                return Err(CoreError::Invalid(
                    "A code was already sent. Start sign-in again to retry.".into(),
                ));
            }
            let tx = flow.stdin_tx.take().ok_or_else(|| {
                CoreError::Invalid("This sign-in flow is no longer waiting for a code.".into())
            })?;
            flow.code_submitted = true;
            flow.state = "verifying".into();
            tx
        };
        tx.send(format!("{code}\n"))
            .await
            .map_err(|_| CoreError::EngineUnavailable("Sign-in process closed.".into()))
    }

    /// Returns the current status of a sign-in flow.
    pub fn status(&self, engine_id: &str, flow_id: &str) -> Result<AuthFlowStatus> {
        let guard = self.lock();
        guard
            .get(flow_id)
            .filter(|f| f.engine_id == engine_id)
            .map(AuthFlow::snapshot)
            .ok_or_else(|| CoreError::NotFound("Sign-in flow not found.".into()))
    }

    /// Cancels an active sign-in flow, kills its child process, and removes its temp directory.
    pub fn cancel(&self, engine_id: &str, flow_id: &str) -> Result<()> {
        let mut guard = self.lock();
        let flow = guard
            .get_mut(flow_id)
            .filter(|f| f.engine_id == engine_id)
            .ok_or_else(|| CoreError::NotFound("Sign-in flow not found.".into()))?;
        flow.cancelled = true;
        if let Some(tx) = flow.cancel_tx.take() {
            let _ = tx.send(());
        }
        flow.stdin_tx = None;
        flow.state = "failed".into();
        flow.error = Some("Sign-in cancelled.".into());
        let _ = std::fs::remove_dir_all(&flow.temp_dir);
        Ok(())
    }
}

/// Runs `claude auth logout` with a 30-second timeout.
pub async fn logout(binary: &str, config_dir: Option<&str>) -> Result<()> {
    let mut cmd = claude_command(binary, config_dir, "Could not start Claude Code sign-out.")?;
    cmd.args(["auth", "logout"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let status = tokio::time::timeout(AUTH_CMD_TIMEOUT, cmd.status())
        .await
        .map_err(|_| CoreError::EngineUnavailable("Claude Code sign-out timed out.".into()))?
        .map_err(|_| {
            CoreError::EngineUnavailable("Could not start Claude Code sign-out.".into())
        })?;
    if !status.success() {
        return Err(CoreError::EngineUnavailable(
            "Could not sign out of Claude Code.".into(),
        ));
    }
    Ok(())
}

/// Runs `claude auth status --json` with a 30-second timeout.
pub async fn auth_status(binary: &str, config_dir: Option<&str>) -> Result<Value> {
    let mut cmd = claude_command(
        binary,
        config_dir,
        "Could not start Claude Code status check.",
    )?;
    cmd.args(["auth", "status", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(AUTH_CMD_TIMEOUT, cmd.output())
        .await
        .map_err(|_| CoreError::EngineUnavailable("Claude Code status check timed out.".into()))?
        .map_err(|_| {
            CoreError::EngineUnavailable("Could not start Claude Code status check.".into())
        })?;
    if !output.status.success() {
        return Ok(json!({ "loggedIn": false }));
    }
    serde_json::from_slice::<Value>(&output.stdout).map_err(|err| {
        CoreError::EngineUnavailable(format!(
            "Claude Code returned invalid auth status JSON: {err}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_sign_in_url_allows_only_official_https_hosts() {
        for ok in [
            "https://claude.ai/oauth/authorize?client_id=abc",
            "https://console.anthropic.com/oauth/authorize",
            "https://claude.com/login",
            "https://sub.claude.ai/auth",
        ] {
            assert_eq!(validate_sign_in_url(ok).as_deref(), Some(ok), "{ok}");
        }
        for bad in [
            "",
            "http://claude.ai/oauth",
            "https://evil-claude.ai/oauth",
            "https://claude.ai.evil.com/oauth",
            "https://user:pass@claude.ai/oauth",
            "https://claude.ai/oauth with space",
            "javascript:alert(1)",
        ] {
            assert!(validate_sign_in_url(bad).is_none(), "{bad}");
        }
        let oversized = format!("https://claude.ai/{}", "a".repeat(MAX_URL_LENGTH));
        assert!(validate_sign_in_url(&oversized).is_none());
    }

    #[test]
    fn validate_code_rejects_empty_whitespace_and_oversized() {
        assert_eq!(validate_code("  abc123_XYZ-9  ").unwrap(), "abc123_XYZ-9");
        assert!(validate_code("").is_err());
        assert!(validate_code("   ").is_err());
        assert!(validate_code("abc def").is_err());
        assert!(validate_code("abc\ndef").is_err());
        assert!(validate_code(&"x".repeat(MAX_CODE_LENGTH + 1)).is_err());
    }

    #[test]
    fn validate_method_accepts_known_methods_only() {
        assert_eq!(validate_method("claudeai").unwrap(), "claudeai");
        assert_eq!(validate_method("console").unwrap(), "console");
        assert_eq!(validate_method("sso").unwrap(), "sso");
        assert!(validate_method("other").is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn auth_status_rejects_invalid_json_on_zero_exit() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testing::TempDir::new();
        let script = dir.path().join("fake-claude-auth");
        std::fs::write(&script, "#!/bin/sh\nprintf 'not-json'\nexit 0\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let err = auth_status(script.to_str().unwrap(), None)
            .await
            .expect_err("invalid JSON on exit 0 must not fabricate loggedIn: false");
        assert!(
            matches!(err, CoreError::EngineUnavailable(ref msg) if msg.contains("invalid auth status JSON")),
            "expected EngineUnavailable parse error, got {err:?}"
        );
    }
}
