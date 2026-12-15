use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

use orbyn_util::error::{CoreError, Result};

/// Git's well-known empty tree, the parent side of a root commit's diff.
pub(super) const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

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
    Ok(text(
        &git(cwd, &["hash-object", "-t", "tree", "--stdin"]).await?,
    ))
}

pub async fn git(cwd: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = git_raw(cwd, args).await?;
    if !output.status.success() {
        return Err(CoreError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(output.stdout)
}

pub async fn git_raw(cwd: &Path, args: &[&str]) -> Result<std::process::Output> {
    let mut command = command(cwd);
    command.args(SAFE_CONFIG).args(args);
    let output = async {
        orbyn_host::process::ManagedChild::spawn(command)?
            .output()
            .await
    }
    .await;
    output.map_err(|error| CoreError::Git(format!("Could not run git: {error}")))
}

/// The `-c name=` overrides that switch off every filter and diff converter the repository's own config names: a clean filter
/// can make an edit read as the original bytes, and each of them runs a program the worker chose.
async fn converter_overrides(cwd: &Path) -> Vec<String> {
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
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .flat_map(|name| ["-c".to_owned(), format!("{name}=")])
        .collect()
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
    let overrides = converter_overrides(cwd).await;
    let attributes = no_attributes(cwd).await?;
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

async fn hardened(cwd: &Path, extra: &[&str], args: &[&str]) -> Result<Vec<u8>> {
    let command = hardened_command(cwd, extra, args).await?;
    let output = async {
        orbyn_host::process::ManagedChild::spawn(command)?
            .output()
            .await
    }
    .await
    .map_err(|error| CoreError::Git(format!("Could not run git: {error}")))?;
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

/// `git_hardened` that never holds more than `cap` bytes of output: past the cap the process tree is stopped and the call is an
/// error. For read paths whose output size a repository controls (messages, file lists, blame). Dropping the future stops git too.
pub async fn git_hardened_capped(cwd: &Path, args: &[&str], cap: usize) -> Result<Vec<u8>> {
    let (status, bytes) = git_hardened_output_capped(cwd, args, cap).await?;
    if !status.success() {
        return Err(CoreError::Git("git failed".into()));
    }
    Ok(bytes)
}

/// [`git_byte_exact`] with the byte cap of [`git_hardened_capped`].
pub async fn git_byte_exact_capped(cwd: &Path, args: &[&str], cap: usize) -> Result<Vec<u8>> {
    let (status, bytes) = hardened_output_capped(cwd, CREW_BYTE_EXACT, args, cap).await?;
    if !status.success() {
        return Err(CoreError::Git("git failed".into()));
    }
    Ok(bytes)
}

/// `git_hardened_capped`, with the exit status kept for a caller that reads a non-zero one as an answer rather than a failure:
/// a merge dry run reports a conflict as status 1. The output is still capped and stderr still drained.
pub async fn git_hardened_output_capped(
    cwd: &Path,
    args: &[&str],
    cap: usize,
) -> Result<(std::process::ExitStatus, Vec<u8>)> {
    hardened_output_capped(cwd, &[], args, cap).await
}

async fn hardened_output_capped(
    cwd: &Path,
    extra: &[&str],
    args: &[&str],
    cap: usize,
) -> Result<(std::process::ExitStatus, Vec<u8>)> {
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
    let drain = async {
        if let Some(err) = stderr.as_mut() {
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
    Ok((status, bytes))
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// Runs git for a real user action: hooks stay on, and nothing may prompt.
pub async fn git_user(cwd: &Path, args: &[&str], timeout: std::time::Duration) -> Result<String> {
    let mut command = command(cwd);
    command.args(args).env("GIT_TERMINAL_PROMPT", "0");
    let output = tokio::time::timeout(timeout, command.output())
        .await
        .map_err(|_| CoreError::Git("Git did not finish in time.".into()))?
        .map_err(|error| CoreError::Git(format!("Could not run git: {error}")))?;
    if !output.status.success() {
        return Err(CoreError::Git(orbyn_util::util::tail(
            &String::from_utf8_lossy(&output.stderr),
            1024,
        )));
    }
    Ok(text(&output.stdout))
}

/// Builds a Git process for `cwd`. Every Git Orbyn runs starts here, so its
/// environment, streams and drop behaviour are set once.
pub fn command(cwd: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .env("GIT_OPTIONAL_LOCKS", "0")
        // The repository is the one `cwd` names, never one the service's own environment points at.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    orbyn_host::child_env::for_tool(command.as_std_mut());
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
    let path = String::from_utf8_lossy(&output);
    let path = path.strip_suffix('\n').unwrap_or(&path);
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
