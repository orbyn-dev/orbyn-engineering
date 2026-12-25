use std::path::{Path, PathBuf};
use std::sync::Arc;

use orbyn_contracts as wire;
use orbyn_contracts::{EscapeCheckState, ResultState};
use tokio_util::sync::CancellationToken;

use super::super::check_proof;
use super::{
    DriveEntry, PROOF_SECONDS, SCRATCH_STALE_SECONDS, driving, escape_check_change, is_hex,
    starting,
};
use crate::app::Core;
use crate::crew::{MergeOperation, MergeRequest};
use crate::error::{CoreError, Result};

use crate::store::{CheckFinish, EscapeCheckRecord};
use crate::util::unix_now;

impl Core {
    /// Called when a crew task ends. Cheap for every task that is not a check's worker.
    pub(crate) fn spawn_escape_check_ended(self: &Arc<Self>, task_id: &str) {
        let Ok(Some(check)) = self.store.crew_escape_check_for_task(task_id) else {
            return;
        };
        self.spawn_escape_check_drive(&check.escape_id);
    }

    pub(super) fn spawn_escape_check_drive(self: &Arc<Self>, escape_id: &str) {
        let (core, id) = (self.clone(), escape_id.to_owned());
        tokio::spawn(async move { core.escape_check_drive(&id).await });
    }

    /// The service's tick, which never waits for a proof: each is its own task.
    ///
    /// - a `writing` check whose task does not exist (the core stopped between the accept and the start) goes back to `proposed`
    ///   with a plain reason, unless this process is starting it;
    /// - a `writing` check whose task ended gets its proof (or, where the proof needs approval, waits for it);
    /// - a proven check whose merge exists becomes `merged`;
    /// - a queued merge of a withdrawn check is turned down;
    /// - proof folders a crash left are removed.
    pub async fn crew_escape_check_reconcile(self: &Arc<Self>) {
        match self.store.crew_escape_checks_without_task() {
            Ok(lost) => {
                for check in lost {
                    let busy = starting()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .contains(&check.escape_id);
                    if let (false, Some(task)) = (busy, check.task_id.as_deref())
                        && let Err(error) = self.store.unwind_escape_check_accept(
                            &check.project_id,
                            &check.escape_id,
                            task,
                            "Orbyn stopped before the worker started. Accept it again.",
                            unix_now(),
                        )
                    {
                        tracing::warn!(%error, "a stuck escape check could not be put back");
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "the escape checks could not be read"),
        }
        match self
            .store
            .crew_escape_checks_in(&[EscapeCheckState::Writing])
        {
            Ok(open) => {
                for check in open {
                    self.spawn_escape_check_drive(&check.escape_id);
                }
            }
            Err(error) => tracing::warn!(%error, "the escape checks could not be read"),
        }
        match self
            .store
            .crew_escape_checks_in(&[EscapeCheckState::Proven])
        {
            Ok(proven) => {
                for check in proven {
                    let Some(task) = check.task_id.as_deref() else {
                        continue;
                    };
                    if matches!(self.store.crew_merge(task), Ok(Some(_)))
                        && let Err(error) =
                            self.store
                                .merge_escape_check(&check.escape_id, task, unix_now())
                    {
                        tracing::warn!(%error, "a merged escape check could not be recorded");
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "the escape checks could not be read"),
        }
        match self.store.crew_escape_checks_unproven_queued() {
            Ok(queued) => {
                for (_, task) in queued {
                    if let Err(error) = self
                        .crew_reject_merge(&task, "The check is no longer proven for this task.")
                    {
                        tracing::warn!(%error, "a withdrawn check's queued merge could not be turned down");
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "the escape checks could not be read"),
        }
        let root = self.proof_root();
        let older = std::time::Duration::from_secs(SCRATCH_STALE_SECONDS);
        let _ = tokio::task::spawn_blocking(move || prune_scratch(&root, older)).await;
    }

    fn proof_root(&self) -> PathBuf {
        self.config.data_dir.join("crew-escape-proof")
    }

    /// Whether the proof can be confined on this machine. In tests the flag that turns worker confinement off also says "not
    /// confinable", so one test world takes the approval branch on every platform and `world_confined` takes the confined one.
    async fn proof_confined(&self) -> bool {
        if cfg!(test) && !self.config.crew_confine_workers {
            return false;
        }
        tokio::task::spawn_blocking(check_proof::confined)
            .await
            .unwrap_or(false)
    }

    /// Takes a `writing` check whose task has ended to its end: the proof when the task passed, `failed` when it did not.
    async fn escape_check_drive(self: &Arc<Self>, escape_id: &str) {
        let Some(mut token) = acquire_drive(escape_id) else {
            return;
        };
        loop {
            let outcome = self.escape_check_finish(escape_id, &token).await;
            if let Err(error) = outcome {
                tracing::warn!(%error, "an escape check could not be finished");
            }
            let Some(next) = release_or_rerun_drive(escape_id) else {
                break;
            };
            token = next;
        }
    }

    async fn escape_check_finish(
        self: &Arc<Self>,
        escape_id: &str,
        token: &CancellationToken,
    ) -> Result<()> {
        let Some(check) = self.store.crew_escape_check(escape_id)? else {
            return Ok(());
        };
        let Some(task_id) = check.task_id.clone() else {
            return Ok(());
        };
        if check.state != EscapeCheckState::Writing {
            return Ok(());
        }
        let Some(task) = self.store.crew_task(&task_id)? else {
            return Ok(());
        };
        let finish = match task.state.as_str() {
            "passed" => match self.escape_check_prove(&check, &task_id, token).await {
                Ok(Proof::Done(finish)) => finish,
                Ok(Proof::Waiting) => return Ok(()),
                Err(error) => CheckFinish::Failed {
                    proof: None,
                    note: format!("The proof could not run: {}", error.public_message()),
                },
            },
            "stopped" => CheckFinish::Failed {
                proof: None,
                note: "The worker stopped before it finished the check.".into(),
            },
            "cancelled" => CheckFinish::Failed {
                proof: None,
                note: "The worker's task was cancelled.".into(),
            },
            _ => return Ok(()),
        };
        let proven = matches!(finish, CheckFinish::Proven(_));
        let wrote = self
            .store
            .finish_escape_check(escape_id, &task_id, &finish, unix_now())?;
        if proven && wrote {
            self.escape_check_queue(&check, &task_id).await;
        }
        Ok(())
    }

    pub(super) fn check_is_proven(&self, escape_id: &str, task_id: &str) -> Result<bool> {
        Ok(self.store.crew_escape_check(escape_id)?.is_some_and(|c| {
            c.state == EscapeCheckState::Proven && c.task_id.as_deref() == Some(task_id)
        }))
    }

    /// Re-verifies that `escape_id` is still proven for `task_id` after queueing. Returns `true`
    /// when proven, rejects the queued merge when definitely no longer proven, and fails open to
    /// the reconcile tick on transient store errors.
    pub(super) fn recheck_queued_escape_check(&self, escape_id: &str, task_id: &str) -> bool {
        match self.check_is_proven(escape_id, task_id) {
            Ok(true) => true,
            Ok(false) => {
                if matches!(self.store.merge_entry(task_id), Ok(Some(_)))
                    && let Err(error) = self
                        .crew_reject_merge(task_id, "The check is no longer proven for this task.")
                {
                    tracing::warn!(%error, "a withdrawn check's queued merge could not be turned down");
                }
                false
            }
            Err(error) => {
                tracing::warn!(%error, "a check's state could not be re-read after queueing; leaving merge for reconcile");
                false
            }
        }
    }

    /// Queues a proven check like any change, through the merge queue's own entry, only while the check is still `proven` (a
    /// withdrawal that came first wins). A withdrawal that lands during the queueing turns the entry down again. A refusal is noted
    /// on the check, never retried here.
    async fn escape_check_queue(self: &Arc<Self>, check: &EscapeCheckRecord, task_id: &str) {
        match self.check_is_proven(&check.escape_id, task_id) {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                tracing::warn!(%error, "a check's state could not be read before queueing");
                return;
            }
        }
        let escape = match self.store.crew_escape(&check.escape_id) {
            Ok(Some(escape)) => escape,
            Ok(None) => {
                tracing::warn!(escape = %check.escape_id, "escape row missing before queueing check");
                return;
            }
            Err(error) => {
                tracing::warn!(%error, escape = %check.escape_id, "could not read escape row before queueing check");
                return;
            }
        };
        let branch = match self.store.crew_merge(&escape.merge_task_id) {
            Ok(Some(merge)) => merge.branch,
            Ok(None) => "main".to_owned(),
            Err(error) => {
                tracing::warn!(%error, merge_task = %escape.merge_task_id, "could not read escaped merge before queueing check");
                return;
            }
        };
        let note = match self
            .crew_merge_request(
                task_id,
                &MergeRequest {
                    operation: MergeOperation::Queue,
                    branch,
                },
            )
            .await
        {
            Ok(_) => "Queued for merge like any change.".to_owned(),
            Err(error) => format!(
                "Proven, not queued: {} Queue it from the Review queue.",
                error.public_message()
            ),
        };
        if !self.recheck_queued_escape_check(&check.escape_id, task_id) {
            return;
        }
        if let Err(error) =
            self.store
                .note_escape_check(&check.escape_id, task_id, &note, unix_now())
        {
            tracing::warn!(%error, "a check's queue note could not be saved");
        }
    }

    /// The worker's change, judged and proved. `Failed` for anything that is not a proven check; `Waiting` when the proof needs a
    /// person's approval of the exact change first; an error only when git or the scratch space could not be used.
    async fn escape_check_prove(
        &self,
        check: &EscapeCheckRecord,
        task_id: &str,
        token: &CancellationToken,
    ) -> Result<Proof> {
        let failed = |note: String| Ok(Proof::Done(CheckFinish::Failed { proof: None, note }));
        let escape = self
            .store
            .crew_escape(&check.escape_id)?
            .ok_or_else(|| CoreError::NotFound("escape".into()))?;
        let merge = self
            .store
            .crew_merge(&escape.merge_task_id)?
            .ok_or_else(|| CoreError::NotFound("merge".into()))?;
        if !is_hex(&merge.merge_commit, 40) || !is_hex(&check.fix_commit, 40) {
            return failed("A commit the proof needs is not a full commit id.".into());
        }
        let repo = PathBuf::from(self.store.project(&check.project_id)?.path);
        let Some(base) = self
            .store
            .crew_run(task_id)?
            .and_then(|run| run.base_commit)
            .filter(|b| is_hex(b, 40))
        else {
            return failed(
                "The worker's starting commit is not known, so its change cannot be judged.".into(),
            );
        };
        let Some(commit) = self
            .store
            .crew_results(task_id)?
            .into_iter()
            .rfind(|r| r.state == ResultState::Passed)
            .and_then(|r| r.commit)
            .map(|c| c.as_str().to_owned())
            .filter(|c| is_hex(c, 40) && c.bytes().any(|b| b != b'0'))
        else {
            return failed("The worker's result names no commit.".into());
        };
        let files = match escape_check_change(&repo, &base, &commit, &check.path).await? {
            Ok(files) => files,
            Err(why) => return failed(why),
        };
        let hash = check_proof::diff_hash(&files);
        let paths: Vec<String> = files.iter().map(|(p, _)| p.clone()).collect();
        self.store.record_escape_check_diff(
            &check.escape_id,
            task_id,
            &commit,
            &hash,
            &paths,
            unix_now(),
        )?;
        let confined = self.proof_confined().await;
        if !confined {
            // Never unrestricted and unreviewed: the proof waits for a person to approve exactly this commit and hash.
            let current = self.store.crew_escape_check(&check.escape_id)?;
            let approved = current.is_some_and(|c| {
                c.state == EscapeCheckState::Writing
                    && c.approved_commit.as_deref() == Some(commit.as_str())
                    && c.approved_hash.as_deref() == Some(hash.as_str())
            });
            if !approved {
                return Ok(Proof::Waiting);
            }
        }
        let escaped = merge.merge_commit.clone();
        let fix = check.fix_commit.clone();
        let Some(on_escape) = self
            .escape_check_run_at(&repo, &escaped, &files, &check.run, confined, token)
            .await?
        else {
            return failed("The check could not be run on the escaped merge.".into());
        };
        let Some(on_fix) = self
            .escape_check_run_at(&repo, &fix, &files, &check.run, confined, token)
            .await?
        else {
            return failed("The check could not be run on the fix.".into());
        };
        let proof = wire::EscapeCheckProof {
            escaped_commit: escaped,
            fix_commit: fix,
            fails_on_escape: !on_escape,
            passes_on_fix: on_fix,
        };
        if proof.fails_on_escape && proof.passes_on_fix {
            return Ok(Proof::Done(CheckFinish::Proven(proof)));
        }
        let note = match (proof.fails_on_escape, proof.passes_on_fix) {
            (false, true) => "It passes on the escaped merge too, so it proves nothing.",
            (true, false) => {
                "It fails on the fix too, so it does not separate the escape from its fix."
            }
            _ => "It passes on the escaped merge and fails on the fix, the wrong way round.",
        };
        Ok(Proof::Done(CheckFinish::Failed {
            proof: Some(proof),
            note: note.into(),
        }))
    }

    /// Runs `run` on `commit` in a fresh tree made from `git archive` with `files` laid over it: `Some(passed)`, or `None` when the
    /// command could not run (did not start, ran out of time, or was cancelled), which is not a verdict on the test. The tree is
    /// always removed.
    async fn escape_check_run_at(
        &self,
        repo: &Path,
        commit: &str,
        files: &[(String, Vec<u8>)],
        run: &str,
        confined: bool,
        token: &CancellationToken,
    ) -> Result<Option<bool>> {
        let scratch = self.proof_root().join(crate::util::new_id());
        let tree = check_proof::tree(&scratch);
        let (from, rev, to) = (repo.to_path_buf(), commit.to_owned(), tree.clone());
        let built = tokio::task::spawn_blocking(move || check_proof::extract(&from, &rev, &to))
            .await
            .map_err(|error| CoreError::Internal(error.to_string()))
            .and_then(|done| done)
            .and_then(|()| check_proof::lay(&tree, files));
        let outcome = match built {
            Ok(()) => Ok(check_proof::run(
                run,
                &scratch,
                &self.config.data_dir,
                confined,
                std::time::Duration::from_secs(PROOF_SECONDS),
                token,
            )
            .await),
            Err(error) => Err(error),
        };
        let cleanup = scratch;
        let _ = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(cleanup)).await;
        outcome
    }
}

/// Acquires exclusive drive ownership for `escape_id`, or marks the active driver to re-run
/// immediately when another trigger (such as approval) arrives before cleanup completes.
pub(super) fn acquire_drive(escape_id: &str) -> Option<CancellationToken> {
    let mut busy = driving().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = busy.get_mut(escape_id) {
        entry.rerun = true;
        return None;
    }
    let token = CancellationToken::new();
    busy.insert(
        escape_id.to_owned(),
        DriveEntry {
            token: token.clone(),
            rerun: false,
        },
    );
    Some(token)
}

/// Releases drive ownership, or hands back a fresh token when another trigger arrived while the
/// previous pass was finishing.
pub(super) fn release_or_rerun_drive(escape_id: &str) -> Option<CancellationToken> {
    let mut busy = driving().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = busy.get_mut(escape_id)
        && entry.rerun
    {
        entry.rerun = false;
        let next = CancellationToken::new();
        entry.token = next.clone();
        return Some(next);
    }
    busy.remove(escape_id);
    None
}

/// What the proof step decided: an end, or a wait for a person's approval.
enum Proof {
    Done(CheckFinish),
    Waiting,
}

/// Removes proof folders under `root` not touched for `older`: a crash left them.
fn prune_scratch(root: &Path, older: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age >= older);
        if stale {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// A machine-wide gate for the merge queue: a task that an accept ever created for an escape check may be queued or merged only while
/// that escape's **current** check names this same task and is `proven`. `recorded` is whether an accept ever created the task (a row
/// that is never deleted), so a retried, withdrawn or proposed-again check cannot hide its old worker's change. Pure so every entry reads
/// the same rule; `None` when the task is no check's, or its check is proven for it.
pub fn escape_check_blocks_queue(
    task_id: &str,
    recorded: bool,
    check: Option<&EscapeCheckRecord>,
    commit: Option<&str>,
) -> Option<String> {
    if !recorded && check.is_none() {
        return None;
    }
    let Some(check) = check else {
        return Some(
            "This task was written for an escape check that no longer exists, so it cannot be queued for merge.".into(),
        );
    };
    if check.task_id.as_deref() != Some(task_id) {
        return Some(
            "This task was an earlier attempt at an escape check, not the check's current one, so it cannot be queued for merge.".into(),
        );
    }
    let state = match check.state {
        EscapeCheckState::Proven => {
            // The change being queued or merged must be the one that was proven, not a later commit on the same task.
            return match (commit, check.diff_commit.as_deref()) {
                (Some(queued), proven) if proven != Some(queued) => Some(
                    "This task's check was proven on a different commit than the one being queued, so it cannot be merged.".into(),
                ),
                _ => None,
            };
        }
        EscapeCheckState::Proposed => "only proposed",
        EscapeCheckState::Writing => "still being written or proven",
        EscapeCheckState::Failed => "failed",
        EscapeCheckState::Withdrawn => "withdrawn",
        EscapeCheckState::Merged => "already merged",
    };
    Some(format!(
        "This task writes a check for an escape, and the check is {state}, not proven, so it cannot be queued for merge."
    ))
}

impl Core {
    /// Refuses to queue or merge a task whose escape check is not `proven` for it. **Fails closed**: a check that cannot be read
    /// refuses too, with a plain reason. The one helper every merge-queue and merge-processing entry calls.
    pub(crate) fn refuse_unproven_escape_check(
        &self,
        task_id: &str,
        commit: Option<&str>,
    ) -> Result<()> {
        match self.store.crew_escape_check_task_status(task_id) {
            Ok((recorded, check)) => match escape_check_blocks_queue(task_id, recorded, check.as_ref(), commit) {
                None => Ok(()),
                Some(why) => Err(CoreError::Invalid(why)),
            },
            Err(_) => Err(CoreError::Invalid(
                "This task may write a check for an escape, and its state could not be read, so it cannot be queued for merge.".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::app::CoreConfig;
    use crate::testing::TempDir;

    #[tokio::test]
    async fn escape_check_queue_aborts_on_escape_store_error_instead_of_falling_back_to_main() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.crew_preview = true;
        let core = Arc::new(Core::open(config).unwrap());
        let db_path = core.config.data_dir.join("orbyn.sqlite3");
        let sha = "a".repeat(40);
        rusqlite::Connection::open(&db_path)
            .unwrap()
            .execute_batch(&format!(
                "PRAGMA foreign_keys = OFF;
                 DROP TRIGGER IF EXISTS crew_escape_checks_writer57_insert;
                 DROP TRIGGER IF EXISTS crew_escape_checks_writer57_update;
                 INSERT INTO crew_escape_checks (escape_id, project_id, path, asserts, run, fix_commit, task_id, state, attempts, proposed_unix, updated_unix)
                 VALUES ('esc-1', 'proj-1', 'tests/escape.rs', 'check fails', 'cargo test', '{sha}', 'task-1', 'proven', 1, 100, 100);
                 DROP TABLE crew_escapes;"
            ))
            .unwrap();
        let check = core.store.crew_escape_check("esc-1").unwrap().unwrap();
        core.escape_check_queue(&check, "task-1").await;
        let after = core.store.crew_escape_check("esc-1").unwrap().unwrap();
        assert_eq!(
            after.note, None,
            "store error reading escape row must abort before queueing onto fallback branch"
        );
    }
}
