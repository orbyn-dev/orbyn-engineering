use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

use orbyn_util::error::{CoreError, Result};

/// Git's well-known empty tree, the parent side of a root commit's diff.
pub(super) const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

pub(super) const NETWORK_GIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
const STDERR_CAP: usize = 4096;
const VALUE_FLAGS: &[&str] = &[
    "-c",
    "-C",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--super-prefix",
    "--config-env",
    "--exec-path",
];

/// Refuses repository-configured programs on read paths.
pub(super) const SAFE_CONFIG: &[&str] = &[
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "diff.external=",
];

/// Checkpoints hold the files' own bytes. Line-ending settings and attributes would
/// rewrite them on the way in or out, so neither applies to a snapshot or a restore.
pub(super) const BYTE_EXACT: &[&str] = &[
    "-c",
    "core.autocrlf=false",
    "-c",
    "core.safecrlf=false",
    "-c",
    "core.attributesFile=",
];

/// Crew's review checks compare bytes. Line-ending conversion and the untracked cache could
/// normalize a change away or hide a new file, so only those checks add these on top of `git_hardened`.
const CREW_BYTE_EXACT: &[&str] = &[
    "-c",
    "core.autocrlf=false",
    "-c",
    "core.safecrlf=false",
    "-c",
    "core.untrackedCache=false",
];

/// The Git release that started honouring `GIT_ATTR_SOURCE`. Older Git reads the checkout's own
/// `.gitattributes` instead, which could normalize a byte change away from a byte-exact read.
pub(super) const ATTR_SOURCE_FROM: (u32, u32) = (2, 40);

/// The repository's own empty tree. Reading attributes from it hides `.gitattributes`.
pub(super) async fn no_attributes(cwd: &Path) -> Result<String> {
    super::hardening_cache::no_attributes(cwd).await
}

pub(super) async fn uncached_no_attributes(cwd: &Path) -> Result<String> {
    Ok(text(
        &git(cwd, &["hash-object", "-t", "tree", "--stdin"]).await?,
    ))
}

pub async fn git(cwd: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = git_raw(cwd, args).await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let stderr = crate::forge::auth_context::redact_current_forge_secret(&stderr);
        return Err(CoreError::Git(if stderr.is_empty() {
            format!("git failed ({})", output.status)
        } else {
            stderr
        }));
    }
    Ok(output.stdout)
}

pub(super) fn is_network_op(args: &[&str]) -> bool {
    let mut skip = false;
    for arg in args {
        if std::mem::take(&mut skip) {
            continue;
        }
        if VALUE_FLAGS.contains(arg) {
            skip = true;
        } else if !arg.starts_with('-') {
            return matches!(*arg, "fetch" | "clone" | "pull" | "push" | "ls-remote");
        }
    }
    false
}

pub async fn git_raw(cwd: &Path, args: &[&str]) -> Result<std::process::Output> {
    let mut command = command(cwd);
    command.args(SAFE_CONFIG).args(args);
    let network = is_network_op(args);
    let active_auth = if network {
        crate::forge::auth_context::current_forge_auth()
    } else {
        None
    };
    let _ephemeral_auth = match &active_auth {
        Some(auth) => {
            let ephemeral = crate::forge::auth_context::EphemeralGitAuth::create(auth)?;
            ephemeral.apply(&mut command);
            Some(ephemeral)
        }
        None => None,
    };
    let run = async {
        orbyn_host::process::ManagedChild::spawn(command)?
            .output()
            .await
    };
    let output = if network {
        tokio::time::timeout(NETWORK_GIT_TIMEOUT, run)
            .await
            .map_err(|_| CoreError::Git("Git timed out waiting for the network.".into()))?
    } else {
        run.await
    };
    output.map_err(|error| {
        let msg = format!("Could not run git: {error}");
        let msg = match &active_auth {
            Some(auth) => {
                crate::forge::auth_context::redact_forge_secret(&msg, auth.token.expose())
            }
            None => msg,
        };
        CoreError::Git(msg)
    })
}

/// The `-c name=` overrides that switch off every filter and diff converter the repository's own config names: a clean filter
/// can make an edit read as the original bytes, and each of them runs a program the worker chose.
pub(super) async fn uncached_converter_overrides(cwd: &Path) -> (Vec<String>, bool) {
    let Ok(out) = git_raw(
        cwd,
        &[
            "config",
            "--name-only",
            "--get-regexp",
            r"^(filter\..*\.(clean|smudge|process)|diff\..*\.(textconv|command))$",
        ],
    )
    .await
    else {
        return (Vec::new(), false);
    };
    let ok = matches!(out.status.code(), Some(0 | 1));
    let overrides = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .flat_map(|name| ["-c".to_owned(), format!("{name}=")])
        .collect();
    (overrides, ok)
}

/// Git for the checks that read what a worker changed. Anything the worker could set in the repository to hide an edit, or to
/// make the core run a program of its choosing, is off: repository filters and diff converters, attributes (from the tree, the
/// global file and the system), and replace refs. A caller that relies on a changed file showing in a diff uses this.
/// Line-ending conversion is deliberately left as the checkout configures it: these reads compare a working tree against its
/// index, and forcing the conversion off reports a clean `core.autocrlf=true` checkout as changed. A read that must compare
/// bytes uses [`git_byte_exact`].
pub async fn git_hardened(cwd: &Path, args: &[&str]) -> Result<Vec<u8>> {
    hardened(cwd, &[], args).await
}

/// `git_hardened` plus the settings Crew's byte-exact review checks need: no line-ending conversion and no untracked cache.
/// Only those checks call this; every other caller keeps `git_hardened` as is.
pub async fn git_byte_exact(cwd: &Path, args: &[&str]) -> Result<Vec<u8>> {
    hardened(cwd, CREW_BYTE_EXACT, args).await
}

async fn hardened_command(cwd: &Path, extra: &[&str], args: &[&str]) -> Result<Command> {
    let (overrides, attributes) = super::hardening_cache::preflight(cwd).await?;
    let mut command = command(cwd);
    command
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_ATTR_SOURCE", &attributes)
        .args(SAFE_CONFIG)
        .args(["-c", "core.attributesFile="])
        .args(extra)
        .args(&overrides)
        .args(args);
    Ok(command)
}

async fn hardened_raw(cwd: &Path, extra: &[&str], args: &[&str]) -> Result<std::process::Output> {
    let command = hardened_command(cwd, extra, args).await?;
    async {
        orbyn_host::process::ManagedChild::spawn(command)?
            .output()
            .await
    }
    .await
    .map_err(|error| CoreError::Git(format!("Could not run git: {error}")))
}

pub(super) async fn git_hardened_raw(cwd: &Path, args: &[&str]) -> Result<std::process::Output> {
    hardened_raw(cwd, &[], args).await
}

async fn hardened(cwd: &Path, extra: &[&str], args: &[&str]) -> Result<Vec<u8>> {
    let output = hardened_raw(cwd, extra, args).await?;
    if !output.status.success() {
        return Err(CoreError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(output.stdout)
}

/// The major and minor version in `git version` output, such as `git version 2.39.3 (Apple Git-146)` or
/// `git version 2.45.1.windows.1`.
pub fn git_version(output: &str) -> Option<(u32, u32)> {
    let version = output.trim().strip_prefix("git version ")?;
    let mut parts = version.split(|c: char| !c.is_ascii_digit());
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// Whether this Git honours `GIT_ATTR_SOURCE`, which keeps the checkout's own `.gitattributes` out of a read.
/// A byte-exact read needs that: otherwise a text attribute could normalize a byte change away.
pub async fn reads_attributes_from_source(cwd: &Path) -> bool {
    let Ok(out) = git_raw(cwd, &["version"]).await else {
        return false;
    };
    git_version(&text(&out.stdout)).is_some_and(|version| version >= ATTR_SOURCE_FROM)
}

async fn run_capped(cwd: &Path, extra: &[&str], args: &[&str], cap: usize) -> Result<Vec<u8>> {
    let (status, bytes, stderr) = hardened_output_capped(cwd, extra, args, cap).await?;
    if !status.success() {
        let msg = orbyn_util::util::tail(&String::from_utf8_lossy(&stderr), 1024);
        let msg = msg.trim();
        return Err(CoreError::Git(
            if msg.is_empty() { "git failed" } else { msg }.into(),
        ));
    }
    Ok(bytes)
}

/// `git_hardened` that never holds more than `cap` bytes of output: past the cap the process tree is stopped and the call is an
/// error. For read paths whose output size a repository controls (messages, file lists, blame). Dropping the future stops git too.
pub async fn git_hardened_capped(cwd: &Path, args: &[&str], cap: usize) -> Result<Vec<u8>> {
    run_capped(cwd, &[], args, cap).await
}

/// [`git_byte_exact`] with the byte cap of [`git_hardened_capped`].
pub async fn git_byte_exact_capped(cwd: &Path, args: &[&str], cap: usize) -> Result<Vec<u8>> {
    run_capped(cwd, CREW_BYTE_EXACT, args, cap).await
}

/// `git_hardened_capped`, with the exit status kept for a caller that reads a non-zero one as an answer rather than a failure:
/// a merge dry run reports a conflict as status 1. The output is still capped and stderr still drained.
pub async fn git_hardened_output_capped(
    cwd: &Path,
    args: &[&str],
    cap: usize,
) -> Result<(std::process::ExitStatus, Vec<u8>)> {
    let (status, bytes, _) = hardened_output_capped(cwd, &[], args, cap).await?;
    Ok((status, bytes))
}

async fn hardened_output_capped(
    cwd: &Path,
    extra: &[&str],
    args: &[&str],
    cap: usize,
) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>)> {
    use tokio::io::AsyncReadExt;
    let command = hardened_command(cwd, extra, args).await?;
    let mut child = orbyn_host::process::ManagedChild::spawn(command)
        .map_err(|error| CoreError::Git(format!("Could not run git: {error}")))?;
    let mut stdout = child.child_mut().stdout.take();
    let mut stderr = child.child_mut().stderr.take();
    drop(child.child_mut().stdin.take());
    let read = async {
        let mut bytes = Vec::new();
        if let Some(out) = stdout.as_mut() {
            out.take(cap as u64 + 1).read_to_end(&mut bytes).await?;
        }
        Ok::<_, std::io::Error>(bytes)
    };
    let stderr_buf = std::sync::Mutex::new(Vec::new());
    let drain = async {
        if let Some(err) = stderr.as_mut() {
            let mut buf = Vec::new();
            err.take(STDERR_CAP as u64).read_to_end(&mut buf).await?;
            if let Ok(mut guard) = stderr_buf.lock() {
                *guard = buf;
            }
            tokio::io::copy(err, &mut tokio::io::sink()).await?;
        }
        Ok::<_, std::io::Error>(())
    };
    // stdout and stderr are drained together: a chatty stderr must not stop git from finishing its stdout. The cap is checked as
    // soon as stdout ends (at the cap or at EOF), whatever stderr is doing; an over-cap call drops the child, which stops the tree.
    tokio::pin!(read, drain);
    let mut drained = false;
    let bytes = loop {
        tokio::select! {
            bytes = &mut read => {
                break bytes.map_err(|error| CoreError::Git(format!("Could not read git: {error}")))?;
            }
            result = &mut drain, if !drained => {
                result.map_err(|error| CoreError::Git(format!("Could not read git: {error}")))?;
                drained = true;
            }
        }
    };
    if bytes.len() > cap {
        return Err(CoreError::Git("git output is too large".into()));
    }
    let finish = async {
        if !drained {
            let _ = (&mut drain).await;
        }
    };
    let (_, status) = tokio::join!(finish, child.wait());
    let status = status.map_err(|error| CoreError::Git(format!("Could not run git: {error}")))?;
    let stderr = stderr_buf
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();
    Ok((status, bytes, stderr))
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// Runs git for a real user action: hooks stay on, and nothing may prompt.
pub async fn git_user(cwd: &Path, args: &[&str], timeout: std::time::Duration) -> Result<String> {
    let mut command = command(cwd);
    command.args(args).env("GIT_TERMINAL_PROMPT", "0");
    let active_auth = crate::forge::auth_context::current_forge_auth();
    let _ephemeral_auth = match &active_auth {
        Some(auth) => {
            let ephemeral = crate::forge::auth_context::EphemeralGitAuth::create(auth)?;
            ephemeral.apply(&mut command);
            Some(ephemeral)
        }
        None => None,
    };
    let output = tokio::time::timeout(timeout, command.output())
        .await
        .map_err(|_| CoreError::Git("Git did not finish in time.".into()))?
        .map_err(|error| {
            let msg = format!("Could not run git: {error}");
            let msg = match &active_auth {
                Some(auth) => {
                    crate::forge::auth_context::redact_forge_secret(&msg, auth.token.expose())
                }
                None => msg,
            };
            CoreError::Git(msg)
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = match &active_auth {
            Some(auth) => {
                crate::forge::auth_context::redact_forge_secret(&stderr, auth.token.expose())
            }
            None => stderr.into_owned(),
        };
        return Err(CoreError::Git(orbyn_util::util::tail(&stderr, 1024)));
    }
    let stdout = text(&output.stdout);
    Ok(match &active_auth {
        Some(auth) => crate::forge::auth_context::redact_forge_secret(&stdout, auth.token.expose()),
        None => stdout,
    })
}

/// Builds a Git process for `cwd`. Every Git Orbyn runs starts here, so its
/// environment, streams and drop behaviour are set once.
/// Applies the shared Git environment to a command: non-interactive, no repository overrides
/// from the service environment, null stdin and piped output, with the tool child environment.
fn configure_git_command(cwd: &Path, command: &mut std::process::Command) {
    command
        .current_dir(cwd)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        // The repository is the one `cwd` names, never one the service's own environment points at.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
}

/// Blocking HEAD read for a caller that must recheck inside a synchronous database transaction.
/// It shares the hardened Git environment with [`command`], without waiting on a runtime.
pub fn head_commit_blocking(cwd: &Path) -> Result<String> {
    let mut command = std::process::Command::new("git");
    configure_git_command(cwd, &mut command);
    orbyn_host::child_env::for_tool(&mut command);
    command
        .args(SAFE_CONFIG)
        .args(["rev-parse", "--verify", "HEAD^{commit}"]);
    let output = command
        .output()
        .map_err(|error| CoreError::Git(format!("Could not run git: {error}")))?;
    if !output.status.success() {
        return Err(CoreError::Git(
            "The checkout revision could not be read.".into(),
        ));
    }
    let sha = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if sha.is_empty() {
        return Err(CoreError::Git(
            "The checkout has no readable HEAD revision.".into(),
        ));
    }
    Ok(sha)
}

pub fn command(cwd: &Path) -> Command {
    let mut command = Command::new("git");
    configure_git_command(cwd, command.as_std_mut());
    orbyn_host::child_env::for_tool(command.as_std_mut());
    command.kill_on_drop(true);
    command
}

/// Filesystem-only check, so adding an untrusted folder runs nothing in it.
pub fn is_git_repo(path: &Path) -> bool {
    path.join(".git").exists()
}

/// Git coordinates belong to this checkout, independently of a selected project
/// subfolder. Strip only Git's line terminator; spaces can belong to the path.
pub async fn checkout_root(cwd: &Path) -> Result<PathBuf> {
    let output = git(cwd, &["rev-parse", "--show-toplevel"]).await?;
    parse_checkout_root(&output)
}

/// Hardened variant of [`checkout_root`] for untrusted checkout reads and diffs.
pub(super) async fn checkout_root_hardened(cwd: &Path) -> Result<PathBuf> {
    let output = git_hardened(cwd, &["rev-parse", "--show-toplevel"]).await?;
    parse_checkout_root(&output)
}

fn parse_checkout_root(output: &[u8]) -> Result<PathBuf> {
    let path = String::from_utf8_lossy(output);
    let path = path
        .strip_suffix('\n')
        .map(|trimmed| trimmed.strip_suffix('\r').unwrap_or(trimmed))
        .unwrap_or(&path);
    orbyn_util::util::canonicalize(Path::new(path)).map_err(Into::into)
}

/// Git lists the primary checkout first, including when invoked from a linked
/// worktree's subfolder or a repository with a separate Git directory.
pub async fn primary_checkout(cwd: &Path) -> Result<PathBuf> {
    let output = git(cwd, &["worktree", "list", "--porcelain", "-z"]).await?;
    let first = output.split(|byte| *byte == 0).next().unwrap_or_default();
    let first = String::from_utf8_lossy(first);
    let path = first
        .strip_prefix("worktree ")
        .ok_or_else(|| CoreError::Git("The primary checkout is unavailable.".into()))?;
    orbyn_util::util::canonicalize(Path::new(path)).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_checkout_root_strips_crlf_and_lf() {
        let dir = orbyn_util::testing::TempDir::new();
        let expected = orbyn_util::util::canonicalize(dir.path()).unwrap();
        let lf = format!("{}\n", dir.path().display());
        let crlf = format!("{}\r\n", dir.path().display());
        assert_eq!(parse_checkout_root(lf.as_bytes()).unwrap(), expected);
        assert_eq!(parse_checkout_root(crlf.as_bytes()).unwrap(), expected);
    }
}
