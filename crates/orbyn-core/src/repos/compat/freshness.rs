//! A run may reuse evidence only while its selected revisions and tool inputs still match.
use super::spec::{
    RepoTarget, compute_environment_fingerprint, resolve_commit_sha, validate_check,
};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::repo_compat::{CompatMatrixUpdate, StoredCompatMatrix};
use crate::util::now;
use std::time::Duration;

pub(super) async fn wait_for_access_loss(access: impl Fn() -> bool) {
    let mut timer = tokio::time::interval(Duration::from_millis(250));
    loop {
        timer.tick().await;
        if !access() {
            return;
        }
    }
}

impl Core {
    pub(super) fn compat_access_matches(
        &self,
        matrix: &StoredCompatMatrix,
        service: &RepoTarget,
        client: &RepoTarget,
    ) -> bool {
        [service, client].into_iter().all(|repo| {
            self.verify_trusted_git_repo(&matrix.project_id, &repo.id)
                .is_ok_and(|current| current.path == repo.path)
        })
    }

    pub(super) async fn require_current_inputs(&self, m: &StoredCompatMatrix) -> Result<()> {
        let service = self.verify_trusted_git_repo(&m.project_id, &m.service_repo_id)?;
        let client = self.verify_trusted_git_repo(&m.project_id, &m.client_repo_id)?;
        let check = validate_check(&m.check)?;
        let (sc, sn, cc, cn) = tokio::try_join!(
            resolve_commit_sha(&service.path, &service.name, &m.service_current_ref),
            resolve_commit_sha(&service.path, &service.name, &m.service_candidate_ref),
            resolve_commit_sha(&client.path, &client.name, &m.client_current_ref),
            resolve_commit_sha(&client.path, &client.name, &m.client_candidate_ref),
        )?;
        let environment = compute_environment_fingerprint(&check);
        if sc == m.service_current_sha
            && sn == m.service_candidate_sha
            && cc == m.client_current_sha
            && cn == m.client_candidate_sha
            && environment == m.environment_fingerprint
        {
            return Ok(());
        }
        // Never execute a different revision or tool on the previous Run request.
        self.store.compat_update(
            &m.project_id,
            &m.id,
            &CompatMatrixUpdate {
                expected_generation: m.generation,
                service_current_ref: m.service_current_ref.clone(),
                service_current_sha: sc,
                service_candidate_ref: m.service_candidate_ref.clone(),
                service_candidate_sha: sn,
                client_current_ref: m.client_current_ref.clone(),
                client_current_sha: cc,
                client_candidate_ref: m.client_candidate_ref.clone(),
                client_candidate_sha: cn,
                check,
                check_fingerprint: m.check_fingerprint.clone(),
                environment_fingerprint: environment,
                updated_at: now(),
            },
        )?;
        Err(CoreError::Invalid(
            "Compatibility inputs changed. Review the refreshed matrix before running again."
                .into(),
        ))
    }
}
