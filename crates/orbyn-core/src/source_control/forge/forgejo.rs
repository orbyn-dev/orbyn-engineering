//! Forgejo REST v1 over the account selected by gt. The application never reads a token.
//! The Git origin pins the entire instance URL (including its mount) and repository.

mod actions;
mod reads;
mod review;
#[cfg(test)]
mod tests;

use super::{Forge, process};
use crate::error::{CoreError, Result};
use crate::source_control::git::{git, text};
use crate::util::json::field;
use reqwest::Url;
use serde_json::Value;
use std::path::Path;

pub(super) use actions::{job_log, rerun_job};
pub(super) use reads::{
    conversation, fetch_pull, list_pulls, open_dependencies, pull_checks, pull_detail, pull_files,
    pull_revisions, revision_files, scoped_files, timeline,
};
pub(super) use review::{
    add_comment, edit_comment, label_candidates, react, reply_to_thread, reviewer_candidates,
    set_labels, set_reviewers, set_thread_resolved, submit_review, update_pull,
};

const MAX_PAGE: usize = 50;
const MAX_PAGES: usize = 20;
const MAX_BYTES: usize = 8 * 1024 * 1024;

fn invalid_reply() -> CoreError {
    CoreError::Git("Forgejo returned an unexpected response for this repository.".into())
}

fn too_large() -> CoreError {
    CoreError::Unsupported(
        "This Forgejo result is too large to display. Open it on the host.".into(),
    )
}

pub(super) fn origin(remote: &str) -> Result<(String, String)> {
    let invalid = || CoreError::Invalid("Use an unambiguous HTTPS or SSH Forgejo origin.".into());
    if remote.contains(['\\', '?', '#', '%'])
        || remote.chars().any(char::is_whitespace)
        || remote.split('/').any(|part| matches!(part, "." | ".."))
    {
        return Err(invalid());
    }
    let normalized = if remote.contains("://") {
        remote.to_owned()
    } else {
        let (host, path) = remote.split_once(':').ok_or_else(invalid)?;
        if host.contains('/') || path.starts_with('/') {
            return Err(invalid());
        }
        format!("ssh://{host}/{path}")
    };
    let url = Url::parse(&normalized).map_err(|_| invalid())?;
    let host = url
        .host_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    if url.password().is_some()
        || !matches!(url.scheme(), "https" | "ssh")
        || (url.scheme() == "https" && !url.username().is_empty())
    {
        return Err(invalid());
    }
    let mut base = if url.scheme() == "ssh" {
        // SSH ports describe git transport, never the HTTPS API.
        format!("https://{host}")
    } else {
        url.origin().ascii_serialization()
    };
    let path = url
        .path()
        .strip_prefix('/')
        .ok_or_else(invalid)?
        .trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let parts: Vec<_> = path.split('/').collect();
    if parts.len() < 2
        || parts.iter().any(|part| {
            part.is_empty()
                || matches!(*part, "." | "..")
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
    {
        return Err(invalid());
    }
    let (mount, repo) = parts.split_at(parts.len() - 2);
    if !mount.is_empty() {
        base.push('/');
        base.push_str(&mount.join("/"));
    }
    Ok((base, repo.join("/")))
}

fn login<'a>(accounts: &'a Value, base: &str) -> Result<&'a str> {
    let mut matches = accounts
        .as_array()
        .ok_or_else(invalid_reply)?
        .iter()
        .filter(|account| {
            field(account, "host").trim_end_matches('/') == base
                && account["active"] == true
                && account["credential_available"] == true
                && account["verified"] != false
                && account["error"].is_null()
        });
    let Some(account) = matches.next() else {
        return Err(CoreError::Unsupported(
            "Sign in to this Forgejo instance with gt auth login.".into(),
        ));
    };
    let user = field(account, "user");
    if matches.next().is_some()
        || user.is_empty()
        || user.starts_with('-')
        || !user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Err(CoreError::Invalid(
            "Select one active gt account for this Forgejo instance.".into(),
        ));
    }
    Ok(user)
}

pub(super) struct Repository<'a> {
    cwd: &'a Path,
    base: String,
    repo: String,
    user: String,
}

impl<'a> Repository<'a> {
    pub(super) async fn open(cwd: &'a Path) -> Result<Self> {
        let remote = git(cwd, &["remote", "get-url", "origin"]).await?;
        Self::from_url(cwd, &text(&remote)).await
    }

    pub(super) fn user(&self) -> &str {
        &self.user
    }

    /// Before publication there is no origin. Pin the intended repository to
    /// the same active gt account and instance as the ordinary read path.
    pub(super) async fn from_url(cwd: &'a Path, remote: &str) -> Result<Self> {
        let (base, repo) = origin(remote)?;
        let output = process::spawn(
            Forge::Forgejo,
            cwd,
            &[
                "auth",
                "status",
                "--json",
                "host,user,active,credential_available",
            ],
            None,
        )
        .await?;
        if !output.success {
            return Err(CoreError::Unsupported(
                "Check gt auth status and install Gitea CLI 2 or later.".into(),
            ));
        }
        let accounts: Value = serde_json::from_str(&output.stdout).map_err(|_| invalid_reply())?;
        let user = login(&accounts, &base)?.to_owned();
        Ok(Self {
            cwd,
            base,
            repo,
            user,
        })
    }

    pub(super) fn base(&self) -> &str {
        &self.base
    }

    pub(super) fn repo(&self) -> &str {
        &self.repo
    }

    pub(super) fn browser_url(&self, number: u64) -> String {
        format!("{}/{}/pulls/{number}", self.base, self.repo)
    }

    pub(super) async fn request(
        &self,
        method: &str,
        route: &str,
        input: Option<&str>,
    ) -> Result<String> {
        self.request_with_status(method, route, input)
            .await
            .map(|(_, text)| text)
    }

    async fn request_with_status(
        &self,
        method: &str,
        route: &str,
        input: Option<&str>,
    ) -> Result<(Option<u16>, String)> {
        let url = format!("{}/api/v1/{route}", self.base);
        let mut args = vec![
            "api",
            "--include",
            "--host",
            &self.base,
            "--user",
            &self.user,
            "--method",
            method,
        ];
        if input.is_some() {
            args.extend(["--input", "-"]);
        }
        args.push(&url);
        let output = process::spawn(Forge::Forgejo, self.cwd, &args, input).await?;
        // gt prints headers on stderr. Never propagate raw headers, command output or auth errors.
        let status = output
            .stderr
            .lines()
            .rev()
            .find(|s| s.starts_with("HTTP/"))
            .and_then(|s| s.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok());
        if !output.success || status.is_some_and(|s| !(200..300).contains(&s)) {
            return Err(match status {
                Some(401 | 403) => CoreError::Git("Forgejo denied this request. Check the active gt account and repository permissions.".into()),
                Some(404) => CoreError::NotFound("Forgejo resource".into()),
                Some(409) => CoreError::Git("The Forgejo request conflicted with the current state. Refresh before retrying.".into()),
                _ => CoreError::Git("Forgejo did not confirm the operation. Refresh before retrying.".into()),
            });
        }
        if output.stdout.len() > MAX_BYTES {
            return Err(too_large());
        }
        Ok((status, output.stdout))
    }

    async fn raw(&self, path: &str) -> Result<String> {
        self.request(
            "GET",
            format!("repos/{}/{path}", self.repo).trim_end_matches('/'),
            None,
        )
        .await
    }

    pub(super) async fn get(&self, path: &str) -> Result<Value> {
        serde_json::from_str(&self.raw(path).await?).map_err(|_| invalid_reply())
    }

    pub(super) async fn send(&self, method: &str, path: &str, body: &Value) -> Result<Value> {
        let input = body.to_string();
        let response = self
            .request(method, &format!("repos/{}/{path}", self.repo), Some(&input))
            .await?;
        if response.trim().is_empty() {
            Ok(Value::Null)
        } else {
            serde_json::from_str(&response).map_err(|_| invalid_reply())
        }
    }

    pub(super) async fn pull(&self, number: u64) -> Result<Value> {
        let value = self.get(&format!("pulls/{number}")).await?;
        if value["number"].as_u64() != Some(number)
            || number == 0
            || !field(&value, "html_url").eq_ignore_ascii_case(&self.browser_url(number))
        {
            return Err(invalid_reply());
        }
        Ok(value)
    }

    // Endpoints such as issue comments and reviewers ignore page and limit entirely.
    async fn array(&self, path: &str) -> Result<Vec<Value>> {
        match self.get(path).await? {
            Value::Array(items) if items.len() <= MAX_PAGE * MAX_PAGES => Ok(items),
            Value::Array(_) => Err(too_large()),
            _ => Err(invalid_reply()),
        }
    }

    async fn pages(&self, path: &str) -> Result<Vec<Value>> {
        let sep = if path.contains('?') { '&' } else { '?' };
        let mut rows = Vec::new();
        let mut remaining = MAX_BYTES;
        for page in 1..=MAX_PAGES {
            let raw = self
                .raw(&format!("{path}{sep}limit={MAX_PAGE}&page={page}"))
                .await?;
            remaining = remaining.checked_sub(raw.len()).ok_or_else(too_large)?;
            let items: Vec<Value> = serde_json::from_str(&raw).map_err(|_| invalid_reply())?;
            let count = items.len();
            if count > MAX_PAGE || (count > 0 && rows.ends_with(&items)) {
                return Err(invalid_reply());
            }
            rows.extend(items);
            if count < MAX_PAGE {
                return Ok(rows);
            }
        }
        Err(too_large())
    }
}

pub(super) async fn has_active_login(cwd: &Path) -> Result<bool> {
    let remote = git(cwd, &["remote", "get-url", "origin"]).await?;
    active_login_at(cwd, &text(&remote)).await
}

pub(super) async fn active_login_at(cwd: &Path, remote: &str) -> Result<bool> {
    if origin(remote).is_err() {
        return Ok(false);
    }
    match Repository::from_url(cwd, remote).await {
        Ok(_) => Ok(true),
        Err(CoreError::Unsupported(_)) => Ok(false),
        Err(err) => Err(err),
    }
}

pub(super) async fn viewer(cwd: &Path) -> Option<String> {
    let repo = Repository::open(cwd).await.ok()?;
    let raw = repo.request("GET", "user", None).await.ok()?;
    let account: Value = serde_json::from_str(&raw).ok()?;
    field(&account, "login")
        .eq_ignore_ascii_case(&repo.user)
        .then_some(repo.user)
}
