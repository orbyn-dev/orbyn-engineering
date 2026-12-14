//! GitLab issues through the REST API (docs/issues.md, "GitLab"). The token comes from the keychain, goes only
//! in the `PRIVATE-TOKEN` header of a request to the connection's own https host, and is never logged or put in
//! an error. Everything the tracker returns is untrusted text: it is cut to the limits below, never parsed for
//! instructions, and an error is always the service's own sentence, never the tracker's reply.

mod client;
mod parse;

pub(crate) use self::client::GitLab;
pub(crate) use self::parse::gitlab_path_of_remote;

#[cfg(test)]
pub(in crate::issues::gitlab) use self::client::*;
#[cfg(not(test))]
use self::client::*;
#[cfg(test)]
pub(in crate::issues::gitlab) use self::parse::*;
#[cfg(not(test))]
use self::parse::*;
#[cfg(test)]
pub(in crate::issues::gitlab) use crate::error::{CoreError, Result};
#[cfg(not(test))]
use crate::error::{CoreError, Result};
use crate::issues::frame::cut;
#[cfg(test)]
pub(in crate::issues::gitlab) use crate::issues::query::{
    AssigneeFilter, IssueQuery, IssueSort, MAX_LIMIT, StateFilter,
};
#[cfg(not(test))]
use crate::issues::query::{AssigneeFilter, IssueQuery, IssueSort, MAX_LIMIT, StateFilter};
use crate::issues::shared::validate::MAX_LABEL_CHARS;
#[cfg(test)]
pub(in crate::issues::gitlab) use crate::issues::{
    IssueEdit, IssueSource, MAX_TEMPLATES, NewIssue, ScopeList,
};
#[cfg(not(test))]
use crate::issues::{IssueEdit, IssueSource, MAX_TEMPLATES, NewIssue, ScopeList};
use async_trait::async_trait;
#[cfg(test)]
pub(in crate::issues::gitlab) use orbyn_contracts::{
    IssueActivityKind, IssueCounts, IssueStateCategory, TrackerKind,
};
use orbyn_contracts::{
    IssueAssigneeCandidate, IssueCandidateLabel, IssueCandidates, IssueCloseReason, IssueComment,
    IssueDetail, IssueReaction, IssueSummary, IssueTemplate,
};
use reqwest::Method;
#[cfg(test)]
pub(in crate::issues::gitlab) use serde_json::Value;
#[cfg(not(test))]
use serde_json::Value;
use serde_json::json;
#[cfg(test)]
pub(in crate::issues::gitlab) use zeroize::Zeroizing;

const MAX_NOTE_PAGES: u32 = 5;
pub(super) const MAX_AWARD_PAGES: u32 = 5;
const MAX_CANDIDATES: usize = 200;
const CANDIDATE_PAGES: u32 = 2;

#[async_trait]
impl IssueSource for GitLab {
    fn can_write(&self) -> bool {
        true
    }

    fn can_edit(&self) -> bool {
        true
    }

    async fn create(&self, scope: &str, new: &NewIssue<'_>) -> Result<IssueDetail> {
        let project = project_segment(scope)?;
        // GitLab takes labels as one comma-separated value, so a name with a comma in it would silently become two.
        if new.labels.iter().any(|label| label.contains(',')) {
            return Err(CoreError::Invalid(
                "A GitLab label cannot contain a comma.".into(),
            ));
        }
        let payload = json!({
            "title": new.title,
            "description": new.body,
            "labels": new.labels.join(","),
            "assignee_ids": assignee_ids(new.assignees)?,
        });
        let path = format!("/api/v4/projects/{project}/issues");
        let got = self
            .send(Method::POST, &path, &[], Some(&payload), "project")
            .await
            .map_err(|error| super::possibly_created("GitLab", error))?;
        let value = parse_json(&got.body)?;
        let summary = summary(&self.host, scope, &value).ok_or_else(unreadable)?;
        // A new issue has no comments: its own reply is the whole answer, so a successful create is never reported
        // as a failure by a second read.
        Ok(IssueDetail {
            summary,
            body: cut(&text(&value, "description"), MAX_BODY_BYTES).to_owned(),
            comments: Vec::new(),
            linked_pull_requests: Vec::new(),
            linked_threads: Vec::new(),
            activity: Vec::new(),
            reactions: None,
            states: Some(gitlab_states()),
        })
    }

    async fn comment(&self, scope: &str, key: &str, body: &str) -> Result<IssueComment> {
        let project = project_segment(scope)?;
        key_ok(key)?;
        let path = format!("/api/v4/projects/{project}/issues/{key}/notes");
        let got = self
            .send(
                Method::POST,
                &path,
                &[],
                Some(&json!({ "body": body })),
                "issue",
            )
            .await?;
        let value = parse_json(&got.body)?;
        Ok(IssueComment {
            id: value
                .get("id")
                .and_then(Value::as_u64)
                .map(|id| id.to_string())
                .ok_or_else(unreadable)?,
            author: value.get("author").and_then(actor),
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
        let project = project_segment(scope)?;
        key_ok(key)?;
        if let Some(comment) = comment {
            note_id_ok(comment)?;
        }
        let award = award_name(reaction);
        let subject = match comment {
            Some(comment) => {
                format!("/api/v4/projects/{project}/issues/{key}/notes/{comment}/award_emoji")
            }
            None => format!("/api/v4/projects/{project}/issues/{key}/award_emoji"),
        };
        // GitLab deletes an award by its id and takes no name there: the reader's own award is looked up first, so
        // both directions answer the same way when the reaction is already (or no longer) there.
        let login = self.signed_in_login().await?;
        let own = self.own_award(&subject, award, &login).await?;
        match (on, own) {
            (true, None) => {
                self.send(
                    Method::POST,
                    &subject,
                    &[("name", award.to_owned())],
                    None,
                    "issue",
                )
                .await?;
            }
            (false, Some(id)) => {
                self.send(
                    Method::DELETE,
                    &format!("{subject}/{id}"),
                    &[],
                    None,
                    "issue",
                )
                .await?;
            }
            // Already there, or nothing to take back: nothing is written and the answer is the issue.
            (_, _) => {}
        }
        let mut detail = self.get(scope, key).await?;
        detail.reactions = self.issue_reactions(&project, key).await;
        Ok(detail)
    }

    /// Writes the present fields in one `PUT` and answers the issue as a detail read has it, so the reply carries the
    /// comments and the states a read does (docs/issues.md, "Issue writes and list controls"). GitLab takes `labels`
    /// as one comma-separated value and `assignees` by numeric user id.
    async fn update(&self, scope: &str, key: &str, edit: &IssueEdit<'_>) -> Result<IssueDetail> {
        let project = project_segment(scope)?;
        key_ok(key)?;
        // A write replaces a whole set, and every one of those sets is cut by the read: the description at 64 KiB, the
        // labels at 100 and the assignees at 50. The checks that need no request run first, so a write refused on the
        // text alone is refused before anything is read.
        if let Some(body) = edit.body
            && body.len() + 4 > MAX_BODY_BYTES
        {
            // A body this close to the cap may be the cut form: writing it back would drop what GitLab holds past the
            // cut, which cannot be recovered from here. Refused loudly; the description can be edited in GitLab.
            return Err(CoreError::Invalid(
                "A GitLab description of about 64 KiB cannot be written: the read may have cut it. Edit it in GitLab."
                    .into(),
            ));
        }
        if let Some(labels) = edit.labels {
            // GitLab takes labels as one comma-separated value, so a name with a comma would silently become two.
            if labels.iter().any(|label| label.contains(',')) {
                return Err(CoreError::Invalid(
                    "A GitLab label cannot contain a comma.".into(),
                ));
            }
            // The read cuts a longer stored name to 200 characters and the picker seeds its selection from those
            // names, so writing a name at that length could replace the real label with the cut form.
            if labels
                .iter()
                .any(|label| label.chars().count() == MAX_LABEL)
            {
                return Err(CoreError::Invalid(
                    "A GitLab label of 200 characters cannot be written: the read may have cut it. Rename it in GitLab."
                        .into(),
                ));
            }
        }
        let assignees = edit.assignees.map(assignee_ids).transpose()?;
        // A set shorter than the cap is no proof the read did not cut it: the person only ever saw what the read
        // returned, so whatever they send was derived from it, and replacing the set would drop the entries past the
        // cut. What GitLab holds is read before anything is written, and a stored set past the cut refuses the write
        // whatever the values say or however much of them was edited.
        if edit.body.is_some() || edit.labels.is_some() || edit.assignees.is_some() {
            let stored = self.stored_clipped(&project, key).await?;
            if stored.description && edit.body.is_some() {
                return Err(CoreError::Invalid(
                    "This GitLab description is longer than one read, so Orbyn only has its first 64 KiB: writing it back would drop the rest. Edit it in GitLab."
                        .into(),
                ));
            }
            if stored.labels && edit.labels.is_some() {
                return Err(CoreError::Invalid(
                    "This GitLab issue has more labels than one read, so Orbyn only has the first 100: writing the set back would drop the rest. Change them in GitLab."
                        .into(),
                ));
            }
            if stored.assignees && edit.assignees.is_some() {
                return Err(CoreError::Invalid(
                    "This GitLab issue has more assignees than one read, so Orbyn only has the first 50: writing the set back would drop the rest. Change them in GitLab."
                        .into(),
                ));
            }
        }
        let mut payload = serde_json::Map::new();
        if let Some(title) = edit.title {
            payload.insert("title".into(), json!(title));
        }
        if let Some(body) = edit.body {
            payload.insert("description".into(), json!(body));
        }
        if let Some(labels) = edit.labels {
            payload.insert("labels".into(), json!(labels.join(",")));
        }
        if let Some(assignees) = assignees {
            payload.insert("assignee_ids".into(), json!(assignees));
        }
        self.put_issue(&project, key, &Value::Object(payload))
            .await?;
        self.get(scope, key).await
    }

    /// Closes or reopens the issue and answers it as it is now stored. GitLab keeps no close reason, so the reason
    /// a person chose is not stored and the answer's `IssueState.close_reason` says what it stored with `null`.
    async fn set_state(
        &self,
        scope: &str,
        key: &str,
        state: &str,
        _close_reason: Option<IssueCloseReason>,
    ) -> Result<IssueDetail> {
        let project = project_segment(scope)?;
        key_ok(key)?;
        let event = if closing(state)? { "close" } else { "reopen" };
        self.put_issue(&project, key, &json!({ "state_event": event }))
            .await?;
        self.get(scope, key).await
    }

    /// The project's labels and its members, inherited ones included, at most 200 of each (docs/issues.md, "Issue
    /// writes and list controls"). GitLab addresses a person by numeric user id, so an assignee candidate's `id` is
    /// that id, which is what a write sends.
    async fn candidates(&self, scope: &str) -> Result<IssueCandidates> {
        let project = project_segment(scope)?;
        let mut truncated = false;
        let mut labels: Vec<IssueCandidateLabel> = Vec::new();
        let labels_path = format!("/api/v4/projects/{project}/labels");
        for page in 1..=CANDIDATE_PAGES {
            let got = self
                .fetch(&labels_path, &candidate_page(page), "project")
                .await?;
            let value = parse_json(&got.body)?;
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
                // A label Orbyn cannot write in full is not offered as a shorter, different one: GitLab allows
                // names up to 255 characters and a write carries 200 at most, while the read cuts at 200, so the
                // name shown could be a cut form and a name of exactly that length is one `update` refuses. Such
                // labels are left out, and the answer says the list is partial.
                if name.chars().count() >= MAX_LABEL_CHARS {
                    truncated = true;
                    continue;
                }
                labels.push(IssueCandidateLabel {
                    name: name.to_owned(),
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
        let members_path = format!("/api/v4/projects/{project}/members/all");
        for page in 1..=CANDIDATE_PAGES {
            let got = self
                .fetch(&members_path, &candidate_page(page), "project")
                .await?;
            let value = parse_json(&got.body)?;
            let rows = value.as_array().ok_or_else(unreadable)?;
            for row in rows {
                let Some(login) = row
                    .get("username")
                    .and_then(Value::as_str)
                    .filter(|login| !login.is_empty())
                else {
                    continue;
                };
                let Some(id) = row.get("id").and_then(Value::as_u64) else {
                    continue;
                };
                if assignees.len() >= MAX_CANDIDATES {
                    truncated = true;
                    break;
                }
                assignees.push(IssueAssigneeCandidate {
                    login: clip(login, MAX_LOGIN),
                    name: row
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|name| !name.is_empty())
                        .map(|name| clip(name, MAX_LOGIN)),
                    id: id.to_string(),
                });
            }
            if rows.len() < CANDIDATE_PAGE {
                break;
            }
            if page == CANDIDATE_PAGES {
                truncated = true;
            }
        }
        // The picker keys an assignee by the login the read shows and sends the id it looks up by that login. Two members
        // whose kept login is the same word cannot be told apart by it, and the issue's own assignee read is that same
        // word, so offering either would let Apply reassign the issue to the wrong person. Neither is offered and the
        // answer says it is partial, as a label name the read would cut is left out rather than cut.
        let mut distinct: Vec<IssueAssigneeCandidate> = Vec::with_capacity(assignees.len());
        let mut shared: Vec<String> = Vec::new();
        for who in assignees {
            if shared.contains(&who.login) {
                continue;
            }
            if let Some(index) = distinct.iter().position(|kept| kept.login == who.login) {
                shared.push(distinct.remove(index).login);
                truncated = true;
                continue;
            }
            distinct.push(who);
        }
        Ok(IssueCandidates {
            labels,
            assignees: distinct,
            truncated,
        })
    }

    /// One template by its key: a single read of its body, for a create that names it, not the whole list.
    async fn template(&self, scope: &str, id: &str) -> Result<Option<IssueTemplate>> {
        let project = project_segment(scope)?;
        let Some(key) = template_segment(id) else {
            return Ok(None);
        };
        match self.template_body(&project, key, None).await {
            Ok(template) => Ok(Some(template)),
            Err(CoreError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    async fn templates(&self, scope: &str) -> Result<Vec<IssueTemplate>> {
        let project = project_segment(scope)?;
        // One page of 100 covers the 50 kept: GitLab pages this list at 20 by default, and a project with more
        // than that would silently answer only the first page.
        let listed = self
            .fetch(
                &format!("/api/v4/projects/{project}/templates/issues"),
                &[("per_page", "100".to_owned())],
                "project",
            )
            .await?;
        let value = parse_json(&listed.body)?;
        let entries = value.as_array().ok_or_else(unreadable)?;
        let mut templates = Vec::new();
        for entry in entries.iter().take(MAX_TEMPLATES) {
            let Some(key) = entry
                .get("key")
                .and_then(Value::as_str)
                .and_then(template_segment)
            else {
                continue;
            };
            let name = clip(
                entry
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .unwrap_or(&key),
                MAX_TITLE,
            );
            // A template whose body cannot be read is left out, not the whole list: the others still answer. A refused or
            // rate-limited token is the same for every one of them, so that fails the read.
            match self.template_body(&project, key, Some(name)).await {
                Ok(template) => templates.push(template),
                Err(CoreError::NotFound(_) | CoreError::TrackerUnavailable(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(templates)
    }

    async fn list(&self, scope: &str, query: &IssueQuery) -> Result<ScopeList> {
        let project = project_segment(scope)?;
        let page = page_of(scope, query)?;
        let per_page = query.limit.clamp(1, MAX_LIMIT);
        let mut params: Vec<(&str, String)> = vec![
            (
                "state",
                match query.state {
                    StateFilter::Open => "opened",
                    StateFilter::Closed => "closed",
                    StateFilter::All => "all",
                }
                .to_owned(),
            ),
            (
                "order_by",
                match query.sort {
                    IssueSort::Updated => "updated_at",
                    IssueSort::Created => "created_at",
                }
                .to_owned(),
            ),
            ("sort", "desc".to_owned()),
            ("per_page", per_page.to_string()),
            ("page", page.to_string()),
        ];
        if !query.labels.is_empty() {
            if query.labels.iter().any(|l| l.contains(',')) {
                return Err(CoreError::Invalid(
                    "A GitLab label filter cannot contain a comma.".into(),
                ));
            }
            params.push(("labels", query.labels.join(",")));
        }
        match &query.assignee {
            AssigneeFilter::Any => {}
            AssigneeFilter::Me => params.push(("scope", "assigned_to_me".to_owned())),
            AssigneeFilter::NoOne => params.push(("assignee_id", "None".to_owned())),
            AssigneeFilter::Login(login) => params.push(("assignee_username", login.clone())),
        }
        if !query.text.is_empty() {
            params.push(("search", query.text.clone()));
        }
        let path = format!("/api/v4/projects/{project}/issues");
        let (listed, counts) =
            tokio::join!(self.fetch(&path, &params, "project"), self.counts(&project));
        let listed = listed?;
        let value = parse_json(&listed.body)?;
        let rows = value.as_array().ok_or_else(unreadable)?;
        let issues: Vec<IssueSummary> = rows
            .iter()
            .filter_map(|v| summary(&self.host, scope, v))
            .collect();
        let advertised = listed
            .headers
            .get("x-next-page")
            .and_then(|v| v.to_str().ok())
            .map(str::trim);
        let next_page = match advertised {
            Some(text) => text.parse::<u32>().ok(),
            None => (rows.len() == per_page).then_some(page + 1),
        };
        Ok(ScopeList {
            issues,
            counts,
            next: next_page
                .filter(|n| (2..=MAX_PAGE).contains(n))
                .map(|n| cursor_for(scope, query, n)),
        })
    }

    async fn get(&self, scope: &str, key: &str) -> Result<IssueDetail> {
        let project = project_segment(scope)?;
        key_ok(key)?;
        let issue_path = format!("/api/v4/projects/{project}/issues/{key}");
        let issue = self.fetch(&issue_path, &[], "issue").await?;
        let value = parse_json(&issue.body)?;
        let summary = summary(&self.host, scope, &value)
            .ok_or_else(|| CoreError::NotFound("issue".into()))?;
        let mut comments = Vec::new();
        let mut page = 1u32;
        while page <= MAX_NOTE_PAGES {
            let notes = self
                .fetch(
                    &format!("{issue_path}/notes"),
                    &[
                        ("per_page", "100".to_owned()),
                        ("order_by", "created_at".to_owned()),
                        ("sort", "asc".to_owned()),
                        ("page", page.to_string()),
                    ],
                    "issue",
                )
                .await?;
            let parsed = parse_json(&notes.body)?;
            let rows = parsed.as_array().ok_or_else(unreadable)?;
            comments.extend(user_comments(rows, MAX_COMMENTS - comments.len()));
            if comments.len() >= MAX_COMMENTS {
                break;
            }
            let advertised = notes
                .headers
                .get("x-next-page")
                .and_then(|v| v.to_str().ok())
                .map(str::trim);
            let next = match advertised {
                Some(text) => text.parse::<u32>().ok(),
                None => (rows.len() >= 100).then_some(page + 1),
            };
            match next {
                Some(next) if next > page => page = next,
                _ => break,
            }
        }
        // The state changes come with the detail, best effort. GitLab lists them oldest first whatever `sort` says, so
        // the newest are on the last page: the first page names how many pages there are, the last one (and the one
        // before it, when the last is short) holds the newest 50. A timeline GitLab will not answer, or whose length it
        // does not state, leaves the issue shown with no event known (docs/issues.md).
        let activity = self.timeline(&issue_path).await;
        Ok(IssueDetail {
            summary,
            body: cut(&text(&value, "description"), MAX_BODY_BYTES).to_owned(),
            comments,
            linked_pull_requests: Vec::new(),
            linked_threads: Vec::new(),
            activity,
            reactions: None,
            states: Some(gitlab_states()),
        })
    }
}

#[cfg(test)]
mod tests;
