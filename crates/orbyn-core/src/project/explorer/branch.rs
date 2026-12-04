//! The branch status stream behind `vcs-branch:`: where each watched worktree's checkout stands (branch or detached HEAD, tracking
//! ref, ahead/behind). Two things cue a read: a `data_changed` for `explorer:<project>` (a window holds the explorer lease for the
//! same worktrees), and a change to the few Git files that say where a followed checkout stands (see [`super::branch_files`]: its
//! `HEAD`, the current branch's ref file and `packed-refs`). The explorer's own watch skips Git's folder, so a switch or commit made
//! outside Orbyn is seen through the second. A read that differs from the last one sent is sent; one that does not is dropped.
//! Reads for a burst of cues are folded into one, at most once per [`SETTLE`] after the first.
//!
//! Known limit: the Git files watch covers those files only. A fetch updates `refs/remotes/...`, which is not watched, so ahead and
//! behind change at the next cue after a fetch run outside Orbyn. If the watcher cannot start, the follow runs on the cue alone.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{ShellEvent, VcsBranch};
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::mpsc;

use super::branch_files::{Dirty, GitFiles};
use super::{Core, CoreError, Result, topic};
use crate::host::shell::ShellWatch;
use crate::source_control::scm::checkout_position;

/// After a cue, wait this long for the rest of a burst before reading Git.
const SETTLE: Duration = Duration::from_millis(500);

/// The first frames and the follower that yields the later ones.
pub struct BranchFollow {
    core: Arc<Core>,
    watch: ShellWatch,
    pairs: Vec<(String, String)>,
    last: HashMap<(String, String), VcsBranch>,
    queue: VecDeque<VcsBranch>,
    /// One per pair, in step with `pairs`; `None` where the watcher could not start. Dropped with the follow.
    files: Vec<Option<GitFiles>>,
    /// Indexes of pairs whose Git files changed; the receiver wakes the reader and `dirty` says which. `dirty` also keeps the
    /// channel open.
    wakes: mpsc::Receiver<()>,
    dirty: Arc<Dirty>,
}

impl Core {
    /// The status of one worktree now, read from Git. A project that is not a Git repository is refused.
    pub async fn vcs_branch(&self, project_id: &str, worktree_id: &str) -> Result<VcsBranch> {
        let target = self.explorer_target(project_id, worktree_id).await?;
        self.explorer_guard(&target)?;
        if !target.project.is_git {
            return Err(CoreError::Invalid(
                "That folder is not a Git repository.".into(),
            ));
        }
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

    /// Reads every pair now (any refusal fails the whole call, like the explorer's) and follows them. The shell watch is taken
    /// before the first read, so a cue that arrives meanwhile is not lost.
    pub async fn vcs_branch_follow(
        self: &Arc<Self>,
        pairs: &[(String, String)],
    ) -> Result<BranchFollow> {
        let watch = self.shell.watch();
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
            let mut now = self.vcs_branch(project, worktree).await?;
            // The Git files are watched after the first read, which also validates the pair; a second read closes the gap.
            let watcher = match self.explorer_target(project, worktree).await {
                Ok(target) => GitFiles::new(&target.path, index, dirty.clone()).await,
                Err(_) => None,
            };
            let watcher = match watcher {
                Some(mut watcher) => {
                    watcher.retarget(now.branch.as_deref());
                    if let Ok(again) = self.vcs_branch(project, worktree).await {
                        // The switch may have landed between the first read and the watch: follow the branch read last.
                        watcher.retarget(again.branch.as_deref());
                        now = again;
                    }
                    Some(watcher)
                }
                None => None,
            };
            files.push(watcher);
            queue.push_back(now.clone());
            last.insert((project.clone(), worktree.clone()), now);
        }
        Ok(BranchFollow {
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
    /// The next status to send: the first reads, then each change. `None` when the shell is gone.
    pub async fn next(&mut self) -> Option<VcsBranch> {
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
            for (index, pair) in self.pairs.clone().into_iter().enumerate() {
                if !cued.contains(&pair.0) && !touched.contains(&index) {
                    continue;
                }
                // A read that fails (the worktree is going away) keeps what was last sent; the lease's end closes the topic.
                let Ok(mut now) = self.core.vcs_branch(&pair.0, &pair.1).await else {
                    continue;
                };
                // A switch moves the branch's ref file: watch the new one, and read again if the watch moved.
                if let Some(Some(files)) = self.files.get_mut(index)
                    && files.retarget(now.branch.as_deref())
                    && let Ok(again) = self.core.vcs_branch(&pair.0, &pair.1).await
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
