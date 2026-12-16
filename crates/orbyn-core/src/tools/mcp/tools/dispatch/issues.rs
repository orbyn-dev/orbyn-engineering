use std::path::{Path, PathBuf};

use orbyn_contracts::{CommentIssue, CreateIssue, IssueKey, IssueSetStateInput, Project, Thread};
use serde_json::{Value, json};

use super::super::{
    ISSUE_NOTE, NO_ISSUE_READER, issue_close_reason, issue_query, issue_ref_value,
    issue_summary_value, optional_text, strings, text,
};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::issues::ProjectReader;

/// The key an issue tool asks for, in the tracker and scope its project's own reader named.
/// The request cannot supply either, so a key outside this project's scope is impossible by
/// construction.
fn issue_key(args: &Value, reader: &ProjectReader) -> Result<IssueKey> {
    Ok(IssueKey {
        tracker: reader.tracker,
        scope: reader.scope.clone(),
        key: text(args, "key")?.to_owned(),
    })
}

/// Finds an unambiguous nested Git target under `<root>/repo/` when `root` is an outer
/// Orbyn library workspace (`skills/catalog.json` + `repo/`). Prefers `<root>/repo/<name>`
/// matching the workspace folder's name, otherwise a sole non-`-wt` Git checkout under `repo/`.
fn nested_workspace_repo(root: &Path) -> Option<PathBuf> {
    if !root.join("skills/catalog.json").is_file() {
        return None;
    }
    let repo_dir = root.join("repo");
    if !repo_dir.is_dir() {
        return None;
    }
    if let Some(name) = root.file_name() {
        let same = repo_dir.join(name);
        if same.is_dir() && same.join(".git").exists() {
            return Some(same);
        }
    }
    let entries = std::fs::read_dir(&repo_dir).ok()?;
    let mut found: Option<PathBuf> = None;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with('.') || name.ends_with("-wt") {
            continue;
        }
        let path = entry.path();
        if path.is_dir() && path.join(".git").exists() {
            if found.is_some() {
                return None;
            }
            found = Some(path);
        }
    }
    found
}

impl Core {
    /// Returns true if a registered project more specific than `outer` covers `candidate`
    /// and is explicitly untrusted.
    fn nested_checkout_untrusted(&self, candidate: &Path, outer: &Project) -> bool {
        let outer_root = Path::new(&outer.path);
        let candidate_real =
            crate::util::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf());
        let outer_real =
            crate::util::canonicalize(outer_root).unwrap_or_else(|_| outer_root.to_path_buf());
        self.store
            .list_projects()
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| entry.id != outer.id && !entry.trusted)
            .any(|entry| {
                let entry_root = Path::new(&entry.path);
                let entry_real = crate::util::canonicalize(entry_root)
                    .unwrap_or_else(|_| entry_root.to_path_buf());
                entry_real != outer_real
                    && entry_real.starts_with(&outer_real)
                    && candidate_real.starts_with(&entry_real)
            })
    }

    /// The caller project's issue reader, or the one refusal every issue tool shares.
    /// Prefers the thread's active checkout/worktree (`own.cwd`) or nested `repo/*` target
    /// over the outer project path so nested workspaces query the active repository.
    async fn issue_reader(&self, own: &Thread) -> Result<ProjectReader> {
        let project = self.store.project(&own.project_id)?;
        if project.scratch || !project.trusted {
            return Err(CoreError::Invalid(NO_ISSUE_READER.into()));
        }
        let project_root = Path::new(&project.path);
        let cwd = Path::new(&own.cwd);
        if !own.cwd.is_empty()
            && cwd != project_root
            && cwd.is_dir()
            && !self.nested_checkout_untrusted(cwd, &project)
            && let Some(reader) = self.checkout_issue_reader(cwd).await?
        {
            return Ok(reader);
        }
        if let Some(nested) = nested_workspace_repo(project_root)
            && !self.nested_checkout_untrusted(&nested, &project)
            && let Some(reader) = self.checkout_issue_reader(&nested).await?
        {
            return Ok(reader);
        }
        self.project_issue_reader(&project)
            .await?
            .ok_or_else(|| CoreError::Invalid(NO_ISSUE_READER.into()))
    }

    pub(super) async fn run_issue_tool(
        &self,
        own: &Thread,
        name: &str,
        args: &Value,
    ) -> Result<Value> {
        Ok(match name {
            "orbyn_issue_list" => {
                let reader = self.issue_reader(own).await?;
                let query = issue_query(args, reader.tracker)?;
                let page = self
                    .scope_issues_without_counts(reader.tracker, &reader.scope, &query)
                    .await?;
                json!({
                    "issues": page.issues.iter().map(issue_summary_value).collect::<Vec<_>>(),
                    "note": ISSUE_NOTE,
                })
            }
            "orbyn_issue_read" => {
                let reader = self.issue_reader(own).await?;
                let key = issue_key(args, &reader)?;
                let detail = self.issue(&key).await?;
                let mut issue = issue_summary_value(&detail.summary);
                issue["body"] = json!(self.issue_body_for_tool(&detail.body));
                issue["note"] = json!(ISSUE_NOTE);
                issue
            }
            "orbyn_issue_create" => {
                let reader = self.issue_reader(own).await?;
                let detail = self
                    .create_issue(CreateIssue {
                        tracker: reader.tracker,
                        scope: reader.scope.clone(),
                        title: text(args, "title")?.to_owned(),
                        body: optional_text(args, "body")?,
                        labels: strings(args, "labels")?,
                        assignees: strings(args, "assignees")?,
                        template: optional_text(args, "template")?,
                        project_id: Some(own.project_id.clone()),
                    })
                    .await?;
                let created_key = IssueKey {
                    tracker: detail.summary.tracker,
                    scope: detail.summary.scope.clone(),
                    key: detail.summary.key.clone(),
                };
                let _ = self.link_issue(&own.id, &created_key).await;
                let mut issue = issue_summary_value(&detail.summary);
                issue["body"] = json!(self.issue_body_for_tool(&detail.body));
                issue["note"] = json!(ISSUE_NOTE);
                issue
            }
            "orbyn_issue_comment" => {
                let reader = self.issue_reader(own).await?;
                let key = issue_key(args, &reader)?;
                let comment = self
                    .comment_issue(CommentIssue {
                        tracker: reader.tracker,
                        scope: reader.scope.clone(),
                        key: key.key,
                        body: text(args, "body")?.to_owned(),
                    })
                    .await?;
                json!({
                    "id": comment.id,
                    "author": comment.author,
                    "created_at": comment.created_at,
                    "body": self.issue_body_for_tool(&comment.body),
                    "note": ISSUE_NOTE,
                })
            }
            "orbyn_issue_set_state" => {
                let reader = self.issue_reader(own).await?;
                let key = issue_key(args, &reader)?;
                let detail = self
                    .set_state_issue(IssueSetStateInput {
                        tracker: reader.tracker,
                        scope: reader.scope.clone(),
                        key: key.key,
                        state: text(args, "state")?.to_owned(),
                        close_reason: issue_close_reason(args)?,
                    })
                    .await?;
                let mut issue = issue_summary_value(&detail.summary);
                issue["body"] = json!(self.issue_body_for_tool(&detail.body));
                issue["note"] = json!(ISSUE_NOTE);
                issue
            }
            "orbyn_issue_link" => {
                let reader = self.issue_reader(own).await?;
                let key = issue_key(args, &reader)?;
                self.link_issue(&own.id, &key).await?;
                json!({ "linked": true })
            }
            "orbyn_issue_unlink" => {
                let reader = self.issue_reader(own).await?;
                let key = issue_key(args, &reader)?;
                self.unlink_issue(&own.id, &key)?;
                json!({ "unlinked": true })
            }
            "orbyn_issue_watch" => {
                let reader = self.issue_reader(own).await?;
                let key = issue_key(args, &reader)?;
                json!(self.watch_issue(&own.id, &key).await?)
            }
            "orbyn_issue_unwatch" => {
                let reader = self.issue_reader(own).await?;
                let key = issue_key(args, &reader)?;
                self.unwatch_issue(&own.id, &key)?;
                json!({ "unwatched": true })
            }
            "orbyn_issue_thread_list" => {
                // Stored links only: a tracker that was disconnected later does not hide what this thread linked.
                let issues = self
                    .store
                    .issue_links()?
                    .get(&own.id)
                    .into_iter()
                    .flatten()
                    .map(issue_ref_value)
                    .collect::<Vec<_>>();
                json!({ "issues": issues })
            }
            other => return Err(CoreError::NotFound(format!("tool {other}"))),
        })
    }
}
