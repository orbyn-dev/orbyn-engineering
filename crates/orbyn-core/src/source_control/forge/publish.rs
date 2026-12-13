//! Publish the current committed branch into a new Azure or Forgejo repository.
//! Host credentials stay with the CLI, and Git uses its own credential helper.
use super::{
    Forge, azure, create::check_branch_operand, crew::is_commit, forgejo::Repository, process,
};
use crate::error::{CoreError, Result};
use crate::source_control::{
    git::{git, git_raw, text},
    scm::git_user,
};
use crate::util::json::field;
use orbyn_contracts::PublishProject;
use reqwest::Url;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

#[cfg(test)]
mod tests;

fn invalid() -> CoreError {
    CoreError::Invalid("Check the publication host, account, project and repository name.".into())
}
fn uncertain() -> CoreError {
    CoreError::Git(
        "The host did not confirm the new repository. Check the host before trying again.".into(),
    )
}
fn incomplete() -> CoreError {
    CoreError::Git(
        "The remote repository was created. Check origin and the published branch before retrying."
            .into(),
    )
}

fn safe_name(name: &str, spaces: bool) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name.trim() == name
        && !name.starts_with(['.', '-'])
        && name.chars().all(|c| {
            c.is_alphanumeric()
                || matches!(c, '.' | '_' | '-')
                || (spaces && matches!(c, ' ' | '(' | ')'))
        })
}

fn base_url(request: &PublishProject) -> Result<&str> {
    let base = request
        .host_url
        .as_deref()
        .ok_or_else(invalid)?
        .trim_end_matches('/');
    if !base.starts_with("https://")
        || base.contains(['@', '?', '#', '%', '\\'])
        || base.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(invalid());
    }
    let parsed = Url::parse(base).map_err(|_| invalid())?;
    if parsed.host_str().is_none() || parsed.as_str().trim_end_matches('/') != base {
        return Err(invalid());
    }
    Ok(base)
}

async fn azure_project(cwd: &Path, org: &str, project: &str, private: bool) -> Result<Value> {
    let row = process::call_json(
        Forge::Azure,
        cwd,
        &[
            "devops",
            "project",
            "show",
            "--organization",
            org,
            "--project",
            project,
            "--detect",
            "false",
            "--output",
            "json",
        ],
    )
    .await?;
    if !azure::guid(field(&row, "id"))
        || ![field(&row, "id"), field(&row, "name")]
            .iter()
            .any(|key| key.eq_ignore_ascii_case(project))
        || !safe_name(field(&row, "name"), true)
    {
        return Err(invalid());
    }
    match field(&row, "visibility") {
        "private" => Ok(row),
        "public" if !private => Ok(row),
        "public" => Err(CoreError::Invalid(
            "The Azure project is public. Confirm public publication or choose a private project."
                .into(),
        )),
        _ => Err(CoreError::Invalid(
            "Azure did not confirm the project's visibility.".into(),
        )),
    }
}

async fn create_azure(cwd: &Path, name: &str, request: &PublishProject) -> Result<String> {
    let org = base_url(request)?;
    let project = request
        .project
        .as_deref()
        .filter(|p| safe_name(p, true))
        .ok_or_else(invalid)?;
    if request.owner.is_some()
        || !safe_name(name, true)
        || name.ends_with(".git")
        || azure::origin(&format!("{org}/p/_git/r"))
            .is_none_or(|(organization, _, _)| organization != org)
    {
        return Err(invalid());
    }
    let row = azure_project(cwd, org, project, request.private).await?;
    let project_id = field(&row, "id");
    let project_name = field(&row, "name");
    let mut remote = Url::parse(org).map_err(|_| invalid())?;
    remote
        .path_segments_mut()
        .map_err(|_| invalid())?
        .extend([project_name, "_git", name]);
    let remote = remote.to_string();
    check_destination(cwd, &remote).await?;
    let created = process::call_json(
        Forge::Azure,
        cwd,
        &[
            "repos",
            "create",
            "--organization",
            org,
            "--project",
            project_id,
            "--name",
            name,
            "--detect",
            "false",
            "--output",
            "json",
        ],
    )
    .await
    .map_err(|_| uncertain())?;
    if !azure::guid(field(&created, "id"))
        || field(&created, "name") != name
        || !field(&created["project"], "id").eq_ignore_ascii_case(project_id)
        || azure::origin(field(&created, "remoteUrl")) != azure::origin(&remote)
    {
        return Err(uncertain());
    }
    let verified = azure_project(cwd, org, project_id, request.private)
        .await
        .map_err(|_| incomplete())?;
    if field(&verified, "name") != project_name {
        return Err(incomplete());
    }
    let target = azure::Target::resolve_remote(cwd, &remote)
        .await
        .map_err(|_| incomplete())?;
    if !target
        .repository
        .eq_ignore_ascii_case(field(&created, "id"))
        || !target.project.eq_ignore_ascii_case(project_id)
    {
        return Err(incomplete());
    }
    Ok(remote)
}

async fn create_forgejo(cwd: &Path, name: &str, request: &PublishProject) -> Result<String> {
    let base = base_url(request)?;
    let owner = request
        .owner
        .as_deref()
        .filter(|user| safe_name(user, false))
        .ok_or_else(invalid)?;
    if request.project.is_some() || !safe_name(name, false) || name.ends_with(".git") {
        return Err(invalid());
    }
    if !process::gt_ready(cwd).await {
        return Err(Forge::Forgejo.unsupported("publish without gt 2 or later"));
    }
    let url = format!("{base}/{owner}/{name}");
    let remote = format!("{url}.git");
    let repo = Repository::from_url(cwd, &remote).await?;
    if repo.user() != owner {
        return Err(invalid());
    }
    let me = repo.request("GET", "user", None).await?;
    let me: Value = serde_json::from_str(&me).map_err(|_| invalid())?;
    if field(&me, "login") != owner || me["id"].as_u64().is_none_or(|id| id == 0) {
        return Err(invalid());
    }
    check_destination(cwd, &remote).await?;
    let payload = json!({"name":name,"private":request.private,"auto_init":false}).to_string();
    let response = repo
        .request("POST", "user/repos", Some(&payload))
        .await
        .map_err(|_| uncertain())?;
    let created: Value = serde_json::from_str(&response).map_err(|_| uncertain())?;
    let matches = |row: &Value| {
        row["id"].as_u64().is_some_and(|id| id > 0)
            && row["owner"]["id"] == me["id"]
            && field(&row["owner"], "login") == owner
            && field(row, "name") == name
            && row["private"] == request.private
            && field(row, "html_url") == url
            && field(row, "clone_url") == remote
    };
    if !matches(&created) {
        return Err(uncertain());
    }
    let verified = repo.get("").await.map_err(|_| incomplete())?;
    if !matches(&verified) || verified["id"] != created["id"] || verified["empty"] != true {
        return Err(incomplete());
    }
    Ok(remote)
}

/// Check effective config, including includes, before creating a repository or
/// pushing a literal URL. Never print a rewrite rule, which can contain secrets.
pub(crate) async fn check_destination(cwd: &Path, remote: &str) -> Result<()> {
    let output = git_raw(
        cwd,
        &[
            "config",
            "--null",
            "--get-regexp",
            r"^url\..*\.(pushinsteadof|insteadof)$",
        ],
    )
    .await?;
    if output.status.code() == Some(1) && output.stdout.is_empty() && output.stderr.is_empty() {
        return Ok(());
    }
    let unreadable = || CoreError::Git("Could not verify Git URL rewrite rules.".into());
    if !output.status.success() {
        return Err(unreadable());
    }
    for entry in output.stdout.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let split = entry
            .iter()
            .position(|b| *b == b'\n')
            .ok_or_else(unreadable)?;
        let prefix = &entry[split + 1..];
        if prefix.contains(&b'\n') || remote.as_bytes().starts_with(prefix) {
            return Err(CoreError::Invalid(
                "Git would redirect this repository to another remote.".into(),
            ));
        }
    }
    Ok(())
}

async fn branch(cwd: &Path) -> Result<(String, String)> {
    if text(&git(cwd, &["remote"]).await?)
        .lines()
        .any(|s| s == "origin")
    {
        return Err(CoreError::Invalid(
            "This project already has an origin.".into(),
        ));
    }
    let branch = text(&git(cwd, &["branch", "--show-current"]).await?);
    check_branch_operand(&branch)?;
    // Resolve the branch we just read, even if another checkout moves HEAD.
    let revision = format!("refs/heads/{branch}^{{commit}}");
    let head = text(
        &git(cwd, &["rev-parse", "--verify", &revision])
            .await
            .map_err(|_| {
                CoreError::Invalid("Commit the first change before publishing this branch.".into())
            })?,
    );
    if !is_commit(&head) {
        return Err(invalid());
    }
    Ok((branch, head))
}

pub(crate) async fn create_and_push(
    forge: Forge,
    cwd: &Path,
    name: &str,
    request: &PublishProject,
    expected_branch: Option<&str>,
) -> Result<()> {
    let pinned = branch(cwd).await?;
    if expected_branch.is_some_and(|expected| expected != pinned.0) {
        return Err(CoreError::Invalid(
            "The selected branch changed. Refresh the repository before publishing.".into(),
        ));
    }
    let remote = match forge {
        Forge::Azure => create_azure(cwd, name, request).await?,
        Forge::Forgejo => create_forgejo(cwd, name, request).await?,
        _ => return Err(forge.unsupported("publish through this adapter")),
    };
    attach_and_push(cwd, &remote, &pinned)
        .await
        .map_err(|_| incomplete())
}

async fn attach_and_push(cwd: &Path, remote: &str, pinned: &(String, String)) -> Result<()> {
    if &branch(cwd).await? != pinned {
        return Err(incomplete());
    }
    let (branch, head) = pinned;
    git(cwd, &["remote", "add", "origin", remote]).await?;
    for args in [
        &["remote", "get-url", "--push", "--all", "origin"][..],
        &["remote", "get-url", "--all", "origin"][..],
    ] {
        if text(&git(cwd, args).await?) != remote {
            return Err(incomplete());
        }
    }
    // Push one immutable commit. No tags, submodule pushes or implicit refspecs.
    let refspec = format!("{head}:refs/heads/{branch}");
    git_user(
        cwd,
        &[
            "-c",
            "http.followRedirects=false",
            "-c",
            "push.followTags=false",
            "push",
            "--recurse-submodules=no",
            "--",
            "origin",
            &refspec,
        ],
        Duration::from_secs(300),
    )
    .await?;
    let tracking = format!("refs/remotes/origin/{branch}");
    if text(&git(cwd, &["rev-parse", "--verify", &tracking]).await?) != *head {
        return Err(incomplete());
    }
    let upstream = format!("--set-upstream-to={tracking}");
    git(cwd, &["branch", &upstream, "--", branch]).await?;
    Ok(())
}
