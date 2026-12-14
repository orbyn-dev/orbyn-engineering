use super::parse::classify;
use super::payload::{
    actor, assignees_of, github_states, labels_of, reaction_counts, rest_state, text,
};
use crate::error::{CoreError, Result};
use crate::issues::MAX_TEMPLATE_BODY_BYTES;
use crate::issues::frame::cut;
use crate::issues::template::{MAX_TEMPLATE_NAME_CHARS, decoded, escaped_path, markdown_template};
use crate::source_control::forge::{Forge, call, call_input};
use orbyn_contracts::{
    IssueComment, IssueDetail, IssueReaction, IssueReactionCount, IssueSummary, IssueTemplate,
    TrackerKind,
};
use serde_json::Value;

/// The one issue a reaction is added to, by its GraphQL node id: `addReaction` takes a node id, never a number.
const ISSUE_NODE_QUERY: &str = "query OrbynIssueNode($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){issue(number:$number){id}}}";
/// Resolves a comment's node id to its own repository and issue number before a reaction mutation is sent.
const COMMENT_SCOPE_QUERY: &str = "query OrbynCommentScope($id:ID!){node(id:$id){__typename ... on IssueComment{issue{number repository{nameWithOwner}}}}}";
pub(super) fn unreadable() -> CoreError {
    CoreError::TrackerUnavailable("GitHub answered something unreadable.".into())
}

pub(super) fn parse_json(out: &str) -> Result<Value> {
    serde_json::from_str(out).map_err(|_| unreadable())
}

/// One `gh` read whose answer must be JSON.
pub(super) async fn run(cwd: &std::path::Path, args: &[String]) -> Result<Value> {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = call(Forge::GitHub, cwd, &refs).await.map_err(classify)?;
    parse_json(&out)
}

/// One GraphQL call through the person's `gh`. `gh api graphql` can exit zero while its answer holds an `errors`
/// array, so a refused mutation is read there and never mistaken for a success; the words are classified as every
/// other `gh` failure is and never passed on.
pub(super) async fn graphql(cwd: &std::path::Path, args: &[String]) -> Result<Value> {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = call(Forge::GitHub, cwd, &refs).await.map_err(classify)?;
    let value = parse_json(&out)?;
    if let Some(errors) = value
        .get("errors")
        .and_then(Value::as_array)
        .filter(|errors| !errors.is_empty())
    {
        let words: Vec<&str> = errors
            .iter()
            .filter_map(|error| error.get("message").and_then(Value::as_str))
            .collect();
        return Err(classify(CoreError::Git(words.join(" "))));
    }
    Ok(value)
}

/// A create whose outcome nobody saw: the issue may exist now, so the answer says so and nothing retries. A refusal
/// keeps its own meaning and changes nothing.
pub(super) fn possibly_created(error: CoreError) -> CoreError {
    match error {
        CoreError::TrackerUnavailable(_) => CoreError::TrackerUnavailable(
            "GitHub did not answer, so the issue was possibly created. Re-read the list before writing it again."
                .into(),
        ),
        other => other,
    }
}

/// The comment a REST answer stored: its node id as text (the numeric id when the reply has none), its author, its
/// body as GitHub kept it and when.
pub(super) fn stored_comment(value: &Value) -> Result<IssueComment> {
    // The node id is what a reaction takes; the REST reply also carries its numeric id, which can only name the
    // comment for an edit or a delete. A reply without a node id (an older shape) falls back to the numeric one.
    let id = value
        .get("node_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            value.get("id").and_then(|id| {
                id.as_u64()
                    .map(|id| id.to_string())
                    .or_else(|| id.as_str().map(str::to_owned))
            })
        })
        .filter(|id| !id.is_empty())
        .ok_or_else(unreadable)?;
    Ok(IssueComment {
        id,
        author: value.get("user").and_then(actor),
        body: text(value, "body"),
        created_at: text(value, "created_at"),
    })
}

/// A summary from the REST issue shape `POST /repos/{scope}/issues` answers with: the same fields as a read, in the
/// API's own spelling.
pub(super) fn rest_summary(scope: &str, value: &Value) -> Option<IssueSummary> {
    let number = value.get("number").and_then(Value::as_u64)?;
    Some(IssueSummary {
        tracker: TrackerKind::Github,
        scope: scope.to_owned(),
        key: number.to_string(),
        display_key: format!("#{number}"),
        title: text(value, "title"),
        url: text(value, "html_url"),
        author: value.get("user").and_then(actor),
        state: rest_state(value),
        created_at: text(value, "created_at"),
        updated_at: text(value, "updated_at"),
        closed_at: Some(text(value, "closed_at")).filter(|t| !t.is_empty()),
        assignees: assignees_of(value),
        labels: labels_of(value),
        comment_count: value
            .get("comments")
            .and_then(Value::as_u64)
            .map_or(0, |count| u32::try_from(count).unwrap_or(u32::MAX)),
    })
}

/// The issue a create just made, from the create's own answer: nothing is read again, so a successful create cannot
/// be reported as a failure. A new issue has no comments.
pub(super) fn created_detail(scope: &str, value: &Value) -> Result<IssueDetail> {
    let summary = rest_summary(scope, value).ok_or_else(unreadable)?;
    Ok(IssueDetail {
        summary,
        body: text(value, "body"),
        comments: Vec::new(),
        activity: Vec::new(),
        linked_pull_requests: Vec::new(),
        linked_threads: Vec::new(),
        reactions: None,
        states: Some(github_states()),
    })
}

/// One PATCH of the issue's own fields, the person's text in the body's field values and never in an argument. The
/// answer is not read here: the caller reads the issue back for the shape a detail read has.
pub(super) async fn patch_issue(
    cwd: &std::path::Path,
    scope: &str,
    key: &str,
    payload: &Value,
) -> Result<()> {
    let args: Vec<String> = vec![
        "api".to_owned(),
        "-X".to_owned(),
        "PATCH".to_owned(),
        format!("repos/{scope}/issues/{key}"),
        "--input".to_owned(),
        "-".to_owned(),
    ];
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    call_input(Forge::GitHub, cwd, &refs, &payload.to_string())
        .await
        .map_err(classify)?;
    Ok(())
}

/// The tracker's own word for one reaction, as its GraphQL `ReactionContent` spells it.
pub(super) fn reaction_content(reaction: IssueReaction) -> &'static str {
    match reaction {
        IssueReaction::ThumbsUp => "THUMBS_UP",
        IssueReaction::ThumbsDown => "THUMBS_DOWN",
        IssueReaction::Laugh => "LAUGH",
        IssueReaction::Hooray => "HOORAY",
        IssueReaction::Confused => "CONFUSED",
        IssueReaction::Heart => "HEART",
        IssueReaction::Rocket => "ROCKET",
        IssueReaction::Eyes => "EYES",
    }
}

/// A GitHub issue key is a number, checked before `gh` runs.
pub(super) fn key_ok(key: &str) -> Result<()> {
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_digit()) || key.len() > 9 {
        return Err(CoreError::Invalid("A GitHub issue key is a number.".into()));
    }
    Ok(())
}

pub(super) fn scope_ok(scope: &str) -> Result<()> {
    let ok = scope.split('/').count() == 2
        && scope.split('/').all(|p| {
            !p.is_empty()
                && !p.starts_with(['-', '.'])
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        });
    if ok {
        Ok(())
    } else {
        Err(CoreError::Invalid("A GitHub scope is owner/repo.".into()))
    }
}

/// The reactions `gh` reports for one issue, or `None` when this `gh` cannot say. It is a read of its own because
/// `reactionGroups` is a field an older `gh` does not know: naming it in the detail read would fail that whole call,
/// and the module's rule is that a field a tracker lacks becomes empty, never an error. Only the react answer carries
/// counts (docs/issues.md); a plain detail read does not ask for them.
pub(super) async fn optional_reactions(
    cwd: &std::path::Path,
    scope: &str,
    key: &str,
) -> Option<Vec<IssueReactionCount>> {
    let args: Vec<String> = [
        "issue",
        "view",
        key,
        "--repo",
        scope,
        "--json",
        "reactionGroups",
    ]
    .map(str::to_owned)
    .into();
    let value = run(cwd, &args).await.ok()?;
    reaction_counts(&value)
}

/// Refuses a comment node id that is not on this repository and issue: one read, made only when a reaction names a
/// comment. A node id from another issue or repository is `not_found` (the usual refusal wording) and no mutation is
/// sent, so such a reaction can never be written outside the connection's scope.
pub(super) async fn comment_belongs(
    cwd: &std::path::Path,
    scope: &str,
    key: &str,
    comment: &str,
) -> Result<()> {
    let args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "-f".to_owned(),
        format!("query={COMMENT_SCOPE_QUERY}"),
        "-f".to_owned(),
        format!("id={comment}"),
    ];
    let value = graphql(cwd, &args).await?;
    let refused = || CoreError::NotFound("issue".into());
    let node = value
        .pointer("/data/node")
        .filter(|node| !node.is_null())
        .ok_or_else(refused)?;
    let wants = key.parse::<u64>().map_err(|_| refused())?;
    let repository = node
        .pointer("/issue/repository/nameWithOwner")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let number = node.pointer("/issue/number").and_then(Value::as_u64);
    if node.get("__typename").and_then(Value::as_str) != Some("IssueComment")
        || number != Some(wants)
        || !repository.eq_ignore_ascii_case(scope)
    {
        return Err(refused());
    }
    Ok(())
}

/// The GraphQL node id of one issue: `addReaction` and `removeReaction` take a node id, never a number.
pub(super) async fn node_id(cwd: &std::path::Path, scope: &str, key: &str) -> Result<String> {
    let (owner, name) = scope
        .split_once('/')
        .ok_or_else(|| CoreError::Invalid("A GitHub scope is owner/repo.".into()))?;
    let args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "-f".to_owned(),
        format!("query={ISSUE_NODE_QUERY}"),
        "-f".to_owned(),
        format!("owner={owner}"),
        "-f".to_owned(),
        format!("name={name}"),
        "-F".to_owned(),
        format!("number={key}"),
    ];
    let value = graphql(cwd, &args).await?;
    value
        .pointer("/data/repository/issue/id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| CoreError::NotFound("issue".into()))
}

/// The folder a GitHub repository keeps its issue templates in, one file each (docs/issues.md, "As built"): the
/// contents API lists it and answers one file's body per markdown template.
pub(super) const TEMPLATE_DIR: &str = ".github/ISSUE_TEMPLATE";

/// The contents endpoint for one file of that listing, with every `/`-separated segment percent-encoded so that a
/// file name holding a `%`, a `#`, a `?` or a space still addresses the one file the listing named.
pub(super) fn contents_endpoint(scope: &str, path: &str) -> String {
    format!("repos/{scope}/contents/{}", escaped_path(path))
}

/// One markdown issue template from one contents answer: its file name as both its id and its fallback name, plus the
/// front matter's `name`, `about` and `labels` when the file carries them. `None` when the answer is not a base64 body
/// this reader can carry, so the read keeps the templates it can read rather than failing on the one it cannot.
pub(super) fn read_template(name: &str, file: &Value) -> Option<IssueTemplate> {
    if file.get("encoding").and_then(Value::as_str) != Some("base64") {
        return None;
    }
    let bytes = decoded(file.get("content").and_then(Value::as_str)?)?;
    let text = String::from_utf8_lossy(&bytes);
    let (header, body) = markdown_template(&text);
    Some(IssueTemplate {
        // The template's id is its file name: it is what a create names, and the same file answers the same id on
        // every read.
        id: name.to_owned(),
        name: header
            .name
            .unwrap_or_else(|| name.chars().take(MAX_TEMPLATE_NAME_CHARS).collect()),
        description: header.about,
        body: cut(body, MAX_TEMPLATE_BODY_BYTES).to_owned(),
        labels: header.labels,
    })
}
