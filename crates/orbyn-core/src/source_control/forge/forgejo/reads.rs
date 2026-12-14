//! Normalize Forgejo PRs without interpreting review summaries as threaded comments.

use super::super::{
    PullFilter,
    crew::is_commit,
    parse::{check_state, id_of, parse_pull, person},
    providers::github::{parse_github_file, parse_github_revision},
};
use super::{Repository, invalid_reply, too_large};
use crate::error::{CoreError, Result};
use crate::source_control::git::{patch_chunk_is_for, split_git_patch};
use crate::util::json::{field, optional};
use orbyn_contracts::{
    PullCheck, PullComment, PullConversation, PullFile, PullRequest, PullRequestDetail,
    PullRevision, PullThread, PullTimelineEvent,
};
use reqwest::Url;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

fn summary(repo: &Repository<'_>, value: &Value) -> Result<PullRequest> {
    let mut pull = parse_pull(value).ok_or_else(invalid_reply)?;
    let url = repo.browser_url(pull.number);
    if pull.number == 0 || !field(value, "html_url").eq_ignore_ascii_case(&url) {
        return Err(invalid_reply());
    }
    pull.url = url;
    pull.author = person(&value["user"]);
    pull.head = field(&value["head"], "ref").to_owned();
    pull.base = field(&value["base"], "ref").to_owned();
    if value["merged"] == true {
        pull.state = "merged".into();
    }
    Ok(pull)
}

pub(in super::super) async fn fetch_pull(cwd: &Path, number: u64) -> Result<PullRequest> {
    let repo = Repository::open(cwd).await?;
    summary(&repo, &repo.pull(number).await?)
}

pub(in super::super) async fn list_pulls(
    cwd: &Path,
    filter: &PullFilter,
) -> Result<Vec<PullRequest>> {
    let repo = Repository::open(cwd).await?;
    let state = match filter.state.as_str() {
        "merged" | "closed" => "closed",
        "open" | "" => "open",
        "all" => "all",
        _ => return Err(CoreError::Invalid("Unknown pull request state.".into())),
    };
    let mut pulls = Vec::new();
    let search = filter.search.as_ref().map(|s| s.to_lowercase());
    for page in 1..=super::MAX_PAGES {
        let rows = repo
            .array(&format!(
                "pulls?state={state}&sort=recentupdate&limit={}&page={page}",
                super::MAX_PAGE
            ))
            .await?;
        for value in &rows {
            let pull = summary(&repo, value)?;
            if (state == "closed" && pull.state != filter.state)
                || filter.head.as_ref().is_some_and(|h| *h != pull.head)
                || filter
                    .author
                    .as_deref()
                    .is_some_and(|a| Some(a) != pull.author.as_deref())
                || filter
                    .label
                    .as_ref()
                    .is_some_and(|l| !pull.labels.contains(l))
                || search
                    .as_ref()
                    .is_some_and(|s| !pull.title.to_lowercase().contains(s))
            {
                continue;
            }
            pulls.push(pull);
            if pulls.len() == 100 {
                return Ok(pulls);
            }
        }
        if rows.len() < super::MAX_PAGE {
            return Ok(pulls);
        }
    }
    Err(too_large())
}

pub(super) fn head(value: &Value) -> Result<&str> {
    let sha = field(&value["head"], "sha");
    if !is_commit(sha) {
        return Err(invalid_reply());
    }
    Ok(sha)
}

pub(super) async fn statuses(repo: &Repository<'_>, pull: &Value) -> Result<Vec<Value>> {
    let sha = head(pull)?;
    let rows = repo
        .pages(&format!("statuses/{sha}?sort=highestindex"))
        .await?;
    // Forgejo can return older pending rows first even with sort=highestindex.
    // Distinct updates may also share a timestamp. Compare IDs across all pages.
    let mut latest = BTreeMap::<String, (u64, Value)>::new();
    for row in rows {
        let key = optional(&row, "context").ok_or_else(invalid_reply)?;
        let id = row["id"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or_else(invalid_reply)?;
        if !row["status"].is_string() {
            return Err(invalid_reply());
        }
        if let Some((previous, status)) = latest.get(&key) {
            if *previous == id && status != &row {
                return Err(invalid_reply());
            }
            if *previous >= id {
                continue;
            }
        }
        latest.insert(key, (id, row));
    }
    Ok(latest.into_values().map(|(_, row)| row).collect())
}

pub(super) fn check_url(repo: &Repository<'_>, target: &str) -> Option<String> {
    if target.is_empty() {
        return None;
    }
    let url = Url::parse(&format!("{}/{}/", repo.base, repo.repo))
        .ok()?
        .join(target)
        .ok()?;
    (matches!(url.scheme(), "https" | "http")
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.to_string())
}

pub(in super::super) async fn pull_checks(
    cwd: &Path,
    number: u64,
    expected_head: Option<&str>,
) -> Result<Vec<PullCheck>> {
    let repo = Repository::open(cwd).await?;
    let pull = repo.pull(number).await?;
    let sha = head(&pull)?;
    if expected_head.is_some_and(|expected| !expected.eq_ignore_ascii_case(sha)) {
        return Err(CoreError::PullHeadChanged);
    }
    let mut checks: Vec<_> = statuses(&repo, &pull)
        .await?
        .into_iter()
        .map(|row| {
            let status = field(&row, "status");
            PullCheck {
                blocking: None,
                action_selector: None,
                can_view_log: None,
                can_rerun: None,
                name: field(&row, "context").to_owned(),
                state: if status == "warning" {
                    "neutral"
                } else {
                    check_state("", status)
                }
                .into(),
                description: optional(&row, "description"),
                url: check_url(&repo, field(&row, "target_url")),
                workflow: None,
            }
        })
        .collect();
    super::actions::annotate(&repo, &pull, &mut checks).await;
    if expected_head.is_some() && head(&repo.pull(number).await?)? != sha {
        return Err(CoreError::PullHeadChanged);
    }
    Ok(checks)
}

pub(in super::super) async fn open_dependencies(
    repo: &Repository<'_>,
    number: u64,
) -> Result<Vec<Option<u64>>> {
    match repo.pages(&format!("issues/{number}/dependencies")).await {
        Ok(rows) => Ok(rows
            .iter()
            .filter(|row| field(row, "state") != "closed")
            .map(|row| row["number"].as_u64().filter(|id| *id > 0))
            .collect()),
        Err(CoreError::NotFound(_)) => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

pub(in super::super) async fn pull_detail(cwd: &Path, number: u64) -> Result<PullRequestDetail> {
    let repo = Repository::open(cwd).await?;
    let value = repo.pull(number).await?;
    let pull = summary(&repo, &value)?;
    let comments_path = format!("issues/{number}/comments");
    let timeline_path = format!("issues/{number}/timeline");
    let (checks, comments, events, dependencies) = tokio::join!(
        statuses(&repo, &value),
        repo.array(&comments_path),
        repo.pages(&timeline_path),
        open_dependencies(&repo, number)
    );
    // A denied auxiliary read must not hide the PR itself or imply a green build.
    let auto_merge = pull.state == "open"
        && events
            .as_deref()
            .unwrap_or_default()
            .iter()
            .rev()
            .find_map(|event| match field(event, "type") {
                "pull_scheduled_merge" => Some(true),
                "pull_cancel_scheduled_merge" => Some(false),
                _ => None,
            })
            .unwrap_or(false);
    Ok(PullRequestDetail {
        forge: Some("forgejo".into()),
        capabilities: Some(
            [
                "comment",
                "review",
                "edit_comment",
                "react",
                "base",
                "maintainer_edits",
                "reviewers",
                "labels",
                "merge",
                "delete_after_merge",
            ]
            .into_iter()
            .chain(
                super::super::lifecycle::can_update_forgejo_branch(&repo, &value)
                    .then_some("update_branch"),
            )
            .map(str::to_owned)
            .collect(),
        ),
        pull,
        body: field(&value, "body").to_owned(),
        checks: json!(checks.ok()),
        comments: json!(comments.ok()),
        mergeable: match value["mergeable"].as_bool() {
            Some(false) => Some("conflicting".into()),
            Some(true) => match dependencies {
                Ok(open) if !open.is_empty() => Some("blocked".into()),
                Ok(_) => Some("mergeable".into()),
                Err(_) => Some("unknown".into()),
            },
            None => match dependencies {
                Ok(open) if !open.is_empty() => Some("blocked".into()),
                _ => None,
            },
        },
        reviewers: value["requested_reviewers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(person)
            .collect(),
        head_sha: optional(&value["head"], "sha").filter(|s| is_commit(s)),
        base_sha: optional(&value["base"], "sha").filter(|s| is_commit(s)),
        additions: value["additions"].as_u64(),
        deletions: value["deletions"].as_u64(),
        changed_files: value["changed_files"].as_u64(),
        maintainer_can_modify: value["allow_maintainer_edit"].as_bool(),
        auto_merge,
    })
}

fn comment(row: &Value, kind: &str) -> Result<PullComment> {
    let id = row["id"]
        .as_u64()
        .filter(|id| *id > 0)
        .ok_or_else(invalid_reply)?;
    let line = row["position"]
        .as_i64()
        .filter(|p| *p != 0)
        .map(i64::unsigned_abs);
    Ok(PullComment {
        id: id.to_string(),
        kind: kind.into(),
        author: person(&row["user"]),
        body: field(row, "body").to_owned(),
        created_at: optional(row, "created_at").or_else(|| optional(row, "submitted_at")),
        path: optional(row, "path"),
        line,
    })
}

pub(in super::super) async fn conversation(cwd: &Path, number: u64) -> Result<PullConversation> {
    let repo = Repository::open(cwd).await?;
    let mut comments = repo
        .array(&format!("issues/{number}/comments"))
        .await?
        .iter()
        .map(|row| comment(row, "issue"))
        .collect::<Result<Vec<_>>>()?;
    let reviews = repo.pages(&format!("pulls/{number}/reviews")).await?;
    let mut threads = Vec::new();
    let mut inline_requests = 0;
    for review in reviews {
        if matches!(field(&review, "state"), "PENDING" | "REQUEST_REVIEW") {
            continue;
        }
        let review_id = review["id"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or_else(invalid_reply)?;
        if !field(&review, "body").is_empty() {
            let mut summary = comment(&review, "review")?;
            // Review IDs inhabit a different namespace from issue comment IDs.
            summary.id = format!("review:{review_id}");
            comments.push(summary);
        }
        if review["comments_count"].as_u64() == Some(0) {
            continue;
        }
        inline_requests += 1;
        if inline_requests > 32 {
            return Err(too_large());
        }
        let path = format!("pulls/{number}/reviews/{review_id}/comments");
        for row in repo.array(&path).await? {
            if threads.len() >= 1000 {
                return Err(too_large());
            }
            let note = comment(&row, "review")?;
            threads.push(PullThread {
                id: note.id.clone(),
                resolved: row["resolver"].is_object(),
                path: note.path.clone(),
                line: note.line,
                comments: vec![note],
            });
        }
    }
    comments.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    Ok(PullConversation { comments, threads })
}

pub(in super::super) async fn timeline(cwd: &Path, number: u64) -> Result<Vec<PullTimelineEvent>> {
    let repo = Repository::open(cwd).await?;
    let rows = repo.pages(&format!("issues/{number}/timeline")).await?;
    Ok(rows
        .iter()
        .map(|row| PullTimelineEvent {
            id: id_of(row, "id"),
            kind: field(row, "type").to_owned(),
            actor: person(&row["user"]),
            created_at: optional(row, "created_at"),
            text: optional(row, "body")
                .or_else(|| optional(&row["label"], "name"))
                .or_else(|| optional(row, "new_title")),
        })
        .collect())
}

pub(in super::super) async fn pull_revisions(cwd: &Path, number: u64) -> Result<Vec<PullRevision>> {
    let repo = Repository::open(cwd).await?;
    let rows = repo
        .pages(&format!(
            "pulls/{number}/commits?files=false&verification=false"
        ))
        .await?;
    rows.iter()
        .map(|row| {
            let revision = parse_github_revision(row);
            if !is_commit(&revision.sha) {
                return Err(invalid_reply());
            }
            Ok(revision)
        })
        .collect()
}

// Forgejo's files JSON omits the patch. Use exact Git headers, never positional
// matching, as a binary, rename or a truncated patch can change the ordering.
pub(super) fn files(rows: &[Value], diff: &str) -> Result<Vec<PullFile>> {
    let patches: HashMap<_, _> = split_git_patch(diff.as_bytes())
        .into_iter()
        .filter_map(|chunk| {
            let header = chunk.split(|b| *b == b'\n').next()?;
            Some((std::str::from_utf8(header).ok()?, chunk))
        })
        .collect();
    rows.iter()
        .map(|row| {
            let mut file = parse_github_file(row);
            if file.path.is_empty() {
                return Err(invalid_reply());
            }
            let old = file.previous_path.as_deref().unwrap_or(&file.path);
            let header = format!("diff --git a/{old} b/{}", file.path);
            if let Some(chunk) = patches.get(header.as_str())
                && (file.previous_path.is_some() || patch_chunk_is_for(chunk, &file.path))
                && let Ok(body) = std::str::from_utf8(chunk)
                && let Some(index) = body.find("\n@@ ")
            {
                let patch = &body[index + 1..];
                if !row["additions"].is_number() {
                    file.additions = patch.lines().filter(|l| l.starts_with('+')).count() as u64;
                }
                if !row["deletions"].is_number() {
                    file.deletions = patch.lines().filter(|l| l.starts_with('-')).count() as u64;
                }
                file.patch = Some(patch.to_owned());
            }
            Ok(file)
        })
        .collect()
}

pub(in super::super) async fn pull_files(cwd: &Path, number: u64) -> Result<Vec<PullFile>> {
    let repo = Repository::open(cwd).await?;
    let before = repo.pull(number).await?;
    read_files(&repo, number, &before).await
}

pub(in super::super) async fn scoped_files(
    cwd: &Path,
    number: u64,
    expected_head: Option<&str>,
) -> Result<(Vec<PullFile>, Option<Value>)> {
    let repo = Repository::open(cwd).await?;
    let before = repo.pull(number).await?;
    let sha = head(&before)?;
    if expected_head.is_some_and(|expected| !expected.eq_ignore_ascii_case(sha)) {
        return Err(CoreError::PullHeadChanged);
    }
    let viewer = repo
        .request("GET", "user", None)
        .await
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());
    let rows = read_files(&repo, number, &before).await?;
    let current = Repository::open(cwd).await?;
    if current.user() != repo.user()
        || current.base() != repo.base()
        || current.repo() != repo.repo()
    {
        return Err(CoreError::PullHeadChanged);
    }
    let identity = viewer.and_then(|account| forgejo_scope(&repo, &before, &account));
    Ok((rows, identity))
}

pub(super) fn forgejo_scope(repo: &Repository<'_>, pull: &Value, viewer: &Value) -> Option<Value> {
    if !field(viewer, "login").eq_ignore_ascii_case(repo.user()) {
        return None;
    }
    let id = viewer["id"].as_u64().filter(|id| *id > 0)?;
    let repository = pull["base"]["repo"]["id"].as_u64().filter(|id| *id > 0)?;
    let base = optional(&pull["base"], "sha").filter(|sha| is_commit(sha))?;
    let destination = optional(&pull["base"], "ref")?;
    let source = optional(&pull["head"], "ref")?;
    Some(json!([
        "forgejo",
        repo.base(),
        repo.repo(),
        repository,
        id,
        source,
        destination,
        pull["head"]["sha"],
        base,
        pull["head"]["repo"]["id"]
    ]))
}

async fn read_files(repo: &Repository<'_>, number: u64, before: &Value) -> Result<Vec<PullFile>> {
    let sha = head(before)?;
    let rows = repo.pages(&format!("pulls/{number}/files")).await?;
    let diff = repo.raw(&format!("pulls/{number}.diff")).await?;
    let after = repo.pull(number).await?;
    if sha != head(&after)?
        || before["base"]["sha"] != after["base"]["sha"]
        || ["base", "head"].iter().any(|&side| {
            before[side]["ref"] != after[side]["ref"]
                || before[side]["repo"]["id"] != after[side]["repo"]["id"]
        })
    {
        return Err(CoreError::PullHeadChanged);
    }
    files(&rows, &diff)
}

pub(in super::super) async fn revision_files(cwd: &Path, sha: &str) -> Result<Vec<PullFile>> {
    if !is_commit(sha) {
        return Err(CoreError::Invalid("That is not a commit.".into()));
    }
    let repo = Repository::open(cwd).await?;
    let commit = repo.get(&format!("git/commits/{sha}?files=true")).await?;
    if field(&commit, "sha") != sha {
        return Err(invalid_reply());
    }
    let rows = commit["files"].as_array().ok_or_else(invalid_reply)?;
    let diff = repo.raw(&format!("git/commits/{sha}.diff")).await?;
    files(rows, &diff)
}
