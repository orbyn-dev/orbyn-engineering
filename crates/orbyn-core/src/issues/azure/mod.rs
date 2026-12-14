//! Azure DevOps work items through the REST API (docs/issues.md, "Azure DevOps as built"). The PAT comes from
//! the keychain, goes only in the `Authorization: Basic base64(":" + PAT)` header of a request to the
//! connection's own https host, and is never logged or put in an error. Listing needs one WIQL POST, which only
//! reads: its body is fixed text plus validated filter values, with single quotes doubled and every value
//! length-capped, so no value can change the query's structure. Everything the tracker returns is untrusted text:
//! it is cut to the limits below, HTML is reduced to plain text, it is never parsed for instructions, and an
//! error is always the service's own sentence, never the tracker's reply.
//!
//! UNVERIFIED against a live Azure DevOps. The WIQL grammar, `$top`, the batch form of `/workitems?ids=` with its
//! `fields` list, the work item fields (`System.State` values, `System.CreatedDate`, `System.ChangedDate`,
//! `_links.html.href`), the identity fields (`uniqueName`, `displayName`), `System.Tags` as a semicolon-separated
//! string, the `Microsoft.VSTS.Common.ClosedDate` field and the preview comments shape (`text` as plain text,
//! `createdBy`, `createdDate`, `id` or `commentId`, `$top=50` and `order=asc`, and whether that endpoint pages)
//! are from the REST API as understood; a service version, a process template or a proxy may differ.

mod client;
mod edit;
mod parse;
mod remote;

pub(crate) use self::client::Azure;
pub(in crate::issues) use self::remote::{
    azure_scope_of_remote, check_connect_host, check_connect_scope,
};

#[cfg(test)]
pub(in crate::issues::azure) use self::client::*;
#[cfg(not(test))]
use self::client::*;
#[cfg(test)]
pub(in crate::issues::azure) use self::edit::state_category;
use self::edit::{html_body, state_of};
#[cfg(test)]
pub(in crate::issues::azure) use self::parse::*;
#[cfg(not(test))]
use self::parse::*;
#[cfg(test)]
pub(in crate::issues::azure) use self::remote::*;
#[cfg(not(test))]
use self::remote::*;
#[cfg(test)]
pub(in crate::issues::azure) use crate::error::{CoreError, Result};
#[cfg(not(test))]
use crate::error::{CoreError, Result};
use crate::issues::frame::cut;
#[cfg(not(test))]
use crate::issues::query::IssueQuery;
#[cfg(test)]
pub(in crate::issues::azure) use crate::issues::query::{AssigneeFilter, IssueQuery, StateFilter};
#[cfg(test)]
pub(in crate::issues::azure) use crate::issues::{IssueEdit, IssueSource, NewIssue, ScopeList};
#[cfg(not(test))]
use crate::issues::{IssueEdit, IssueSource, NewIssue, ScopeList};
use async_trait::async_trait;
#[cfg(test)]
pub(in crate::issues::azure) use base64::Engine as _;
#[cfg(test)]
pub(in crate::issues::azure) use orbyn_contracts::{IssueActivityKind, TrackerKind};
use orbyn_contracts::{
    IssueCandidates, IssueCloseReason, IssueComment, IssueDetail, IssueReaction, IssueStateCategory,
};
use reqwest::Method;
#[cfg(test)]
pub(in crate::issues::azure) use serde_json::Value;
#[cfg(not(test))]
use serde_json::Value;
use serde_json::json;
#[cfg(test)]
pub(in crate::issues::azure) use zeroize::Zeroizing;

#[async_trait]
impl IssueSource for Azure {
    fn can_write(&self) -> bool {
        true
    }

    fn can_edit(&self) -> bool {
        true
    }

    async fn update(&self, scope: &str, key: &str, edit: &IssueEdit<'_>) -> Result<IssueDetail> {
        self.update_work_item(scope, key, edit).await
    }

    async fn set_state(
        &self,
        scope: &str,
        key: &str,
        state: &str,
        close_reason: Option<IssueCloseReason>,
    ) -> Result<IssueDetail> {
        self.set_work_item_state(scope, key, state, close_reason)
            .await
    }

    async fn candidates(&self, scope: &str) -> Result<IssueCandidates> {
        self.work_item_candidates(scope).await
    }

    async fn create(&self, scope: &str, new: &NewIssue<'_>) -> Result<IssueDetail> {
        let (org, project) = scope_parts(scope)?;
        let base = self.project_base(&org, &project)?;
        if new.assignees.len() > 1 {
            return Err(CoreError::Invalid(
                "Azure DevOps assigns one person to a work item.".into(),
            ));
        }
        let mut fields = vec![json!({
            "op": "add",
            "path": "/fields/System.Title",
            "value": new.title,
        })];
        if !new.body.is_empty() {
            fields.push(json!({
                "op": "add",
                "path": "/fields/System.Description",
                "value": html_body(new.body),
            }));
        }
        if !new.labels.is_empty() {
            if new.labels.iter().any(|label| label.contains(';')) {
                return Err(CoreError::Invalid(
                    "Azure DevOps cannot use a label with a semicolon in it.".into(),
                ));
            }
            fields.push(json!({
                "op": "add",
                "path": "/fields/System.Tags",
                "value": new.labels.join("; "),
            }));
        }
        if let Some(assignee) = new.assignees.first() {
            fields.push(json!({
                "op": "add",
                "path": "/fields/System.AssignedTo",
                "value": assignee,
            }));
        }
        let kind = self.work_item_type(&base).await?;
        let got = self
            .send(
                Method::POST,
                // Azure DevOps 7.1 addresses a create by the literal `$` and the type: `/workitems/$Task`.
                &format!("{base}/_apis/wit/workitems/${}", encode_segment(&kind)),
                &[("api-version", "7.1".to_owned())],
                Some(Value::Array(fields).to_string()),
                "application/json-patch+json",
                "project",
            )
            .await
            .map_err(|error| super::possibly_created("Azure DevOps", error))?;
        let value = parse(&got.body)?;
        let mut summary = summary(&self.host, &base, scope, &value)?;
        let fields = value.get("fields").ok_or_else(unreadable)?;
        // The states the new work item's type offers, read after the create. A failed states read leaves them
        // absent rather than reporting a create the tracker already stored as a failure.
        let states = self
            .states_for_item(&base, fields, &mut summary, Some(kind.as_str()))
            .await;
        // A new work item has no comments: its own reply is the whole answer, so a successful create is never
        // reported as a failure by a second read.
        Ok(IssueDetail {
            summary,
            body: cut(
                &html_to_text(
                    fields
                        .get("System.Description")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                ),
                MAX_BODY_BYTES,
            )
            .to_owned(),
            comments: Vec::new(),
            linked_pull_requests: Vec::new(),
            linked_threads: Vec::new(),
            activity: Vec::new(),
            reactions: None,
            states,
        })
    }

    async fn comment(&self, scope: &str, key: &str, body: &str) -> Result<IssueComment> {
        let (org, project) = scope_parts(scope)?;
        key_ok(key)?;
        let base = self.project_base(&org, &project)?;
        let got = self
            .send(
                Method::POST,
                &format!("{base}/_apis/wit/workItems/{key}/comments"),
                &[
                    ("format", "markdown".to_owned()),
                    ("api-version", "7.1-preview.4".to_owned()),
                ],
                Some(json!({ "text": body }).to_string()),
                "application/json",
                "work item",
            )
            .await?;
        stored_comment(&parse(&got.body)?)
    }

    async fn react(
        &self,
        scope: &str,
        key: &str,
        comment: Option<&str>,
        reaction: IssueReaction,
        on: bool,
    ) -> Result<IssueDetail> {
        let (org, project) = scope_parts(scope)?;
        key_ok(key)?;
        let base = self.project_base(&org, &project)?;
        // A work item itself takes no reaction: Azure DevOps reacts on its comments only.
        let Some(comment) = comment else {
            return Err(CoreError::Invalid(
                "Azure DevOps reactions go on comments only.".into(),
            ));
        };
        comment_id_ok(comment)?;
        let Some(kind) = reaction_type(reaction) else {
            return Err(CoreError::Invalid(format!(
                "Azure DevOps has no such reaction. It has: {REACTION_SET}."
            )));
        };
        // Azure DevOps 7.1-preview.1 nests the reaction under the work item's own comment, not a flat resource.
        let path = format!("{base}/_apis/wit/workItems/{key}/comments/{comment}/reactions/{kind}");
        let method = if on { Method::PUT } else { Method::DELETE };
        match self
            .send(
                method,
                &path,
                &[("api-version", "7.1-preview.1".to_owned())],
                None,
                "application/json",
                "work item",
            )
            .await
        {
            Ok(_) => {}
            // There is no reaction of that kind left to take back: a removal is idempotent at the answer.
            Err(CoreError::NotFound(_)) if !on => {}
            Err(error) => return Err(error),
        }
        let mut detail = self.get(scope, key).await?;
        // Azure DevOps reports reactions on comments, not on the work item, so the issue carries none.
        detail.reactions = None;
        Ok(detail)
    }

    async fn list(&self, scope: &str, query: &IssueQuery) -> Result<ScopeList> {
        let (org, project) = scope_parts(scope)?;
        let base = self.project_base(&org, &project)?;
        let offset = offset_of(scope, query)?;
        let per_page = query.limit.clamp(1, PAGE_LIMIT);
        let top = offset + per_page as u32;
        let query_text = wiql(query)?;
        let ids = self.ids(&base, &query_text, top).await?;
        let ids = &ids[..ids.len().min(top as usize)];
        let page: Vec<u64> = ids
            .iter()
            .skip(offset as usize)
            .take(per_page)
            .copied()
            .collect();
        let items = self.fetch_items(&base, &page).await?;
        let mut issues = Vec::with_capacity(items.len());
        for item in &items {
            issues.push(summary(&self.host, &base, scope, item)?);
        }
        let full = page.len() == per_page;
        let next = (full && offset + per_page as u32 <= MAX_OFFSET)
            .then(|| cursor_for(scope, query, offset + per_page as u32));
        Ok(ScopeList {
            issues,
            counts: None,
            next,
        })
    }

    async fn get(&self, scope: &str, key: &str) -> Result<IssueDetail> {
        let (org, project) = scope_parts(scope)?;
        key_ok(key)?;
        let base = self.project_base(&org, &project)?;
        let fetched = self
            .fetch(
                Method::GET,
                &format!("{base}/_apis/wit/workitems/{key}"),
                &[("api-version", "7.1".to_owned())],
                None,
                "work item",
            )
            .await?;
        let value = parse(&fetched.body)?;
        // Linked pull requests are Planned, so relations are not expanded. A 404 on the preview comments read
        // means the endpoint is not there, not that the work item is missing: the comments are empty.
        let comments = match self
            .fetch(
                Method::GET,
                &format!("{base}/_apis/wit/workItems/{key}/comments"),
                &[
                    ("$top", "50".to_owned()),
                    ("order", "asc".to_owned()),
                    ("api-version", "7.1-preview.4".to_owned()),
                ],
                None,
                "work item",
            )
            .await
        {
            Ok(fetched) => comments_from(&parse(&fetched.body)?)?,
            Err(CoreError::NotFound(_)) => Vec::new(),
            Err(error) => return Err(error),
        };
        let mut summary = summary(&self.host, &base, scope, &value)?;
        summary.comment_count = u32::try_from(comments.len()).unwrap_or(u32::MAX);
        let fields = value.get("fields").ok_or_else(unreadable)?;
        // The states the work item's type offers, in the type's order. A failed states read leaves the detail
        // without them rather than failing an issue the main read answered.
        let states = self
            .states_for_item(&base, fields, &mut summary, None)
            .await;
        // The state changes come from the revisions, best effort: a history Azure DevOps will not answer, or one
        // longer than the pages read, leaves the work item shown with no event known (docs/issues.md).
        let activity = match self.revisions(&base, key).await {
            Some(revisions) => activity(&revisions, |name| {
                states
                    .as_ref()
                    .and_then(|states| states.iter().find(|state| state.name == name.trim()))
                    .map_or_else(|| state_of(name).category, |state| state.category)
                    == IssueStateCategory::Closed
            }),
            None => Vec::new(),
        };
        Ok(IssueDetail {
            summary,
            body: cut(
                &html_to_text(
                    fields
                        .get("System.Description")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                ),
                MAX_BODY_BYTES,
            )
            .to_owned(),
            comments,
            linked_pull_requests: Vec::new(),
            linked_threads: Vec::new(),
            activity,
            reactions: None,
            states,
        })
    }
}

#[cfg(test)]
mod tests;
