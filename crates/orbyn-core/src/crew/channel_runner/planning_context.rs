//! Shared Team turn-context helpers for checkout revision, stack scan, and decisions.
use std::collections::HashSet;
use std::path::Path;

use orbyn_contracts::{ChiefCommsMode, DecisionEvidenceResult, Thread};

use crate::app::Core;
use crate::crew::decisions::DecisionResolution;
use crate::crew::skills::RepoStackProfile;

impl Core {
    pub(crate) async fn crew_ctx(
        core: Option<&Self>,
        thread: &Thread,
        prompt: &str,
        selected: &[String],
        chief_comms_mode: ChiefCommsMode,
    ) -> Option<String> {
        match core {
            Some(core) => {
                core.crew_turn_context_with_sem_for_mode(thread, prompt, selected, chief_comms_mode)
                    .await
            }
            None => None,
        }
    }

    pub(super) fn planning_seen_versions(
        &self,
        project_id: &str,
        task_key: &str,
    ) -> crate::error::Result<HashSet<String>> {
        self.store
            .decision_task_seen(project_id, task_key)
            .inspect_err(|error| {
                tracing::warn!(
                    project_id,
                    task_key,
                    %error,
                    "could not read seen decision versions for task"
                );
            })
    }

    pub(super) fn record_decisions(
        &self,
        thread: &Thread,
        task_key: &str,
        resolution: &DecisionResolution,
        current_revision: Option<&str>,
    ) {
        if resolution.matches.is_empty() {
            return;
        }
        let version_ids: Vec<String> = resolution
            .matches
            .iter()
            .map(|matched| matched.version_id.clone())
            .collect();
        if let Err(error) =
            self.store
                .record_decision_task_seen(&thread.project_id, task_key, &version_ids)
        {
            tracing::debug!(%error, "could not persist seen decision versions");
        }
        if current_revision.is_some() {
            for matched in &resolution.matches {
                if matched.evidence_state == DecisionEvidenceResult::Unknown
                    && let Err(error) = self.store.challenge_decision_version(
                        &thread.project_id,
                        &matched.version_id,
                        "matched_unverified_revision",
                    )
                {
                    tracing::debug!(%error, "could not challenge unverified decision");
                }
            }
        }
    }
}

/// Runs cached manifest detection without blocking an async worker thread.
pub(super) async fn detect_stack(cwd: &str) -> Option<RepoStackProfile> {
    let cwd = cwd.to_owned();
    tokio::task::spawn_blocking(move || RepoStackProfile::detect_cached(Path::new(&cwd)))
        .await
        .ok()
}

pub(super) async fn revision(core: &Core, thread: &Thread, prompt: &str) -> Option<String> {
    if !core.crew_enabled()
        || prompt.trim_start().starts_with("<crew-")
        || !core
            .store
            .project(&thread.project_id)
            .is_ok_and(|project| project.trusted)
    {
        return None;
    }
    crate::source_control::git::git_hardened_capped(
        Path::new(&thread.cwd),
        &["rev-parse", "--verify", "HEAD^{commit}"],
        128,
    )
    .await
    .ok()
    .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
    .filter(|revision| !revision.is_empty())
}

#[cfg(test)]
pub(super) fn checkout_revision_for_test(cwd: &str) -> Option<String> {
    let out = crate::testing::git(Path::new(cwd), &["rev-parse", "--verify", "HEAD^{commit}"]);
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|revision| !revision.is_empty())
}

pub(super) fn chief_task_key(thread: &Thread, prompt: &str) -> String {
    format!(
        "thread:{}:{}",
        thread.id,
        crate::util::sha256_hex(prompt.as_bytes())
    )
}

pub(super) fn channel_task_key(thread: &Thread, task_id: &str) -> String {
    format!("channel:{}:{}", thread.id, task_id)
}

#[cfg(test)]
mod tests {
    use crate::store::NewProject;
    use crate::testing::TempDir;
    use crate::{Core, CoreConfig};

    #[test]
    fn planning_seen_versions_propagates_store_error_instead_of_returning_empty() {
        let dir = TempDir::new();
        let config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        let core = Core::open(config).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: "/project",
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();

        // Normal absent rows return Ok(empty).
        assert!(
            core.planning_seen_versions(&project.id, "task-1")
                .unwrap()
                .is_empty()
        );

        // Genuine SQLite failure propagates Err instead of silently returning empty.
        core.store
            .writer_for_test()
            .execute_batch("DROP TABLE crew_decision_task_seen;")
            .unwrap();
        assert!(core.planning_seen_versions(&project.id, "task-1").is_err());
    }
}
