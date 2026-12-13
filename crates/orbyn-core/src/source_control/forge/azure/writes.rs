//! Collaboration APIs use the repository and thread IDs captured on read.
//! Never replay an uncertain mutation through a second transport.
use super::{
    CoreError, Forge, Path, Result, Target, Value, array, changes, field, identity, invalid, sha,
    transport,
};
use crate::source_control::forge::call;
use orbyn_contracts::{AddPullComment, PullCandidate, SetPullPeople, SubmitReview, UpdatePull};
use serde_json::json;
use std::collections::BTreeSet;

fn number_id(raw: &str) -> Result<u64> {
    raw.parse::<u64>()
        .ok()
        .filter(|id| *id > 0 && id.to_string() == raw)
        .ok_or_else(|| CoreError::Invalid("Choose an Azure thread or comment ID.".into()))
}
pub(super) fn comment_ids(raw: &str) -> Result<(u64, u64)> {
    let (thread, comment) = raw.split_once('-').ok_or_else(|| invalid("comment ID"))?;
    Ok((number_id(thread)?, number_id(comment)?))
}
fn route(number: u64) -> String {
    format!("pullRequestId={number}")
}
fn comment_route(number: u64, id: &str) -> Result<[String; 3]> {
    let (thread, comment) = comment_ids(id)?;
    Ok([
        route(number),
        format!("threadId={thread}"),
        format!("commentId={comment}"),
    ])
}

async fn reply(
    target: &Target,
    cwd: &Path,
    number: u64,
    thread: u64,
    parent: u64,
    body: &str,
) -> Result<()> {
    let response = target
        .send(
            cwd,
            "POST",
            "pullRequestThreadComments",
            &[route(number), format!("threadId={thread}")],
            Some(&json!({"parentCommentId":parent,"content":body,"commentType":"text"})),
        )
        .await?;
    if response["id"].as_u64().is_none() {
        return Err(invalid(
            "reply confirmation. Refresh the conversation before retrying",
        ));
    }
    Ok(())
}

pub(in crate::source_control::forge) async fn reply_to_thread(
    cwd: &Path,
    number: u64,
    thread: &str,
    body: &str,
) -> Result<()> {
    let thread = number_id(thread)?;
    let target = Target::resolve(cwd).await?;
    let row = target
        .get(
            cwd,
            "pullRequestThreads",
            &[route(number), format!("threadId={thread}")],
            &[],
        )
        .await?;
    let root = array(&row, "comments")?
        .iter()
        .find(|c| c["parentCommentId"].as_u64().unwrap_or(0) == 0 && c["isDeleted"] != true)
        .and_then(|c| c["id"].as_u64())
        .ok_or_else(|| invalid("thread root"))?;
    reply(&target, cwd, number, thread, root, body).await
}

fn thread_body(body: &str) -> Value {
    json!({"comments":[{"parentCommentId":0,"content":body,"commentType":"text"}],"status":"active"})
}

pub(super) fn anchor(
    body: &str,
    path: &str,
    line: u64,
    iteration: u64,
    entries: &[Value],
) -> Result<Value> {
    let path = changes::path_of(path)?;
    let tracked = entries
        .iter()
        .find(|row| {
            field(&row["item"], "path").strip_prefix('/') == Some(path)
                && !field(row, "changeType").to_lowercase().contains("delete")
        })
        .and_then(|r| r["changeTrackingId"].as_u64())
        .filter(|id| *id > 0 && line > 0 && line <= i32::MAX as u64)
        .ok_or_else(|| {
            CoreError::Invalid("Refresh the Azure diff and select a current line.".into())
        })?;
    let mut payload = thread_body(body);
    let position = json!({"line":line,"offset":1});
    payload["threadContext"] =
        json!({"filePath":format!("/{path}"),"rightFileStart":position,"rightFileEnd":position});
    payload["pullRequestThreadContext"] = json!({"changeTrackingId":tracked,"iterationContext":{"firstComparingIteration":iteration,"secondComparingIteration":iteration}});
    Ok(payload)
}

async fn post(target: &Target, cwd: &Path, number: u64, payload: &Value) -> Result<()> {
    let row = target
        .send(
            cwd,
            "POST",
            "pullRequestThreads",
            &[route(number)],
            Some(payload),
        )
        .await?;
    if row["id"].as_u64().is_none() {
        return Err(invalid("thread confirmation. Refresh before retrying"));
    }
    Ok(())
}

pub(in crate::source_control::forge) async fn add_comment(
    cwd: &Path,
    number: u64,
    request: &AddPullComment,
) -> Result<()> {
    let target = Target::resolve(cwd).await?;
    if let Some(reply_to) = request.reply_to.as_deref() {
        let (thread, parent) = comment_ids(reply_to)?;
        return reply(&target, cwd, number, thread, parent, &request.body).await;
    }
    let payload = match (&request.path, request.line) {
        (Some(path), Some(line)) => {
            let iteration = target.latest(cwd, number).await?;
            if request.expected_head.as_deref() != Some(&iteration.head) {
                return Err(CoreError::PullHeadChanged);
            }
            let entries = target.changes(cwd, number, iteration.id).await?;
            let body = anchor(&request.body, path, line, iteration.id, &entries)?;
            verify_head(&target, cwd, number, &iteration.head).await?;
            body
        }
        (None, None) => thread_body(&request.body),
        _ => {
            return Err(CoreError::Invalid(
                "An inline comment needs a file and line.".into(),
            ));
        }
    };
    post(&target, cwd, number, &payload).await
}

pub(in crate::source_control::forge) async fn edit_comment(
    cwd: &Path,
    number: u64,
    comment: &str,
    _kind: &str,
    body: &str,
) -> Result<()> {
    let route = comment_route(number, comment)?;
    let target = Target::resolve(cwd).await?;
    let row = target
        .send(
            cwd,
            "PATCH",
            "pullRequestThreadComments",
            &route,
            Some(&json!({"content":body})),
        )
        .await?;
    if field(&row, "content") != body {
        return Err(invalid("comment update confirmation"));
    }
    Ok(())
}

pub(in crate::source_control::forge) async fn set_thread_resolved(
    cwd: &Path,
    number: u64,
    thread: &str,
    resolved: bool,
) -> Result<()> {
    let thread = number_id(thread)?;
    let target = Target::resolve(cwd).await?;
    let state = if resolved { "fixed" } else { "active" };
    let row = target
        .send(
            cwd,
            "PATCH",
            "pullRequestThreads",
            &[route(number), format!("threadId={thread}")],
            Some(&json!({"status":state})),
        )
        .await?;
    if field(&row, "status") != state {
        return Err(invalid("thread update confirmation"));
    }
    Ok(())
}

pub(in crate::source_control::forge) async fn react(
    cwd: &Path,
    number: u64,
    comment: &str,
    _kind: &str,
    content: &str,
) -> Result<()> {
    if content != "+1" {
        return Err(Forge::Azure.unsupported("add reactions other than a like"));
    }
    let route = comment_route(number, comment)?;
    Target::resolve(cwd)
        .await?
        .send(cwd, "POST", "pullRequestCommentLikes", &route, None)
        .await?;
    Ok(())
}

async fn verify_head(target: &Target, cwd: &Path, number: u64, expected: &str) -> Result<()> {
    let current = target.pull(cwd, number).await?;
    if sha(&current["lastMergeSourceCommit"]).as_deref() != Some(expected) {
        return Err(CoreError::PullHeadChanged);
    }
    Ok(())
}

pub(in crate::source_control::forge) async fn submit_review(
    cwd: &Path,
    number: u64,
    review: &SubmitReview,
) -> Result<()> {
    let vote = match review.event.as_str() {
        "approve" => Some("approve"),
        "request_changes" => Some("wait-for-author"),
        "comment" if !review.body.trim().is_empty() || !review.comments.is_empty() => None,
        _ => {
            return Err(CoreError::Invalid(
                "Choose an Azure review action or write a comment.".into(),
            ));
        }
    };
    let target = Target::resolve(cwd).await?;
    let pull = target.pull(cwd, number).await?;
    let head = sha(&pull["lastMergeSourceCommit"]).ok_or_else(|| invalid("review head"))?;
    if review.expected_head.as_deref() != Some(head.as_str()) {
        return Err(CoreError::PullHeadChanged);
    }
    let mut comments = Vec::new();
    if !review.comments.is_empty() {
        let iteration = target.latest(cwd, number).await?;
        if iteration.head != head {
            return Err(CoreError::PullHeadChanged);
        }
        let entries = target.changes(cwd, number, iteration.id).await?;
        for line in &review.comments {
            comments.push(anchor(
                &line.body,
                &line.path,
                line.line,
                iteration.id,
                &entries,
            )?);
        }
    }
    if !review.body.trim().is_empty() {
        comments.push(thread_body(&review.body));
    }
    // Azure writes each thread and vote separately. Once a write is attempted
    // it may have reached the service even if the CLI loses the response.
    let mut attempted = false;
    let result: Result<()> = async {
        for body in &comments {
            verify_head(&target, cwd, number, &head).await?;
            attempted = true;
            post(&target, cwd, number, body).await?;
        }
        if let Some(vote) = vote {
            verify_head(&target, cwd, number, &head).await?;
            attempted = true;
            let receipt = target
                .pr_command(
                    cwd,
                    "set-vote",
                    &["--id", &number.to_string(), "--vote", vote],
                )
                .await?;
            let expected = if vote == "approve" { 10 } else { -5 };
            if receipt["vote"].as_i64() != Some(expected) {
                return Err(CoreError::ReviewIncomplete);
            }
        }
        Ok(())
    }
    .await;
    result.map_err(|error| {
        if attempted {
            CoreError::ReviewIncomplete
        } else {
            error
        }
    })
}

pub(in crate::source_control::forge) async fn set_reviewers(
    cwd: &Path,
    number: u64,
    change: &SetPullPeople,
) -> Result<()> {
    let target = Target::resolve(cwd).await?;
    target.pull(cwd, number).await?;
    let id = number.to_string();
    for (operation, names) in [("add", &change.add), ("remove", &change.remove)] {
        if names.is_empty() {
            continue;
        }
        let mut params = vec![
            "repos",
            "pr",
            "reviewer",
            operation,
            "--id",
            &id,
            "--organization",
            &target.organization,
            "--detect",
            "false",
            "--output",
            "json",
            "--reviewers",
        ];
        params.extend(names.iter().map(String::as_str));
        call(Forge::Azure, cwd, &params).await?;
    }
    Ok(())
}

pub(in crate::source_control::forge) async fn set_labels(
    cwd: &Path,
    number: u64,
    change: &SetPullPeople,
) -> Result<()> {
    let target = Target::resolve(cwd).await?;
    let pr = [route(number)];
    let mut remove = Vec::new();
    if !change.remove.is_empty() {
        let current = target.get(cwd, "pullRequestLabels", &pr, &[]).await?;
        let labels = array(&current, "value")?;
        for name in &change.remove {
            let id = labels
                .iter()
                .find(|r| field(r, "name") == name)
                .map(|r| field(r, "id"))
                .filter(|id| transport::guid(id))
                .ok_or_else(|| invalid("label ID"))?;
            remove.push(format!("labelIdOrName={id}"));
        }
    }
    for name in &change.add {
        target
            .send(
                cwd,
                "POST",
                "pullRequestLabels",
                &pr,
                Some(&json!({"name":name})),
            )
            .await?;
    }
    for id in remove {
        target
            .send(
                cwd,
                "DELETE",
                "pullRequestLabels",
                &[route(number), id],
                None,
            )
            .await?;
    }
    Ok(())
}

// Suggestions come from recent PRs in this repository. Do not enumerate an
// organization's user directory or require organization administration access.
async fn suggestions(cwd: &Path, reviewers: bool) -> Result<Vec<PullCandidate>> {
    let target = Target::resolve(cwd).await?;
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
                "all",
                "--top",
                "100",
            ],
        )
        .await?;
    let mut names = BTreeSet::new();
    for row in rows
        .as_array()
        .ok_or_else(|| invalid("pull request list"))?
    {
        target.validate(row, None)?;
        if reviewers {
            for user in row["reviewers"]
                .as_array()
                .into_iter()
                .flatten()
                .chain([&row["createdBy"]])
            {
                if let Some(name) = identity(user) {
                    names.insert(name);
                }
            }
        } else {
            for label in row["labels"].as_array().into_iter().flatten() {
                if let Some(name) = label["name"].as_str() {
                    names.insert(name.into());
                }
            }
        }
    }
    Ok(names
        .into_iter()
        .map(|name| PullCandidate {
            name,
            description: Some("Recent pull requests".into()),
        })
        .collect())
}
pub(in crate::source_control::forge) async fn reviewer_candidates(
    cwd: &Path,
) -> Result<Vec<PullCandidate>> {
    suggestions(cwd, true).await
}
pub(in crate::source_control::forge) async fn label_candidates(
    cwd: &Path,
) -> Result<Vec<PullCandidate>> {
    suggestions(cwd, false).await
}

pub(in crate::source_control::forge) async fn update_pull(
    cwd: &Path,
    number: u64,
    update: &UpdatePull,
) -> Result<()> {
    if update.maintainer_can_modify.is_some() {
        return Err(Forge::Azure.unsupported("change maintainer edits"));
    }
    let mut patch = json!({});
    if let Some(title) = &update.title {
        patch["title"] = json!(title);
    }
    if let Some(body) = &update.body {
        patch["description"] = json!(body);
    }
    if let Some(draft) = update.draft {
        patch["isDraft"] = json!(draft);
    }
    if let Some(base) = &update.base {
        patch["targetRefName"] = json!(format!(
            "refs/heads/{}",
            base.strip_prefix("refs/heads/").unwrap_or(base)
        ));
    }
    if patch.as_object().is_none_or(|fields| fields.is_empty()) {
        return Err(CoreError::Invalid(
            "Choose a pull request field to update.".into(),
        ));
    }
    let target = Target::resolve(cwd).await?;
    target.pull(cwd, number).await?;
    let row = target
        .send(cwd, "PATCH", "pullRequests", &[route(number)], Some(&patch))
        .await?;
    target.validate(&row, Some(number))?;
    if patch
        .as_object()
        .is_some_and(|fields| fields.iter().any(|(k, v)| row.get(k) != Some(v)))
    {
        return Err(CoreError::Git(
            "Azure did not confirm all edits. Refresh the pull request before retrying.".into(),
        ));
    }
    Ok(())
}
