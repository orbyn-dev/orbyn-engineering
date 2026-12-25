//! Collect forge reads in trusted-project order, preserving per-project failures.

use std::path::Path;

use orbyn_contracts::{Project, PullList, PullListEntry, PullListFailure, PullRequest};

use super::forges::ensure_host_enabled_for;
use crate::error::Result;
use crate::repos::in_project_order;
use crate::source_control::forge::{self, Forge, PullFilter};

pub(super) async fn list_one(
    cwd: &Path,
    filter: &PullFilter,
    disabled: &[String],
) -> Result<Vec<PullRequest>> {
    list_for(forge::forge_of(cwd).await?, cwd, filter, disabled).await
}

async fn list_for(
    forge: Forge,
    cwd: &Path,
    filter: &PullFilter,
    disabled: &[String],
) -> Result<Vec<PullRequest>> {
    ensure_host_enabled_for(disabled, forge)?;
    forge::list_pulls(forge, cwd, filter).await
}

async fn project_list(
    cwd: &Path,
    filter: &PullFilter,
    disabled: &[String],
) -> Result<Vec<PullRequest>> {
    // Only aggregate lists skip projects without an origin. A failed lookup after
    // finding the remote must still reach the user as a partial-list failure.
    let Some(forge) = forge::forge_if_origin(cwd).await? else {
        return Ok(Vec::new());
    };
    list_for(forge, cwd, filter, disabled).await
}

pub(super) async fn read_all(
    projects: Vec<Project>,
    filter: PullFilter,
    disabled: Vec<String>,
) -> Result<PullList> {
    let reads = projects
        .iter()
        .map(|p| project_list(Path::new(&p.path), &filter, &disabled))
        .collect();
    let results = in_project_order(reads).await;
    let mut list = PullList {
        pulls: Vec::new(),
        failed: Vec::new(),
    };
    for (project, result) in projects.into_iter().zip(results) {
        match result {
            Ok(pulls) => list
                .pulls
                .extend(pulls.into_iter().map(|pull| PullListEntry {
                    project_id: project.id.clone(),
                    pull,
                })),
            Err(error) => list.failed.push(PullListFailure {
                project_id: project.id,
                message: error.public_message(),
            }),
        }
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{TempDir, run_git};

    #[tokio::test]
    async fn aggregate_skips_missing_origin_but_reports_a_disabled_forge() {
        let repo = TempDir::new();
        let cwd = repo.path();
        run_git(cwd, &["init", "-q"]);
        let filter = PullFilter::default();
        let disabled = ["github".to_owned()];
        assert!(
            project_list(cwd, &filter, &disabled)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(list_one(cwd, &filter, &disabled).await.is_err());
        run_git(
            cwd,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/example/test.git",
            ],
        );
        let error = project_list(cwd, &filter, &disabled).await.unwrap_err();
        assert!(error.public_message().contains("turned off"));
    }
}
