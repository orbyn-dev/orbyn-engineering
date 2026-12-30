//! Cross-repository compatibility verification engine (#6090, docs/multi-repo.md).

mod freshness;
mod plan;
mod runner;
mod spec;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use orbyn_contracts::{
    CompatMatrix, CompatPairKind, CompatPairOutcome, CompatPairResult, CreateCompatMatrix,
    UpdateCompatMatrix,
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::repo_compat::{ALL_PAIRS, CompatMatrixUpdate, StoredCompatMatrix, pair_shas};
use crate::util::{new_id, now};
use spec::{
    compat_on, compute_check_fingerprint, compute_environment_fingerprint, resolve_commit_sha,
    to_wire_matrix, validate_check, validate_ref,
};

const CANCEL_WAIT_LIMIT: Duration = Duration::from_secs(3);

#[derive(Clone)]
struct ActiveCompatRun {
    token: CancellationToken,
    done: watch::Receiver<bool>,
}

/// Active compatibility runs keyed by `matrix_id` so updates, cancels, and deletes stop cleanly.
#[derive(Default)]
pub(crate) struct CompatDesk {
    runs: Mutex<HashMap<String, ActiveCompatRun>>,
}

impl CompatDesk {
    fn runs(&self) -> std::sync::MutexGuard<'_, HashMap<String, ActiveCompatRun>> {
        self.runs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Core {
    async fn stop_active_compat_run(&self, matrix_id: &str) {
        let active = self.repos.compat.runs().get(matrix_id).cloned();
        if let Some(mut run) = active {
            run.token.cancel();
            let _ = tokio::time::timeout(CANCEL_WAIT_LIMIT, run.done.wait_for(|&v| v)).await;
        }
    }

    pub fn list_compat_matrices(&self, project_id: &str) -> Result<Vec<CompatMatrix>> {
        compat_on(self)?;
        self.store.project(project_id)?;
        Ok(self
            .store
            .compat_list(project_id)?
            .into_iter()
            .map(to_wire_matrix)
            .collect())
    }

    pub fn get_compat_matrix(&self, project_id: &str, matrix_id: &str) -> Result<CompatMatrix> {
        compat_on(self)?;
        self.store.project(project_id)?;
        let stored = self
            .store
            .compat_get(project_id, matrix_id)?
            .ok_or_else(|| CoreError::NotFound("compatibility matrix".into()))?;
        Ok(to_wire_matrix(stored))
    }

    pub async fn create_compat_matrix(
        &self,
        project_id: &str,
        input: CreateCompatMatrix,
    ) -> Result<CompatMatrix> {
        compat_on(self)?;
        if input.service_repo_id == input.client_repo_id {
            return Err(CoreError::Invalid(
                "Service and client repositories must be distinct.".into(),
            ));
        }
        let service = self.verify_trusted_git_repo(project_id, &input.service_repo_id)?;
        let client = self.verify_trusted_git_repo(project_id, &input.client_repo_id)?;
        let check = validate_check(&input.check)?;

        let svc_cur_ref = validate_ref(&input.service_current_ref, "service_current_ref")?;
        let svc_cand_ref = validate_ref(&input.service_candidate_ref, "service_candidate_ref")?;
        let cli_cur_ref = validate_ref(&input.client_current_ref, "client_current_ref")?;
        let cli_cand_ref = validate_ref(&input.client_candidate_ref, "client_candidate_ref")?;

        let (svc_cur_sha, svc_cand_sha, cli_cur_sha, cli_cand_sha) = tokio::try_join!(
            resolve_commit_sha(&service.path, &service.name, &svc_cur_ref),
            resolve_commit_sha(&service.path, &service.name, &svc_cand_ref),
            resolve_commit_sha(&client.path, &client.name, &cli_cur_ref),
            resolve_commit_sha(&client.path, &client.name, &cli_cand_ref),
        )?;

        let check_fp = compute_check_fingerprint(&check);
        let env_fp = compute_environment_fingerprint(&check);
        let timestamp = now();
        let matrix_id = new_id();

        let mut stored = StoredCompatMatrix {
            id: matrix_id,
            project_id: project_id.to_owned(),
            service_repo_id: service.id,
            service_repo_name: service.name,
            client_repo_id: client.id,
            client_repo_name: client.name,
            service_current_ref: svc_cur_ref,
            service_current_sha: svc_cur_sha,
            service_candidate_ref: svc_cand_ref,
            service_candidate_sha: svc_cand_sha,
            client_current_ref: cli_cur_ref,
            client_current_sha: cli_cur_sha,
            client_candidate_ref: cli_cand_ref,
            client_candidate_sha: cli_cand_sha,
            check,
            check_fingerprint: check_fp.clone(),
            environment_fingerprint: env_fp.clone(),
            generation: 1,
            pairs: Vec::with_capacity(4),
            created_at: timestamp.clone(),
            updated_at: timestamp,
        };
        stored.pairs = ALL_PAIRS
            .iter()
            .map(|&pair| {
                let (svc_sha, cli_sha) = pair_shas(&stored, pair);
                CompatPairResult {
                    pair,
                    service_sha: svc_sha.to_owned(),
                    client_sha: cli_sha.to_owned(),
                    check_fingerprint: check_fp.clone(),
                    environment_fingerprint: env_fp.clone(),
                    outcome: CompatPairOutcome::Pending,
                    exit_code: None,
                    duration_ms: None,
                    evidence: None,
                    stale: false,
                    stale_reason: None,
                    finished_at: None,
                }
            })
            .collect();

        self.store.compat_insert(&stored)?;
        Ok(to_wire_matrix(stored))
    }

    pub async fn update_compat_matrix(
        &self,
        project_id: &str,
        matrix_id: &str,
        input: UpdateCompatMatrix,
    ) -> Result<CompatMatrix> {
        compat_on(self)?;
        let existing = self
            .store
            .compat_get(project_id, matrix_id)?
            .ok_or_else(|| CoreError::NotFound("compatibility matrix".into()))?;
        let service = self.verify_trusted_git_repo(project_id, &existing.service_repo_id)?;
        let client = self.verify_trusted_git_repo(project_id, &existing.client_repo_id)?;

        let svc_cur_ref = match input.service_current_ref {
            Some(r) => validate_ref(&r, "service_current_ref")?,
            None => existing.service_current_ref.clone(),
        };
        let svc_cand_ref = match input.service_candidate_ref {
            Some(r) => validate_ref(&r, "service_candidate_ref")?,
            None => existing.service_candidate_ref.clone(),
        };
        let cli_cur_ref = match input.client_current_ref {
            Some(r) => validate_ref(&r, "client_current_ref")?,
            None => existing.client_current_ref.clone(),
        };
        let cli_cand_ref = match input.client_candidate_ref {
            Some(r) => validate_ref(&r, "client_candidate_ref")?,
            None => existing.client_candidate_ref.clone(),
        };
        let check = match input.check {
            Some(spec) => validate_check(&spec)?,
            None => existing.check.clone(),
        };

        let (svc_cur_sha, svc_cand_sha, cli_cur_sha, cli_cand_sha) = tokio::try_join!(
            resolve_commit_sha(&service.path, &service.name, &svc_cur_ref),
            resolve_commit_sha(&service.path, &service.name, &svc_cand_ref),
            resolve_commit_sha(&client.path, &client.name, &cli_cur_ref),
            resolve_commit_sha(&client.path, &client.name, &cli_cand_ref),
        )?;

        self.stop_active_compat_run(matrix_id).await;

        let check_fp = compute_check_fingerprint(&check);
        let env_fp = compute_environment_fingerprint(&check);
        let updated = self
            .store
            .compat_update(
                project_id,
                matrix_id,
                &CompatMatrixUpdate {
                    expected_generation: existing.generation,
                    service_current_ref: svc_cur_ref,
                    service_current_sha: svc_cur_sha,
                    service_candidate_ref: svc_cand_ref,
                    service_candidate_sha: svc_cand_sha,
                    client_current_ref: cli_cur_ref,
                    client_current_sha: cli_cur_sha,
                    client_candidate_ref: cli_cand_ref,
                    client_candidate_sha: cli_cand_sha,
                    check,
                    check_fingerprint: check_fp,
                    environment_fingerprint: env_fp,
                    updated_at: now(),
                },
            )?
            .ok_or_else(|| CoreError::NotFound("compatibility matrix".into()))?;

        Ok(to_wire_matrix(updated))
    }

    pub async fn run_compat_matrix(
        self: &Arc<Self>,
        project_id: &str,
        matrix_id: &str,
    ) -> Result<CompatMatrix> {
        struct RunSlotGuard<'a> {
            desk: &'a CompatDesk,
            matrix_id: &'a str,
            done_tx: Option<watch::Sender<bool>>,
        }
        impl Drop for RunSlotGuard<'_> {
            fn drop(&mut self) {
                if let Some(done_tx) = self.done_tx.take() {
                    self.desk.runs().remove(self.matrix_id);
                    let _ = done_tx.send(true);
                }
            }
        }

        compat_on(self)?;
        let cancel = CancellationToken::new();
        let (done_tx, done_rx) = watch::channel(false);
        {
            let mut runs = self.repos.compat.runs();
            if runs.contains_key(matrix_id) {
                return Err(CoreError::CrewTaskBusy(
                    "A compatibility run is already active for this matrix.".into(),
                ));
            }
            runs.insert(
                matrix_id.to_owned(),
                ActiveCompatRun {
                    token: cancel.clone(),
                    done: done_rx,
                },
            );
        }
        let mut slot_guard = RunSlotGuard {
            desk: &self.repos.compat,
            matrix_id,
            done_tx: Some(done_tx),
        };

        let existing = self
            .store
            .compat_get(project_id, matrix_id)?
            .ok_or_else(|| CoreError::NotFound("compatibility matrix".into()))?;
        self.require_current_inputs(&existing).await?;
        if cancel.is_cancelled() {
            return Err(CoreError::Invalid(
                "Compatibility run cancelled before launch.".into(),
            ));
        }

        let (prepared, to_run) = self
            .store
            .compat_prepare_run(project_id, matrix_id, existing.generation, &now())?
            .ok_or_else(|| CoreError::NotFound("compatibility matrix".into()))?;
        let response = self.get_compat_matrix(&existing.project_id, &existing.id)?;

        let done_tx = slot_guard.done_tx.take().expect("slot guard armed");
        let core = Arc::clone(self);
        let project_id = project_id.to_owned();
        let matrix_id = matrix_id.to_owned();
        tokio::spawn(async move {
            core.execute_compat_run(&project_id, &matrix_id, prepared, to_run, cancel)
                .await;
            core.repos.compat.runs().remove(&matrix_id);
            let _ = done_tx.send(true);
        });

        Ok(response)
    }

    async fn execute_compat_run(
        &self,
        project_id: &str,
        matrix_id: &str,
        frozen: StoredCompatMatrix,
        to_run: Vec<CompatPairKind>,
        cancel: CancellationToken,
    ) {
        let generation = frozen.generation;
        for pair in to_run {
            if cancel.is_cancelled() {
                let _ = self.store.compat_cancel_active_pairs(
                    matrix_id,
                    generation,
                    "Cancelled by user.",
                    &now(),
                );
                return;
            }
            let (svc_target, cli_target) = match (
                self.verify_trusted_git_repo(project_id, &frozen.service_repo_id),
                self.verify_trusted_git_repo(project_id, &frozen.client_repo_id),
            ) {
                (Ok(svc), Ok(cli)) => (svc, cli),
                _ => {
                    cancel.cancel();
                    let _ = self.store.compat_cancel_active_pairs(
                        matrix_id,
                        generation,
                        "Repository trust revoked or repository unavailable.",
                        &now(),
                    );
                    return;
                }
            };
            let (svc_sha, cli_sha) = pair_shas(&frozen, pair);
            match self.store.compat_mark_pair_running(
                matrix_id,
                pair,
                generation,
                svc_sha,
                cli_sha,
                &frozen.check_fingerprint,
                &frozen.environment_fingerprint,
                &now(),
            ) {
                Ok(true) => {}
                _ => return,
            }

            let execute = runner::execute_pair(
                runner::PairExecutionInput {
                    data_dir: &self.config.data_dir,
                    matrix_id,
                    pair,
                    service_repo: &svc_target.path,
                    service_sha: svc_sha,
                    client_repo: &cli_target.path,
                    client_sha: cli_sha,
                    check: &frozen.check,
                    check_fingerprint: &frozen.check_fingerprint,
                    environment_fingerprint: &frozen.environment_fingerprint,
                },
                &cancel,
            );
            tokio::pin!(execute);
            let access = || self.compat_access_matches(&frozen, &svc_target, &cli_target);
            let result = tokio::select! {
                result = &mut execute => result,
                () = freshness::wait_for_access_loss(access) => {
                    cancel.cancel();
                    execute.await
                }
            };
            if cancel.is_cancelled()
                || !access()
                || self.require_current_inputs(&frozen).await.is_err()
            {
                let _ = self.store.compat_cancel_active_pairs(
                    matrix_id,
                    generation,
                    "Cancelled or compatibility inputs are no longer available.",
                    &now(),
                );
                return;
            }

            match self
                .store
                .compat_record_pair_result(matrix_id, generation, &result, &now())
            {
                Ok(true) => {}
                _ => return,
            }

            if result.outcome == CompatPairOutcome::Cancelled {
                let _ = self.store.compat_cancel_active_pairs(
                    matrix_id,
                    generation,
                    "Cancelled by user.",
                    &now(),
                );
                return;
            }
        }
    }

    pub async fn cancel_compat_matrix(
        &self,
        project_id: &str,
        matrix_id: &str,
    ) -> Result<CompatMatrix> {
        compat_on(self)?;
        let existing = self
            .store
            .compat_get(project_id, matrix_id)?
            .ok_or_else(|| CoreError::NotFound("compatibility matrix".into()))?;
        let active = self.repos.compat.runs().get(matrix_id).cloned();
        let Some(mut run) = active else {
            return Err(CoreError::Invalid(
                "No compatibility run is active for this matrix.".into(),
            ));
        };
        run.token.cancel();
        let _ = tokio::time::timeout(CANCEL_WAIT_LIMIT, run.done.wait_for(|&v| v)).await;
        let _ = self.store.compat_cancel_active_pairs(
            matrix_id,
            existing.generation,
            "Cancelled by user.",
            &now(),
        );
        self.get_compat_matrix(project_id, matrix_id)
    }

    pub async fn delete_compat_matrix(&self, project_id: &str, matrix_id: &str) -> Result<()> {
        compat_on(self)?;
        self.store.project(project_id)?;
        let _ = self
            .store
            .compat_get(project_id, matrix_id)?
            .ok_or_else(|| CoreError::NotFound("compatibility matrix".into()))?;
        self.stop_active_compat_run(matrix_id).await;
        if !self.store.compat_delete(project_id, matrix_id)? {
            return Err(CoreError::NotFound("compatibility matrix".into()));
        }
        Ok(())
    }

    /// Startup recovery: cancel interrupted `running` pairs and remove leaked compat worktrees.
    pub(crate) fn compat_recover(&self) {
        if let Err(error) = self
            .store
            .compat_recover_running("Interrupted by service restart", &now())
        {
            tracing::warn!(%error, "could not recover interrupted compatibility runs");
        }
        let root = runner::compat_root(&self.config.data_dir);
        if !root.is_dir() || root.is_symlink() {
            return;
        }
        for project in self.store.list_projects().unwrap_or_default() {
            for matrix in self.store.compat_list(&project.id).unwrap_or_default() {
                let service = self
                    .verify_trusted_git_repo(&project.id, &matrix.service_repo_id)
                    .ok();
                let client = self
                    .verify_trusted_git_repo(&project.id, &matrix.client_repo_id)
                    .ok();
                runner::recover_matrix(&root, &matrix.id, service.as_ref(), client.as_ref());
            }
        }
        let _ = std::fs::remove_dir(root);
    }
}
