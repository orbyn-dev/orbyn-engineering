//! Manual Azure and Forgejo operations. Pin the repository before a mutation,
//! and never report a queued or unconfirmed merge as completed.
use super::{
    Forge,
    azure::Target,
    create::check_branch_operand,
    crew::is_commit,
    forgejo::Repository,
    merge::{check_head, head_in, unreadable_head},
};
use orbyn_contracts::MergePull;
use orbyn_util::error::{CoreError, Result};
use orbyn_util::util::json::field;
use serde_json::{Value, json};
use std::path::Path;

#[cfg(test)]
mod tests;

fn unconfirmed() -> CoreError {
    CoreError::Git("The host did not confirm the requested change. Refresh before retrying.".into())
}

fn invalid_source() -> CoreError {
    CoreError::Invalid(
        "The pull request no longer matches this repository or branch. Refresh before continuing."
            .into(),
    )
}

fn reviewed_head(forge: Forge, row: &Value, expected: Option<&str>) -> Result<String> {
    let head = head_in(forge, row)
        .filter(|s| is_commit(s))
        .ok_or_else(unreadable_head)?;
    if let Some(expected) = expected {
        check_head(expected, Ok(head.clone()))?;
    }
    Ok(head)
}

fn check_merged(row: &Value, expected: &str, base: &str, forge: Forge) -> Result<()> {
    let (complete, result, target) = match forge {
        Forge::Azure => (
            row["status"] == "completed",
            field(&row["lastMergeCommit"], "commitId"),
            field(row, "targetRefName"),
        ),
        Forge::Forgejo => (
            row["merged"] == true,
            field(row, "merge_commit_sha"),
            field(&row["base"], "ref"),
        ),
        _ => return Err(invalid_source()),
    };
    if !complete {
        return Err(CoreError::Git(
            "Merge completion is not confirmed yet. Refresh the pull request before retrying."
                .into(),
        ));
    }
    if !is_commit(result) || target != base || head_in(forge, row).as_deref() != Some(expected) {
        return Err(unconfirmed());
    }
    Ok(())
}

pub(super) async fn create_azure(
    cwd: &Path,
    branch: &str,
    title: &str,
    body: &str,
    base: Option<&str>,
) -> Result<String> {
    let target = Target::resolve(cwd).await?;
    let default;
    let base = match base {
        Some(base) => base,
        None => {
            default = target.get(cwd, "repositories", &[], &[]).await?;
            if default["id"] != target.repository || default["project"]["id"] != target.project {
                return Err(invalid_source());
            }
            field(&default, "defaultBranch")
                .strip_prefix("refs/heads/")
                .ok_or_else(invalid_source)?
        }
    };
    check_branch_operand(base)?;
    let row = target
        .pr_command(
            cwd,
            "create",
            &[
                "--project",
                &target.project,
                "--repository",
                &target.repository,
                "--source-branch",
                branch,
                "--target-branch",
                base,
                &format!("--title={title}"),
                &format!("--description={body}"),
            ],
        )
        .await?;
    let number = target.validate(&row, None)?;
    if field(&row, "sourceRefName").strip_prefix("refs/heads/") != Some(branch)
        || field(&row, "targetRefName").strip_prefix("refs/heads/") != Some(base)
    {
        return Err(unconfirmed());
    }
    Ok(target.pull_url(number))
}

pub(super) async fn create_forgejo(
    cwd: &Path,
    branch: &str,
    title: &str,
    body: &str,
    base: Option<&str>,
) -> Result<String> {
    if branch.contains(':') {
        return Err(invalid_source());
    }
    let repo = Repository::open(cwd).await?;
    let metadata = repo.get("").await?;
    if !field(&metadata, "full_name").eq_ignore_ascii_case(repo.repo()) {
        return Err(invalid_source());
    }
    let base = base.unwrap_or_else(|| field(&metadata, "default_branch"));
    check_branch_operand(base)?;
    let row = repo
        .send(
            "POST",
            "pulls",
            &json!({"title":title,"body":body,"head":branch,"base":base}),
        )
        .await?;
    let number = row["number"]
        .as_u64()
        .filter(|id| *id > 0)
        .ok_or_else(unconfirmed)?;
    let url = repo.browser_url(number);
    if !field(&row, "html_url").eq_ignore_ascii_case(&url)
        || row["head"]["ref"] != branch
        || row["base"]["ref"] != base
    {
        return Err(unconfirmed());
    }
    Ok(url)
}

pub(super) async fn state_azure(cwd: &Path, number: u64, close: bool) -> Result<()> {
    let target = Target::resolve(cwd).await?;
    let before = target.pull(cwd, number).await?;
    let state = if close { "abandoned" } else { "active" };
    if before["status"] == state {
        return Ok(());
    }
    if before["status"] != if close { "active" } else { "abandoned" } {
        return Err(invalid_source());
    }
    let row = target
        .pr_command(
            cwd,
            "update",
            &["--id", &number.to_string(), "--status", state],
        )
        .await?;
    target.validate(&row, Some(number))?;
    if row["status"] != state {
        return Err(unconfirmed());
    }
    Ok(())
}

pub(super) async fn state_forgejo(cwd: &Path, number: u64, close: bool) -> Result<()> {
    let repo = Repository::open(cwd).await?;
    let before = repo.pull(number).await?;
    let state = if close { "closed" } else { "open" };
    if before["merged"] != false {
        return Err(invalid_source());
    }
    if before["state"] == state {
        return Ok(());
    }
    let row = repo
        .send("PATCH", &format!("pulls/{number}"), &json!({"state":state}))
        .await?;
    if row["number"] != number
        || row["state"] != state
        || !field(&row, "html_url").eq_ignore_ascii_case(&repo.browser_url(number))
    {
        return Err(unconfirmed());
    }
    Ok(())
}

/// Only a manual merge of the base into a same-repository source branch.
/// Forgejo's update route accepts no expected SHA, so it must never be used
/// to approve, merge into the base, or rewrite history on behalf of Crew.
pub(super) fn can_update_forgejo_branch(repo: &Repository<'_>, pr: &Value) -> bool {
    let source = &pr["head"];
    let target = &pr["base"];
    let id = target["repo"]["id"].as_u64().filter(|id| *id > 0);
    pr["state"] == "open"
        && pr["merged"] == false
        && pr["mergeable"] == true
        && id.is_some()
        && source["repo"]["id"].as_u64() == id
        && [target, source].iter().all(|branch| {
            let project = &branch["repo"];
            field(project, "full_name").eq_ignore_ascii_case(repo.repo())
                && project["permissions"]["push"] == true
                && project["archived"] != true
                && is_commit(field(branch, "sha"))
                && check_branch_operand(field(branch, "ref")).is_ok()
        })
        && source["ref"] != target["ref"]
        && source["sha"] != target["sha"]
        && pr["merge_base"] != target["sha"]
}

pub(super) async fn update_forgejo_branch(cwd: &Path, number: u64) -> Result<()> {
    let repo = Repository::open(cwd).await?;
    let before = repo.pull(number).await?;
    if !can_update_forgejo_branch(&repo, &before) {
        return Err(Forge::Forgejo.unsupported("update this branch"));
    }
    let route = format!("repos/{}/pulls/{number}/update?style=merge", repo.repo());
    repo.request("POST", &route, None).await?;
    let after = repo.pull(number).await.map_err(|_| unconfirmed())?;
    let commit = field(&after["head"], "sha");
    if !is_commit(commit)
        || before["head"]["sha"] == commit
        || after["state"] != "open"
        || after["merged"] != false
        || after["base"]["sha"] != before["base"]["sha"]
        || ["head", "base"].iter().any(|&side| {
            before[side]["ref"] != after[side]["ref"]
                || before[side]["repo"]["id"] != after[side]["repo"]["id"]
        })
    {
        return Err(unconfirmed());
    }
    let updated = repo
        .get(&format!("git/commits/{commit}?files=false"))
        .await
        .map_err(|_| unconfirmed())?;
    if updated["sha"] != commit
        || !updated["parents"].as_array().is_some_and(|parents| {
            parents.len() == 2
                && parents[0]["sha"] == before["head"]["sha"]
                && parents[1]["sha"] == before["base"]["sha"]
        })
    {
        return Err(unconfirmed());
    }
    Ok(())
}

pub(super) async fn merge_forgejo(
    cwd: &Path,
    number: u64,
    options: &MergePull,
    body: Option<&str>,
) -> Result<()> {
    let repo = Repository::open(cwd).await?;
    let row = repo.pull(number).await?;
    let head = reviewed_head(Forge::Forgejo, &row, options.expected_head.as_deref())?;
    let base = field(&row["base"], "ref");
    if row["state"] != "open" || row["merged"] != false || row["draft"] == true || base.is_empty() {
        return Err(invalid_source());
    }
    match super::forgejo::open_dependencies(&repo, number).await {
        Ok(open) if !open.is_empty() => {
            let numbers: Vec<_> = open
                .into_iter()
                .flatten()
                .map(|id| format!("#{id}"))
                .collect();
            let message = match numbers.as_slice() {
                [] => "Merge is blocked by an open dependency. Close or remove the dependency before merging.".into(),
                [one] => format!(
                    "Merge is blocked by open dependency {one}. Close or remove the dependency before merging."
                ),
                many => format!(
                    "Merge is blocked by open dependencies {}. Close or remove the dependencies before merging.",
                    many.join(", ")
                ),
            };
            return Err(CoreError::Invalid(message));
        }
        Ok(_) => {}
        Err(_) => {
            return Err(CoreError::Git(
                "Could not verify pull request dependencies. Refresh before merging.".into(),
            ));
        }
    }
    let mut request = json!({"Do":options.method,"head_commit_id":head,"force_merge":false,
        "merge_when_checks_succeed":false,"delete_branch_after_merge":options.delete_branch});
    if let Some(subject) = &options.subject {
        request["MergeTitleField"] = json!(subject);
    }
    if let Some(body) = body {
        request["MergeMessageField"] = json!(body);
    }
    let sent = repo
        .send("POST", &format!("pulls/{number}/merge"), &request)
        .await;
    let observed = repo.pull(number).await;
    if let Err(error) = sent {
        if let Ok(current) = &observed {
            if check_merged(current, &head, base, Forge::Forgejo).is_ok() {
                return Ok(());
            }
            if head_in(Forge::Forgejo, current).is_some_and(|sha| is_commit(&sha) && sha != head) {
                return Err(CoreError::PullHeadChanged);
            }
        }
        return Err(error);
    }
    check_merged(
        &observed.map_err(|_| unconfirmed())?,
        &head,
        base,
        Forge::Forgejo,
    )
}

pub(super) async fn merge_azure(
    cwd: &Path,
    number: u64,
    options: &MergePull,
    body: Option<&str>,
) -> Result<()> {
    let target = Target::resolve(cwd).await?;
    let row = target
        .pull(cwd, number)
        .await
        .map_err(|_| unreadable_head())?;
    let head = reviewed_head(Forge::Azure, &row, options.expected_head.as_deref())?;
    let base = field(&row, "targetRefName");
    let branch = field(&row, "sourceRefName");
    if row["status"] != "active"
        || row["isDraft"] == true
        || !base.starts_with("refs/heads/")
        || !branch.starts_with("refs/heads/")
    {
        return Err(invalid_source());
    }

    // The extension resolves resource names dynamically. Require this exact
    // route to read back the same project, repository, PR, refs and source SHA.
    // Never fall back to CLI update --status completed: it rereads a newer SHA.
    let route = [format!("pullRequestId={number}")];
    let verified = target.get(cwd, "pullRequests", &route, &[]).await?;
    target.validate(&verified, Some(number))?;
    reviewed_head(Forge::Azure, &verified, Some(&head))?;
    if verified["targetRefName"] != base
        || verified["sourceRefName"] != branch
        || verified["status"] != "active"
        || verified["isDraft"] == true
    {
        return Err(invalid_source());
    }
    let strategy = match options.method.as_str() {
        "merge" => "noFastForward",
        "squash" => "squash",
        "rebase" => "rebase",
        _ => return Err(Forge::Azure.unsupported("use this merge strategy")),
    };
    let mut completion = json!({"mergeStrategy":strategy,"bypassPolicy":false,"deleteSourceBranch":options.delete_branch});
    let message = [options.subject.as_deref(), body]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    if !message.is_empty() {
        completion["mergeCommitMessage"] = json!(message);
    }
    let payload = json!({"status":"completed","lastMergeSourceCommit":{"commitId":head},"completionOptions":completion});
    let sent = target
        .send(cwd, "PATCH", "pullRequests", &route, Some(&payload))
        .await;
    let observed = target.pull(cwd, number).await;
    let confirmation = match sent {
        Err(error) => {
            if let Ok(current) = &observed {
                if check_merged(current, &head, base, Forge::Azure).is_ok() {
                    return Ok(());
                }
                if head_in(Forge::Azure, current).is_some_and(|sha| is_commit(&sha) && sha != head)
                {
                    return Err(CoreError::PullHeadChanged);
                }
            }
            return Err(error);
        }
        Ok(value) => value,
    };
    target.validate(&confirmation, Some(number))?;
    check_merged(
        &observed.map_err(|_| unconfirmed())?,
        &head,
        base,
        Forge::Azure,
    )
}
