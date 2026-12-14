//! Forgejo issues through REST API v1 (docs/issues.md, "Forgejo as built"). The token comes from the keychain,
//! goes only in the `Authorization: token ...` header of a request to the connection's own https host, and is
//! never logged or put in an error. Everything the tracker returns is untrusted text: it is cut to the limits
//! below, never parsed for instructions, and an error is always the service's own sentence, never the tracker's
//! reply.
//!
//! Forgejo 17.0.3 returns JSON null for an empty reaction list. Pagination headers, `sort=recentupdate`,
//! the comments endpoint (Forgejo 17's API reference lists no page or limit for it, so the answer holds every
//! comment) and the `assigned_by` filter come from the API as understood; a version or an instance behind a proxy
//! may differ.

mod client;
mod parse;
mod templates;

pub(crate) use self::client::Forgejo;
pub(crate) use self::parse::forgejo_path_of_remote;

#[cfg(test)]
pub(in crate::issues::forgejo) use self::client::*;
#[cfg(not(test))]
use self::client::*;
#[cfg(test)]
pub(in crate::issues::forgejo) use self::parse::*;
#[cfg(not(test))]
use self::parse::*;
#[cfg(test)]
pub(in crate::issues::forgejo) use self::templates::*;
#[cfg(not(test))]
use self::templates::*;
#[cfg(test)]
pub(in crate::issues::forgejo) use crate::error::{CoreError, Result};
#[cfg(not(test))]
use crate::error::{CoreError, Result};
use crate::issues::frame::cut;
#[cfg(test)]
pub(in crate::issues::forgejo) use crate::issues::query::{
    AssigneeFilter, IssueQuery, IssueSort, StateFilter,
};
#[cfg(not(test))]
use crate::issues::query::{IssueQuery, IssueSort, StateFilter};
use crate::issues::template::{escaped_path, template_file};
#[cfg(test)]
pub(in crate::issues::forgejo) use crate::issues::{
    IssueEdit, IssueSource, MAX_TEMPLATES, NewIssue, ScopeList,
};
#[cfg(not(test))]
use crate::issues::{IssueEdit, IssueSource, MAX_TEMPLATES, NewIssue, ScopeList};
use async_trait::async_trait;
#[cfg(test)]
pub(in crate::issues::forgejo) use orbyn_contracts::{
    IssueActivityKind, IssueStateCategory, TrackerKind,
};
use orbyn_contracts::{
    IssueAssigneeCandidate, IssueCandidateLabel, IssueCandidates, IssueCloseReason, IssueComment,
    IssueDetail, IssueReaction, IssueSummary, IssueTemplate,
};
use reqwest::Method;
#[cfg(test)]
pub(in crate::issues::forgejo) use reqwest::header::{HeaderMap, HeaderValue};
#[cfg(test)]
pub(in crate::issues::forgejo) use serde_json::Value;
#[cfg(not(test))]
use serde_json::Value;
use serde_json::json;

#[async_trait]
impl IssueSource for Forgejo {
    fn can_write(&self) -> bool {
        true
    }

    fn can_edit(&self) -> bool {
        true
    }

    async fn create(&self, scope: &str, new: &NewIssue<'_>) -> Result<IssueDetail> {
        let (owner, repo) = repository(scope)?;
        let labels = self.label_ids(&owner, &repo, new.labels).await?;
        let payload = json!({
            "title": new.title,
            "body": new.body,
            "labels": labels,
            "assignees": new.assignees,
        });
        let got = self
            .send(
                Method::POST,
                &format!("/api/v1/repos/{owner}/{repo}/issues"),
                &[],
                Some(&payload),
                "repository",
            )
            .await
            .map_err(|error| super::possibly_created("Forgejo", error))?;
        let value = parse_value(&got.body)?;
        let summary = summary(&self.host, scope, &value)
            .ok_or_else(|| CoreError::NotFound("issue".into()))?;
        // A new issue has no comments: its own reply is the whole answer, so a successful create is never reported
        // as a failure by a second read.
        Ok(IssueDetail {
            summary,
            body: cut(&text(&value, "body"), MAX_BODY_BYTES).to_owned(),
            comments: Vec::new(),
            linked_pull_requests: Vec::new(),
            linked_threads: Vec::new(),
            activity: Vec::new(),
            reactions: None,
            states: Some(forgejo_states()),
        })
    }

    async fn comment(&self, scope: &str, key: &str, body: &str) -> Result<IssueComment> {
        let (owner, repo) = repository(scope)?;
        key_ok(key)?;
        let got = self
            .send(
                Method::POST,
                &format!("/api/v1/repos/{owner}/{repo}/issues/{key}/comments"),
                &[],
                Some(&json!({ "body": body })),
                "issue",
            )
            .await?;
        let value = parse_value(&got.body)?;
        Ok(IssueComment {
            id: value
                .get("id")
                .and_then(Value::as_u64)
                .map(|id| id.to_string())
                .ok_or_else(unreadable)?,
            author: value.get("user").and_then(actor),
            body: cut(&text(&value, "body"), MAX_BODY_BYTES).to_owned(),
            created_at: text(&value, "created_at"),
        })
    }

    async fn react(
        &self,
        scope: &str,
        key: &str,
        comment: Option<&str>,
        reaction: IssueReaction,
        on: bool,
    ) -> Result<IssueDetail> {
        let (owner, repo) = repository(scope)?;
        key_ok(key)?;
        let subject = match comment {
            Some(comment) => {
                let id = comment_id(comment)?;
                // Comment reaction URLs omit the issue. Check membership before using that URL.
                let rows = self
                    .issue_comments(&format!("/api/v1/repos/{owner}/{repo}/issues/{key}"))
                    .await?;
                if !rows
                    .iter()
                    .any(|row| row.get("id").and_then(Value::as_u64) == Some(id))
                {
                    return Err(CoreError::NotFound("issue".into()));
                }
                format!("/api/v1/repos/{owner}/{repo}/issues/comments/{id}/reactions")
            }
            None => format!("/api/v1/repos/{owner}/{repo}/issues/{key}/reactions"),
        };
        let word = content_word(reaction);
        // The reader's own reaction is looked up first, so a second add writes nothing and a removal with nothing
        // left writes nothing: both directions answer the same way twice. That holds only as far as the lookup sees,
        // though: a reaction it did not find is absent only when the rows read are the whole list, because a page this
        // reader does not read may still hold it, and neither direction may guess. A repeated add would write a second
        // reaction, and a removal must not answer success while the reader's own reaction could still be there.
        let login = self.signed_in_login().await?;
        let (present, complete) = self.own_reaction(&subject, word, &login).await?;
        if !present && !complete {
            return Err(CoreError::TrackerUnavailable(
                "Forgejo's reaction list is longer than Orbyn reads.".into(),
            ));
        }
        let sent = match (on, present) {
            (true, false) => Some(
                self.send(
                    Method::POST,
                    &subject,
                    &[],
                    Some(&json!({ "content": word })),
                    "issue",
                )
                .await,
            ),
            (false, true) => Some(
                self.send(
                    Method::DELETE,
                    &subject,
                    &[],
                    Some(&json!({ "content": word })),
                    "issue",
                )
                .await,
            ),
            // Already there, or nothing left to take back: nothing is written and the answer is the issue.
            (_, _) => None,
        };
        if let Some(sent) = sent {
            match sent {
                Ok(_) => {}
                // A race between the lookup and the delete leaves nothing to take back.
                Err(CoreError::NotFound(_)) if !on => {}
                Err(error) => return Err(error),
            }
        }
        let mut detail = self.get(scope, key).await?;
        detail.reactions = self.issue_reactions(&owner, &repo, key).await;
        Ok(detail)
    }

    /// The repository's own issue templates (docs/issues.md, "As built (#1548)"): Forgejo has no template endpoint,
    /// so the read is the contents API's listing of its template folder and one body per markdown file. A `.yml` or
    /// `.yaml` issue form is skipped, because its shape needs a YAML reader Orbyn does not carry and a form is not a
    /// body; a repository whose only templates are forms therefore answers none. A repository with no such folder
    /// answers none too, never an error.
    async fn templates(&self, scope: &str) -> Result<Vec<IssueTemplate>> {
        let (owner, repo) = repository(scope)?;
        let Some((folder, entries)) = self.template_folder(&owner, &repo).await? else {
            return Ok(Vec::new());
        };
        // Only a `.md` file is a template this reader can carry: a folder, a submodule, `config.yml` and an issue
        // form (`.yml`/`.yaml`) are not read at all. The 50 places are for templates, so a form, the config or a
        // folder above a markdown file may not take one of them; one read per markdown file keeps the read count
        // bounded.
        //
        // A template's path is its file name in the one folder resolved above, which is the path the per-id read
        // builds from the same name: the list and a create cannot be reading different files.
        let readable = entries.iter().filter_map(|entry| {
            let name = entry.get("name").and_then(Value::as_str)?;
            let file = entry.get("type").and_then(Value::as_str) == Some("file");
            (file && template_file(name)).then_some(name)
        });
        let mut templates = Vec::new();
        for name in readable.take(MAX_TEMPLATES) {
            let file = self
                .fetch(
                    &format!(
                        "/api/v1/repos/{owner}/{repo}/contents/{}",
                        escaped_path(&format!("{folder}/{name}"))
                    ),
                    &[],
                    "template",
                )
                .await?;
            if let Some(template) = read_template(name, &parse_value(&file.body)?) {
                templates.push(template);
            }
        }
        Ok(templates)
    }

    /// One template of this repository by id, read as cheaply as the read allows and from the folder `templates`
    /// resolves (docs/issues.md, "As built (#1548)"). Only a `.md` file is a template, so any other id is no template
    /// before a request is sent, and an id that folder does not hold is `None`; a failed read is not `None` and
    /// answers as the list does.
    ///
    /// The folder is the first of [`TEMPLATE_FOLDERS`] that exists, so this walks the same order and stops at the
    /// first folder that exists. A folder's own file answers both whether the folder exists and whether it holds the
    /// id, which keeps a create to one read when the first folder holds it; only a file that does not answer makes
    /// that folder's listing the test. A folder whose listing answers is the folder the list reads, and an id it does
    /// not hold there is no template at all, never a file from a folder the list never offers.
    async fn template(&self, scope: &str, id: &str) -> Result<Option<IssueTemplate>> {
        let (owner, repo) = repository(scope)?;
        if !template_file(id) {
            return Ok(None);
        }
        for folder in TEMPLATE_FOLDERS {
            let path = format!(
                "/api/v1/repos/{owner}/{repo}/contents/{}",
                escaped_path(&format!("{folder}/{id}"))
            );
            match self.fetch(&path, &[], "template").await {
                Ok(file) => return Ok(read_template(id, &parse_value(&file.body)?)),
                Err(CoreError::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
            if self.folder_listing(&owner, &repo, folder).await?.is_some() {
                return Ok(None);
            }
        }
        Ok(None)
    }

    async fn list(&self, scope: &str, query: &IssueQuery) -> Result<ScopeList> {
        let (owner, repo) = repository(scope)?;
        let page = page_of(scope, query)?;
        if query.labels.iter().any(|label| label.contains(',')) {
            return Err(CoreError::Invalid(
                "A Forgejo label filter cannot contain a comma.".into(),
            ));
        }
        let per_page = query.limit.clamp(1, PAGE_LIMIT);
        let assignee = self.assignee_param(&query.assignee).await?;
        let mut params: Vec<(&str, String)> = vec![
            ("type", "issues".to_owned()),
            (
                "state",
                match query.state {
                    StateFilter::Open => "open",
                    StateFilter::Closed => "closed",
                    StateFilter::All => "all",
                }
                .to_owned(),
            ),
            (
                "sort",
                match query.sort {
                    IssueSort::Updated => "recentupdate",
                    IssueSort::Created => "latest",
                }
                .to_owned(),
            ),
            ("limit", per_page.to_string()),
            ("page", page.to_string()),
        ];
        if !query.labels.is_empty() {
            params.push(("labels", query.labels.join(",")));
        }
        if let Some(login) = assignee {
            params.push(("assigned_by", login));
        }
        if !query.text.is_empty() {
            params.push(("q", query.text.clone()));
        }
        let path = format!("/api/v1/repos/{owner}/{repo}/issues");
        let (listed, counts) =
            tokio::join!(self.fetch(&path, &params, "repository"), self.counts(&path));
        let listed = listed?;
        let value = parse_value(&listed.body)?;
        let rows = value.as_array().ok_or_else(unreadable)?;
        let issues: Vec<IssueSummary> = rows
            .iter()
            .filter_map(|v| summary(&self.host, scope, v))
            .collect();
        let next_page = next_page_from_link(&listed.headers)
            .or_else(|| (rows.len() == per_page).then_some(page + 1));
        Ok(ScopeList {
            issues,
            counts,
            next: next_page
                .filter(|n| (2..=MAX_PAGE).contains(n))
                .map(|n| cursor_for(scope, query, n)),
        })
    }

    async fn get(&self, scope: &str, key: &str) -> Result<IssueDetail> {
        let (owner, repo) = repository(scope)?;
        key_ok(key)?;
        let issue_path = format!("/api/v1/repos/{owner}/{repo}/issues/{key}");
        let issue = self.fetch(&issue_path, &[], "issue").await?;
        let value = parse_value(&issue.body)?;
        let summary = summary(&self.host, scope, &value)
            .ok_or_else(|| CoreError::NotFound("issue".into()))?;
        let rows = self.issue_comments(&issue_path).await?;
        let activity = self.timeline(&issue_path).await;
        Ok(IssueDetail {
            summary,
            body: cut(&text(&value, "body"), MAX_BODY_BYTES).to_owned(),
            comments: comments_from(&rows),
            linked_pull_requests: Vec::new(),
            linked_threads: Vec::new(),
            activity,
            reactions: None,
            states: Some(forgejo_states()),
        })
    }

    /// Writes the present fields and answers the issue as a detail read has it, so the reply carries the comments and
    /// the states a read does (docs/issues.md, "Issue writes and list controls"). Forgejo takes the title, the body and
    /// the assignees by login on the issue itself, and the labels as the whole set of ids on their own endpoint.
    async fn update(&self, scope: &str, key: &str, edit: &IssueEdit<'_>) -> Result<IssueDetail> {
        let (owner, repo) = repository(scope)?;
        key_ok(key)?;
        // A write replaces a whole set, and every one of those sets is cut by the read: the body at 64 KiB, the labels
        // at 100 and the assignees at 50. The checks that need no request run first, so a write refused on the text
        // alone is refused before anything is read.
        if let Some(body) = edit.body
            && body.len() + 4 > MAX_BODY_BYTES
        {
            // A body this close to the cap may be the cut form: writing it back would drop what Forgejo holds past the
            // cut, which cannot be recovered from here. Refused loudly; the body can be edited in Forgejo.
            return Err(CoreError::Invalid(
                "A Forgejo body of about 64 KiB cannot be written: the read may have cut it. Edit it in Forgejo."
                    .into(),
            ));
        }
        if let Some(labels) = edit.labels {
            // The read cuts a longer stored name to 200 characters and the picker seeds its selection from those
            // names, so writing a name at that length could replace the real label with the cut form.
            if labels
                .iter()
                .any(|label| label.chars().count() == MAX_LABEL)
            {
                return Err(CoreError::Invalid(
                    "A Forgejo label of 200 characters cannot be written: the read may have cut it. Rename it in Forgejo."
                        .into(),
                ));
            }
        }
        // The person's id is Forgejo's login, so an assignee is checked before anything is read.
        let assignees = edit.assignees.map(assignee_logins).transpose()?;
        // A value shorter than the cap is no proof the read did not cut it: the person only ever saw what the read
        // returned, so whatever they send was derived from it, and replacing the field would drop what lies past the
        // cut. What Forgejo holds is read before anything is written, and a stored body or set past the cut refuses
        // the write whatever the values say or however much of them was edited.
        if edit.body.is_some() || edit.labels.is_some() || edit.assignees.is_some() {
            let stored = self.stored_clipped(&owner, &repo, key).await?;
            if (stored.body && edit.body.is_some())
                || (stored.labels && edit.labels.is_some())
                || (stored.assignees && edit.assignees.is_some())
            {
                return Err(CoreError::Invalid(CLIPPED_READ_REFUSAL.into()));
            }
        }
        // Labels are resolved by name against the repository's own: Forgejo writes them by id, so a name the
        // repository does not carry refuses the write rather than being dropped.
        let mut label_ids: Option<Vec<u64>> = None;
        if let Some(names) = edit.labels {
            label_ids = Some(self.label_ids(&owner, &repo, names).await?);
        }
        let mut payload = serde_json::Map::new();
        if let Some(title) = edit.title {
            payload.insert("title".into(), json!(title));
        }
        if let Some(body) = edit.body {
            payload.insert("body".into(), json!(body));
        }
        if let Some(assignees) = assignees {
            payload.insert("assignees".into(), json!(assignees));
        }
        // The edit may carry only a label set; then there is nothing for the issue's own PATCH to write.
        if !payload.is_empty() {
            self.patch_issue(&owner, &repo, key, &Value::Object(payload))
                .await?;
        }
        if let Some(labels) = label_ids {
            self.replace_labels(&owner, &repo, key, &labels).await?;
        }
        self.get(scope, key).await
    }

    /// Closes or reopens the issue and answers it as it is now stored. Forgejo keeps no close reason, so the reason a
    /// person chose is not stored and the answer's `IssueState.close_reason` says what it stored with `null`.
    async fn set_state(
        &self,
        scope: &str,
        key: &str,
        state: &str,
        _close_reason: Option<IssueCloseReason>,
    ) -> Result<IssueDetail> {
        let (owner, repo) = repository(scope)?;
        key_ok(key)?;
        let state = if closing(state)? { "closed" } else { "open" };
        self.patch_issue(&owner, &repo, key, &json!({ "state": state }))
            .await?;
        self.get(scope, key).await
    }

    /// The repository's labels and its assignable people, at most 200 of each (docs/issues.md, "Issue writes and list
    /// controls"). Forgejo addresses a person by login, so an assignee candidate's `id` is that login, which is what a
    /// write sends.
    async fn candidates(&self, scope: &str) -> Result<IssueCandidates> {
        let (owner, repo) = repository(scope)?;
        let mut truncated = false;
        let mut labels: Vec<IssueCandidateLabel> = Vec::new();
        let labels_path = format!("/api/v1/repos/{owner}/{repo}/labels");
        for page in 1..=CANDIDATE_PAGES {
            let got = self
                .fetch(&labels_path, &candidate_page(page), "repository")
                .await?;
            let value = parse_value(&got.body)?;
            let rows = value.as_array().ok_or_else(unreadable)?;
            for row in rows {
                let Some(name) = row
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                else {
                    continue;
                };
                if labels.len() >= MAX_CANDIDATES {
                    truncated = true;
                    break;
                }
                labels.push(IssueCandidateLabel {
                    name: clip(name, MAX_LABEL),
                    color: row
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|color| !color.is_empty())
                        .map(|color| clip(color, MAX_COLOR)),
                });
            }
            if rows.len() < CANDIDATE_PAGE {
                break;
            }
            if page == CANDIDATE_PAGES {
                truncated = true;
            }
        }
        let mut assignees: Vec<IssueAssigneeCandidate> = Vec::new();
        let assignees_path = format!("/api/v1/repos/{owner}/{repo}/assignees");
        for page in 1..=CANDIDATE_PAGES {
            let got = self
                .fetch(&assignees_path, &candidate_page(page), "repository")
                .await?;
            let value = parse_value(&got.body)?;
            let rows = value.as_array().ok_or_else(unreadable)?;
            for row in rows {
                let Some(login) = row
                    .get("login")
                    .and_then(Value::as_str)
                    .filter(|login| !login.is_empty())
                else {
                    continue;
                };
                // A login the write would refuse is not offered as a person: the same check runs on the way out.
                if login.len() > MAX_LOGIN || !segment_ok(login) {
                    continue;
                }
                if assignees.len() >= MAX_CANDIDATES {
                    truncated = true;
                    break;
                }
                assignees.push(IssueAssigneeCandidate {
                    login: login.to_owned(),
                    name: row
                        .get("full_name")
                        .and_then(Value::as_str)
                        .filter(|name| !name.is_empty())
                        .map(|name| clip(name, MAX_LOGIN)),
                    id: login.to_owned(),
                });
            }
            if rows.len() < CANDIDATE_PAGE {
                break;
            }
            if page == CANDIDATE_PAGES {
                truncated = true;
            }
        }
        Ok(IssueCandidates {
            labels,
            assignees,
            truncated,
        })
    }
}

#[cfg(test)]
mod tests;
