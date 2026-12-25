//! The branch and status streams behind `vcs-branch:` and `vcs-status:`: where each watched worktree's checkout stands (branch
//! or detached HEAD, tracking ref, ahead/behind) and, for `vcs-status:`, its working-tree counts (changed, untracked, conflicted).
//! Two things cue a read: a `data_changed` for `explorer:<project>` (a window holds the explorer lease for the same worktrees), and
//! a change to the few Git files that say where a followed checkout stands (see [`super::branch_files`]: its `HEAD`, the current
//! branch's ref file, `packed-refs`, config files, and for `vcs-status:` its `index`). The explorer's own watch skips Git's folder,
//! so a switch, stage or commit made outside Orbyn is seen through the second. A read that differs from the last one sent is sent;
//! one that does not is dropped. Reads for a burst of cues are folded into one, at most once per [`SETTLE`] after the first.
//!
//! Known limit: the Git files watch covers those files only. A fetch updates `refs/remotes/...`, which is not watched, so ahead and
//! behind change at the next cue after a fetch run outside Orbyn. If the watcher cannot start, the follow runs on the cue alone.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use orbyn_contracts::{ShellEvent, VcsBranch, VcsStatus, VcsStatusUpdate};
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::mpsc;

use super::branch_files::{Dirty, GitFiles};
use super::{Core, CoreError, Result, Target, topic};
use crate::host::shell::ShellWatch;
use crate::source_control::scm::{checkout_position, checkout_status};

/// After a cue, wait this long for the rest of a burst before reading Git.
const SETTLE: Duration = Duration::from_millis(500);

trait FollowState: Clone + PartialEq + Send + Sync + 'static {
    const WATCH_INDEX: bool;

    fn branch(&self) -> Option<&str>;

    fn read<'a>(
        core: &'a Core,
        project_id: &'a str,
        worktree_id: &'a str,
    ) -> impl Future<Output = Result<Self>> + Send + 'a;
}

impl FollowState for VcsBranch {
    const WATCH_INDEX: bool = false;

    fn branch(&self) -> Option<&str> {
        self.branch.as_deref()
    }

    fn read<'a>(
        core: &'a Core,
        project_id: &'a str,
        worktree_id: &'a str,
    ) -> impl Future<Output = Result<Self>> + Send + 'a {
        core.vcs_branch(project_id, worktree_id)
    }
}

impl FollowState for VcsStatusUpdate {
    const WATCH_INDEX: bool = true;

    fn branch(&self) -> Option<&str> {
        self.status.branch.as_deref()
    }

    fn read<'a>(
        core: &'a Core,
        project_id: &'a str,
        worktree_id: &'a str,
    ) -> impl Future<Output = Result<Self>> + Send + 'a {
        core.vcs_status(project_id, worktree_id)
    }
}

struct Follow<T> {
    core: Arc<Core>,
    watch: ShellWatch,
    pairs: Vec<(String, String)>,
    last: HashMap<(String, String), T>,
    queue: VecDeque<T>,
    /// One per pair, in step with `pairs`; `None` where the watcher could not start. Dropped with the follow.
    files: Vec<Option<GitFiles>>,
    /// Indexes of pairs whose Git files changed; the receiver wakes the reader and `dirty` says which. `dirty` also keeps the
    /// channel open.
    wakes: mpsc::Receiver<()>,
    dirty: Arc<Dirty>,
}

/// The first frames and the follower that yields the later ones for `vcs-branch:`.
pub struct BranchFollow(Follow<VcsBranch>);

/// The first frames and the follower that yields the later ones for `vcs-status:`.
pub struct StatusFollow(Follow<VcsStatusUpdate>);

impl Core {
    async fn vcs_target(&self, project_id: &str, worktree_id: &str) -> Result<Target> {
        let target = self.explorer_target(project_id, worktree_id).await?;
        self.explorer_guard(&target)?;
        if !target.project.is_git {
            return Err(CoreError::Invalid(
                "That folder is not a Git repository.".into(),
            ));
        }
        Ok(target)
    }

    /// The branch status of one worktree now, read from Git. A project that is not a Git repository is refused.
    pub async fn vcs_branch(&self, project_id: &str, worktree_id: &str) -> Result<VcsBranch> {
        let target = self.vcs_target(project_id, worktree_id).await?;
        let position = checkout_position(&target.path).await?;
        Ok(VcsBranch {
            project_id: project_id.to_owned(),
            worktree_id: target.id,
            branch: position.branch,
            detached: position.detached,
            head: position.head,
            upstream: position.upstream,
            ahead: position.ahead,
            behind: position.behind,
        })
    }

    /// The branch and working-tree status of one worktree now, read from Git. A project that is not a Git repository is refused.
    pub async fn vcs_status(&self, project_id: &str, worktree_id: &str) -> Result<VcsStatusUpdate> {
        let target = self.vcs_target(project_id, worktree_id).await?;
        let (position, dirty) = checkout_status(&target.path).await?;
        Ok(VcsStatusUpdate {
            project_id: project_id.to_owned(),
            worktree_id: target.id,
            status: VcsStatus {
                branch: position.branch,
                detached: position.detached,
                head: position.head,
                upstream: position.upstream,
                ahead: position.ahead,
                behind: position.behind,
                changed: dirty.changed,
                untracked: dirty.untracked,
                conflicted: dirty.conflicted,
            },
        })
    }

    /// Reads every pair now (any refusal fails the whole call, like the explorer's) and follows them. The shell watch is taken
    /// before the first read, so a cue that arrives meanwhile is not lost.
    pub async fn vcs_branch_follow(
        self: &Arc<Self>,
        pairs: &[(String, String)],
    ) -> Result<BranchFollow> {
        self.follow(pairs).await.map(BranchFollow)
    }

    /// Reads every pair's full VCS status now (any refusal fails the whole call, like the explorer's) and follows them.
    pub async fn vcs_status_follow(
        self: &Arc<Self>,
        pairs: &[(String, String)],
    ) -> Result<StatusFollow> {
        self.follow(pairs).await.map(StatusFollow)
    }

    async fn follow<T: FollowState>(
        self: &Arc<Self>,
        pairs: &[(String, String)],
    ) -> Result<Follow<T>> {
        let watch = self.shell.watch_observer();
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .cloned()
            .collect();
        let mut last = HashMap::new();
        let mut queue = VecDeque::new();
        let (dirty, wakes) = Dirty::new(64);
        let mut files = Vec::new();
        for (index, (project, worktree)) in pairs.iter().enumerate() {
            let target = self.vcs_target(project, worktree).await?;
            let mut watcher =
                GitFiles::new(&target.path, index, dirty.clone(), T::WATCH_INDEX).await;
            let mut now = T::read(self, project, worktree).await?;
            if let Some(files) = watcher.as_mut()
                && files.retarget(now.branch())
                && let Ok(again) = T::read(self, project, worktree).await
            {
                // The switch may have landed before the newly discovered branch ref file was watched.
                files.retarget(again.branch());
                now = again;
            }
            files.push(watcher);
            queue.push_back(now.clone());
            last.insert((project.clone(), worktree.clone()), now);
        }
        Ok(Follow {
            core: self.clone(),
            watch,
            pairs,
            last,
            queue,
            files,
            wakes,
            dirty,
        })
    }
}

impl BranchFollow {
    /// The next branch status to send: the first reads, then each change. `None` when the shell is gone.
    pub async fn next(&mut self) -> Option<VcsBranch> {
        self.0.next().await
    }
}

impl StatusFollow {
    /// The next full VCS status to send: the first reads, then each change. `None` when the shell is gone.
    pub async fn next(&mut self) -> Option<VcsStatusUpdate> {
        self.0.next().await
    }
}

impl<T: FollowState> Follow<T> {
    /// The next status to send: the first reads, then each change. `None` when the shell is gone.
    async fn next(&mut self) -> Option<T> {
        loop {
            if let Some(status) = self.queue.pop_front() {
                return Some(status);
            }
            let mut cued = BTreeSet::new();
            let mut touched = BTreeSet::new();
            tokio::select! {
                first = self.watch.events.recv() => self.cue(&mut cued, first).ok()?,
                Some(()) = self.wakes.recv() => {}
            }
            tokio::time::sleep(SETTLE).await;
            while self.wakes.try_recv().is_ok() {}
            touched.extend(self.dirty.take());
            loop {
                match self.watch.events.try_recv() {
                    Ok(event) => self.cue(&mut cued, Ok(event)).ok()?,
                    Err(TryRecvError::Lagged(_)) => {
                        self.cue(&mut cued, Err(RecvError::Lagged(0))).ok()?
                    }
                    Err(_) => break,
                }
            }
            let core = &self.core;
            let due: Vec<_> = self
                .pairs
                .iter()
                .enumerate()
                .filter(|(i, p)| cued.contains(&p.0) || touched.contains(i))
                .map(|(i, p)| (i, p.clone()))
                .collect();
            let reads: Vec<_> = stream::iter(due)
                .map(|(i, pair)| async move {
                    let now = T::read(core, &pair.0, &pair.1).await.ok()?;
                    Some((i, pair, now))
                })
                .buffer_unordered(4)
                .filter_map(std::future::ready)
                .collect()
                .await;
            for (index, pair, mut now) in reads {
                // A switch moves the branch's ref file: watch the new one, and read again if the watch moved.
                if let Some(Some(files)) = self.files.get_mut(index)
                    && files.retarget(now.branch())
                    && let Ok(again) = T::read(&self.core, &pair.0, &pair.1).await
                {
                    now = again;
                }
                if self.last.get(&pair) != Some(&now) {
                    self.last.insert(pair, now.clone());
                    self.queue.push_back(now);
                }
            }
        }
    }

    /// Notes which watched projects a shell event names. A lagged receiver missed some, so every project is read again.
    fn cue(
        &self,
        cued: &mut BTreeSet<String>,
        event: std::result::Result<ShellEvent, RecvError>,
    ) -> std::result::Result<(), ()> {
        match event {
            Ok(ShellEvent::DataChanged { what }) => {
                for (project, _) in &self.pairs {
                    if what == topic(project) {
                        cued.insert(project.clone());
                    }
                }
                Ok(())
            }
            Ok(_) => Ok(()),
            Err(RecvError::Lagged(_)) => {
                cued.extend(self.pairs.iter().map(|(project, _)| project.clone()));
                Ok(())
            }
            Err(RecvError::Closed) => Err(()),
        }
    }
}

#[cfg(test)]
mod send_bounds {
    use orbyn_contracts::{VcsBranch, VcsStatusUpdate};

    use super::{Follow, FollowState};

    fn check_send<T: FollowState>(f: &mut Follow<T>) {
        fn assert_send<F: std::future::Future + Send>(_: &F) {}
        assert_send(&f.next());
    }

    #[test]
    fn follow_next_is_send() {
        let _: fn(&mut Follow<VcsBranch>) = check_send::<VcsBranch>;
        let _: fn(&mut Follow<VcsStatusUpdate>) = check_send::<VcsStatusUpdate>;
    }
}
