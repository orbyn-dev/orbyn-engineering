//! The branch status stream behind `vcs-branch:`: where each watched worktree's checkout stands (branch or detached HEAD, tracking
//! ref, ahead/behind). It has no watcher of its own. It rides the explorer's: a window holds the explorer lease for the same
//! worktrees, and a `data_changed` for `explorer:<project>` is the cue to read again. A read that differs from the last one sent is
//! sent; one that does not is dropped. Reads for a burst of cues are folded into one, at most once per [`SETTLE`] after the first.
//!
//! Known limit: the explorer's watch skips Git's own folder, so a change that touches no working-tree file (a commit, a fetch run
//! outside Orbyn) is seen at the next cue, not at once. A run that ends and every Orbyn git action announce the project.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{ShellEvent, VcsBranch};
use tokio::sync::broadcast::error::{RecvError, TryRecvError};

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
        for (project, worktree) in &pairs {
            let now = self.vcs_branch(project, worktree).await?;
            queue.push_back(now.clone());
            last.insert((project.clone(), worktree.clone()), now);
        }
        Ok(BranchFollow {
            core: self.clone(),
            watch,
            pairs,
            last,
            queue,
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
            let first = self.watch.events.recv().await;
            self.cue(&mut cued, first).ok()?;
            tokio::time::sleep(SETTLE).await;
            loop {
                match self.watch.events.try_recv() {
                    Ok(event) => self.cue(&mut cued, Ok(event)).ok()?,
                    Err(TryRecvError::Lagged(_)) => {
                        self.cue(&mut cued, Err(RecvError::Lagged(0))).ok()?
                    }
                    Err(_) => break,
                }
            }
            for pair in self.pairs.clone() {
                if !cued.contains(&pair.0) {
                    continue;
                }
                // A read that fails (the worktree is going away) keeps what was last sent; the lease's end closes the topic.
                let Ok(now) = self.core.vcs_branch(&pair.0, &pair.1).await else {
                    continue;
                };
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
