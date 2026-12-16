use std::path::PathBuf;

use orbyn_contracts::{RestorePoint, RestoreWorkspace, Thread};
use serde_json::{Value, json};

use super::{checkpoint_ref, refused};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::git;
use crate::util::new_id;

fn restore_failed_before_changes() -> CoreError {
    CoreError::Git("Your files were not changed. The thread was not rewound.".into())
}

/// One folder a restore makes match: the ends it has to match, and the safety snapshot of what stands there now, so
/// every change it overwrites can be brought back.
pub(super) struct Restoring {
    pub(super) repo_id: Option<String>,
    pub(super) worktree: PathBuf,
    pub(super) target: String,
    pub(super) safety: String,
}

/// What a restore's audit row says it did. A single folder keeps the shape it always had; a multi-repository thread
/// names each repository, because one row now moves several worktrees.
fn restore_detail(restores: &[Restoring]) -> Value {
    if let [one] = restores
        && one.repo_id.is_none()
    {
        return json!({ "target": one.target, "safety": one.safety });
    }
    json!({
        "repositories": restores
            .iter()
            .map(|one| json!({
                "repo_id": one.repo_id,
                "target": one.target,
                "safety": one.safety,
            }))
            .collect::<Vec<_>>(),
    })
}

impl Core {
    /// Whether a folder still holds exactly what its safety snapshot recorded, taken again just before it is written.
    async fn folder_matches_its_safety(&self, one: &Restoring) -> Result<bool> {
        let index = self.scratch_index()?;
        let now = git::snapshot(&one.worktree, None, &index).await?;
        git::same_tree(&one.worktree, &one.safety, &now).await
    }

    /// Writes each folder's restore, one folder at a time, and refuses one whose files moved since its safety
    /// snapshot: that change is in no snapshot, so writing over it would lose it. The position of the folder that
    /// could not be written comes with the error, so a caller can record which folders did move.
    pub(super) async fn apply_restores(
        &self,
        restores: &[Restoring],
    ) -> std::result::Result<(), (usize, CoreError)> {
        for (position, one) in restores.iter().enumerate() {
            let unchanged = self
                .folder_matches_its_safety(one)
                .await
                .map_err(|error| (position, error))?;
            if !unchanged {
                return Err((
                    position,
                    CoreError::Git(
                        "Your files changed while the restore was preparing, so this folder was left as it is."
                            .into(),
                    ),
                ));
            }
            git::restore_worktree(&one.worktree, &one.safety, &one.target)
                .await
                .map_err(|error| (position, error))?;
        }
        Ok(())
    }

    /// Words for the folder a restore could not move, without its path: a repository's name, or the thread's own
    /// folder for an ordinary thread.
    fn restore_root_name(&self, thread_id: &str, repo_id: Option<&str>) -> String {
        let Some(repo_id) = repo_id else {
            return "the thread's own folder".to_owned();
        };
        let named = self.store.thread_repos(thread_id).ok().and_then(|repos| {
            repos
                .into_iter()
                .find(|repo| repo.repo_id == repo_id)
                .map(|repo| repo.name)
        });
        match named {
            Some(name) => format!("the repository \"{name}\""),
            None => "a repository".to_owned(),
        }
    }

    /// The error a restore that stopped part-way returns: it names the folder that could not be written and the ones
    /// that already moved, so a client showing only the error cannot read it as "nothing changed" (docs/multi-repo.md).
    /// A failure before any folder moved keeps its own words, so the two cases stay apart.
    pub(super) fn restore_stopped(
        &self,
        thread_id: &str,
        moved: &[Restoring],
        failed: &Restoring,
        error: &CoreError,
        rewound: bool,
    ) -> CoreError {
        let mut sentence = if moved.is_empty() {
            "Your files were not changed.".to_owned()
        } else {
            "Your files may have changed.".to_owned()
        };
        if rewound {
            sentence.push_str(" The thread was not rewound.");
        }
        sentence.push_str(&format!(
            " {} could not be restored",
            self.restore_root_name(thread_id, failed.repo_id.as_deref())
        ));
        if !moved.is_empty() {
            let names: Vec<String> = moved
                .iter()
                .map(|one| self.restore_root_name(thread_id, one.repo_id.as_deref()))
                .collect();
            sentence.push_str(&format!(", and {} already moved back", names.join(", ")));
        }
        sentence.push_str(&format!(" ({error})."));
        CoreError::Git(sentence)
    }

    /// Records a restore that stopped part-way. The success row keeps its shape; this one lists the folders that did
    /// move and names the one that could not, so a partial restore is never read as a whole one (docs/multi-repo.md).
    fn audit_partial_restore(
        &self,
        actor: &str,
        thread_id: &str,
        moved: &[Restoring],
        failed: &Restoring,
    ) -> Result<()> {
        let mut detail = restore_detail(moved);
        if let Some(fields) = detail.as_object_mut() {
            fields.insert(
                "failed".to_owned(),
                json!({
                    "repo_id": failed.repo_id,
                    "target": failed.target,
                    "safety": failed.safety,
                }),
            );
        }
        self.audit_thread(actor, "workspace.restore.failed", thread_id, detail)
    }

    /// Puts the files back. Refused while another live thread shares a folder it would move,
    /// since its work would be overwritten without its knowledge. The files as
    /// they stood are kept in a checkpoint ref first, so this can be undone. A folder whose
    /// files changed after that snapshot is left as it is rather than overwritten, and one
    /// restore runs at a time so a safety snapshot never records half of another's work
    /// (docs/multi-repo.md).
    pub async fn restore_workspace(
        &self,
        thread_id: &str,
        request: &RestoreWorkspace,
        actor: &str,
    ) -> Result<()> {
        // A run admitted while the restore waited for its turn could change a file after that folder's safety
        // snapshot, so the thread is held against runs for the whole restore. The hold is taken under the admission
        // lock, as a rewind's is, so no run starts between the idle check and the snapshots.
        let _held_against_runs = self.runs.hold_for_rewind(thread_id)?;
        let thread = self.idle_thread(thread_id)?;
        // A second restore could otherwise snapshot the folders this one has already moved and not the rest,
        // recording half a restore as the point to come back to.
        let _one_restore_at_a_time = self.workspace_restores.lock().await;
        let roots = self.restore_roots(&thread)?;
        self.refuse_shared_roots(&thread, &roots)?;
        let mut restores = Vec::new();
        for (repo_id, worktree) in roots {
            let checkpoint =
                self.thread_checkpoint(thread_id, &request.run_id, repo_id.as_deref())?;
            let target = match request.point {
                RestorePoint::Start => checkpoint.start,
                RestorePoint::End => checkpoint
                    .end
                    .ok_or_else(|| CoreError::Invalid("This turn never finished.".into()))?,
            };
            let safety = checkpoint_ref(thread_id, &new_id(), repo_id.as_deref(), "before-restore");
            let current = git::snapshot(&worktree, Some(&safety), &self.scratch_index()?).await?;
            restores.push(Restoring {
                repo_id,
                worktree,
                target,
                safety: current,
            });
        }
        self.audit_thread(
            actor,
            "workspace.restore",
            thread_id,
            restore_detail(&restores),
        )?;
        match self.apply_restores(&restores).await {
            Ok(()) => Ok(()),
            Err((position, error)) => {
                tracing::warn!(%error, thread = %thread_id, "restore could not move a folder back");
                let (moved, failed) = restores.split_at(position);
                let failed = &failed[0];
                if let Err(audit) = self.audit_partial_restore(actor, thread_id, moved, failed) {
                    tracing::warn!(%audit, thread = %thread_id, "could not record a partial restore");
                }
                Err(self.restore_stopped(thread_id, moved, failed, &error, false))
            }
        }
    }

    /// Restores the files a rewind asked for, before the thread is marked rewound. The
    /// success row is written only after the files are back; a restore that stops part-way
    /// writes the folders it did move and the one it could not, and names that one in the
    /// error a person sees (docs/multi-repo.md).
    pub(super) async fn restore_for_rewind(
        &self,
        thread: &Thread,
        run_id: &str,
        actor: &str,
    ) -> Result<()> {
        // One restore at a time: a safety snapshot taken while another had moved only some folders would record
        // half a restore as the point to come back to.
        let _one_restore_at_a_time = self.workspace_restores.lock().await;
        let roots = self.restore_roots(thread)?;
        self.refuse_shared_roots(thread, &roots)?;
        let mut restores = Vec::new();
        for (repo_id, worktree) in roots {
            let checkpoint = self
                .thread_checkpoint(&thread.id, run_id, repo_id.as_deref())
                .map_err(|error| match error {
                    CoreError::NotFound(_) => refused(
                        404,
                        "not_found",
                        "The checkpoint for this run was not found.",
                    ),
                    other => other,
                })?;
            let target = checkpoint.start;
            let safety =
                checkpoint_ref(&thread.id, &new_id(), repo_id.as_deref(), "before-restore");
            let index = self.scratch_index().map_err(|error| {
                tracing::warn!(%error, thread = %thread.id, "rewind could not prepare a checkpoint");
                restore_failed_before_changes()
            })?;
            let current = git::snapshot(&worktree, Some(&safety), &index)
                .await
                .map_err(|error| {
                    tracing::warn!(%error, thread = %thread.id, "rewind could not snapshot the workspace");
                    restore_failed_before_changes()
                })?;
            restores.push(Restoring {
                repo_id,
                worktree,
                target,
                safety: current,
            });
        }
        match self.apply_restores(&restores).await {
            Ok(()) => self.audit_thread(
                actor,
                "workspace.restore",
                &thread.id,
                restore_detail(&restores),
            ),
            Err((position, error)) => {
                tracing::warn!(%error, thread = %thread.id, "rewind could not restore the workspace");
                let (moved, failed) = restores.split_at(position);
                let failed = &failed[0];
                if let Err(audit) = self.audit_partial_restore(actor, &thread.id, moved, failed) {
                    tracing::warn!(%audit, thread = %thread.id, "could not record a partial rewind restore");
                }
                Err(self.restore_stopped(&thread.id, moved, failed, &error, true))
            }
        }
    }
}
