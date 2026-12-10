//! The few files of a checkout's Git folder that say where it stands, watched for `vcs-branch:` and `vcs-status:`: the checkout's
//! own `HEAD`, the current branch's ref file, `packed-refs`, the config files (and `index` when `watch_index` is set). The explorer's
//! watch skips `.git`, so a switch, stage or commit made outside Orbyn would otherwise wait for the next cue.
//!
//! Git replaces these files by renaming a `.lock` over them, so the watch is on their directories, not on the files: the checkout's
//! git dir (for a linked worktree, its own folder under `worktrees/`), the common git dir and the folder that holds the branch's ref
//! file, all non-recursive, and every event is filtered to the target names (a `.lock` for one counts) before it reaches the follower.
//! That is at most three directory handles per followed worktree; a linked worktree on the same repository shares two of its paths
//! with the main checkout but holds its own handles.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc::{self, Receiver, Sender};

use crate::source_control::git::git;

/// The followed worktrees whose Git files changed, by index. The set holds every one however many wake-ups the channel can hold;
/// the channel only tells the reader to look.
pub(super) struct Dirty {
    pending: Mutex<BTreeSet<usize>>,
    wake: Sender<()>,
}

impl Dirty {
    /// The shared set and the receiver that wakes the reader (`capacity` wake-ups at most).
    pub(super) fn new(capacity: usize) -> (Arc<Self>, Receiver<()>) {
        let (wake, wakes) = mpsc::channel(capacity);
        let dirty = Arc::new(Self {
            pending: Mutex::new(BTreeSet::new()),
            wake,
        });
        (dirty, wakes)
    }

    fn mark(&self, index: usize) {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(index);
        // A full channel already holds a wake-up, and the reader takes the whole set after it.
        let _ = self.wake.try_send(());
    }

    /// Every index marked since the last call.
    pub(super) fn take(&self) -> BTreeSet<usize> {
        std::mem::take(&mut *self.pending.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The paths whose change is worth a read.
#[derive(Default)]
struct Targets {
    files: BTreeSet<PathBuf>,
}

impl Targets {
    fn hits(&self, path: &Path) -> bool {
        if self.files.contains(path) {
            return true;
        }
        // `HEAD.lock` renamed onto `HEAD` is reported on the lock's name on some platforms.
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        name.strip_suffix(".lock")
            .zip(path.parent())
            .is_some_and(|(stem, parent)| self.files.contains(&parent.join(stem)))
    }
}

/// The native watcher of one followed worktree. Dropping it stops the watch.
pub(super) struct GitFiles {
    native: RecommendedWatcher,
    gitdir: PathBuf,
    common: PathBuf,
    targets: Arc<Mutex<Targets>>,
    watched: BTreeSet<PathBuf>,
    watch_index: bool,
}

impl GitFiles {
    /// Watches the git dir and the common dir of the checkout at `cwd`. `None` when Git or the watcher is unavailable; the caller
    /// then relies on the explorer's cue alone.
    pub(super) async fn new(
        cwd: &Path,
        index: usize,
        touched: Arc<Dirty>,
        watch_index: bool,
    ) -> Option<Self> {
        let (gitdir, common) = resolve(cwd).await?;
        let targets = Arc::new(Mutex::new(Targets::default()));
        let seen = targets.clone();
        let native = RecommendedWatcher::new(
            move |event: notify::Result<Event>| {
                let wanted = match &event {
                    // A watcher error may have dropped events: read again.
                    Err(_) => true,
                    Ok(event) if matches!(event.kind, EventKind::Access(_)) => false,
                    Ok(event) => {
                        let targets = seen.lock().unwrap_or_else(PoisonError::into_inner);
                        event.need_rescan() || event.paths.iter().any(|path| targets.hits(path))
                    }
                };
                if wanted {
                    touched.mark(index);
                }
            },
            Config::default(),
        )
        .inspect_err(|error| tracing::warn!(%error, "git file watch unavailable"))
        .ok()?;
        let mut files = Self {
            native,
            gitdir,
            common,
            targets,
            watched: BTreeSet::new(),
            watch_index,
        };
        files.retarget(None);
        Some(files)
    }

    /// Points the watch at the files that matter for `branch` (none when HEAD is detached). Returns whether the watched folders
    /// changed, which means a change made before the new watch began may have been missed and the caller should read once more.
    pub(super) fn retarget(&mut self, branch: Option<&str>) -> bool {
        // `config` and the worktree's own config hold the upstream (`branch.<name>.remote` and `merge`).
        let mut files = BTreeSet::from([
            self.gitdir.join("HEAD"),
            self.gitdir.join("config.worktree"),
            self.common.join("packed-refs"),
            self.common.join("config"),
        ]);
        if self.watch_index {
            files.insert(self.gitdir.join("index"));
        }
        let mut dirs = BTreeSet::from([self.gitdir.clone(), self.common.clone()]);
        if let Some(branch) = branch {
            let reference = branch
                .split('/')
                .fold(self.common.join("refs").join("heads"), |path, part| {
                    path.join(part)
                });
            // The nearest folder that exists: a nested branch name whose folder is not made yet (it is packed) climbs to the first
            // one that is, and the folders between are targets too, so the one that appears is seen.
            let mut folder = reference.parent().map(Path::to_path_buf);
            let mut between = Vec::new();
            while let Some(path) = folder {
                if path.is_dir() || path == self.common {
                    dirs.insert(path);
                    break;
                }
                folder = path.parent().map(Path::to_path_buf);
                between.push(path);
            }
            files.extend(between);
            files.insert(reference);
        }
        *self.targets.lock().unwrap_or_else(PoisonError::into_inner) = Targets { files };
        let changed = dirs != self.watched;
        for gone in self.watched.difference(&dirs) {
            let _ = self.native.unwatch(gone);
        }
        let mut kept = BTreeSet::new();
        for dir in dirs {
            if self.watched.contains(&dir) {
                kept.insert(dir);
            } else if let Err(error) = self.native.watch(&dir, RecursiveMode::NonRecursive) {
                tracing::debug!(%error, "git file watch refused a folder");
            } else {
                kept.insert(dir);
            }
        }
        self.watched = kept;
        changed
    }
}

/// The checkout's git dir and the common git dir, both absolute and resolved. They are one folder for a main checkout.
async fn resolve(cwd: &Path) -> Option<(PathBuf, PathBuf)> {
    let output = git(cwd, &["rev-parse", "--git-dir", "--git-common-dir"])
        .await
        .ok()?;
    let output = String::from_utf8_lossy(&output).into_owned();
    let mut lines = output.lines().map(str::trim);
    let place = |line: &str| {
        let path = cwd.join(line);
        crate::util::canonicalize(&path).ok()
    };
    let gitdir = place(lines.next()?)?;
    let common = place(lines.next()?)?;
    Some((gitdir, common))
}
