//! Closed-task Crew evidence artifact retention and manual pruning.
//! Local `.png` and `.log` blobs under `crew-evidence/<task id's digest>` are deleted once a task and any
//! linked fix tasks are closed, while immutable `crew_evidence` rows keep their content hashes and
//! `crew_artifact_prunes` records when and why each blob was removed.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::Path;

use orbyn_contracts::FlowArtifactPrunedReason;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::{lifecycle, valid_id};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::now;

/// Closed-task artifact blobs are retained for 30 days by default before automatic pruning.
pub const DEFAULT_ARTIFACT_RETENTION_DAYS: i64 = 30;

impl Core {
    /// Prunes local artifact blobs for closed task `task_id` (and any closed linked fix tasks, so
    /// Flow's `building` view and disk state stay consistent). Fails closed if `task_id` is invalid,
    /// missing, open, or has a non-final linked fix task. Idempotent across repeated calls.
    pub fn prune_crew_task_artifacts(
        &self,
        task_id: &str,
        reason: FlowArtifactPrunedReason,
        actor: &str,
    ) -> Result<usize> {
        valid_id(task_id)?;
        let task = self
            .store
            .crew_task(task_id)?
            .ok_or_else(|| CoreError::Invalid(format!("crew task {task_id} does not exist")))?;
        if !lifecycle::is_final(&task.state) {
            return Err(CoreError::Invalid(format!(
                "crew task {task_id} is not closed"
            )));
        }
        if let Some(parent_fix) = self.store.crew_fix_for_task(task_id)?
            && self
                .store
                .crew_task(&parent_fix.subject_id)?
                .is_some_and(|subject| !lifecycle::is_final(&subject.state))
        {
            return Err(CoreError::Invalid(format!(
                "crew task {} is not closed",
                parent_fix.subject_id
            )));
        }
        let fixes = self.store.crew_fixes_of(task_id)?;
        let mut target_ids = Vec::with_capacity(1 + fixes.len());
        let mut seen = HashSet::new();
        if seen.insert(task_id.to_owned()) {
            target_ids.push(task_id.to_owned());
        }
        for fix in fixes {
            let fix_task = self.store.crew_task(&fix.fix_task_id)?.ok_or_else(|| {
                CoreError::Invalid(format!(
                    "linked fix task {} does not exist",
                    fix.fix_task_id
                ))
            })?;
            if !lifecycle::is_final(&fix_task.state) {
                return Err(CoreError::Invalid(format!(
                    "linked fix task {} is not closed",
                    fix.fix_task_id
                )));
            }
            if seen.insert(fix.fix_task_id.clone()) {
                target_ids.push(fix.fix_task_id);
            }
        }

        let mut total = 0usize;
        for tid in target_ids {
            total += self.prune_single_task_artifacts(&tid, reason, actor)?;
        }
        Ok(total)
    }

    /// Sweeps closed Crew tasks whose `updated_at <= now - retention_days` and prunes any
    /// unpruned local artifact blobs with reason `Retention`.
    pub fn prune_closed_crew_artifacts(&self, retention_days: i64) -> Result<usize> {
        if retention_days < 0 {
            return Err(CoreError::Invalid(
                "artifact retention days cannot be negative".into(),
            ));
        }
        let cutoff = (OffsetDateTime::now_utc() - time::Duration::days(retention_days))
            .format(&Rfc3339)
            .map_err(|error| CoreError::Internal(error.to_string()))?;
        let tasks = self
            .store
            .crew_tasks_eligible_for_artifact_pruning(&cutoff)?;
        let mut total = 0usize;
        for task in tasks {
            total += self.prune_single_task_artifacts(
                &task.id,
                FlowArtifactPrunedReason::Retention,
                "system:retention",
            )?;
        }
        Ok(total)
    }

    fn prune_single_task_artifacts(
        &self,
        task_id: &str,
        reason: FlowArtifactPrunedReason,
        actor: &str,
    ) -> Result<usize> {
        let evidence = self.store.crew_evidence(task_id)?;
        let already_pruned = self.store.crew_pruned_artifacts(task_id)?;
        let mut seen = HashSet::new();
        let mut hashes = Vec::new();
        for row in evidence {
            for artifact in row.artifacts {
                let hash = artifact.hash.as_str();
                if !already_pruned.contains_key(hash) && seen.insert(hash.to_owned()) {
                    hashes.push(hash.to_owned());
                }
            }
        }
        if !hashes.is_empty() {
            let base_dir = self.crew_page_evidence_dir(task_id);
            delete_task_artifact_blobs(&base_dir, &hashes)?;
        }
        let pruned_at = now();
        self.store
            .record_crew_artifact_prune(task_id, &hashes, &pruned_at, reason, actor)
    }
}

fn ensure_real_dir(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                Err(CoreError::Invalid(
                    "Refusing to traverse a symlink or non-directory in crew evidence.".into(),
                ))
            } else {
                Ok(true)
            }
        }
    }
}

fn delete_task_artifact_blobs(base_dir: &Path, hashes: &[String]) -> Result<()> {
    if !ensure_real_dir(base_dir)? {
        return Ok(());
    }
    for sub in [None, Some("reruns"), Some("proofs")] {
        let parent = match sub {
            None => base_dir.to_path_buf(),
            Some(name) => {
                let candidate = base_dir.join(name);
                if !ensure_real_dir(&candidate)? {
                    continue;
                }
                candidate
            }
        };
        let objects = parent.join("objects");
        if !ensure_real_dir(&objects)? {
            continue;
        }
        for hash in hashes {
            let Some(hex) = hash.strip_prefix("sha256:") else {
                continue;
            };
            if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            for ext in ["png", "log"] {
                let file_path = objects.join(format!("{hex}.{ext}"));
                match std::fs::symlink_metadata(&file_path) {
                    Err(error) if error.kind() == ErrorKind::NotFound => continue,
                    Err(error) => return Err(error.into()),
                    Ok(meta) => {
                        if meta.file_type().is_symlink() || !meta.is_file() {
                            return Err(CoreError::Invalid(
                                "Refusing to delete a symlink or non-file in crew evidence.".into(),
                            ));
                        }
                        match std::fs::remove_file(&file_path) {
                            Ok(()) => {}
                            Err(error) if error.kind() == ErrorKind::NotFound => {}
                            Err(error) => return Err(error.into()),
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
