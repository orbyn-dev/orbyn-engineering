//! Forgejo's review comments are line notes. The REST API does not offer
//! a threaded reply or resolution action in the supported versions.

use super::super::{create::check_branch_operand, crew::is_commit, review::valid_names};
use super::{Forge, Repository, invalid_reply};
use orbyn_contracts::{
    AddPullComment, PullCandidate, ReviewLineComment, SetPullPeople, SubmitReview, UpdatePull,
};
use orbyn_util::error::{CoreError, Result};
use orbyn_util::util::json::{field, optional};
use serde_json::{Value, json};
use std::path::Path;

pub(in super::super) async fn update_pull(
    cwd: &Path,
    number: u64,
    update: &UpdatePull,
) -> Result<()> {
    if update.draft.is_some() {
        return Err(Forge::Forgejo.unsupported("change draft state"));
    }
    if let Some(base) = update.base.as_deref() {
        check_branch_operand(base)?;
    }
    let mut payload = json!({});
    for (key, value) in [
        ("title", &update.title),
        ("body", &update.body),
        ("base", &update.base),
    ] {
        if let Some(value) = value {
            payload[key] = json!(value);
        }
    }
    if let Some(allow) = update.maintainer_can_modify {
        payload["allow_maintainer_edit"] = json!(allow);
    }
    if payload == json!({}) {
        return Ok(());
    }
    let repo = Repository::open(cwd).await?;
    let result = repo
        .send("PATCH", &format!("pulls/{number}"), &payload)
        .await?;
    if result["number"] != number
        || !field(&result, "html_url").eq_ignore_ascii_case(&repo.browser_url(number))
    {
        return Err(invalid_reply());
    }
    Ok(())
}

pub(in super::super) async fn reply_to_thread(_: &Path, _: u64, _: &str, _: &str) -> Result<()> {
    Err(Forge::Forgejo.unsupported("reply to threads. Open the discussion on Forgejo to reply"))
}

pub(in super::super) async fn set_thread_resolved(
    _: &Path,
    _: u64,
    _: &str,
    _: bool,
) -> Result<()> {
    Err(Forge::Forgejo
        .unsupported("resolve threads. Open the discussion on Forgejo to change its state"))
}

pub(in super::super) async fn add_comment(
    cwd: &Path,
    number: u64,
    request: &AddPullComment,
) -> Result<()> {
    if request.reply_to.is_some() {
        return Err(Forge::Forgejo.unsupported("reply to threads"));
    }
    match (&request.path, request.line) {
        (None, None) => {
            let repo = Repository::open(cwd).await?;
            // An issue and a pull share a number space and the comments API.
            repo.pull(number).await?;
            let response = repo
                .send(
                    "POST",
                    &format!("issues/{number}/comments"),
                    &json!({"body":request.body}),
                )
                .await?;
            if !field(&response, "pull_request_url").eq_ignore_ascii_case(&repo.browser_url(number))
                || response["id"].as_u64().is_none()
            {
                return Err(invalid_reply());
            }
            Ok(())
        }
        (Some(path), Some(line)) => {
            submit_review(
                cwd,
                number,
                &SubmitReview {
                    expected_head: request.expected_head.clone(),
                    event: "comment".into(),
                    body: String::new(),
                    comments: vec![ReviewLineComment {
                        path: path.clone(),
                        line,
                        body: request.body.clone(),
                    }],
                },
            )
            .await
        }
        _ => Err(CoreError::Invalid(
            "Choose a file and line for the comment.".into(),
        )),
    }
}

async fn check_comment(
    repo: &Repository<'_>,
    number: u64,
    comment: &str,
    kind: &str,
) -> Result<String> {
    if !matches!(kind, "issue" | "review") || comment.starts_with("review:") {
        return Err(Forge::Forgejo.unsupported("change a review summary"));
    }
    let id = comment
        .parse::<u64>()
        .ok()
        .filter(|id| *id > 0 && id.to_string() == comment)
        .ok_or_else(|| CoreError::Invalid("Choose a valid Forgejo comment.".into()))?;
    let path = format!("issues/comments/{id}");
    let row = repo.get(&path).await?;
    if row["id"] != id
        || !field(&row, "pull_request_url").eq_ignore_ascii_case(&repo.browser_url(number))
    {
        return Err(CoreError::Invalid(
            "This comment does not belong to the selected pull request.".into(),
        ));
    }
    Ok(path)
}

pub(in super::super) async fn edit_comment(
    cwd: &Path,
    number: u64,
    comment: &str,
    kind: &str,
    body: &str,
) -> Result<()> {
    let repo = Repository::open(cwd).await?;
    let path = check_comment(&repo, number, comment, kind).await?;
    let result = repo.send("PATCH", &path, &json!({"body":body})).await?;
    if field(&result, "body") != body {
        return Err(invalid_reply());
    }
    Ok(())
}

pub(in super::super) async fn react(
    cwd: &Path,
    number: u64,
    comment: &str,
    kind: &str,
    content: &str,
) -> Result<()> {
    if !matches!(
        content,
        "+1" | "-1" | "laugh" | "hooray" | "confused" | "heart" | "rocket" | "eyes"
    ) {
        return Err(CoreError::Invalid("Choose a known reaction.".into()));
    }
    let repo = Repository::open(cwd).await?;
    let path = check_comment(&repo, number, comment, kind).await?;
    repo.send(
        "POST",
        &format!("{path}/reactions"),
        &json!({"content":content}),
    )
    .await?;
    Ok(())
}

pub(super) fn review_body(review: &SubmitReview, sha: &str) -> Result<Value> {
    let event = match review.event.as_str() {
        "approve" => "APPROVED",
        "request_changes" => "REQUEST_CHANGES",
        "comment" => "COMMENT",
        _ => return Err(CoreError::Invalid("Choose a valid review action.".into())),
    };
    if !is_commit(sha) {
        return Err(invalid_reply());
    }
    if review.expected_head.as_deref() != Some(sha) {
        return Err(CoreError::PullHeadChanged);
    }
    let mut comments = Vec::new();
    for comment in &review.comments {
        if comment.line == 0
            || comment.line > i64::MAX as u64
            || comment.path.is_empty()
            || comment.path.starts_with('/')
            || comment
                .path
                .split('/')
                .any(|p| matches!(p, "." | ".." | ""))
            || comment.path.chars().any(char::is_control)
        {
            return Err(CoreError::Invalid(
                "Choose a file and a valid line for the review.".into(),
            ));
        }
        comments.push(json!({"body":comment.body,"path":comment.path,"new_position":comment.line,"old_position":0}));
    }
    Ok(json!({"event":event,"body":review.body,"commit_id":sha,"comments":comments}))
}

pub(in super::super) async fn submit_review(
    cwd: &Path,
    number: u64,
    review: &SubmitReview,
) -> Result<()> {
    let repo = Repository::open(cwd).await?;
    let pull = repo.pull(number).await?;
    let sha = field(&pull["head"], "sha");
    let payload = review_body(review, sha)?;
    let result = repo
        .send("POST", &format!("pulls/{number}/reviews"), &payload)
        .await?;
    if result["state"] != payload["event"] || field(&result, "commit_id") != sha {
        return Err(invalid_reply());
    }
    Ok(())
}

pub(in super::super) async fn set_reviewers(
    cwd: &Path,
    number: u64,
    change: &SetPullPeople,
) -> Result<()> {
    valid_names(&change.add)?;
    valid_names(&change.remove)?;
    let repo = Repository::open(cwd).await?;
    let path = format!("pulls/{number}/requested_reviewers");
    for (method, users) in [("POST", &change.add), ("DELETE", &change.remove)] {
        if !users.is_empty() {
            repo.send(method, &path, &json!({"reviewers":users}))
                .await?;
        }
    }
    Ok(())
}

pub(in super::super) async fn set_labels(
    cwd: &Path,
    number: u64,
    change: &SetPullPeople,
) -> Result<()> {
    valid_names(&change.add)?;
    valid_names(&change.remove)?;
    let repo = Repository::open(cwd).await?;
    let pull = repo.pull(number).await?;
    let labels = repo.pages("labels").await?;
    let resolve = |items: &[Value], name: &str| {
        let mut ids = items
            .iter()
            .filter(|l| field(l, "name") == name)
            .filter_map(|l| l["id"].as_u64());
        let first = ids.next();
        if first.is_none() || ids.next().is_some() {
            return Err(CoreError::Invalid(
                "Select an unambiguous Forgejo label.".into(),
            ));
        }
        first.ok_or_else(invalid_reply)
    };
    let add = change
        .add
        .iter()
        .map(|name| resolve(&labels, name))
        .collect::<Result<Vec<_>>>()?;
    let current = pull["labels"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let remove = change
        .remove
        .iter()
        .map(|name| resolve(current, name))
        .collect::<Result<Vec<_>>>()?;
    let path = format!("issues/{number}/labels");
    if !add.is_empty() {
        repo.send("POST", &path, &json!({"labels":add})).await?;
    }
    for id in remove {
        repo.send("DELETE", &format!("{path}/{id}"), &Value::Null)
            .await?;
    }
    Ok(())
}

pub(in super::super) async fn reviewer_candidates(cwd: &Path) -> Result<Vec<PullCandidate>> {
    let repo = Repository::open(cwd).await?;
    Ok(repo
        .array("reviewers")
        .await?
        .iter()
        .filter_map(|user| {
            Some(PullCandidate {
                name: optional(user, "login")?,
                description: optional(user, "full_name"),
            })
        })
        .collect())
}

pub(in super::super) async fn label_candidates(cwd: &Path) -> Result<Vec<PullCandidate>> {
    let repo = Repository::open(cwd).await?;
    Ok(repo
        .pages("labels")
        .await?
        .iter()
        .filter_map(|label| {
            Some(PullCandidate {
                name: optional(label, "name")?,
                description: optional(label, "description"),
            })
        })
        .collect())
}
