//! What a person's revert takes with it (docs/crew.md, "Autopilot"). A later merge depends on the one reverted when the files it
//! changed intersect the files that merge changed: a deliberately conservative file-level proxy, read with
//! `git diff-tree -r --name-only --no-renames -z <before_commit> <merge_commit>` in the repository the merge record names. When
//! either merge's files cannot be read, the later merge depends (fail closed). One function decides, for the read
//! (`autopilot_revert_check`) and for the refusal, so they always agree.

use std::collections::BTreeSet;
use std::sync::Arc;

use orbyn_contracts as wire;

use crate::app::Core;
use crate::crew::autopilot::merge::gitops;
use crate::crew::autopilot::merge::queue::MergeTarget;
use crate::crew::autopilot::merge::watch::revert_merge;
use crate::error::{CoreError, Result};
use crate::store::MergeRecord;

/// The merges after `record` on its branch that are not reverted, oldest first.
pub(in crate::crew::autopilot::merge) fn later_merges(
    core: &Core,
    record: &MergeRecord,
) -> Result<Vec<MergeRecord>> {
    Ok(core
        .store
        .crew_merges(&record.repo, &record.branch)?
        .into_iter()
        .filter(|m| m.id > record.id && m.review_state != "reverted")
        .collect())
}

/// The files `merge` changed, or none when git could not say.
async fn files_of(merge: &MergeRecord) -> Option<BTreeSet<String>> {
    gitops::changed_paths(
        std::path::Path::new(&merge.repo),
        &merge.before_commit,
        &merge.merge_commit,
    )
    .await
    .ok()
}

/// For each of `later`, whether it depends on `record`.
pub(in crate::crew::autopilot::merge) async fn depends(
    record: &MergeRecord,
    later: &[MergeRecord],
) -> Vec<bool> {
    let base = files_of(record).await;
    let mut verdicts = Vec::with_capacity(later.len());
    for merge in later {
        let shares = match (&base, files_of(merge).await) {
            (Some(base), Some(files)) => !base.is_disjoint(&files),
            _ => true,
        };
        verdicts.push(shares);
    }
    verdicts
}

/// The merges a revert `with_later` takes: every one of `later` that depends on `record`, or on a merge already taken
/// (transitively, because a dependent's own files count), oldest first.
async fn taken(record: &MergeRecord, later: &[MergeRecord]) -> Vec<MergeRecord> {
    let Some(mut files) = files_of(record).await else {
        return later.to_vec();
    };
    let mut chosen = Vec::new();
    for (index, merge) in later.iter().enumerate() {
        match files_of(merge).await {
            Some(own) if own.is_disjoint(&files) => {}
            Some(own) => {
                files.extend(own);
                chosen.push(merge.clone());
            }
            None => {
                // Unknown changed files fail closed for this merge and every merge after it.
                chosen.extend_from_slice(&later[index..]);
                break;
            }
        }
    }
    chosen
}

fn plural(count: usize) -> String {
    if count == 1 {
        "1 later merge depends".to_owned()
    } else {
        format!("{count} later merges depend")
    }
}

impl Core {
    /// A person's revert of a local merge, alone or with the later merges that depend on it. Every revert goes through
    /// `revert_merge`, one at a time and under the one merge lock, newest first, so each is checked and recorded like a single
    /// revert. A revert alone is refused while any later merge depends. If one revert in a `with_later` run fails, the run
    /// stops: the reverts already made stand (the branch moved and those merges read `reverted`), nothing is undone, and the
    /// refusal says which commits were made and which merge stopped it. Returns `(task, revert commit)` in the order made.
    pub(in crate::crew::autopilot::merge) async fn crew_revert_scoped(
        self: &Arc<Self>,
        task_id: &str,
        reason: Option<&str>,
        scope: wire::AutopilotRevertScope,
        target: &MergeTarget,
        now: i64,
    ) -> Result<Vec<(String, String)>> {
        let _one_at_a_time = self.crew.merges.lock().await;
        let record = self
            .store
            .crew_merge(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("merge of task {task_id}")))?;
        if record.review_state == "reverted" {
            return Err(CoreError::Invalid("this merge was already reverted".into()));
        }
        let later = later_merges(self, &record)?;
        let mut run = vec![record.clone()];
        match scope {
            wire::AutopilotRevertScope::Alone => {
                let count = depends(&record, &later)
                    .await
                    .into_iter()
                    .filter(|d| *d)
                    .count();
                if count > 0 {
                    return Err(CoreError::Invalid(format!(
                        "{} on this one (they change the same files), so it cannot be reverted alone. Revert it with the later merges.",
                        plural(count)
                    )));
                }
            }
            wire::AutopilotRevertScope::WithLater => {
                run.extend(taken(&record, &later).await);
                // Newest first: each later merge goes before the ones it depends on.
                run.reverse();
            }
        }
        let total = run.len();
        let mut made: Vec<(String, String)> = Vec::new();
        for merge in &run {
            match revert_merge(self, merge, target, reason, now).await? {
                Ok(commit) => {
                    self.learn_person_merge_revert(&merge.task_id);
                    made.push((merge.task_id.clone(), commit));
                }
                Err(why) if made.is_empty() => return Err(CoreError::Invalid(why)),
                Err(why) => {
                    let commits: Vec<&str> = made.iter().map(|(_, c)| c.as_str()).collect();
                    return Err(CoreError::Invalid(format!(
                        "Reverted {} of {total} merges ({}) and stopped at {}: {why}. The reverts made stand; the rest are not done.",
                        made.len(),
                        commits.join(", "),
                        merge.task_id
                    )));
                }
            }
        }
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::taken;
    use crate::crew::fixtures::merge_record;
    use crate::testing::run_git;

    #[tokio::test]
    async fn unreadable_intermediate_merge_marks_subsequent_merges_dependent() {
        let dir =
            std::env::temp_dir().join(format!("orbyn-revert-scope-{}", crate::util::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let head = |root: &std::path::Path| -> String {
            let out = std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(root)
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        run_git(&dir, &["init", "-q"]);
        run_git(&dir, &["config", "user.email", "t@example.com"]);
        run_git(&dir, &["config", "user.name", "T"]);
        std::fs::write(dir.join("a.txt"), "0\n").unwrap();
        std::fs::write(dir.join("b.txt"), "0\n").unwrap();
        std::fs::write(dir.join("c.txt"), "0\n").unwrap();
        run_git(&dir, &["add", "."]);
        run_git(&dir, &["commit", "-q", "-m", "base"]);
        let c0 = head(&dir);

        std::fs::write(dir.join("a.txt"), "1\n").unwrap();
        run_git(&dir, &["commit", "-q", "-am", "m0"]);
        let c1 = head(&dir);

        std::fs::write(dir.join("b.txt"), "1\n").unwrap();
        run_git(&dir, &["commit", "-q", "-am", "m1"]);
        let c2 = head(&dir);

        std::fs::write(dir.join("c.txt"), "1\n").unwrap();
        run_git(&dir, &["commit", "-q", "-am", "m2"]);
        let c3 = head(&dir);

        let repo = dir.to_string_lossy().into_owned();
        let make = |id: i64, task: &str, before: &str, merge: &str| {
            let mut rec = merge_record(task, &repo, "main", "low");
            rec.id = id;
            rec.before_commit = before.to_owned();
            rec.merge_commit = merge.to_owned();
            rec
        };
        let m0 = make(1, "t0", &c0, &c1);
        let m1_readable = make(2, "t1", &c1, &c2);
        let m1_unreadable = make(2, "t1", &c1, "0000000000000000000000000000000000000000");
        let m2 = make(3, "t2", &c2, &c3);

        // Disjoint readable merges are not taken.
        assert!(taken(&m0, &[m1_readable, m2.clone()]).await.is_empty());

        // When m1 cannot be read, both m1 and subsequent m2 must be taken (fail-closed transitive closure).
        let ids: Vec<String> = taken(&m0, &[m1_unreadable, m2])
            .await
            .into_iter()
            .map(|m| m.task_id)
            .collect();
        assert_eq!(ids, vec!["t1", "t2"]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
