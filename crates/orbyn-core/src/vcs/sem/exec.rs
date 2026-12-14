use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use orbyn_contracts::SemBinarySource;
use tokio::process::Command;

pub(super) const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
pub(super) const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
const MAX_STDERR_BYTES: usize = 256 * 1024;

const STRIPPED_ENV_VARS: &[&str] = &[
    "SEM_CLOUD",
    "SEM_CLOUD_URL",
    "SEM_CLOUD_TOKEN",
    "SEM_API_KEY",
    "SEM_TOKEN",
    "SEM_ENDPOINT",
    "SEM_RELATIONS_LOCAL",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SemTarget {
    pub(super) program: PathBuf,
    pub(super) prefix: Vec<OsString>,
    pub(super) source: SemBinarySource,
}

pub(super) fn resolve_sem() -> std::result::Result<SemTarget, (SemBinarySource, String)> {
    if let Some(raw) = std::env::var_os("ORBYN_SEM_BIN")
        && !raw.to_string_lossy().trim().is_empty()
    {
        let path = PathBuf::from(&raw);
        if path.is_file() {
            return Ok(SemTarget {
                program: path,
                prefix: Vec::new(),
                source: SemBinarySource::EnvOverride,
            });
        }
        return Err((
            SemBinarySource::Unavailable,
            format!("ORBYN_SEM_BIN points to a missing file: {}", path.display()),
        ));
    }

    let bin_name = if cfg!(windows) { "sem.exe" } else { "sem" };
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        let mut candidates = Vec::new();
        if let Some(parent) = exe_dir.parent() {
            candidates.push(parent.join("Helpers").join(bin_name));
        }
        candidates.push(exe_dir.join(bin_name));
        if let Some(parent) = exe_dir.parent() {
            candidates.push(parent.join("Resources").join("helpers").join(bin_name));
        }
        if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
            return Ok(SemTarget {
                program: found,
                prefix: Vec::new(),
                source: SemBinarySource::Bundled,
            });
        }
    }

    if let Some(resolved) = crate::host::process::resolve("sem") {
        return Ok(SemTarget {
            program: resolved.program,
            prefix: resolved.prefix,
            source: SemBinarySource::Path,
        });
    }

    Err((
        SemBinarySource::Unavailable,
        "sem binary not found (checked ORBYN_SEM_BIN, bundled helpers, and PATH).".to_owned(),
    ))
}

fn build_sem_command(target: &SemTarget, cwd: &Path, args: &[String]) -> Command {
    let mut cmd = Command::new(&target.program);
    cmd.args(&target.prefix)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::host::child_env::for_tool(cmd.as_std_mut());
    for key in STRIPPED_ENV_VARS {
        cmd.env_remove(key);
    }
    cmd.env("SEM_NO_NETWORK", "1")
        .env("SEM_NO_TELEMETRY", "1")
        .env("DO_NOT_TRACK", "1")
        .env("SEM_NO_UPDATE_CHECK", "1")
        .env("SEM_CLOUD", "0")
        .env("NO_COLOR", "1");
    cmd
}

pub(super) async fn run_sem_raw(
    target: &SemTarget,
    cwd: &Path,
    args: &[String],
    timeout: Duration,
    label: &str,
) -> std::result::Result<(bool, String, String), String> {
    let cmd = build_sem_command(target, cwd, args);
    let child = crate::host::process::ManagedChild::spawn(cmd)
        .map_err(|e| format!("Failed to launch sem: {e}"))?;
    match tokio::time::timeout(
        timeout,
        child.output_capped(MAX_OUTPUT_BYTES, MAX_STDERR_BYTES),
    )
    .await
    {
        Ok(Ok(out)) => Ok((
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )),
        Ok(Err(crate::host::process::CappedOutputError::TooLarge)) => Err(format!(
            "{label} output exceeded {MAX_OUTPUT_BYTES} bytes limit."
        )),
        Ok(Err(crate::host::process::CappedOutputError::Io(e))) => {
            Err(format!("Failed while reading {label} output: {e}"))
        }
        Err(_) => Err(format!("{label} timed out after {}s.", timeout.as_secs())),
    }
}

pub(super) async fn run_sem_checked(
    target: &SemTarget,
    cwd: &Path,
    args: &[String],
    label: &str,
) -> std::result::Result<String, String> {
    let (ok, stdout, stderr) = run_sem_raw(target, cwd, args, QUERY_TIMEOUT, label).await?;
    if ok {
        Ok(stdout)
    } else {
        Err(failure_detail(
            &stderr,
            &stdout,
            &format!("{label} failed."),
        ))
    }
}

pub(super) fn failure_detail(stderr: &str, stdout: &str, fallback: &str) -> String {
    [stderr.trim(), stdout.trim()]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}
