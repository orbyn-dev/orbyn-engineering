//! Reviewing a pull request: comments, reactions, review submissions, reviewers and labels.

use super::process::{call, call_input, call_json, call_pages, use_gt};
use super::providers::github::{ADD_THREAD_REPLY_MUTATION, RESOLVE_MUTATION, UNRESOLVE_MUTATION};
use super::providers::gitlab::gitlab_emoji;
use super::pulls::pull_detail;
use super::{Forge, azure, forgejo};
use orbyn_contracts::{
    AddPullComment, PullCandidate, ReviewLineComment, SetPullPeople, SubmitReview,
};
use orbyn_util::error::{CoreError, Result};
use orbyn_util::util::json::{field, optional};
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn is_github_review(kind: &str) -> bool {
    kind == "review"
}

pub(super) async fn head_sha(forge: Forge, cwd: &Path, number: u64) -> Result<(String, Value)> {
    let detail = pull_detail(forge, cwd, number).await?;
    let sha = detail
        .head_sha
        .ok_or_else(|| CoreError::Git("The forge gave no head commit.".into()))?;
    Ok((sha, json!({ "base_sha": detail.base_sha })))
}

pub async fn add_comment(
    forge: Forge,
    cwd: &Path,
    number: u64,
    request: &AddPullComment,
) -> Result<()> {
    add_comment_at(
        forge,
        cwd,
        number,
        request,
        request.expected_head.as_deref(),
    )
    .await
}

async fn add_comment_at(
    forge: Forge,
    cwd: &Path,
    number: u64,
    request: &AddPullComment,
    expected: Option<&str>,
) -> Result<()> {
    let id = number.to_string();
    let body_field = format!("body={}", request.body);
    match (forge, &request.reply_to, &request.path, request.line) {
        (Forge::GitHub, Some(reply), _, _) => {
            let path = format!("repos/{{owner}}/{{repo}}/pulls/{id}/comments/{reply}/replies");
            call(forge, cwd, &["api", "-X", "POST", &path, "-f", &body_field]).await?;
        }
        (Forge::GitHub, None, Some(file), Some(line)) => {
            let (sha, _) = head_sha(forge, cwd, number).await?;
            if let Some(expected) = expected {
                super::merge::check_head(expected, Ok(sha.clone()))?;
            }
            let path = format!("repos/{{owner}}/{{repo}}/pulls/{id}/comments");
            let commit = format!("commit_id={sha}");
            let file = format!("path={file}");
            let line = format!("line={line}");
            call(
                forge,
                cwd,
                &[
                    "api",
                    "-X",
                    "POST",
                    &path,
                    "-f",
                    &body_field,
                    "-f",
                    &commit,
                    "-f",
                    &file,
                    "-F",
                    &line,
                    "-f",
                    "side=RIGHT",
                ],
            )
            .await?;
        }
        (Forge::GitHub, None, _, _) => {
            call(forge, cwd, &["pr", "comment", &id, "--body", &request.body]).await?;
        }
        (Forge::GitLab, Some(reply), _, _) => {
            let path = format!("projects/:id/merge_requests/{id}/discussions/{reply}/notes");
            call(forge, cwd, &["api", "-X", "POST", &path, "-f", &body_field]).await?;
        }
        (Forge::GitLab, None, Some(file), Some(line)) => {
            let (sha, refs) = head_sha(forge, cwd, number).await?;
            if let Some(expected) = expected {
                super::merge::check_head(expected, Ok(sha.clone()))?;
            }
            let path = format!("projects/:id/merge_requests/{id}/discussions");
            let base = format!("position[base_sha]={}", field(&refs, "base_sha"));
            let head = format!("position[head_sha]={sha}");
            let start = format!("position[start_sha]={}", field(&refs, "base_sha"));
            let new_path = format!("position[new_path]={file}");
            let new_line = format!("position[new_line]={line}");
            call(
                forge,
                cwd,
                &[
                    "api",
                    "-X",
                    "POST",
                    &path,
                    "-f",
                    &body_field,
                    "-f",
                    "position[position_type]=text",
                    "-f",
                    &base,
                    "-f",
                    &head,
                    "-f",
                    &start,
                    "-f",
                    &new_path,
                    "-F",
                    &new_line,
                ],
            )
            .await?;
        }
        (Forge::GitLab, None, _, _) => {
            call(forge, cwd, &["mr", "note", &id, "--message", &request.body]).await?;
        }
        (Forge::Azure, ..) => return azure::add_comment(cwd, number, request).await,
        (Forge::Forgejo, ..) if use_gt() => {
            return forgejo::add_comment(cwd, number, request).await;
        }
        (Forge::Forgejo | Forge::Bitbucket, ..) => {
            return Err(forge.unsupported("comment"));
        }
    }
    Ok(())
}

/// Replies inside a review thread. GitHub names a thread only by its GraphQL node id, so its
/// reply is the GraphQL mutation. GitLab and Azure use provider-specific thread IDs.
pub async fn reply_to_thread(
    forge: Forge,
    cwd: &Path,
    number: u64,
    thread: &str,
    body: &str,
) -> Result<()> {
    match forge {
        Forge::GitHub => {
            let query = format!("query={ADD_THREAD_REPLY_MUTATION}");
            let thread_id = format!("pullRequestReviewThreadId={thread}");
            let body = format!("body={body}");
            call(
                forge,
                cwd,
                &[
                    "api", "graphql", "-f", &query, "-f", &thread_id, "-f", &body,
                ],
            )
            .await
            .map(|_| ())
        }
        Forge::GitLab => {
            let path = format!("projects/:id/merge_requests/{number}/discussions/{thread}/notes");
            let body = format!("body={body}");
            call(forge, cwd, &["api", "-X", "POST", &path, "-f", &body])
                .await
                .map(|_| ())
        }
        Forge::Azure => azure::reply_to_thread(cwd, number, thread, body).await,
        Forge::Forgejo if use_gt() => forgejo::reply_to_thread(cwd, number, thread, body).await,
        _ => Err(forge.unsupported("reply to a review thread")),
    }
}

pub async fn edit_comment(
    forge: Forge,
    cwd: &Path,
    number: u64,
    comment: &str,
    kind: &str,
    body: &str,
) -> Result<()> {
    let body_field = format!("body={body}");
    let path = match forge {
        Forge::GitHub if is_github_review(kind) => {
            format!("repos/{{owner}}/{{repo}}/pulls/comments/{comment}")
        }
        Forge::GitHub => format!("repos/{{owner}}/{{repo}}/issues/comments/{comment}"),
        Forge::GitLab => format!("projects/:id/merge_requests/{number}/notes/{comment}"),
        Forge::Azure => return azure::edit_comment(cwd, number, comment, kind, body).await,
        Forge::Forgejo if use_gt() => {
            return forgejo::edit_comment(cwd, number, comment, kind, body).await;
        }
        _ => return Err(forge.unsupported("edit comments")),
    };
    let method = if forge == Forge::GitHub {
        "PATCH"
    } else {
        "PUT"
    };
    call(forge, cwd, &["api", "-X", method, &path, "-f", &body_field])
        .await
        .map(|_| ())
}

pub async fn set_thread_resolved(
    forge: Forge,
    cwd: &Path,
    number: u64,
    thread: &str,
    resolved: bool,
) -> Result<()> {
    match forge {
        Forge::GitHub => {
            let mutation = if resolved {
                RESOLVE_MUTATION
            } else {
                UNRESOLVE_MUTATION
            };
            let query = format!("query={mutation}");
            let id = format!("id={thread}");
            call(forge, cwd, &["api", "graphql", "-f", &query, "-f", &id])
                .await
                .map(|_| ())
        }
        Forge::GitLab => {
            let path = format!("projects/:id/merge_requests/{number}/discussions/{thread}");
            let value = format!("resolved={resolved}");
            call(forge, cwd, &["api", "-X", "PUT", &path, "-F", &value])
                .await
                .map(|_| ())
        }
        Forge::Azure => azure::set_thread_resolved(cwd, number, thread, resolved).await,
        Forge::Forgejo if use_gt() => {
            forgejo::set_thread_resolved(cwd, number, thread, resolved).await
        }
        _ => Err(forge.unsupported("resolve conversations")),
    }
}

pub async fn react(
    forge: Forge,
    cwd: &Path,
    number: u64,
    comment: &str,
    kind: &str,
    content: &str,
) -> Result<()> {
    const REACTIONS: &[&str] = &[
        "+1", "-1", "laugh", "hooray", "confused", "heart", "rocket", "eyes",
    ];
    if !REACTIONS.contains(&content) {
        return Err(CoreError::Invalid("Choose a known reaction.".into()));
    }
    match forge {
        Forge::GitHub => {
            let scope = if is_github_review(kind) {
                "pulls"
            } else {
                "issues"
            };
            let path = format!("repos/{{owner}}/{{repo}}/{scope}/comments/{comment}/reactions");
            let value = format!("content={content}");
            call(forge, cwd, &["api", "-X", "POST", &path, "-f", &value])
                .await
                .map(|_| ())
        }
        Forge::GitLab => {
            let path = format!("projects/:id/merge_requests/{number}/notes/{comment}/award_emoji");
            let value = format!("name={}", gitlab_emoji(content));
            call(forge, cwd, &["api", "-X", "POST", &path, "-f", &value])
                .await
                .map(|_| ())
        }
        Forge::Azure => azure::react(cwd, number, comment, kind, content).await,
        Forge::Forgejo if use_gt() => forgejo::react(cwd, number, comment, kind, content).await,
        _ => Err(forge.unsupported("react")),
    }
}

/// The body of a GitHub review with line comments.
pub(super) fn review_payload(
    event: &str,
    body: &str,
    comments: &[ReviewLineComment],
    expected: Option<&str>,
) -> Value {
    let mut payload = json!({
        "event": event.to_uppercase(),
        "body": body,
        "comments": comments
            .iter()
            .map(|comment| json!({
                "path": comment.path,
                "line": comment.line,
                "side": "RIGHT",
                "body": comment.body,
            }))
            .collect::<Vec<_>>(),
    });
    if let Some(expected) = expected {
        payload["commit_id"] = json!(expected);
    }
    payload
}

async fn verify_review_head(
    forge: Forge,
    cwd: &Path,
    number: u64,
    expected: Option<&str>,
) -> Result<()> {
    if let Some(expected) = expected {
        let current = super::merge::current_head(forge, cwd, number)
            .await
            .map_err(|_| {
                CoreError::Git(
                    "Could not verify the current review commit. Refresh and try again.".into(),
                )
            })?;
        super::merge::check_head(expected, Ok(current))?;
    }
    Ok(())
}

pub async fn submit_review(
    forge: Forge,
    cwd: &Path,
    number: u64,
    review: &SubmitReview,
) -> Result<()> {
    let id = number.to_string();
    let event = review.event.as_str();
    if !matches!(event, "approve" | "request_changes" | "comment") {
        return Err(CoreError::Invalid(
            "That review action is not available.".into(),
        ));
    }
    let expected = review.expected_head.as_deref();
    if forge == Forge::GitLab && event == "request_changes" {
        return Err(CoreError::Invalid(
            "That review action is not available.".into(),
        ));
    }
    if matches!(forge, Forge::GitHub | Forge::GitLab) {
        verify_review_head(forge, cwd, number, expected).await?;
    }
    match forge {
        Forge::GitHub if review.comments.is_empty() && expected.is_none() => {
            let flag = format!("--{}", event.replace('_', "-"));
            call(
                forge,
                cwd,
                &["pr", "review", &id, &flag, "--body", &review.body],
            )
            .await?;
        }
        Forge::GitHub => {
            let path = format!("repos/{{owner}}/{{repo}}/pulls/{id}/reviews");
            let payload =
                review_payload(event, &review.body, &review.comments, expected).to_string();
            call_input(
                forge,
                cwd,
                &["api", "-X", "POST", &path, "--input", "-"],
                &payload,
            )
            .await?;
        }
        Forge::GitLab => {
            // GitLab posts each discussion separately. A later failure cannot undo it.
            let mut posted = false;
            let result = async {
                for comment in &review.comments {
                    let request = AddPullComment {
                        expected_head: None,
                        body: comment.body.clone(),
                        path: Some(comment.path.clone()),
                        line: Some(comment.line),
                        reply_to: None,
                    };
                    add_comment_at(forge, cwd, number, &request, expected).await?;
                    posted = true;
                }
                if (event == "approve" && !review.body.trim().is_empty())
                    || (event == "comment" && !review.body.is_empty())
                {
                    // The initial preflight covers the first write only.
                    if posted {
                        verify_review_head(forge, cwd, number, expected).await?;
                    }
                    call(forge, cwd, &["mr", "note", &id, "--message", &review.body]).await?;
                    posted = true;
                }
                if event == "approve" {
                    if posted {
                        verify_review_head(forge, cwd, number, expected).await?;
                    }
                    if let Some(sha) = expected {
                        let path = format!("projects/:id/merge_requests/{id}/approve");
                        call(
                            forge,
                            cwd,
                            &["api", "-X", "POST", &path, "-f", &format!("sha={sha}")],
                        )
                        .await
                        .map_err(|err| super::merge::head_moved(forge, err))?;
                    } else {
                        call(forge, cwd, &["mr", "approve", &id]).await?;
                    }
                }
                Ok(())
            }
            .await;
            return result.map_err(|err| {
                if posted {
                    CoreError::ReviewIncomplete
                } else {
                    err
                }
            });
        }
        Forge::Azure => return azure::submit_review(cwd, number, review).await,
        Forge::Forgejo if use_gt() => return forgejo::submit_review(cwd, number, review).await,
        _ => return Err(forge.unsupported("review")),
    }
    Ok(())
}

pub(super) fn joined(names: &[String]) -> Option<String> {
    (!names.is_empty()).then(|| names.join(","))
}

pub(super) fn valid_names(names: &[String]) -> Result<()> {
    if names
        .iter()
        .any(|name| name.is_empty() || name.starts_with('-') || name.contains(','))
    {
        return Err(CoreError::Invalid("That name is not valid.".into()));
    }
    Ok(())
}

pub async fn set_reviewers(
    forge: Forge,
    cwd: &Path,
    number: u64,
    change: &SetPullPeople,
) -> Result<()> {
    valid_names(&change.add)?;
    valid_names(&change.remove)?;
    let id = number.to_string();
    match forge {
        Forge::GitHub => {
            let mut args = vec!["pr", "edit", id.as_str()];
            let (add, remove) = (joined(&change.add), joined(&change.remove));
            if let Some(add) = &add {
                args.extend(["--add-reviewer", add]);
            }
            if let Some(remove) = &remove {
                args.extend(["--remove-reviewer", remove]);
            }
            call(forge, cwd, &args).await.map(|_| ())
        }
        Forge::GitLab => {
            let names: Vec<String> = change
                .add
                .iter()
                .map(|name| format!("+{name}"))
                .chain(change.remove.iter().map(|name| format!("-{name}")))
                .collect();
            let names = names.join(",");
            call(forge, cwd, &["mr", "update", &id, "--reviewer", &names])
                .await
                .map(|_| ())
        }
        Forge::Azure => azure::set_reviewers(cwd, number, change).await,
        Forge::Forgejo if use_gt() => forgejo::set_reviewers(cwd, number, change).await,
        _ => Err(forge.unsupported("change reviewers")),
    }
}

pub async fn set_labels(
    forge: Forge,
    cwd: &Path,
    number: u64,
    change: &SetPullPeople,
) -> Result<()> {
    valid_names(&change.add)?;
    valid_names(&change.remove)?;
    let id = number.to_string();
    let (add, remove) = (joined(&change.add), joined(&change.remove));
    let (program, add_flag, remove_flag) = match forge {
        Forge::GitHub => (["pr", "edit"], "--add-label", "--remove-label"),
        Forge::GitLab => (["mr", "update"], "--label", "--unlabel"),
        Forge::Azure => return azure::set_labels(cwd, number, change).await,
        Forge::Forgejo if use_gt() => return forgejo::set_labels(cwd, number, change).await,
        _ => return Err(forge.unsupported("change labels")),
    };
    let mut args = vec![program[0], program[1], id.as_str()];
    if let Some(add) = &add {
        args.extend([add_flag, add]);
    }
    if let Some(remove) = &remove {
        args.extend([remove_flag, remove]);
    }
    call(forge, cwd, &args).await.map(|_| ())
}

pub async fn reviewer_candidates(forge: Forge, cwd: &Path) -> Result<Vec<PullCandidate>> {
    let (args, name): (&[&str], &str) = match forge {
        Forge::GitHub => (
            &[
                "api",
                "--paginate",
                "repos/{owner}/{repo}/assignees?per_page=100",
            ],
            "login",
        ),
        Forge::GitLab => (
            &["api", "--paginate", "projects/:id/members/all?per_page=100"],
            "username",
        ),
        Forge::Azure => return azure::reviewer_candidates(cwd).await,
        Forge::Forgejo if use_gt() => return forgejo::reviewer_candidates(cwd).await,
        _ => return Err(forge.unsupported("list reviewers")),
    };
    Ok(call_pages(forge, cwd, args)
        .await?
        .iter()
        .map(|person| PullCandidate {
            name: field(person, name).to_owned(),
            description: optional(person, "name"),
        })
        .collect())
}

pub async fn label_candidates(forge: Forge, cwd: &Path) -> Result<Vec<PullCandidate>> {
    let value = match forge {
        Forge::GitHub => {
            call_json(
                forge,
                cwd,
                &[
                    "label",
                    "list",
                    "--limit",
                    "200",
                    "--json",
                    "name,description",
                ],
            )
            .await?
        }
        Forge::GitLab => call_json(forge, cwd, &["label", "list", "--output", "json"]).await?,
        Forge::Azure => return azure::label_candidates(cwd).await,
        Forge::Forgejo if use_gt() => return forgejo::label_candidates(cwd).await,
        _ => return Err(forge.unsupported("list labels")),
    };
    Ok(value
        .as_array()
        .into_iter()
        .flatten()
        .map(|label| PullCandidate {
            name: field(label, "name").to_owned(),
            description: optional(label, "description"),
        })
        .collect())
}
