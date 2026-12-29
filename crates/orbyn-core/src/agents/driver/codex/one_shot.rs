use super::CodexDriver;
use super::runtime::{
    codex_home_launch_args, materialize_shadow_home, resolve_codex_executable,
    resolve_shared_codex_home, shadow_home_dir,
};
use crate::agents::driver::ProbeDir;
use crate::agents::driver::pipes::one_shot_at;
use crate::error::Result;
use orbyn_contracts::{AuthState, ProviderInstance};
use std::ffi::OsString;
use std::path::Path;

pub(super) struct PreparedLaunch {
    pub(super) command: crate::host::process::ResolvedCommand,
    pub(super) home_args: Vec<OsString>,
    pub(super) endpoint_args: Vec<String>,
    pub(super) env: Vec<(String, String)>,
}

impl CodexDriver {
    /// Resolves the Codex binary, materializes any shadow home, and assembles launch
    /// arguments and unconfined spawn env shared by app-server runs, short sessions, and
    /// one-shot calls.
    pub(super) fn prepare_launch(&self, include_unconfined_env: bool) -> Result<PreparedLaunch> {
        let command = resolve_codex_executable(&self.program, self.data_dir.as_deref())?;
        let mut home_args = Vec::new();
        let mut env_home = None;
        if let Some(sh) = self.shadow_home.as_deref() {
            materialize_shadow_home(&resolve_shared_codex_home(), sh)?;
            home_args.extend(codex_home_launch_args(sh));
            env_home = Some(sh.to_string_lossy().into_owned());
        }
        let endpoint_args = codex_endpoint_args(self.base_url.as_deref());
        let mut env = Vec::new();
        if include_unconfined_env {
            if let Some(h) = env_home {
                env.push(("CODEX_HOME".into(), h));
            }
            env.extend(self.instance_spawn_env(false));
        }
        Ok(PreparedLaunch {
            command,
            home_args,
            endpoint_args,
            env,
        })
    }
}

pub(super) fn parse_login(status: i32, stdout: &str) -> AuthState {
    if status == 0 && stdout.to_ascii_lowercase().contains("logged in") {
        AuthState::LoggedIn
    } else if status != 0 || stdout.to_ascii_lowercase().contains("not logged in") {
        AuthState::LoggedOut
    } else {
        AuthState::Unknown
    }
}

pub(super) fn exec_args<'a>(
    sh_args: &'a [String],
    endpoint_args: &'a [String],
    model: Option<&'a str>,
    disable_mcp: bool,
) -> Vec<&'a str> {
    let mut args = vec![
        "exec",
        "--ephemeral",
        "--skip-git-repo-check",
        "--sandbox",
        "read-only",
        "--color",
        "never",
        "-c",
        "model_reasoning_effort=\"low\"",
    ];
    if disable_mcp {
        args.extend(["-c", "mcp_servers={}"]);
    }
    args.extend(sh_args.iter().map(String::as_str));
    args.extend(endpoint_args.iter().map(String::as_str));
    if let Some(model) = model {
        args.extend(["--model", model]);
    }
    args.push("-");
    args
}

async fn run(
    driver: &CodexDriver,
    prompt: &str,
    model: Option<&str>,
    disable_mcp: bool,
) -> Result<String> {
    let launch = driver.prepare_launch(true)?;
    let prog = launch.command.path.to_string_lossy().into_owned();
    let sh_args: Vec<String> = launch
        .home_args
        .into_iter()
        .filter_map(|s| s.into_string().ok())
        .collect();
    let args = exec_args(&sh_args, &launch.endpoint_args, model, disable_mcp);
    let dir = ProbeDir::new()?;
    let env: Vec<(&str, &str)> = launch
        .env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    one_shot_at(&prog, &args, prompt, dir.path(), &env).await
}

pub(super) async fn run_one_shot(
    driver: &CodexDriver,
    prompt: &str,
    model: Option<&str>,
) -> Result<String> {
    run(driver, prompt, model, false).await
}

pub(super) async fn run_write_text(
    driver: &CodexDriver,
    prompt: &str,
    model: Option<&str>,
) -> Result<String> {
    run(driver, prompt, model, true).await
}

pub(super) async fn probe_login(
    program: &str,
    shadow: Option<&Path>,
    parse: fn(i32, &str) -> orbyn_contracts::AuthState,
    extra_env: &[(String, String)],
) -> (orbyn_contracts::AuthState, Option<String>) {
    use crate::agents::engines::probe::read_login;
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;

    if shadow.is_none() && extra_env.is_empty() {
        return read_login(program, &["login", "status"], parse, |_| None).await;
    }

    let read = async {
        if let Some(shadow) = shadow {
            materialize_shadow_home(&resolve_shared_codex_home(), shadow).ok()?;
        }
        let resolved = crate::host::process::resolve(program)?;
        let mut cmd = tokio::process::Command::new(&resolved.program);
        cmd.args(&resolved.prefix)
            .args(["login", "status"])
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        crate::host::child_env::for_engine(cmd.as_std_mut());
        // The selected connection's plain environment, bound secrets and declared endpoint;
        // values are only ever handed to the child, never logged.
        for (key, value) in extra_env {
            cmd.env(key, value);
        }
        if let Some(shadow) = shadow {
            cmd.env("CODEX_HOME", shadow);
        }
        let mut child = cmd.spawn().ok()?;
        let (stdout, stderr) = (child.stdout.take()?, child.stderr.take()?);
        const CAP: u64 = 256 * 1024;
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let (mut out_r, mut err_r) = (stdout.take(CAP), stderr.take(CAP));
        let (r1, r2) = tokio::join!(out_r.read_to_end(&mut out), err_r.read_to_end(&mut err));
        r1.ok()?;
        r2.ok()?;
        let status = match child.try_wait().ok()? {
            Some(s) => s,
            None if out.len() as u64 >= CAP || err.len() as u64 >= CAP => {
                let _ = child.start_kill();
                child.wait().await.ok()?
            }
            None => child.wait().await.ok()?,
        };
        let (out, err) = (String::from_utf8_lossy(&out), String::from_utf8_lossy(&err));
        Some(parse(status.code().unwrap_or(-1), &format!("{out}{err}")))
    };
    let auth = tokio::time::timeout(std::time::Duration::from_secs(10), read)
        .await
        .ok()
        .flatten()
        .unwrap_or(orbyn_contracts::AuthState::Unknown);
    (auth, None)
}

/// The login-status probe for a Codex driver: the base engine has no connection environment;
/// a named connection gets the same plain environment, bound secrets and declared endpoint
/// as its runs.
pub(super) async fn probe_driver_login(
    driver: &CodexDriver,
    program: &str,
) -> (orbyn_contracts::AuthState, Option<String>) {
    probe_login(
        program,
        driver.shadow_home.as_deref(),
        parse_login,
        &driver.instance_spawn_env(false),
    )
    .await
}

impl super::CodexDriver {
    /// This driver as a named connection, with the connection's environment and bound
    /// keychain secrets for its CLI process.
    pub(super) fn named(
        &self,
        instance: &ProviderInstance,
        env: crate::agents::driver::InstanceEnv,
    ) -> Self {
        let keep_plain = |pairs: Vec<(String, String)>| -> Vec<(String, String)> {
            pairs
                .into_iter()
                .filter(|(key, _)| !crate::agents::engines::instances::is_endpoint_env_key(key))
                .collect()
        };
        Self {
            program: instance
                .program
                .clone()
                .unwrap_or_else(|| self.program.clone()),
            sandbox: self.sandbox.clone(),
            named: Some((
                instance.id.clone(),
                instance.name.clone().unwrap_or_else(|| instance.id.clone()),
            )),
            data_dir: self.data_dir.clone(),
            shadow_home: self
                .data_dir
                .as_deref()
                .map(|dir| shadow_home_dir(dir, &instance.id)),
            launch_env: keep_plain(env.plain),
            launch_secrets: keep_plain(env.secrets),
            base_url: crate::agents::providers::instance_store::declared_endpoint(instance),
        }
    }

    /// The connection's spawn environment for a Codex process: plain settings always and bound
    /// keychain secrets only while unconfined. The declared server URL is never an environment
    /// variable here (Codex does not honor `OPENAI_BASE_URL`); it reaches the process as the
    /// `-c openai_base_url=...` launch configuration instead. Never logged.
    pub(super) fn instance_spawn_env(&self, confined: bool) -> Vec<(String, String)> {
        let mut env = self.launch_env.clone();
        if !confined {
            env.extend(self.launch_secrets.iter().cloned());
        }
        env
    }
}

/// Codex's own endpoint override for the built-in OpenAI provider: `-c openai_base_url="<url>"`.
/// Codex ignores `OPENAI_BASE_URL` in the environment, so the declared connection endpoint is
/// handed over as launch configuration and never as a plain environment variable.
pub(super) fn codex_endpoint_args(base_url: Option<&str>) -> Vec<String> {
    let Some(url) = base_url.map(str::trim).filter(|url| !url.is_empty()) else {
        return Vec::new();
    };
    let quoted = serde_json::to_string(url).unwrap_or_else(|_| format!("\"{url}\""));
    vec!["-c".to_owned(), format!("openai_base_url={quoted}")]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::driver::EngineDriver;

    #[test]
    fn write_text_args_disable_mcp_servers_and_stay_read_only() {
        let args = exec_args(&[], &[], Some("gpt-5.4-mini"), true);
        assert_eq!(
            args,
            vec![
                "exec",
                "--ephemeral",
                "--skip-git-repo-check",
                "--sandbox",
                "read-only",
                "--color",
                "never",
                "-c",
                "model_reasoning_effort=\"low\"",
                "-c",
                "mcp_servers={}",
                "--model",
                "gpt-5.4-mini",
                "-",
            ]
        );
    }

    #[test]
    fn endpoint_args_are_inserted_before_stdin_prompt_dash() {
        let endpoint = codex_endpoint_args(Some("https://codex.example/v1"));
        let args = exec_args(&[], &endpoint, Some("gpt-5.4-mini"), false);
        assert_eq!(args.last().copied(), Some("-"));
        let dash_pos = args.iter().position(|&arg| arg == "-").unwrap();
        let override_pos = args
            .iter()
            .position(|&arg| arg == "openai_base_url=\"https://codex.example/v1\"")
            .unwrap();
        assert!(
            override_pos < dash_pos,
            "endpoint override must precede positional '-': {args:?}"
        );
        assert_eq!(args[override_pos - 1], "-c");
    }

    #[test]
    fn codex_driver_supports_one_shot_and_writing() {
        let driver = CodexDriver::new("codex".into(), "workspace-write".into());
        assert!(driver.supports_one_shot());
        assert!(driver.supports_writing());
    }

    #[test]
    fn the_declared_endpoint_is_a_codex_config_override_not_an_environment_variable() {
        assert!(codex_endpoint_args(None).is_empty());
        assert!(codex_endpoint_args(Some("   ")).is_empty());
        assert_eq!(
            codex_endpoint_args(Some("https://codex.example/v1")),
            vec![
                "-c".to_owned(),
                "openai_base_url=\"https://codex.example/v1\"".to_owned(),
            ]
        );
    }
}
