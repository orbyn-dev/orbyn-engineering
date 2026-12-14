//! Linear issues through its GraphQL API (docs/issues.md, "Linear as built"). One endpoint,
//! `https://api.linear.app/graphql`, with fixed query strings and GraphQL variables; nothing the person types is ever
//! spliced into the query. Reads are queries; every write is a fixed mutation string with values only in variables.
//! The token comes from the keychain, goes only in the
//! `Authorization` header of a request to that one host, and is never logged or put in an error. Everything the
//! tracker returns is untrusted text: it is cut to the limits below and is never parsed for instructions.
//!
//! UNVERIFIED against a live Linear. The query and field names, the filter comparators, the error codes in
//! `extensions.code`, the rate-limit headers and `teams(first: 20)` come from Linear's public GraphQL schema and
//! documentation; a workspace plan or GraphQL revision may differ.

mod client;
pub(in crate::issues::linear) mod edit;
mod parse;

pub(crate) use self::client::Linear;
use self::edit::states_from;
pub(in crate::issues) use self::parse::team_key;
#[cfg(test)]
pub(in crate::issues) use self::parse::validate_linear_host;

#[cfg(test)]
pub(in crate::issues::linear) use self::client::*;
#[cfg(not(test))]
use self::client::*;
#[cfg(test)]
pub(in crate::issues::linear) use self::edit::*;
#[cfg(test)]
pub(in crate::issues::linear) use self::parse::*;
#[cfg(not(test))]
use self::parse::*;
#[cfg(test)]
pub(in crate::issues::linear) use crate::error::{CoreError, Result};
#[cfg(not(test))]
use crate::error::{CoreError, Result};
use crate::issues::frame::cut;
#[cfg(not(test))]
use crate::issues::query::IssueQuery;
#[cfg(test)]
pub(in crate::issues::linear) use crate::issues::query::{AssigneeFilter, IssueQuery, StateFilter};
#[cfg(test)]
pub(in crate::issues::linear) use crate::issues::{
    IssueEdit, IssueSource, MAX_TEMPLATE_BODY_BYTES, MAX_TEMPLATES, NewIssue, ScopeList,
};
#[cfg(not(test))]
use crate::issues::{
    IssueEdit, IssueSource, MAX_TEMPLATE_BODY_BYTES, MAX_TEMPLATES, NewIssue, ScopeList,
};
use async_trait::async_trait;
#[cfg(test)]
pub(in crate::issues::linear) use orbyn_contracts::{
    IssueActivityKind, IssueStateCategory, TrackerKind,
};
use orbyn_contracts::{
    IssueCandidates, IssueCloseReason, IssueComment, IssueDetail, IssueReaction, IssueTemplate,
};
#[cfg(test)]
pub(in crate::issues::linear) use serde_json::Value;
#[cfg(not(test))]
use serde_json::Value;
use serde_json::json;

#[async_trait]
impl IssueSource for Linear {
    fn can_write(&self) -> bool {
        true
    }

    fn can_edit(&self) -> bool {
        true
    }

    /// The team's own issue templates: Linear's templates live on the team, and a form-shaped one renders only on
    /// Linear's site (this shape carries no form), so only body-shaped issue templates are answered.
    async fn templates(&self, scope: &str) -> Result<Vec<IssueTemplate>> {
        team_key(scope)?;
        let value = self
            .graph(TEAM_TEMPLATES_QUERY, json!({ "key": scope }), true)
            .await?;
        let Some(nodes) = value
            .pointer("/data/teams/nodes/0/templates/nodes")
            .and_then(Value::as_array)
        else {
            return Err(CoreError::TrackerUnavailable(
                "Linear has no team by that key.".into(),
            ));
        };
        if nodes.is_empty() {
            return Ok(Vec::new());
        }
        // A failed label read is the tracker's failure, not an empty label set: a template answered without its labels
        // would create issues the person did not mean.
        let labels = self.label_names(scope).await?;
        let mut templates = Vec::new();
        for row in nodes.iter().take(MAX_TEMPLATES) {
            if row.get("type").and_then(Value::as_str) != Some("issue")
                || row.get("hasFormFields").and_then(Value::as_bool) == Some(true)
            {
                continue;
            }
            let Some(id) = row
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
            else {
                continue;
            };
            let name = clip(&text(row, "name"), MAX_TITLE);
            if name.is_empty() {
                continue;
            }
            let content = text(row, "content");
            let fallback = row
                .pointer("/templateData/description")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let body = if content.is_empty() {
                fallback.to_owned()
            } else {
                content
            };
            let label_ids: Vec<&str> = row
                .pointer("/templateData/labelIds")
                .and_then(Value::as_array)
                .map(|ids| ids.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let labels = label_ids
                .into_iter()
                .filter_map(|id| {
                    labels
                        .iter()
                        .find(|(seen, _)| seen == id)
                        .map(|(_, name)| clip(name, MAX_LABEL))
                })
                .take(MAX_LABELS)
                .collect();
            templates.push(IssueTemplate {
                id: id.to_owned(),
                name,
                description: Some(clip(&text(row, "description"), MAX_LABEL))
                    .filter(|description| !description.is_empty()),
                body: cut(&body, MAX_TEMPLATE_BODY_BYTES).to_owned(),
                labels,
            });
        }
        Ok(templates)
    }

    async fn create(&self, scope: &str, new: &NewIssue<'_>) -> Result<IssueDetail> {
        team_key(scope)?;
        if new.assignees.len() > 1 {
            return Err(CoreError::Invalid(
                "A Linear issue has one assignee at most.".into(),
            ));
        }
        let team_id = self.team_id(scope).await?;
        let labels = self.label_ids(scope, new.labels).await?;
        let mut input = json!({
            "teamId": team_id,
            "title": new.title,
            "description": new.body,
            "labelIds": labels,
        });
        if let Some(assignee) = new.assignees.first() {
            input["assigneeId"] = json!(assignee);
        }
        let value = self
            .graph_write(ISSUE_CREATE_MUTATION, json!({ "input": input }))
            .await
            .map_err(|error| super::possibly_created("Linear", error))?;
        if value
            .pointer("/data/issueCreate/success")
            .and_then(Value::as_bool)
            != Some(true)
        {
            return Err(CoreError::TrackerUnavailable(
                "Linear did not create the issue.".into(),
            ));
        }
        let issue = value
            .pointer("/data/issueCreate/issue")
            .filter(|issue| !issue.is_null())
            .ok_or_else(unreadable)?;
        let summary = summary(scope, issue, 0).ok_or_else(unreadable)?;
        let states = states_from(issue).ok();
        // A new issue has no comments: its own reply is the whole answer, so a successful create is never reported
        // as a failure by a second read.
        Ok(IssueDetail {
            summary,
            body: cut(&text(issue, "description"), MAX_BODY_BYTES).to_owned(),
            comments: Vec::new(),
            linked_pull_requests: Vec::new(),
            linked_threads: Vec::new(),
            activity: Vec::new(),
            reactions: None,
            states,
        })
    }

    async fn comment(&self, scope: &str, key: &str, body: &str) -> Result<IssueComment> {
        let issue = self.issue_internal_id(scope, key).await?;
        let value = self
            .graph_write(
                COMMENT_CREATE_MUTATION,
                json!({ "input": { "issueId": issue, "body": body } }),
            )
            .await?;
        if value
            .pointer("/data/commentCreate/success")
            .and_then(Value::as_bool)
            != Some(true)
        {
            return Err(CoreError::TrackerUnavailable(
                "Linear did not write the comment.".into(),
            ));
        }
        let comment = value
            .pointer("/data/commentCreate/comment")
            .filter(|comment| !comment.is_null())
            .ok_or_else(unreadable)?;
        Ok(IssueComment {
            id: clip(&text(comment, "id"), MAX_ID),
            author: comment.get("user").and_then(actor),
            body: cut(&text(comment, "body"), MAX_BODY_BYTES).to_owned(),
            created_at: text(comment, "createdAt"),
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
        team_key(scope)?;
        let issue = self.issue_internal_id(scope, key).await?;
        if let Some(comment) = comment {
            self.comment_belongs(&issue, comment).await?;
        }
        let emoji = reaction_emoji(reaction);
        if on {
            let input = match comment {
                Some(comment) => json!({ "commentId": comment, "emoji": emoji }),
                None => json!({ "issueId": issue.clone(), "emoji": emoji }),
            };
            let value = self
                .graph_write(REACTION_CREATE_MUTATION, json!({ "input": input }))
                .await?;
            if value
                .pointer("/data/reactionCreate/success")
                .and_then(Value::as_bool)
                != Some(true)
            {
                return Err(CoreError::TrackerUnavailable(
                    "Linear did not add the reaction.".into(),
                ));
            }
        } else if let Some(id) = self.own_reaction(key, comment, emoji).await? {
            let value = self
                .graph_write(REACTION_DELETE_MUTATION, json!({ "id": id }))
                .await?;
            if value
                .pointer("/data/reactionDelete/success")
                .and_then(Value::as_bool)
                != Some(true)
            {
                return Err(CoreError::TrackerUnavailable(
                    "Linear did not take the reaction back.".into(),
                ));
            }
        }
        // Refresh by the resolved internal id, not the key the caller sent: an issue that moved teams keeps its
        // old identifier resolvable for the write but its current identifier no longer names the requested scope.
        let mut detail = self.get(scope, &issue).await?;
        detail.reactions = self.issue_reactions(&issue).await;
        Ok(detail)
    }

    async fn list(&self, scope: &str, query: &IssueQuery) -> Result<ScopeList> {
        team_key(scope)?;
        check_filters(query)?;
        let after = after_of(scope, query)?;
        let got = self
            .fetch(&list_body(scope, query, after.as_deref()))
            .await?;
        let value = Self::answer(&got, false)?;
        let issues = value.pointer("/data/issues").ok_or_else(unreadable)?;
        let rows = issues
            .get("nodes")
            .and_then(Value::as_array)
            .ok_or_else(unreadable)?;
        let page_info = issues.get("pageInfo").ok_or_else(unreadable)?;
        let has_next = page_info
            .get("hasNextPage")
            .and_then(Value::as_bool)
            .ok_or_else(unreadable)?;
        let next = if has_next {
            let end = page_info
                .get("endCursor")
                .and_then(Value::as_str)
                .filter(|end| !end.is_empty() && !end.chars().any(char::is_control))
                .ok_or_else(unreadable)?;
            cursor_for(scope, query, end)
        } else {
            None
        };
        Ok(ScopeList {
            issues: rows
                .iter()
                .filter_map(|row| summary(scope, row, 0))
                // A row from another team is not part of this connection's scope.
                .filter(|issue| {
                    issue
                        .key
                        .split_once('-')
                        .is_some_and(|(team, _)| team == scope)
                })
                .collect(),
            counts: None,
            next,
        })
    }

    async fn get(&self, scope: &str, key: &str) -> Result<IssueDetail> {
        team_key(scope)?;
        issue_key(key)?;
        if identifier_ok(key) && !key.split_once('-').is_some_and(|(team, _)| team == scope) {
            return Err(CoreError::NotFound("issue".into()));
        }
        let got = self.fetch(&detail_body(key)).await?;
        let value = Self::answer(&got, true)?;
        let node = value.pointer("/data/issue").ok_or_else(unreadable)?;
        if node.is_null() {
            return Err(CoreError::NotFound("issue".into()));
        }
        let rows = node
            .pointer("/comments/nodes")
            .and_then(Value::as_array)
            .ok_or_else(unreadable)?;
        let comments = comments_from(rows);
        let comment_count = u32::try_from(comments.len()).unwrap_or(u32::MAX);
        let summary = summary(scope, node, comment_count).ok_or_else(unreadable)?;
        // A UUID names no team before the read, so its identifier is checked after the read.
        if !summary
            .key
            .split_once('-')
            .is_some_and(|(team, _)| team == scope)
        {
            return Err(CoreError::NotFound("issue".into()));
        }
        let states = states_from(node).ok();
        let activity = self.issue_activity(&summary.key).await;
        Ok(IssueDetail {
            summary,
            body: cut(&text(node, "description"), MAX_BODY_BYTES).to_owned(),
            comments,
            linked_pull_requests: Vec::new(),
            linked_threads: Vec::new(),
            activity,
            reactions: None,
            states,
        })
    }

    /// Writes the present fields in one `issueUpdate` and answers the issue as a detail read has it, so the reply
    /// carries the comments and the states a read does (docs/issues.md, "Issue writes and list controls").
    async fn update(&self, scope: &str, key: &str, edit: &IssueEdit<'_>) -> Result<IssueDetail> {
        Linear::update(self, scope, key, edit).await
    }

    /// Moves the issue to one of its team's workflow states and answers it as it is now stored.
    async fn set_state(
        &self,
        scope: &str,
        key: &str,
        state: &str,
        close_reason: Option<IssueCloseReason>,
    ) -> Result<IssueDetail> {
        Linear::set_state(self, scope, key, state, close_reason).await
    }

    /// The team's labels and its members, at most 200 of each (docs/issues.md, "Issue writes and list controls").
    async fn candidates(&self, scope: &str) -> Result<IssueCandidates> {
        Linear::candidates(self, scope).await
    }

    /// The team keys the saved key can see, used by a connection that stores no scope. At most 20 are kept.
    async fn scopes(&self) -> Result<Vec<String>> {
        let got = self.fetch(&json!({ "query": TEAMS_QUERY })).await?;
        let value = Self::answer(&got, false)?;
        let rows = value
            .pointer("/data/teams/nodes")
            .and_then(Value::as_array)
            .ok_or_else(unreadable)?;
        let mut scopes = Vec::new();
        for row in rows {
            if scopes.len() == MAX_TEAMS {
                break;
            }
            let Some(key) = row.get("key").and_then(Value::as_str) else {
                continue;
            };
            if team_key_ok(key) && !scopes.iter().any(|scope| scope == key) {
                scopes.push(key.to_owned());
            }
        }
        Ok(scopes)
    }
}

#[cfg(test)]
mod tests;
