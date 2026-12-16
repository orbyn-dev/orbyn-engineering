use super::CodexDriver;
use super::runtime::{
    codex_home_launch_args, materialize_shadow_home, resolve_codex_executable,
    resolve_shared_codex_home,
};
use crate::agents::driver::ProbeDir;
use crate::agents::driver::pipes::one_shot_at;
use crate::error::Result;

pub(super) fn exec_args<'a>(
    sh_args: &'a [String],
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
    let prog = resolve_codex_executable(&driver.program, driver.data_dir.as_deref())?
        .path
        .to_string_lossy()
        .into_owned();
    let sh_args: Vec<String> = match driver.shadow_home.as_deref() {
        Some(sh) => {
            materialize_shadow_home(&resolve_shared_codex_home(), sh)?;
            codex_home_launch_args(sh)
                .into_iter()
                .filter_map(|s| s.into_string().ok())
                .collect()
        }
        None => Vec::new(),
    };
    let args = exec_args(&sh_args, model, disable_mcp);
    let dir = ProbeDir::new()?;
    let env_home = driver
        .shadow_home
        .as_deref()
        .map(|s| s.to_string_lossy().into_owned());
    let mut owned: Vec<(String, String)> = Vec::new();
    if let Some(h) = &env_home {
        owned.push(("CODEX_HOME".into(), h.clone()));
    }
    owned.extend(driver.instance_spawn_env(false));
    let env: Vec<(&str, &str)> = owned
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::driver::EngineDriver;

    #[test]
    fn write_text_args_disable_mcp_servers_and_stay_read_only() {
        let args = exec_args(&[], Some("gpt-5.4-mini"), true);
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
    fn codex_driver_supports_one_shot_and_writing() {
        let driver = CodexDriver::new("codex".into(), "workspace-write".into());
        assert!(driver.supports_one_shot());
        assert!(driver.supports_writing());
    }
}
