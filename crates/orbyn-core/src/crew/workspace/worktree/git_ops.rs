use std::path::{Path, PathBuf};

use orbyn_contracts::{CrewError, Thread, Worktree};

use super::{
    WriterWorktree, branch_exists, checkout_at, checkout_of, forget_made, made_by_orbyn,
    points_at_this_repository, record_made, text,
};
use crate::app::Core;
use crate::crew::leases::internal;
use crate::crew::tool::invalid;
use crate::source_control::git;

impl Core {
    pub(super) async fn ensure_crew_worktree(
        &self,
        project_id: &str,
        repo: &Path,
        primary: &Path,
        purpose: &str,
        base: Option<&str>,
    ) -> Result<WriterWorktree, CrewError> {
        let target = git::worktree_path(primary, purpose).map_err(internal)?;
        let root = git::worktree_root(primary).map_err(internal)?;
        // A folder a person deleted by hand keeps its registration, and git then refuses any add at
        // that path ("missing but already registered worktree"), so every retry would fail the same
        // way. Only this member's stale registration goes; a folder that still exists, and a locked
        // registration, are left as they are.
        git::clear_missing_worktree(repo, &target).await;
        let options = self
            .worktree_options_for(project_id, base, None)
            .map_err(internal)?;
        // Git keeps one checkout for each branch, so a checkout that holds the member's branch is the
        // worker's wherever it is: it is reused where it is and keeps what it holds, and a start that
        // fails leaves it alone.
        let branch = branch_exists(repo, purpose).await.map_err(internal)?;
        let checkout = match branch {
            true => checkout_of(repo, purpose).await.map_err(internal)?,
            false => None,
        };
        if let Some(checkout) = &checkout
            && checkout.path.exists()
        {
            // Git lists its own registration, not what is in the folder: a checkout of another
            // repository placed at the path is not this member's, and the worker would write there.
            if !points_at_this_repository(repo, &checkout.path).await {
                return Err(invalid(format!(
                    "The checkout that holds this member's branch is not this repository's: {}; \
                     move or remove it yourself.",
                    checkout.path.display()
                )));
            }
            let start = self.member_base(repo, purpose, base).await?;
            return Ok(WriterWorktree {
                worktree: Worktree {
                    path: checkout.path.to_string_lossy().into_owned(),
                    branch: purpose.to_owned(),
                    base: start,
                },
                created: false,
            });
        }
        // Pause creating any new worktree folder when free space falls below crew_min_free_gb.
        self.refuse_low_disk_at(&root, Some(repo)).await?;
        if target.exists() {
            // A worker may have switched branches. The folder alone does not prove ownership.
            if let Some(occupied) = checkout_at(repo, &target).await.map_err(internal)? {
                let branch = occupied.branch.as_deref().unwrap_or("detached HEAD");
                return Err(invalid(format!(
                    "{} is another checkout on {branch}, not this member's worktree; \
                     preserve its work and move or remove it yourself before retrying.",
                    target.display()
                )));
            }
            // Clear an unregistered folder only when Orbyn made it and it still belongs here.
            if !made_by_orbyn(&root, purpose) || !points_at_this_repository(repo, &target).await {
                return Err(invalid(format!(
                    "The folder {} is in the way of the worker's worktree, and Orbyn did not make it \
                     or it is no longer this clone's checkout; move or remove it yourself.",
                    target.display()
                )));
            }
            std::fs::remove_dir_all(&target).map_err(|why| {
                invalid(format!(
                    "A folder in the way of the worker's worktree could not be removed: {why}"
                ))
            })?;
        }
        let path = target.to_string_lossy().into_owned();
        if branch {
            let start = self.member_base(repo, purpose, base).await?;
            // The member's branch is no checkout's, because a person removed the folder by hand and
            // git kept the registration it calls prunable: that registration goes, and the branch is
            // taken back here instead of refused.
            if let Some(checkout) = &checkout {
                git::clear_missing_worktree(repo, &checkout.path).await;
            }
            record_made(&root, purpose, &target)?;
            if let Err(error) = git::git(repo, &["worktree", "add", &path, purpose]).await {
                forget_made(&root, purpose);
                return Err(internal(error));
            }
            // A recovered checkout is populated like a new one, so a worker in it sees the same files.
            git::populate_submodules(&target, &options.submodules).await;
            return Ok(WriterWorktree {
                worktree: Worktree {
                    path,
                    branch: purpose.to_owned(),
                    base: start,
                },
                created: true,
            });
        }
        // A worker's branch is the crew's own: `crew-<member>`, never the person's
        // `branch_name_prefix`, and never the mode that reads a person's title.
        let start = match git::worktree_start(repo, &options).await {
            Some(start) => start,
            None => text(
                &git::git(repo, &["rev-parse", "HEAD"])
                    .await
                    .map_err(internal)?,
            ),
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|why| {
                invalid(format!(
                    "The folder of the worker's worktree could not be made: {why}"
                ))
            })?;
        }
        record_made(&root, purpose, &target)?;
        if let Err(error) = git::git(repo, &["worktree", "add", "-b", purpose, &path, &start]).await
        {
            forget_made(&root, purpose);
            return Err(internal(error));
        }
        git::populate_submodules(&target, &options.submodules).await;
        Ok(WriterWorktree {
            worktree: Worktree {
                path,
                branch: purpose.to_owned(),
                base: start,
            },
            created: true,
        })
    }

    /// The base a run records for a member's checkout when this start admitted no commit of its own:
    /// the admitted commit when the task named one, else where the member's branch forked from this
    /// clone's HEAD, which is the commit the worker's work began at.
    async fn member_base(
        &self,
        repo: &Path,
        purpose: &str,
        base: Option<&str>,
    ) -> Result<String, CrewError> {
        match base {
            Some(base) => Ok(base.to_owned()),
            None => Ok(text(
                &git::git(repo, &["merge-base", "HEAD", purpose])
                    .await
                    .map_err(internal)?,
            )),
        }
    }

    /// Removes a writing worker's worktree when its start failed, so a refused start leaves no
    /// checkout behind. A forced `git worktree remove` takes the folder even from a worker that had
    /// written in it; the branch is left, as the explorer's own worktree removal leaves it. Only a
    /// folder under this project's own `<repo>-wt` root is ever removed.
    pub(in crate::crew) async fn discard_crew_worktree(&self, lead: &Thread, path: &Path) {
        let Ok(project) = self.store.project(&lead.project_id) else {
            return;
        };
        let repo = PathBuf::from(&project.path);
        let Ok(primary) = git::primary_checkout(&repo).await else {
            return;
        };
        let Ok(owner_root) = git::worktree_root(&primary) else {
            return;
        };
        // Git's spelling of a path differs on Windows, so both sides are canonicalized first.
        let (Ok(root), Ok(wanted)) = (
            crate::util::canonicalize(&owner_root),
            crate::util::canonicalize(path),
        ) else {
            return;
        };
        if !wanted.starts_with(&root) {
            return;
        }
        let text = wanted.to_string_lossy().into_owned();
        if let Err(error) = git::git(&repo, &["worktree", "remove", "--force", &text]).await {
            tracing::warn!(%error, "could not remove a crew writer's worktree");
        }
        if wanted.exists()
            && let Err(error) = std::fs::remove_dir_all(&wanted)
        {
            tracing::warn!(%error, "could not remove a crew writer's worktree folder");
        }
        // The folder is gone, so the record that says Orbyn made it has nothing left to describe.
        if !wanted.exists()
            && let Some(name) = wanted.file_name()
        {
            forget_made(&owner_root, &name.to_string_lossy());
        }
    }
}
