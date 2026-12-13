//! Azure DevOps Services. Resolve origin once per operation, pin repository and
//! project GUIDs, and leave all authentication inside the Azure CLI.
mod changes;
mod checks;
mod discussion;
#[cfg(test)]
mod tests;
mod transport;
mod work_items;
mod writes;

use super::{Forge, PullFilter, parse_pull};
use crate::error::{CoreError, Result};
use crate::util::json::{field, optional};
pub(super) use changes::{pull_files, pull_revisions, revision_files, scoped_files};
pub(super) use checks::pull_checks;
pub(super) use discussion::{conversation, timeline};
use orbyn_contracts::{PullRequest, PullRequestDetail};
use serde_json::Value;
use std::path::Path;
pub(super) use transport::{Target, guid, origin};
pub(crate) use work_items::{pull_work_items, set_pull_work_item};
pub(super) use writes::{
    add_comment, edit_comment, label_candidates, react, reply_to_thread, reviewer_candidates,
    set_labels, set_reviewers, set_thread_resolved, submit_review, update_pull,
};

const PAGE: usize = 100;
const MAX_PAGES: usize = 20;

fn invalid(what: &str) -> CoreError {
    CoreError::Git(format!("Azure DevOps returned an invalid {what}."))
}

fn too_many() -> CoreError {
    CoreError::Git("Azure DevOps returned more results than can be loaded safely. Open this view in Azure DevOps.".into())
}

fn array<'a>(row: &'a Value, key: &str) -> Result<&'a [Value]> {
    row[key]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| invalid(key))
}

fn identity(user: &Value) -> Option<String> {
    optional(user, "uniqueName").or_else(|| optional(user, "displayName"))
}

fn sha(row: &Value) -> Option<String> {
    optional(row, "commitId").filter(|s| super::crew::is_commit(s))
}

impl Target {
    // az devops invoke exposes several resources named pullRequests. The CLI's
    // dedicated command looks up the organization-wide ID. Check both GUIDs
    // before using its answer, even for a single-number lookup.
    pub(in crate::source_control::forge) async fn pull(
        &self,
        cwd: &Path,
        number: u64,
    ) -> Result<Value> {
        let row = self
            .pr_command(cwd, "show", &["--id", &number.to_string()])
            .await?;
        self.validate(&row, Some(number))?;
        Ok(row)
    }

    pub(in crate::source_control::forge) fn validate(
        &self,
        row: &Value,
        expected: Option<u64>,
    ) -> Result<u64> {
        let number = row["pullRequestId"]
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or_else(|| invalid("pull request number"))?;
        if expected.is_some_and(|n| n != number)
            || !field(&row["repository"], "id").eq_ignore_ascii_case(&self.repository)
            || !field(&row["repository"]["project"], "id").eq_ignore_ascii_case(&self.project)
        {
            return Err(CoreError::Invalid(
                "The Azure pull request does not match this repository.".into(),
            ));
        }
        Ok(number)
    }

    fn summary(&self, row: &Value) -> Result<PullRequest> {
        let number = self.validate(row, None)?;
        let mut pull = parse_pull(row).ok_or_else(|| invalid("pull request"))?;
        if pull.head.is_empty()
            || pull.base.is_empty()
            || !matches!(pull.state.as_str(), "open" | "closed" | "merged")
        {
            return Err(invalid("pull request state or branches"));
        }
        pull.url = self.pull_url(number);
        pull.author = identity(&row["createdBy"]);
        pull.updated_at = optional(row, "closedDate").or_else(|| optional(row, "lastUpdatedDate"));
        if let Some(reviewers) = row["reviewers"].as_array() {
            let votes = reviewers
                .iter()
                .filter_map(|r| r["vote"].as_i64())
                .collect::<Vec<_>>();
            pull.review_state = Some(
                if votes.iter().any(|v| *v < 0) {
                    "changes_requested"
                } else if reviewers
                    .iter()
                    .any(|r| r["isRequired"] == true && r["vote"].as_i64().unwrap_or(0) == 0)
                {
                    "review_required"
                } else if votes.iter().any(|v| *v > 0) {
                    "approved"
                } else if reviewers.is_empty() {
                    "none"
                } else {
                    "review_required"
                }
                .into(),
            );
        }
        Ok(pull)
    }
}

pub(super) async fn fetch_pull(cwd: &Path, number: u64) -> Result<PullRequest> {
    let target = Target::resolve(cwd).await?;
    target.summary(&target.pull(cwd, number).await?)
}

pub(super) async fn list_pulls(cwd: &Path, filter: &PullFilter) -> Result<Vec<PullRequest>> {
    let target = Target::resolve(cwd).await?;
    let state = match filter.state.as_str() {
        "open" => "active",
        "closed" => "abandoned",
        "merged" => "completed",
        _ => "all",
    };
    let mut result = Vec::new();
    let search = filter.search.as_ref().map(|s| s.to_lowercase());
    let mut seen = std::collections::HashSet::new();
    for page in 0..MAX_PAGES {
        let rows = target
            .pr_command(
                cwd,
                "list",
                &[
                    "--project",
                    &target.project,
                    "--repository",
                    &target.repository,
                    "--status",
                    state,
                    "--skip",
                    &(page * PAGE).to_string(),
                    "--top",
                    &PAGE.to_string(),
                ],
            )
            .await?;
        let rows = rows
            .as_array()
            .ok_or_else(|| invalid("pull request list"))?;
        for row in rows {
            let pull = target.summary(row)?;
            if !seen.insert(pull.number) {
                return Err(invalid("repeated pull request page"));
            }
            if search
                .as_ref()
                .is_none_or(|q| pull.title.to_lowercase().contains(q))
                && filter.head.as_ref().is_none_or(|h| pull.head == *h)
                && filter.author.as_ref().is_none_or(|a| {
                    pull.author.as_ref() == Some(a) || field(&row["createdBy"], "displayName") == a
                })
                && filter
                    .label
                    .as_ref()
                    .is_none_or(|l| pull.labels.contains(l))
            {
                result.push(pull);
                if result.len() == PAGE {
                    return Ok(result);
                }
            }
        }
        if rows.len() < PAGE {
            return Ok(result);
        }
    }
    Err(too_many())
}

pub(super) async fn pull_detail(cwd: &Path, number: u64) -> Result<PullRequestDetail> {
    let target = Target::resolve(cwd).await?;
    let row = target.pull(cwd, number).await?;
    let pull = target.summary(&row)?;
    let reviewers = row["reviewers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(identity)
        .collect();
    let mergeable = match field(&row, "mergeStatus") {
        "succeeded" => "mergeable",
        "conflicts" => "conflicting",
        _ => "unknown",
    };
    Ok(PullRequestDetail {
        forge: Some("azure".into()),
        capabilities: Some(
            [
                "comment",
                "review",
                "reply",
                "resolve",
                "edit_comment",
                "react",
                "draft",
                "base",
                "reviewers",
                "labels",
                "merge",
                "delete_after_merge",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        ),
        pull,
        body: field(&row, "description").into(),
        // These sections use the separate checks and conversation endpoints.
        checks: Value::Null,
        comments: Value::Null,
        mergeable: Some(mergeable.into()),
        reviewers,
        head_sha: sha(&row["lastMergeSourceCommit"]),
        base_sha: sha(&row["lastMergeTargetCommit"]),
        additions: None,
        deletions: None,
        changed_files: None,
        maintainer_can_modify: None,
        auto_merge: row["autoCompleteSetBy"]["id"].is_string(),
    })
}

pub(super) async fn viewer(cwd: &Path) -> Option<String> {
    // Never infer this from az account show. A DevOps PAT may select a
    // different identity from the active Azure subscription.
    let target = Target::resolve(cwd).await.ok()?;
    viewer_for(cwd, &target).await
}

pub(super) async fn viewer_for(cwd: &Path, target: &Target) -> Option<String> {
    identity(&viewer_account(cwd, target).await?)
}

async fn viewer_account(cwd: &Path, target: &Target) -> Option<Value> {
    // The extension resolves "me" via the DevOps connection's authenticated
    // identity. A first-time contributor has no matching PR and stays unknown.
    let mine = target
        .pr_command(
            cwd,
            "list",
            &[
                "--project",
                &target.project,
                "--repository",
                &target.repository,
                "--status",
                "all",
                "--creator",
                "me",
                "--top",
                "1",
            ],
        )
        .await
        .ok()?;
    let row = mine.as_array()?.first()?;
    target.validate(row, None).ok()?;
    Some(row["createdBy"].clone())
}
