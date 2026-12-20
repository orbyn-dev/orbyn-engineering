//! Multi-account `CLAUDE_CONFIG_DIR` resolution and router environment variables
//! (`ANTHROPIC_BASE_URL`, `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY`).

use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use orbyn_contracts::AuthState;
use tokio::io::AsyncReadExt;
use zeroize::Zeroizing;

const LOGIN_PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const LOGIN_PROBE_MAX_BYTES: u64 = 256 * 1024;

/// Expands a leading `~`, normalizes path components, and ensures an explicit
/// config directory exists with `0700` permissions on Unix.
pub fn resolve_config_dir(raw: Option<&str>) -> Option<PathBuf> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let expanded = expand_tilde(trimmed, crate::util::home_dir().as_deref())?;
    let cleaned = normalize_path(&expanded);
    if !cleaned.exists() {
        let _ = create_private_dir(&cleaned);
    }
    Some(cleaned)
}

/// Effective Claude config directory when reading local files:
/// explicit `config_dir`, else `CLAUDE_CONFIG_DIR` env var, else `~/.claude`.
pub fn effective_config_dir(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = explicit {
        return Some(dir.to_path_buf());
    }
    if let Ok(inherited) = std::env::var("CLAUDE_CONFIG_DIR") {
        let trimmed = inherited.trim();
        if !trimmed.is_empty() {
            return Some(normalize_path(Path::new(trimmed)));
        }
    }
    crate::util::home_dir().map(|home| home.join(".claude"))
}

/// Path to Claude's account config file (`.claude.json`).
/// When `config_dir` is explicit or `CLAUDE_CONFIG_DIR` is set in the environment,
/// Claude reads `<config_dir>/.claude.json`; otherwise it reads `~/.claude.json`.
pub fn account_config_path(explicit_config_dir: Option<&Path>) -> Option<PathBuf> {
    account_config_path_with_env(
        explicit_config_dir,
        std::env::var_os("CLAUDE_CONFIG_DIR").as_deref(),
        crate::util::home_dir().as_deref(),
    )
}

fn account_config_path_with_env(
    explicit_config_dir: Option<&Path>,
    env_config_dir: Option<&std::ffi::OsStr>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(dir) = explicit_config_dir {
        return Some(dir.join(".claude.json"));
    }
    if let Some(inherited) = env_config_dir {
        if let Some(text) = inherited.to_str() {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(normalize_path(Path::new(trimmed)).join(".claude.json"));
            }
        } else if !inherited.is_empty() {
            return Some(normalize_path(Path::new(inherited)).join(".claude.json"));
        }
    }
    home.map(|home| home.join(".claude.json"))
}

/// Applies per-instance Claude config dir and router environment variables to `cmd`.
///
/// When `base_url` is set:
/// - sets `ANTHROPIC_BASE_URL`
/// - sets `ANTHROPIC_AUTH_TOKEN` if `auth_token` is provided and non-empty
/// - sets `ANTHROPIC_API_KEY=""` so Claude CLI uses the router token instead of an ambient key.
pub fn apply_instance_env(
    cmd: &mut Command,
    config_dir: Option<&str>,
    base_url: Option<&str>,
    auth_token: Option<&str>,
) {
    if let Some(dir) = resolve_config_dir(config_dir) {
        cmd.env("CLAUDE_CONFIG_DIR", dir);
    }
    if let Some(url) = base_url.map(str::trim).filter(|url| !url.is_empty()) {
        cmd.env("ANTHROPIC_BASE_URL", url);
        if let Some(token) = auth_token.map(str::trim).filter(|token| !token.is_empty()) {
            cmd.env("ANTHROPIC_AUTH_TOKEN", token);
        }
        cmd.env("ANTHROPIC_API_KEY", "");
    }
}

/// Builds per-instance environment overrides (`CLAUDE_CONFIG_DIR`, `ANTHROPIC_BASE_URL`,
/// `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY=""`) for a Claude child process.
///
/// When `confined` is true, `ANTHROPIC_AUTH_TOKEN` is never read or emitted.
/// When `credentials` is `None`:
/// - in non-test builds, reads from the system keychain only when `base_url` is set;
/// - in unit tests (`cfg(test)`), skips the OS keychain so tests stay isolated.
pub fn instance_env_for_spawn(
    instance_id: &str,
    config_dir: Option<&str>,
    base_url: Option<&str>,
    confined: bool,
    credentials: Option<&crate::credentials::Credentials>,
) -> Vec<(&'static str, Zeroizing<String>)> {
    let has_base_url = base_url.map(str::trim).is_some_and(|u| !u.is_empty());
    let secret = if !confined && has_base_url {
        match credentials {
            Some(creds) => creds
                .claude_router_token_for_spawn_bound(instance_id, base_url)
                .ok()
                .flatten(),
            None => system_router_token_for_spawn(instance_id, base_url),
        }
    } else {
        None
    };
    let mut pairs = Vec::new();
    if let Some(dir) = resolve_config_dir(config_dir) {
        pairs.push((
            "CLAUDE_CONFIG_DIR",
            Zeroizing::new(dir.to_string_lossy().into_owned()),
        ));
    }
    if let Some(url) = base_url.map(str::trim).filter(|url| !url.is_empty()) {
        pairs.push(("ANTHROPIC_BASE_URL", Zeroizing::new(url.to_owned())));
        if let Some(token) = secret
            .as_ref()
            .map(|s| s.expose().trim())
            .filter(|t| !t.is_empty())
        {
            pairs.push(("ANTHROPIC_AUTH_TOKEN", Zeroizing::new(token.to_owned())));
        }
        pairs.push(("ANTHROPIC_API_KEY", Zeroizing::new(String::new())));
    }
    pairs
}

fn system_router_token_for_spawn(
    instance_id: &str,
    endpoint: Option<&str>,
) -> Option<crate::credentials::SpawnSecret> {
    #[cfg(test)]
    {
        let _ = (instance_id, endpoint);
        None
    }
    #[cfg(not(test))]
    {
        crate::credentials::Credentials::system(crate::credentials::default_service())
            .claude_router_token_for_spawn_bound(instance_id, endpoint)
            .ok()
            .flatten()
    }
}

/// Probes `claude auth status`, using per-instance `CLAUDE_CONFIG_DIR`, router env vars,
/// and the connection's own environment and bound secrets when configured.
pub(crate) async fn probe_claude_login(
    program: &str,
    instance_id: &str,
    config_dir: Option<&str>,
    base_url: Option<&str>,
    launch_env: &[(String, String)],
    launch_secrets: &[(String, String)],
) -> (AuthState, Option<String>) {
    if config_dir.is_none()
        && base_url.is_none()
        && launch_env.is_empty()
        && launch_secrets.is_empty()
    {
        return crate::agents::engines::probe::read_login(
            program,
            &["auth", "status"],
            parse_auth_status,
            parse_auth_account,
        )
        .await;
    }
    read_login_with_instance_env(
        program,
        &["auth", "status"],
        instance_id,
        config_dir,
        base_url,
        None,
        launch_env,
        launch_secrets,
        parse_auth_status,
        parse_auth_account,
    )
    .await
}

pub(crate) fn parse_auth_status(status: i32, stdout: &str) -> AuthState {
    match serde_json::from_str::<serde_json::Value>(stdout) {
        Ok(value) => match value.get("loggedIn").and_then(serde_json::Value::as_bool) {
            Some(true) => AuthState::LoggedIn,
            Some(false) => AuthState::LoggedOut,
            None => AuthState::Unknown,
        },
        Err(_) if status == 0 => AuthState::Unknown,
        Err(_) => AuthState::LoggedOut,
    }
}

/// The account `claude auth status` names, if it names one.
pub(crate) fn parse_auth_account(stdout: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(stdout).ok()?;
    let email = value.get("email")?.as_str()?.trim();
    (!email.is_empty() && email.len() <= 254 && !email.chars().any(char::is_control))
        .then(|| email.to_owned())
}

/// Runs `claude auth status` with per-instance `CLAUDE_CONFIG_DIR`, router env vars, and
/// connection launch environment / bound secrets.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn read_login_with_instance_env(
    program: &str,
    args: &[&str],
    instance_id: &str,
    config_dir: Option<&str>,
    base_url: Option<&str>,
    credentials: Option<&crate::credentials::Credentials>,
    launch_env: &[(String, String)],
    launch_secrets: &[(String, String)],
    parse: fn(i32, &str) -> AuthState,
    account: fn(&str) -> Option<String>,
) -> (AuthState, Option<String>) {
    let Some(command) = crate::host::process::resolve(program) else {
        return (AuthState::Unknown, None);
    };
    let extra = instance_env_for_spawn(instance_id, config_dir, base_url, false, credentials);
    let mut builder = tokio::process::Command::new(&command.program);
    builder
        .args(&command.prefix)
        .args(args)
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::host::child_env::for_engine(builder.as_std_mut());
    for (k, v) in &extra {
        builder.env(k, v.as_str());
    }
    for (k, v) in launch_env {
        builder.env(k, v);
    }
    for (k, v) in launch_secrets {
        builder.env(k, v);
    }
    let Ok(mut child) = builder.spawn() else {
        return (AuthState::Unknown, None);
    };
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return (AuthState::Unknown, None);
    };
    let read = async {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let (mut limited_out, mut limited_err) = (
            stdout.take(LOGIN_PROBE_MAX_BYTES),
            stderr.take(LOGIN_PROBE_MAX_BYTES),
        );
        let (first, second) = tokio::join!(
            limited_out.read_to_end(&mut out),
            limited_err.read_to_end(&mut err)
        );
        first.ok()?;
        second.ok()?;
        let status = match child.try_wait().ok()? {
            Some(status) => status,
            None if out.len() as u64 >= LOGIN_PROBE_MAX_BYTES
                || err.len() as u64 >= LOGIN_PROBE_MAX_BYTES =>
            {
                child.start_kill().ok()?;
                child.wait().await.ok()?
            }
            None => child.wait().await.ok()?,
        };
        Some((status, out, err))
    };
    match tokio::time::timeout(LOGIN_PROBE_TIMEOUT, read).await {
        Ok(Some((status, out, err))) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out),
                String::from_utf8_lossy(&err)
            );
            (parse(status.code().unwrap_or(-1), &text), account(&text))
        }
        _ => (AuthState::Unknown, None),
    }
}

fn expand_tilde(raw: &str, home: Option<&Path>) -> Option<PathBuf> {
    if raw == "~" {
        return home.map(Path::to_path_buf);
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        return home.map(|h| h.join(rest));
    }
    Some(PathBuf::from(raw))
}

fn normalize_path(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_tilde_handles_home_and_literal_paths() {
        let home = Path::new("/Users/tester");
        assert_eq!(
            expand_tilde("~", Some(home)),
            Some(PathBuf::from("/Users/tester"))
        );
        assert_eq!(
            expand_tilde("~/.claude-work", Some(home)),
            Some(PathBuf::from("/Users/tester/.claude-work"))
        );
        assert_eq!(
            expand_tilde("/var/claude", Some(home)),
            Some(PathBuf::from("/var/claude"))
        );
    }

    #[test]
    fn resolve_config_dir_creates_private_dir_and_rejects_empty() {
        assert!(resolve_config_dir(None).is_none());
        assert!(resolve_config_dir(Some("   ")).is_none());
        assert!(resolve_config_dir(Some("/tmp/bad\0path")).is_none());

        let base =
            std::env::temp_dir().join(format!("orbyn-claude-env-{}", ulid::Ulid::generate()));
        let target = base.join("profile-a");
        let resolved = resolve_config_dir(Some(target.to_str().unwrap())).unwrap();
        assert_eq!(resolved, normalize_path(&target));
        assert!(resolved.is_dir());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&resolved).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn apply_instance_env_sets_router_and_config_dir_vars() {
        let base =
            std::env::temp_dir().join(format!("orbyn-claude-apply-{}", ulid::Ulid::generate()));
        let mut cmd = Command::new("claude");
        apply_instance_env(
            &mut cmd,
            Some(base.to_str().unwrap()),
            Some("https://openrouter.ai/api"),
            Some("sk-router-token"),
        );
        let envs: std::collections::HashMap<_, _> = cmd
            .get_envs()
            .filter_map(|(k, v)| {
                Some((
                    k.to_string_lossy().into_owned(),
                    v?.to_string_lossy().into_owned(),
                ))
            })
            .collect();
        assert_eq!(
            envs.get("CLAUDE_CONFIG_DIR").map(String::as_str),
            Some(normalize_path(&base).to_str().unwrap())
        );
        assert_eq!(
            envs.get("ANTHROPIC_BASE_URL").map(String::as_str),
            Some("https://openrouter.ai/api")
        );
        assert_eq!(
            envs.get("ANTHROPIC_AUTH_TOKEN").map(String::as_str),
            Some("sk-router-token")
        );
        assert_eq!(envs.get("ANTHROPIC_API_KEY").map(String::as_str), Some(""));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn instance_env_for_spawn_reads_router_token_only_when_unconfined() {
        let base =
            std::env::temp_dir().join(format!("orbyn-claude-spawn-{}", ulid::Ulid::generate()));
        let creds = crate::credentials::Credentials::new(
            std::sync::Arc::new(crate::credentials::MemoryBackend::default()),
            "test-service",
        );
        creds
            .claude_router_token_save("claude-work", "sk-router-secret")
            .unwrap();
        creds
            .connection_bindings()
            .set(
                "claude-work",
                Some("https://openrouter.ai/api"),
                &["ANTHROPIC_AUTH_TOKEN".to_owned()],
            )
            .unwrap();

        let unconfined: std::collections::HashMap<_, _> = instance_env_for_spawn(
            "claude-work",
            Some(base.to_str().unwrap()),
            Some("https://openrouter.ai/api"),
            false,
            Some(&creds),
        )
        .into_iter()
        .map(|(k, v)| (k, (*v).clone()))
        .collect();
        assert_eq!(
            unconfined.get("CLAUDE_CONFIG_DIR").map(String::as_str),
            Some(normalize_path(&base).to_str().unwrap())
        );
        assert_eq!(
            unconfined.get("ANTHROPIC_BASE_URL").map(String::as_str),
            Some("https://openrouter.ai/api")
        );
        assert_eq!(
            unconfined.get("ANTHROPIC_AUTH_TOKEN").map(String::as_str),
            Some("sk-router-secret")
        );
        assert_eq!(
            unconfined.get("ANTHROPIC_API_KEY").map(String::as_str),
            Some("")
        );

        let confined: std::collections::HashMap<_, _> = instance_env_for_spawn(
            "claude-work",
            Some(base.to_str().unwrap()),
            Some("https://openrouter.ai/api"),
            true,
            Some(&creds),
        )
        .into_iter()
        .map(|(k, v)| (k, (*v).clone()))
        .collect();
        assert_eq!(
            confined.get("ANTHROPIC_BASE_URL").map(String::as_str),
            Some("https://openrouter.ai/api")
        );
        assert!(!confined.contains_key("ANTHROPIC_AUTH_TOKEN"));
        assert_eq!(
            confined.get("ANTHROPIC_API_KEY").map(String::as_str),
            Some("")
        );

        // A changed endpoint withholds the token until the person explicitly rebinds it.
        let moved: std::collections::HashMap<_, _> = instance_env_for_spawn(
            "claude-work",
            Some(base.to_str().unwrap()),
            Some("https://other.example.com"),
            false,
            Some(&creds),
        )
        .into_iter()
        .map(|(k, v)| (k, (*v).clone()))
        .collect();
        assert_eq!(
            moved.get("ANTHROPIC_BASE_URL").map(String::as_str),
            Some("https://other.example.com")
        );
        assert!(!moved.contains_key("ANTHROPIC_AUTH_TOKEN"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn account_config_path_checks_explicit_then_env_then_home() {
        let home = Path::new("/Users/tester");
        let explicit = Path::new("/custom/claude");
        let env_dir = std::ffi::OsStr::new("/env/claude");
        assert_eq!(
            account_config_path_with_env(Some(explicit), Some(env_dir), Some(home)),
            Some(PathBuf::from("/custom/claude/.claude.json"))
        );
        assert_eq!(
            account_config_path_with_env(None, Some(env_dir), Some(home)),
            Some(normalize_path(Path::new("/env/claude")).join(".claude.json"))
        );
        assert_eq!(
            account_config_path_with_env(None, Some(std::ffi::OsStr::new("   ")), Some(home)),
            Some(PathBuf::from("/Users/tester/.claude.json"))
        );
        assert_eq!(
            account_config_path_with_env(None, None, Some(home)),
            Some(PathBuf::from("/Users/tester/.claude.json"))
        );
    }
}
