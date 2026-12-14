//! GitHub issues through the person's own `gh` (docs/issues.md). Orbyn never reads gh's token. The JSON
//! `gh` prints is the tracker's text and is read defensively: a field that is missing or the wrong type
//! becomes empty, never an error that hides the other issues.

mod parse;
mod payload;
mod write;

pub(in crate::issues::github) use self::parse::*;
pub(in crate::issues::github) use self::payload::*;
pub(in crate::issues::github) use self::write::*;
pub(in crate::issues::github) use crate::error::{CoreError, Result};
pub(in crate::issues::github) use crate::issues::query::IssueQuery;
#[cfg(test)]
pub(in crate::issues::github) use crate::issues::query::{AssigneeFilter, IssueSort, StateFilter};
use crate::issues::template::template_file;
pub(in crate::issues::github) use crate::issues::{
    DependencyFeed, IssueEdit, IssueSource, LabelFeed, MAX_TEMPLATES, NewIssue, ScopeList,
};
#[cfg(test)]
pub(in crate::issues::github) use crate::issues::{DependencyUpdate, LabelEvent};
#[cfg(test)]
pub(in crate::issues::github) use crate::source_control::forge::github_checks;
use crate::source_control::forge::{Forge, call, call_input};
use async_trait::async_trait;
#[cfg(test)]
pub(in crate::issues::github) use orbyn_contracts::{
    IssueActivity, IssueActivityKind, IssueActor, IssueLinkedPull, IssueReactionCount,
    IssueStateCategory, LinkedPullState,
};
pub(in crate::issues::github) use orbyn_contracts::{
    IssueAssigneeCandidate, IssueCandidateLabel, IssueCandidates, IssueCloseReason, IssueComment,
    IssueCounts, IssueDetail, IssueReaction, IssueTemplate,
};
use serde_json::Value;
use std::path::PathBuf;

/// Open Dependabot alerts per `gh api` page, and the cursor pages one read takes (1000 alerts).
const DEPENDENCY_PAGE_SIZE: usize = 100;
const DEPENDENCY_PAGES: u32 = 10;
const DETAIL_FIELDS: &str = "number,title,url,author,state,stateReason,createdAt,updatedAt,closedAt,assignees,labels,comments,body";
const ADD_REACTION_MUTATION: &str = "mutation OrbynAddReaction($subject:ID!,$content:ReactionContent!){addReaction(input:{subjectId:$subject,content:$content}){reaction{content}}}";
const REMOVE_REACTION_MUTATION: &str = "mutation OrbynRemoveReaction($subject:ID!,$content:ReactionContent!){removeReaction(input:{subjectId:$subject,content:$content}){reaction{content}}}";
const MAX_CANDIDATES: usize = 200;

pub(crate) struct GitHub {
    /// Where `gh` runs. With `--repo` it needs no repository, so any folder will do.
    pub(crate) cwd: PathBuf,
}

impl GitHub {
    async fn list_with_counts(
        &self,
        scope: &str,
        query: &IssueQuery,
        include_counts: bool,
    ) -> Result<ScopeList> {
        scope_ok(scope)?;
        if query.cursors.contains_key(&format!("github {scope}")) {
            // GitHub's answer has one page and issues no cursor, so any that arrives was not ours.
            return Err(CoreError::Invalid(
                "That page cursor was not issued for this repository.".into(),
            ));
        }
        let args = list_args(scope, query);
        let (listed, open, closed) = if include_counts {
            let list_fut = run(&self.cwd, &args);
            let count = |state: &str| {
                let args: Vec<String> = [
                    "api",
                    "-X",
                    "GET",
                    "search/issues",
                    "-f",
                    &format!("q=repo:{scope} is:issue is:{state}"),
                    "--jq",
                    ".total_count",
                ]
                .map(str::to_owned)
                .into();
                let cwd = self.cwd.clone();
                async move {
                    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                    let out = tokio::time::timeout(
                        std::time::Duration::from_secs(6),
                        call(Forge::GitHub, &cwd, &refs),
                    )
                    .await
                    .ok()?
                    .ok()?;
                    out.trim().parse::<u32>().ok()
                }
            };
            tokio::join!(list_fut, count("open"), count("closed"))
        } else {
            (run(&self.cwd, &args).await, None, None)
        };
        let listed = listed?;
        let issues = listed
            .as_array()
            .map(|a| a.iter().filter_map(|v| summary(scope, v)).collect())
            .unwrap_or_default();
        Ok(ScopeList {
            issues,
            counts: open
                .zip(closed)
                .map(|(open, closed)| IssueCounts { open, closed }),
            next: None,
        })
    }
}

#[async_trait]
impl IssueSource for GitHub {
    async fn list(&self, scope: &str, query: &IssueQuery) -> Result<ScopeList> {
        self.list_with_counts(scope, query, true).await
    }

    async fn list_without_counts(&self, scope: &str, query: &IssueQuery) -> Result<ScopeList> {
        self.list_with_counts(scope, query, false).await
    }

    async fn dependency_updates(&self, scope: &str) -> Result<DependencyFeed> {
        scope_ok(scope)?;
        // Every page of open alerts through the person's own gh. The alerts endpoint pages by cursor and rejects
        // `page`, so each answer is read with its headers (`-i`) and the `Link: rel="next"` cursor asks for the next
        // page. Any failure (no access, alerts disabled, signed out, gh missing) means the tracker cannot answer,
        // never a refusal, so no event is spent. A feed that still has a next page after DEPENDENCY_PAGES pages is
        // incomplete, and an incomplete feed cannot be a baseline: it answers "cannot" too.
        let mut updates = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..DEPENDENCY_PAGES {
            let mut args: Vec<String> = [
                "api",
                "-i",
                "-X",
                "GET",
                &format!("repos/{scope}/dependabot/alerts"),
                "-f",
                "state=open",
                "-f",
                &format!("per_page={DEPENDENCY_PAGE_SIZE}"),
            ]
            .map(str::to_owned)
            .into();
            if let Some(cursor) = &after {
                args.push("-f".to_owned());
                args.push(format!("after={cursor}"));
            }
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let Ok(out) = call(Forge::GitHub, &self.cwd, &refs).await else {
                return Ok(DependencyFeed::Cannot);
            };
            let Some((headers, body)) = split_response(&out) else {
                return Ok(DependencyFeed::Cannot);
            };
            let Ok(value) = serde_json::from_str::<Value>(body) else {
                return Ok(DependencyFeed::Cannot);
            };
            if !value.is_array() {
                return Ok(DependencyFeed::Cannot);
            }
            updates.extend(dependabot_updates(&value));
            match next_cursor(headers) {
                NextPage::None => return Ok(DependencyFeed::Updates(updates)),
                NextPage::After(cursor) => after = Some(cursor),
                NextPage::Unreadable => return Ok(DependencyFeed::Cannot),
            }
        }
        Ok(DependencyFeed::Cannot)
    }

    async fn label_events(&self, scope: &str, label: &str) -> Result<LabelFeed> {
        scope_ok(scope)?;
        // One page of the repository's issue events, newest first, through the person's own gh. Any failure (no
        // access, signed out, gh missing) means the tracker cannot answer, never a refusal, so no event is spent.
        let args: Vec<String> = [
            "api",
            "-X",
            "GET",
            &format!("repos/{scope}/issues/events"),
            "-f",
            "per_page=100",
        ]
        .map(str::to_owned)
        .into();
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let Ok(out) = call(Forge::GitHub, &self.cwd, &refs).await else {
            return Ok(LabelFeed::Cannot);
        };
        let Ok(value) = serde_json::from_str::<Value>(&out) else {
            return Ok(LabelFeed::Cannot);
        };
        if !value.is_array() {
            return Ok(LabelFeed::Cannot);
        }
        Ok(LabelFeed::Events(label_events_of(&value, label)))
    }

    fn can_write(&self) -> bool {
        true
    }

    fn can_edit(&self) -> bool {
        true
    }

    /// Writes the present fields in one PATCH and answers the issue as `gh` reads it back, so the reply carries the
    /// comments, the linked pull requests and the states a detail read does (docs/issues.md, "Issue writes and
    /// list controls"). GitHub takes `labels` and `assignees` as the whole new set.
    async fn update(&self, scope: &str, key: &str, edit: &IssueEdit<'_>) -> Result<IssueDetail> {
        scope_ok(scope)?;
        key_ok(key)?;
        let mut payload = serde_json::Map::new();
        if let Some(title) = edit.title {
            payload.insert("title".into(), serde_json::json!(title));
        }
        if let Some(body) = edit.body {
            payload.insert("body".into(), serde_json::json!(body));
        }
        if let Some(labels) = edit.labels {
            payload.insert("labels".into(), serde_json::json!(labels));
        }
        if let Some(assignees) = edit.assignees {
            payload.insert("assignees".into(), serde_json::json!(assignees));
        }
        patch_issue(&self.cwd, scope, key, &Value::Object(payload)).await?;
        self.get(scope, key).await
    }

    /// Closes or reopens the issue with the reason its state name carries, then answers it as it is now stored.
    async fn set_state(
        &self,
        scope: &str,
        key: &str,
        state: &str,
        close_reason: Option<IssueCloseReason>,
    ) -> Result<IssueDetail> {
        scope_ok(scope)?;
        key_ok(key)?;
        let closed = closing(state, close_reason)?;
        let mut payload = serde_json::Map::new();
        payload.insert(
            "state".into(),
            serde_json::json!(if closed.is_some() { "closed" } else { "open" }),
        );
        if let Some(reason) = closed {
            payload.insert(
                "state_reason".into(),
                serde_json::json!(match reason {
                    IssueCloseReason::Completed => "completed",
                    IssueCloseReason::NotPlanned => "not_planned",
                }),
            );
        }
        patch_issue(&self.cwd, scope, key, &Value::Object(payload)).await?;
        self.get(scope, key).await
    }

    /// The repository's labels and assignable people, at most 200 of each through `gh` (docs/issues.md, "Issue
    /// writes and list controls"). GitHub addresses a person by login, so an assignee candidate's `id` is its login.
    async fn candidates(&self, scope: &str) -> Result<IssueCandidates> {
        scope_ok(scope)?;
        let label_args: Vec<String> = [
            "label",
            "list",
            "--repo",
            scope,
            "--json",
            "name,color",
            "--limit",
            "200",
        ]
        .map(str::to_owned)
        .into();
        let listed = run(&self.cwd, &label_args).await?;
        let mut labels = Vec::new();
        let mut truncated = false;
        for row in listed.as_array().into_iter().flatten() {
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
                name: name.to_owned(),
                color: row
                    .get("color")
                    .and_then(Value::as_str)
                    .filter(|color| !color.is_empty())
                    .map(str::to_owned),
            });
        }
        // The assignable people, 100 a page: two pages cover the 200 the route keeps, and a full second page may
        // have more behind it.
        let mut assignees: Vec<IssueAssigneeCandidate> = Vec::new();
        for page in 1..=2u32 {
            let args: Vec<String> = vec![
                "api".to_owned(),
                format!("repos/{scope}/assignees?per_page=100&page={page}"),
            ];
            let value = run(&self.cwd, &args).await?;
            let rows = value.as_array().ok_or_else(unreadable)?;
            for row in rows {
                let Some(login) = row
                    .get("login")
                    .and_then(Value::as_str)
                    .filter(|login| !login.is_empty())
                else {
                    continue;
                };
                if assignees.len() >= MAX_CANDIDATES {
                    truncated = true;
                    break;
                }
                assignees.push(IssueAssigneeCandidate {
                    login: login.to_owned(),
                    name: None,
                    id: login.to_owned(),
                });
            }
            if rows.len() < 100 {
                break;
            }
            if page == 2 {
                truncated = true;
            }
        }
        Ok(IssueCandidates {
            labels,
            assignees,
            truncated,
        })
    }

    async fn create(&self, scope: &str, new: &NewIssue<'_>) -> Result<IssueDetail> {
        scope_ok(scope)?;
        // The person's text travels as the JSON body's field values, never as an argument position.
        let payload = serde_json::json!({
            "title": new.title,
            "body": new.body,
            "labels": new.labels,
            "assignees": new.assignees,
        })
        .to_string();
        let args: Vec<String> = vec![
            "api".to_owned(),
            "-X".to_owned(),
            "POST".to_owned(),
            format!("repos/{scope}/issues"),
            "--input".to_owned(),
            "-".to_owned(),
        ];
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let answer = call_input(Forge::GitHub, &self.cwd, &refs, &payload)
            .await
            .map_err(|error| possibly_created(classify(error)))?;
        created_detail(scope, &parse_json(&answer)?)
    }

    async fn comment(&self, scope: &str, key: &str, body: &str) -> Result<IssueComment> {
        scope_ok(scope)?;
        key_ok(key)?;
        let payload = serde_json::json!({ "body": body }).to_string();
        let args: Vec<String> = vec![
            "api".to_owned(),
            "-X".to_owned(),
            "POST".to_owned(),
            format!("repos/{scope}/issues/{key}/comments"),
            "--input".to_owned(),
            "-".to_owned(),
        ];
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let answer = call_input(Forge::GitHub, &self.cwd, &refs, &payload)
            .await
            .map_err(classify)?;
        stored_comment(&parse_json(&answer)?)
    }

    async fn react(
        &self,
        scope: &str,
        key: &str,
        comment: Option<&str>,
        reaction: IssueReaction,
        on: bool,
    ) -> Result<IssueDetail> {
        scope_ok(scope)?;
        key_ok(key)?;
        // A comment id is the subject exactly as the detail carried it, but node ids are global: prove it belongs to
        // this issue before writing to it, or the reaction could land outside the scope the route checked. The issue
        // itself is looked up by its node id.
        let subject = match comment {
            Some(comment) => {
                comment_belongs(&self.cwd, scope, key, comment).await?;
                comment.to_owned()
            }
            None => node_id(&self.cwd, scope, key).await?,
        };
        let mutation = if on {
            ADD_REACTION_MUTATION
        } else {
            REMOVE_REACTION_MUTATION
        };
        let args = vec![
            "api".to_owned(),
            "graphql".to_owned(),
            "-f".to_owned(),
            format!("query={mutation}"),
            "-f".to_owned(),
            format!("subject={subject}"),
            "-f".to_owned(),
            format!("content={}", reaction_content(reaction)),
        ];
        graphql(&self.cwd, &args).await?;
        let mut detail = self.get(scope, key).await?;
        // The counts go in the reaction's answer only. The read is optional so a `gh` without the field still answers
        // the issue it just changed, with no counts rather than a failure.
        detail.reactions = optional_reactions(&self.cwd, scope, key).await;
        Ok(detail)
    }

    /// One template of this repository by id, read as cheaply as the read allows (docs/issues.md, "As built
    /// (#1548, GitHub repository templates)"). A create names one template, and GitHub's contents API answers one
    /// file, so that file alone is read: never the listing and never the other templates' bodies. Only a `.md` file
    /// in [`TEMPLATE_DIR`] is a template, so any other id is no template before a request is sent, and an id the
    /// folder does not hold is `None`; a failed read is not `None` and answers as the list does.
    async fn template(&self, scope: &str, id: &str) -> Result<Option<IssueTemplate>> {
        scope_ok(scope)?;
        if !template_file(id) {
            return Ok(None);
        }
        let args = vec![
            "api".to_owned(),
            contents_endpoint(scope, &format!("{TEMPLATE_DIR}/{id}")),
        ];
        match run(&self.cwd, &args).await {
            Ok(file) => Ok(read_template(id, &file)),
            // A path this folder does not have is no template, exactly as a folder the repository does not have is
            // no templates at all.
            Err(CoreError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The repository's own issue templates (docs/issues.md, "As built"): GitHub has no template endpoint, so the
    /// read is the contents API's listing of `.github/ISSUE_TEMPLATE` and one body per markdown file. A `.yml` issue
    /// form is skipped, because its shape needs a YAML reader Orbyn does not carry and a form is not a body; a
    /// repository whose only templates are forms therefore answers none. A repository with no such folder answers
    /// none too: GitHub's 404 for a path it does not have is "no templates", never an error (#1548).
    async fn templates(&self, scope: &str) -> Result<Vec<IssueTemplate>> {
        scope_ok(scope)?;
        let args = vec![
            "api".to_owned(),
            format!("repos/{scope}/contents/{TEMPLATE_DIR}"),
        ];
        let listing = match run(&self.cwd, &args).await {
            Ok(value) => value,
            Err(CoreError::NotFound(_)) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        // Anything but a list of files at that path is a repository without a templates folder, not a broken answer.
        let Some(entries) = listing.as_array() else {
            return Ok(Vec::new());
        };
        // Only a `.md` file is a template this reader can carry: a folder, a submodule, `config.yml` and an issue form
        // (`.yml`/`.yaml`) are not read at all. The 50 places are for templates, so a form, the config or a folder
        // above a markdown file may not take one of them; one read per markdown file keeps the read count bounded.
        let readable = entries.iter().filter_map(|entry| {
            let name = entry.get("name").and_then(Value::as_str)?;
            let path = entry.get("path").and_then(Value::as_str)?;
            let file = entry.get("type").and_then(Value::as_str) == Some("file");
            (file && template_file(name) && !path.is_empty()).then_some((name, path))
        });
        let mut templates = Vec::new();
        for (name, path) in readable.take(MAX_TEMPLATES) {
            let args = vec!["api".to_owned(), contents_endpoint(scope, path)];
            let file = run(&self.cwd, &args).await?;
            // A body GitHub did not send as base64 (a file over 1 MB, `encoding: "none"`, or content that does not
            // decode) is skipped: the list keeps the templates it can read rather than failing on the one it cannot.
            if let Some(template) = read_template(name, &file) {
                templates.push(template);
            }
        }
        Ok(templates)
    }

    async fn get(&self, scope: &str, key: &str) -> Result<IssueDetail> {
        scope_ok(scope)?;
        key_ok(key)?;
        let args: Vec<String> = [
            "issue",
            "view",
            key,
            "--repo",
            scope,
            "--json",
            DETAIL_FIELDS,
        ]
        .map(str::to_owned)
        .into();
        let value = run(&self.cwd, &args).await?;
        let summary = summary(scope, &value).ok_or_else(|| CoreError::NotFound("issue".into()))?;
        // Linked pull requests are a separate field that older `gh` lacks; without it there are none.
        let links: Vec<String> = [
            "issue",
            "view",
            key,
            "--repo",
            scope,
            "--json",
            "closedByPullRequestsReferences",
        ]
        .map(str::to_owned)
        .into();
        let mut linked = run(&self.cwd, &links)
            .await
            .map(|v| linked_pulls(&v))
            .unwrap_or_default();
        // The link list carries no CI, so each linked pull request is read once for it. The reads go together, so
        // one repository that is slow or refused does not hold up the others, and none of them can fail the issue.
        // Each read is one `gh` call against the account's shared hourly API limit, so only the first
        // `LINKED_CHECKS_READ_LIMIT` links are read; the rest stay shown with `checks` absent (unknown).
        let checks = futures_util::future::join_all(
            linked
                .iter()
                .take(LINKED_CHECKS_READ_LIMIT)
                .map(|pull| linked_checks(&self.cwd, &pull.repository, pull.number)),
        )
        .await;
        for (pull, checks) in linked.iter_mut().zip(checks) {
            pull.checks = checks;
        }
        // The state changes on the issue's own timeline come with the detail (docs/issues.md), best effort: an
        // unreadable timeline leaves the issue shown with no events rather than failing the read.
        let activity = activity_events(&self.cwd, scope, key).await;
        Ok(IssueDetail {
            summary,
            body: text(&value, "body"),
            comments: comments(&value),
            activity,
            linked_pull_requests: linked,
            linked_threads: Vec::new(),
            // Counts are the react answer's alone: a detail read keeps them absent (docs/issues.md, "As built").
            reactions: None,
            states: Some(github_states()),
        })
    }
}

#[cfg(test)]
mod tests;
