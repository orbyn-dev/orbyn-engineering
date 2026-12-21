//! Running one forge CLI call: spawn, timeout and output.

use super::Forge;
use crate::git::text;
use orbyn_host::process::resolve;
use orbyn_util::error::{CoreError, Result};
use orbyn_util::util::tail;
use serde_json::Value;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

pub(super) const FORGE_TIMEOUT: Duration = Duration::from_secs(120);

#[cfg(any(test, feature = "test-support"))]
pub type Fixture = std::sync::Arc<dyn Fn(Forge, &Path, &[&str]) -> Result<String> + Send + Sync>;

#[cfg(any(test, feature = "test-support"))]
tokio::task_local! { static CREW_FIXTURE: Fixture; }

#[cfg(any(test, feature = "test-support"))]
pub type InputFixture =
    std::sync::Arc<dyn Fn(Forge, &Path, &[&str], Option<&str>) -> Result<String> + Send + Sync>;
#[cfg(any(test, feature = "test-support"))]
tokio::task_local! { static CREW_INPUT_FIXTURE: InputFixture; }

#[cfg(any(test, feature = "test-support"))]
pub async fn with_crew_input_fixture<T>(
    fixture: InputFixture,
    future: impl std::future::Future<Output = T>,
) -> T {
    CREW_INPUT_FIXTURE.scope(fixture, future).await
}

/// Scoped to one test future; never changes PATH or a process-wide credential/CLI setting.
#[cfg(any(test, feature = "test-support"))]
pub async fn with_crew_fixture<T>(
    fixture: Fixture,
    future: impl std::future::Future<Output = T>,
) -> T {
    CREW_FIXTURE.scope(fixture, future).await
}

/// The fixture scoped to the running test future, if any. A spawned task does not inherit a task-local, so code that hands work to
/// a task of its own carries the fixture across with this and [`with_crew_fixture_if`].
#[cfg(any(test, feature = "test-support"))]
pub fn current_crew_fixture() -> Option<Fixture> {
    CREW_FIXTURE.try_with(Clone::clone).ok()
}

/// Runs `future` under `fixture` when there is one, and as it is otherwise.
#[cfg(any(test, feature = "test-support"))]
pub async fn with_crew_fixture_if<T>(
    fixture: Option<Fixture>,
    future: impl std::future::Future<Output = T>,
) -> T {
    match fixture {
        Some(fixture) => CREW_FIXTURE.scope(fixture, future).await,
        None => future.await,
    }
}

#[cfg(any(test, feature = "test-support"))]
tokio::task_local! { pub static GT_AVAILABLE: bool; }

/// A binary named gt may also belong to another tool. Check the actual CLI
/// identity before probing an unknown origin or switching away from tea.
pub(super) fn use_gt() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if let Ok(available) = GT_AVAILABLE.try_with(|available| *available) {
        return available;
    }
    resolve("gt").is_some()
}

pub(super) fn gt_version_supported(version: &str) -> bool {
    version
        .trim_start()
        .strip_prefix("gt version ")
        .and_then(|version| version.split('.').next())
        .and_then(|major| major.parse::<u32>().ok())
        .is_some_and(|major| major >= 2)
}

pub(super) async fn gt_ready(cwd: &Path) -> bool {
    use_gt()
        && spawn(Forge::Forgejo, cwd, &["--version"], None)
            .await
            .is_ok_and(|output| output.success && gt_version_supported(&output.stdout))
}

/// Legacy operations use tea's argument syntax. Never retry a failed write
/// through a second program, even when both CLIs are installed.
pub(super) fn command_for(forge: Forge, args: &[&str]) -> Option<&'static str> {
    match (forge, args) {
        // The legacy head check uses tea's repository placeholder syntax.
        (Forge::Forgejo, ["api", endpoint]) if endpoint.starts_with("repos/") => Some("tea"),
        (Forge::Forgejo, ["api", ..] | ["auth", ..]) => Some("gt"),
        (Forge::Forgejo, ["--version"]) if use_gt() => Some("gt"),
        (Forge::Forgejo, _) => Some("tea"),
        _ => forge.program(),
    }
}

/// What one CLI call produced. Some commands report through their exit code.
pub(super) struct Output {
    pub(super) success: bool,
    pub(super) stdout: String,
    pub(super) stderr: String,
}

pub(super) async fn spawn(
    forge: Forge,
    cwd: &Path,
    args: &[&str],
    input: Option<&str>,
) -> Result<Output> {
    #[cfg(any(test, feature = "test-support"))]
    if let Ok(answer) = CREW_INPUT_FIXTURE.try_with(|fixture| fixture(forge, cwd, args, input)) {
        return answer.map(|stdout| Output {
            success: true,
            stdout,
            stderr: String::new(),
        });
    }
    #[cfg(any(test, feature = "test-support"))]
    if let Ok(answer) = CREW_FIXTURE.try_with(|fixture| fixture(forge, cwd, args)) {
        return answer.map(|stdout| Output {
            success: true,
            stdout,
            stderr: String::new(),
        });
    }
    let program = command_for(forge, args).ok_or_else(|| {
        CoreError::Unsupported(format!(
            "{} has no command line tool, and Orbyn does not hold forge tokens.",
            forge.name()
        ))
    })?;
    let command = resolve(program).ok_or_else(|| {
        CoreError::Unsupported(format!("Install {program} and sign in to it to use this."))
    })?;
    let mut builder = Command::new(&command.program);
    builder
        .args(&command.prefix)
        .args(args)
        .current_dir(cwd)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GLAB_NO_PROMPT", "1")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    orbyn_host::child_env::for_tool(builder.as_std_mut());
    let active_auth = if forge == Forge::GitHub {
        super::auth_context::current_forge_auth()
    } else {
        None
    };
    if let Some(auth) = &active_auth {
        for var in super::auth_context::AMBIENT_GITHUB_ENV_VARS {
            builder.env_remove(var);
        }
        builder
            .env("GH_TOKEN", auth.token.expose())
            .env("GH_HOST", &auth.host)
            .env("GH_PROMPT_DISABLED", "1");
    }
    if program == "az" {
        // Probing or calling the extension must never trigger an install.
        builder.env("AZURE_EXTENSION_USE_DYNAMIC_INSTALL", "no");
    }
    let output = tokio::time::timeout(FORGE_TIMEOUT, run_owned(builder, input))
        .await
        .map_err(|_| CoreError::Git(format!("{program} did not finish in time.")))?
        .map_err(|error| {
            let msg = format!("Could not run {program}: {error}");
            let msg = match &active_auth {
                Some(auth) => super::auth_context::redact_forge_secret(&msg, auth.token.expose()),
                None => msg,
            };
            CoreError::Git(msg)
        })?;
    let mut stdout = text(&output.stdout);
    let mut stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if let Some(auth) = &active_auth {
        stdout = super::auth_context::redact_forge_secret(&stdout, auth.token.expose());
        stderr = super::auth_context::redact_forge_secret(&stderr, auth.token.expose());
    }
    Ok(Output {
        success: output.status.success(),
        stdout,
        stderr,
    })
}

/// Runs a forge CLI as the owner of its whole process tree. A CLI such as `az`
/// leaves helpers running after it exits; they end with it, and they end when
/// the service stops or the request is cancelled.
pub(super) async fn run_owned(
    builder: Command,
    input: Option<&str>,
) -> Result<std::process::Output> {
    let mut child = orbyn_host::process::ManagedChild::spawn(builder)?;
    if let (Some(input), Some(mut stdin)) = (input, child.child_mut().stdin.take()) {
        stdin.write_all(input.as_bytes()).await?;
    }
    child.output().await
}

/// True when a forge CLI's failure says the pull request does not exist, by the phrases that forge
/// uses for it. Anything else (auth, network, rate limit, a server error) is not matched.
pub fn no_such_pull(forge: Forge, message: &str) -> bool {
    let message = message.to_lowercase();
    let any = |phrases: &[&str]| phrases.iter().any(|phrase| message.contains(phrase));
    match forge {
        Forge::GitHub => any(&["could not resolve to a pullrequest with the number of"]),
        // A bare 404 may be a proxy's page; GitLab's own answer names the merge request it looked for.
        Forge::GitLab => {
            (message.contains("merge_requests/") && message.contains("404 not found"))
                || any(&["merge request not found"])
        }
        Forge::Azure => any(&["tf401180", "pull request does not exist"]),
        Forge::Forgejo | Forge::Bitbucket => false,
    }
}

pub async fn call(forge: Forge, cwd: &Path, args: &[&str]) -> Result<String> {
    let output = spawn(forge, cwd, args, None).await?;
    if output.success {
        Ok(output.stdout)
    } else {
        Err(CoreError::Git(tail(&output.stderr, 1024)))
    }
}

pub async fn call_input(forge: Forge, cwd: &Path, args: &[&str], input: &str) -> Result<String> {
    let output = spawn(forge, cwd, args, Some(input)).await?;
    if output.success {
        Ok(output.stdout)
    } else {
        Err(CoreError::Git(tail(&output.stderr, 1024)))
    }
}

pub(super) async fn call_json(forge: Forge, cwd: &Path, args: &[&str]) -> Result<Value> {
    Ok(serde_json::from_str(&call(forge, cwd, args).await?)?)
}

/// `--paginate` prints one array per page, so they are read one after another.
pub(super) async fn call_pages(forge: Forge, cwd: &Path, args: &[&str]) -> Result<Vec<Value>> {
    let output = call(forge, cwd, args).await?;
    let mut items = Vec::new();
    for page in serde_json::Deserializer::from_str(&output).into_iter::<Value>() {
        match page? {
            Value::Array(list) => items.extend(list),
            other => items.push(other),
        }
    }
    Ok(items)
}
