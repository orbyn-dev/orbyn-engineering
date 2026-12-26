//! Per-process forge credential isolation, on-demand GitHub token lookup, and secret redaction.

use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use orbyn_contracts::ForgeProvider;
use orbyn_util::error::{CoreError, Result};
use tokio::process::Command;
use zeroize::Zeroize;

/// Ambient GitHub env vars stripped before applying a scoped forge identity.
pub const AMBIENT_GITHUB_ENV_VARS: &[&str] =
    &["GH_TOKEN", "GITHUB_TOKEN", "GH_ENTERPRISE_TOKEN", "GH_HOST"];

const TOKEN_LOOKUP_TIMEOUT: Duration = Duration::from_secs(15);

/// Forge token whose `Debug`/`Display` always prints `[redacted]` and zeroizes on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct RedactedToken(String);

impl RedactedToken {
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl Drop for RedactedToken {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for RedactedToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

impl fmt::Display for RedactedToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

/// Scoped forge authentication bound to a single write task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeWriteAuth {
    pub provider: ForgeProvider,
    pub host: String,
    pub repository: String,
    pub account: String,
    pub token: RedactedToken,
}

tokio::task_local! {
    static FORGE_AUTH: ForgeWriteAuth;
    static TASK_TOKEN_RESOLVER: TokenResolver;
}

std::thread_local! {
    static SYNC_TOKEN_RESOLVER: std::cell::RefCell<Option<TokenResolver>> =
        const { std::cell::RefCell::new(None) };
}

/// Injectable token resolver for tests (supplies synthetic tokens without calling live `gh`).
pub type TokenResolver = Arc<dyn Fn(&str, &str) -> Result<String> + Send + Sync>;

pub async fn with_forge_auth<T>(auth: ForgeWriteAuth, future: impl Future<Output = T>) -> T {
    FORGE_AUTH.scope(auth, future).await
}

pub async fn with_optional_forge_auth<T>(
    auth: Option<ForgeWriteAuth>,
    future: impl Future<Output = T>,
) -> T {
    match auth {
        Some(auth) => FORGE_AUTH.scope(auth, future).await,
        None => future.await,
    }
}

pub fn current_forge_auth() -> Option<ForgeWriteAuth> {
    FORGE_AUTH.try_with(Clone::clone).ok()
}

pub async fn with_token_resolver<T>(resolver: TokenResolver, future: impl Future<Output = T>) -> T {
    TASK_TOKEN_RESOLVER.scope(resolver, future).await
}

pub fn with_sync_token_resolver<T>(resolver: TokenResolver, f: impl FnOnce() -> T) -> T {
    struct Guard(Option<TokenResolver>);
    impl Drop for Guard {
        fn drop(&mut self) {
            SYNC_TOKEN_RESOLVER.with(|cell| *cell.borrow_mut() = self.0.take());
        }
    }
    let prev = SYNC_TOKEN_RESOLVER.with(|cell| cell.borrow_mut().replace(resolver));
    let _guard = Guard(prev);
    f()
}

fn try_injected_token(host: &str, account: &str) -> Option<Result<RedactedToken>> {
    if let Ok(res) = TASK_TOKEN_RESOLVER.try_with(|r| r(host, account)) {
        return Some(res.and_then(|t| validate_token(t, host, account)));
    }
    SYNC_TOKEN_RESOLVER.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|r| r(host, account).and_then(|t| validate_token(t, host, account)))
    })
}

fn revoked_err(host: &str, account: &str) -> CoreError {
    CoreError::PolicyDenied(format!(
        "GitHub account @{account} on {host} is not signed in or its token was revoked. Sign in again and retry."
    ))
}

fn validate_token(raw: String, host: &str, account: &str) -> Result<RedactedToken> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(revoked_err(host, account));
    }
    Ok(RedactedToken::new(trimmed.to_owned()))
}

fn prepare_token_lookup<'a>(
    host: &'a str,
    account: &'a str,
) -> Result<(&'a str, &'a str, Option<Result<RedactedToken>>)> {
    let (host, account) = (host.trim(), account.trim());
    if host.is_empty() || account.is_empty() {
        return Err(CoreError::PolicyDenied(
            "A GitHub host and account are required before writing.".into(),
        ));
    }
    Ok((host, account, try_injected_token(host, account)))
}

fn build_gh_token_cmd(host: &str, account: &str) -> Result<std::process::Command> {
    let cmd_spec = orbyn_host::process::resolve("gh").ok_or_else(|| {
        CoreError::Unsupported("Install gh and sign in to it to use GitHub.".into())
    })?;
    let mut cmd = std::process::Command::new(&cmd_spec.program);
    cmd.args(&cmd_spec.prefix)
        .args(["auth", "token", "--hostname", host, "--user", account])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    orbyn_host::child_env::for_tool(&mut cmd);
    for var in AMBIENT_GITHUB_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd.env("GH_PROMPT_DISABLED", "1");
    Ok(cmd)
}

/// Fetches a scoped GitHub token via `gh auth token --hostname <host> --user <account>`.
/// Strips ambient GitHub tokens and never calls `gh auth switch`.
pub async fn resolve_github_token(host: &str, account: &str) -> Result<RedactedToken> {
    let (host, account, injected) = prepare_token_lookup(host, account)?;
    if let Some(res) = injected {
        return res;
    }
    let mut builder = Command::from(build_gh_token_cmd(host, account)?);
    builder.kill_on_drop(true);
    let out = tokio::time::timeout(
        TOKEN_LOOKUP_TIMEOUT,
        super::process::run_owned(builder, None),
    )
    .await
    .map_err(|_| {
        CoreError::PolicyDenied(format!(
            "Timed out resolving GitHub token for @{account} on {host}."
        ))
    })?
    .map_err(|_| {
        CoreError::PolicyDenied(format!(
            "Could not resolve GitHub token for @{account} on {host}."
        ))
    })?;
    if !out.status.success() {
        return Err(revoked_err(host, account));
    }
    validate_token(
        String::from_utf8_lossy(&out.stdout).into_owned(),
        host,
        account,
    )
}

/// Synchronous version of [`resolve_github_token`] for sync driver env builders.
pub fn resolve_github_token_blocking(host: &str, account: &str) -> Result<RedactedToken> {
    let (host, account, injected) = prepare_token_lookup(host, account)?;
    if let Some(res) = injected {
        return res;
    }
    let out = build_gh_token_cmd(host, account)?.output().map_err(|_| {
        CoreError::PolicyDenied(format!(
            "Could not resolve GitHub token for @{account} on {host}."
        ))
    })?;
    if !out.status.success() {
        return Err(revoked_err(host, account));
    }
    validate_token(
        String::from_utf8_lossy(&out.stdout).into_owned(),
        host,
        account,
    )
}

/// Scrubs raw, URL-encoded, and base64 forms of `token` (including Basic Auth encodings) from `text`.
pub fn redact_forge_secret(text: &str, token: &str) -> String {
    if token.is_empty() || text.is_empty() {
        return text.to_owned();
    }
    let mut out = text.to_owned();
    let forms = [
        encode_base64(format!("x-access-token:{token}").as_bytes()),
        encode_base64(format!(":{token}").as_bytes()),
        encode_base64(token.as_bytes()),
        percent_encode(token, true),
        percent_encode(token, false),
        token.to_owned(),
    ];
    for needle in forms {
        if !needle.is_empty() && out.contains(&needle) {
            out = out.replace(&needle, "[redacted]");
        }
    }
    out
}

pub fn redact_current_forge_secret(text: &str) -> String {
    match current_forge_auth() {
        Some(auth) => redact_forge_secret(text, auth.token.expose()),
        None => text.to_owned(),
    }
}

fn percent_encode(input: &str, upper: bool) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else if upper {
            out.push_str(&format!("%{b:02X}"));
        } else {
            out.push_str(&format!("%{b:02x}"));
        }
    }
    out
}

fn encode_base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for c in input.chunks(3) {
        let n = ((c[0] as u32) << 16)
            | ((c.get(1).copied().unwrap_or(0) as u32) << 8)
            | (c.get(2).copied().unwrap_or(0) as u32);
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if c.len() > 1 {
            T[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Ephemeral per-command git credential directory dropped immediately after the command finishes.
pub struct EphemeralGitAuth {
    dir: PathBuf,
    askpass: PathBuf,
    cred_helper: PathBuf,
    host: String,
}

static EPHEMERAL_COUNTER: AtomicU64 = AtomicU64::new(0);

impl EphemeralGitAuth {
    pub fn create(auth: &ForgeWriteAuth) -> Result<Self> {
        use std::hash::{BuildHasher, RandomState};
        let seq = EPHEMERAL_COUNTER.fetch_add(1, Ordering::Relaxed);
        let rand = RandomState::new().hash_one(seq);
        let dir = std::env::temp_dir().join(format!(
            "orbyn-git-auth-{}-{seq}-{rand:016x}",
            std::process::id()
        ));
        create_new_private_dir(&dir)?;
        let token_path = dir.join("token");
        write_private_file(&token_path, auth.token.expose().as_bytes())?;
        let askpass = write_askpass_script(&dir, &token_path)?;
        let cred_helper = write_cred_helper_script(&dir, &token_path)?;
        Ok(Self {
            dir,
            askpass,
            cred_helper,
            host: auth.host.clone(),
        })
    }

    pub fn apply(&self, command: &mut Command) {
        for var in AMBIENT_GITHUB_ENV_VARS {
            command.env_remove(var);
        }
        let helper_val = git_helper_command(&self.cred_helper);
        command
            .env_remove("GIT_ASKPASS")
            .env_remove("SSH_ASKPASS")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", &self.askpass)
            .env("GIT_CONFIG_COUNT", "2")
            .env("GIT_CONFIG_KEY_0", "credential.helper")
            .env("GIT_CONFIG_VALUE_0", "")
            .env(
                "GIT_CONFIG_KEY_1",
                format!("credential.https://{}.helper", self.host),
            )
            .env("GIT_CONFIG_VALUE_1", helper_val);
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl Drop for EphemeralGitAuth {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn create_new_private_dir(path: &Path) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .map_err(|e| CoreError::Git(format!("Could not create git auth dir: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| CoreError::Git(format!("Could not secure git auth dir: {e}")))?;
    }
    Ok(())
}

pub fn create_private_dir(path: &Path) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .map_err(|e| CoreError::Git(format!("Could not create git auth dir: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| CoreError::Git(format!("Could not secure git auth dir: {e}")))?;
    }
    Ok(())
}

pub fn write_private_file(path: &Path, content: &[u8]) -> Result<()> {
    write_with_mode(path, content, 0o600)
}

fn write_with_mode(path: &Path, content: &[u8], _mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(_mode)
            .open(path)
            .and_then(|mut f| f.write_all(content))
            .and_then(|()| std::fs::set_permissions(path, std::fs::Permissions::from_mode(_mode)))
            .map_err(|e| CoreError::Git(format!("Could not write git auth file: {e}")))?;
    }
    #[cfg(not(unix))]
    std::fs::write(path, content)
        .map_err(|e| CoreError::Git(format!("Could not write git auth file: {e}")))?;
    Ok(())
}

/// Formats a Git `credential.<url>.helper` `!` command safely for the current OS.
pub fn git_helper_command(script: &Path) -> String {
    #[cfg(unix)]
    {
        format!("!{}", shell_quote(script))
    }
    #[cfg(windows)]
    {
        format!("!\"{}\"", script.to_string_lossy().replace('\\', "/"))
    }
}

#[cfg(unix)]
pub fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

#[cfg(windows)]
fn ps_quote(path: &Path) -> String {
    path.to_string_lossy().replace('\'', "''")
}

fn write_askpass_script(dir: &Path, token_path: &Path) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        let script = dir.join("askpass.sh");
        let body = format!(
            "#!/bin/sh\ncase \"$1\" in *Username*|*username*) printf 'x-access-token\\n';; *) cat {};; esac\n",
            shell_quote(token_path)
        );
        write_with_mode(&script, body.as_bytes(), 0o700)?;
        Ok(script)
    }
    #[cfg(windows)]
    {
        let ps1 = dir.join("askpass.ps1");
        let ps_body = format!(
            "param([string]$prompt)\r\nif ($prompt -match '(?i)username') {{ [Console]::WriteLine('x-access-token') }} else {{ [Console]::WriteLine([IO.File]::ReadAllText('{}').Trim()) }}\r\n",
            ps_quote(token_path)
        );
        write_with_mode(&ps1, ps_body.as_bytes(), 0o600)?;
        let script = dir.join("askpass.cmd");
        let cmd_body = format!(
            "@echo off\r\npowershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"{}\" %*\r\n",
            ps1.display()
        );
        write_with_mode(&script, cmd_body.as_bytes(), 0o700)?;
        Ok(script)
    }
}

pub fn write_cred_helper_script(dir: &Path, token_path: &Path) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        let script = dir.join("cred-helper.sh");
        let body = format!(
            "#!/bin/sh\n[ \"$1\" = \"get\" ] && printf 'username=x-access-token\\npassword=%s\\n' \"$(cat {})\"\n",
            shell_quote(token_path)
        );
        write_with_mode(&script, body.as_bytes(), 0o700)?;
        Ok(script)
    }
    #[cfg(windows)]
    {
        let ps1 = dir.join("cred-helper.ps1");
        let ps_body = format!(
            "param([string]$op)\r\nif ($op -ieq 'get') {{ [Console]::WriteLine('username=x-access-token'); [Console]::WriteLine('password=' + [IO.File]::ReadAllText('{}').Trim()) }}\r\n",
            ps_quote(token_path)
        );
        write_with_mode(&ps1, ps_body.as_bytes(), 0o600)?;
        let script = dir.join("cred-helper.cmd");
        let cmd_body = format!(
            "@echo off\r\npowershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"{}\" %*\r\n",
            ps1.display()
        );
        write_with_mode(&script, cmd_body.as_bytes(), 0o700)?;
        Ok(script)
    }
}
