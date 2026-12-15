//! Local-only wrapper around the `sem` CLI (`v0.30.1`), delegating execution,
//! parsing, and validation to [`orbyn_scm::sem`].

#[cfg(test)]
pub(crate) mod tests;

use std::path::{Path, PathBuf};

use orbyn_contracts::{
    SemCertifyResponse, SemDiffResponse, SemFindResponse, SemImpactResponse, SemStatus,
};
pub use orbyn_scm::sem::{
    SEM_PINNED_COMMIT, SEM_PINNED_VERSION, SemFindMode, exec, parse, sem_certify_in, sem_diff_in,
    sem_find_in, sem_impact_in, sem_status as probe_sem_status, validate,
};

use crate::app::Core;
use crate::error::{CoreError, Result};

impl Core {
    /// Resolves and canonicalizes the checkout root for a project or one of its threads.
    pub fn resolve_sem_checkout(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
    ) -> Result<PathBuf> {
        let project = self.store.project(project_id)?;
        let raw = if let Some(tid) = thread_id {
            let thread = self.store.thread(tid)?;
            if thread.project_id != project.id {
                return Err(CoreError::NotFound("thread".into()));
            }
            PathBuf::from(&thread.cwd)
        } else {
            PathBuf::from(&project.path)
        };
        validate::canonicalize_checkout(&raw)
    }

    /// Probes local `sem` availability and version without network or cloud access.
    pub async fn sem_status(&self) -> SemStatus {
        probe_sem_status().await
    }

    /// Runs `sem diff --json` for a project or thread checkout.
    pub async fn sem_diff(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        range: Option<&str>,
        staged: bool,
    ) -> Result<SemDiffResponse> {
        let cwd = self.resolve_sem_checkout(project_id, thread_id)?;
        self.sem_diff_in(&cwd, range, staged).await
    }

    /// Runs `sem diff --json` directly inside a validated checkout path.
    pub async fn sem_diff_in(
        &self,
        cwd: &Path,
        range: Option<&str>,
        staged: bool,
    ) -> Result<SemDiffResponse> {
        sem_diff_in(cwd, range, staged).await
    }

    /// Runs `sem impact --json` for a project or thread checkout.
    pub async fn sem_impact(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        target: Option<&str>,
        diff_range: Option<&str>,
        file: Option<&str>,
        tests_only: bool,
    ) -> Result<SemImpactResponse> {
        let cwd = self.resolve_sem_checkout(project_id, thread_id)?;
        self.sem_impact_in(&cwd, target, diff_range, file, tests_only)
            .await
    }

    /// Runs `sem impact --json` directly inside a validated checkout path.
    pub async fn sem_impact_in(
        &self,
        cwd: &Path,
        target: Option<&str>,
        diff_range: Option<&str>,
        file: Option<&str>,
        tests_only: bool,
    ) -> Result<SemImpactResponse> {
        sem_impact_in(cwd, target, diff_range, file, tests_only).await
    }

    /// Runs `sem certify --json` for a project or thread checkout.
    pub async fn sem_certify(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        range: Option<&str>,
    ) -> Result<SemCertifyResponse> {
        let cwd = self.resolve_sem_checkout(project_id, thread_id)?;
        self.sem_certify_in(&cwd, range).await
    }

    /// Runs `sem certify --json` directly inside a validated checkout path.
    pub async fn sem_certify_in(
        &self,
        cwd: &Path,
        range: Option<&str>,
    ) -> Result<SemCertifyResponse> {
        sem_certify_in(cwd, range).await
    }

    /// Runs `sem find --json` for a project or thread checkout.
    pub async fn sem_find(
        &self,
        project_id: &str,
        thread_id: Option<&str>,
        query: &str,
        mode: SemFindMode,
        file: Option<&str>,
    ) -> Result<SemFindResponse> {
        let cwd = self.resolve_sem_checkout(project_id, thread_id)?;
        self.sem_find_in(&cwd, query, mode, file).await
    }

    /// Runs `sem find --json` directly inside a validated checkout path.
    pub async fn sem_find_in(
        &self,
        cwd: &Path,
        query: &str,
        mode: SemFindMode,
        file: Option<&str>,
    ) -> Result<SemFindResponse> {
        sem_find_in(cwd, query, mode, file).await
    }
}
