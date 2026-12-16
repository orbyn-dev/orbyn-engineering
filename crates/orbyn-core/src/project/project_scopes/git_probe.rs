use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;

use super::MAX_PATH_BYTES;
use super::git_facts::{GitFacts, Watch};
use super::remote::repository_from_config;
use crate::host::process::ManagedChild;
use crate::util::canonicalize;

const MAX_CAPTURE: u64 = 64 * 1024;
const GIT_BUDGET: Duration = Duration::from_secs(2);
const REAP_BUDGET: Duration = Duration::from_secs(1);

/// Counts the Git processes `metadata` starts, so a test shows how many a catalog read
/// spawns instead of trusting a number. Recording the folder each one ran in keeps a
/// parallel test's processes out of another test's count.
#[cfg(test)]
pub(in super::super) mod git_spawns {
    use std::path::Path;
    use std::sync::{Mutex, PoisonError};

    static SPAWNED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    pub(super) fn record(folder: &Path) {
        let mut spawned = SPAWNED.lock().unwrap_or_else(PoisonError::into_inner);
        spawned.push(folder.to_string_lossy().into_owned());
    }

    /// The Git processes started in `folder` so far.
    pub(in super::super) fn count(folder: &Path) -> usize {
        let folder = folder.to_string_lossy();
        let spawned = SPAWNED.lock().unwrap_or_else(PoisonError::into_inner);
        spawned
            .iter()
            .filter(|spawned| spawned.as_str() == folder)
            .count()
    }
}

/// Changes a folder after the discovery that named its work tree and Git directory, and before
/// the watch that has to describe that answer, which is otherwise only a timing window. Keyed by
/// the folder, so a test running beside another one arms only its own observation.
#[cfg(test)]
pub(in super::super) mod discovery_window {
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, PoisonError};

    type Change = Box<dyn FnOnce(&Path) + Send>;

    static ARMED: Mutex<Option<(PathBuf, Change)>> = Mutex::new(None);

    /// Runs `change` after `folder` is next discovered, once.
    pub(in super::super) fn arm(folder: &Path, change: impl FnOnce(&Path) + Send + 'static) {
        let folder = crate::util::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        let mut armed = ARMED.lock().unwrap_or_else(PoisonError::into_inner);
        *armed = Some((folder, Box::new(change)));
    }

    /// Changes `folder` if a test armed it for this observation.
    pub(super) fn run(folder: &Path) {
        let change = {
            let mut armed = ARMED.lock().unwrap_or_else(PoisonError::into_inner);
            let mine = matches!(armed.as_ref(), Some((key, _)) if key == folder);
            if mine { armed.take() } else { None }
        };
        // Run outside the lock: the change reads and writes the filesystem, and a held lock would
        // turn a panicking change into a poisoned one.
        if let Some((_, change)) = change {
            change(folder);
        }
    }
}

pub(super) async fn metadata(
    path: &Path,
    args: &[&str],
    deadline: Instant,
) -> Option<(i32, Vec<u8>)> {
    let budget = deadline
        .saturating_duration_since(Instant::now())
        .min(GIT_BUDGET);
    if budget.is_zero() {
        return None;
    }
    let mut command = crate::source_control::git::command(&std::env::temp_dir());
    command
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "credential.helper=",
            "-c",
            "protocol.allow=never",
        ])
        .arg("-C")
        .arg(path)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "Never")
        .stderr(Stdio::null());
    // Metadata must come from this checkout, not an enclosing Git invocation.
    // Disable trace sinks too: config tracing can otherwise emit remote userinfo.
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text.starts_with("GIT_TRACE")
            || text.starts_with("GIT_CONFIG_")
            || matches!(
                text.as_ref(),
                "GIT_DIR"
                    | "GIT_WORK_TREE"
                    | "GIT_COMMON_DIR"
                    | "GIT_INDEX_FILE"
                    | "GIT_CONFIG"
                    | "GIT_CEILING_DIRECTORIES"
                    | "GIT_DISCOVERY_ACROSS_FILESYSTEM"
            )
        {
            command.env_remove(name);
        }
    }
    #[cfg(unix)]
    let null = "/dev/null";
    #[cfg(windows)]
    let null = "NUL";
    command
        .env("GIT_CONFIG_GLOBAL", null)
        .env("GIT_CONFIG_SYSTEM", null);
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    #[cfg(test)]
    git_spawns::record(path);
    let mut child = ManagedChild::spawn(command).ok()?;
    let mut stdout = child.child_mut().stdout.take()?.take(MAX_CAPTURE + 1);
    let result = tokio::time::timeout(budget, async {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).await.ok()?;
        if bytes.len() as u64 > MAX_CAPTURE {
            return None;
        }
        Some((child.wait().await.ok()?.code()?, bytes))
    })
    .await
    .ok()
    .flatten();
    drop(stdout);
    child.terminate();
    if !matches!(
        tokio::time::timeout(REAP_BUDGET, child.wait()).await,
        Ok(Ok(_))
    ) {
        let _ = tokio::time::timeout(REAP_BUDGET, child.child_mut().kill()).await;
    }
    result
}

/// The configuration an observation reads: the remote a repository is named by, and nothing a link
/// in it could point at. Global and system configuration stay off in [`metadata`].
const CONFIGURATION: [&str; 5] = [
    "config",
    "--no-includes",
    "--null",
    "--get-regexp",
    r"^(remote\..*\.url|include\..*|includeif\..*|url\..*\.(insteadof|pushinsteadof))$",
];

/// The command that names a folder's work tree root and the Git directory it read that from.
const DISCOVERY: [&str; 3] = ["rev-parse", "--show-toplevel", "--absolute-git-dir"];

/// One answer to [`DISCOVERY`]: the work tree root Git named, and the Git directory it named
/// beside it. A folder Git names no work tree for is not one of these.
pub(super) struct Answer {
    pub(super) root: PathBuf,
    pub(super) git_dir: Option<PathBuf>,
}

impl Answer {
    pub(super) fn read(output: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(output).ok()?;
        let mut lines = text.lines();
        // `lines` already drops Git's line terminator, and every byte it leaves belongs to the
        // path: Git names a folder whose name ends in a space, and trimming it names another one.
        let top = lines.next()?;
        if top.len() > MAX_PATH_BYTES {
            return None;
        }
        let root = canonicalize(Path::new(top)).ok()?;
        // Git names its directory after the root; it read the answer from there.
        let git_dir = lines
            .next()
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from);
        Some(Self { root, git_dir })
    }

    /// Whether `self` names the same repository as `other`: the same work tree root, and the same
    /// Git directory the answer was read from. A watch is built from the paths the first answer
    /// named, so a second answer naming another repository is one it does not describe.
    pub(super) fn names(&self, other: &Self) -> bool {
        self.root == other.root
            && match (self.git_dir.as_deref(), other.git_dir.as_deref()) {
                (None, None) => true,
                (Some(mine), Some(theirs)) => matches!(
                    (canonicalize(mine), canonicalize(theirs)),
                    (Ok(mine), Ok(theirs)) if mine == theirs
                ),
                _ => false,
            }
    }
}

/// Observes one folder's Git identity: the two commands that read it, and what their
/// answer rests on. `None` leaves the checkout unobserved, as a failed or partial read
/// always did, and nothing is kept for it.
pub(super) async fn observe(
    path: &Path,
    real: &Path,
    is_git: bool,
    deadline: Instant,
) -> Option<GitFacts> {
    let output = match metadata(path, &DISCOVERY, deadline).await {
        Some((0, output)) => output,
        Some((128, _)) if !is_git && !path.join(".git").exists() => {
            // Git also exits 128 when the configuration above the folder cannot be read, and a
            // folder inside a repository Orbyn cannot read is not a folder without one: it is
            // answered as complete only when the configuration read says there is none.
            return matches!(
                metadata(path, &CONFIGURATION, deadline).await,
                Some((0 | 1, _))
            )
            .then(|| GitFacts::no_work_tree(real));
        }
        _ => return None,
    };
    let first = Answer::read(&output)?;
    // What the answer will rest on is watched before the configuration is read, so no byte the
    // answer comes from is newer than the watch that vouches for it.
    #[cfg(test)]
    discovery_window::run(real);
    let watch = first
        .git_dir
        .as_deref()
        .and_then(|git_dir| Watch::work_tree(real, &first.root, git_dir));
    // The watch is taken after the answer was read, so a repository that changed in between -- one
    // that turned bare, one whose `.git` names another directory, one that became its own
    // repository or lost the one above it -- is one the watch does not describe, however unchanged
    // the files it does cover. Ask Git again, now that the watch vouches for the state that answers,
    // and keep the observation only when both answers name the same repository.
    let Some((0, output)) = metadata(path, &DISCOVERY, deadline).await else {
        return None;
    };
    if !Answer::read(&output).is_some_and(|again| again.names(&first)) {
        return None;
    }
    // Inspect configuration without includes: the identity comes from the files the answer rests
    // on, never from what a link in them points at. Global/system configuration and
    // caller-provided config are disabled in metadata.
    let repository = match metadata(path, &CONFIGURATION, deadline).await {
        Some((0, bytes)) => repository_from_config(&bytes).ok()?,
        Some((1, _)) => None,
        _ => return None,
    };
    // A file that changed while the configuration was read vouches for nothing: the answer is
    // returned once and not kept, as any observation that cannot be watched is.
    let watch = watch.filter(Watch::holds);
    Some(GitFacts::work_tree(real, first.root, watch, repository))
}
