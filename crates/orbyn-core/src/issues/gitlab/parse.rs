use super::client::unreadable;
use crate::error::{CoreError, Result};
use crate::issues::MAX_SCOPE_BYTES;
use crate::issues::frame::cut;
use crate::issues::query::{IssueQuery, StateFilter};
use orbyn_contracts::{
    IssueActivity, IssueActivityKind, IssueActor, IssueComment, IssueLabel, IssueReaction,
    IssueReactionCount, IssueState, IssueStateCategory, IssueSummary, TrackerKind,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(super) const MAX_PAGE: u32 = 1000;
pub(super) const MAX_TITLE: usize = 256;
/// GitLab's label ceiling, and the app's (`web/src/features/issues/edit.ts`, `LABEL_NAME_MAX`): a label travels by name,
/// so a read cuts to the same length the write allows.
pub(super) const MAX_LABEL: usize = 200;
pub(super) const MAX_LOGIN: usize = 80;
const MAX_URL: usize = 2048;
pub(super) const MAX_LABELS: usize = 100;
pub(super) const MAX_ASSIGNEES: usize = 50;
pub(super) const MAX_BODY_BYTES: usize = 64 * 1024;
pub(super) const MAX_COMMENTS: usize = 50;
const MAX_SEGMENTS: usize = 20;
pub(super) const MAX_AWARDS_PER_PAGE: usize = 100;
pub(super) const CANDIDATE_PAGE: usize = 100;
pub(super) const MAX_COLOR: usize = 32;
/// A project path as a person or a remote writes it: two to twenty plain segments, so it names one project
/// and nothing a request could be steered with.
pub(super) fn path_ok(path: &str) -> bool {
    let segments: Vec<&str> = path.split('/').collect();
    path.len() <= MAX_SCOPE_BYTES
        && (2..=MAX_SEGMENTS).contains(&segments.len())
        && segments.iter().all(|s| {
            !s.is_empty()
                && !s.starts_with(['-', '.'])
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        })
}

/// The scope as the single path segment GitLab wants: the `/`s inside it travel as `%2F`.
pub(super) fn project_segment(scope: &str) -> Result<String> {
    if path_ok(scope) {
        Ok(scope.replace('/', "%2F"))
    } else {
        Err(CoreError::Invalid(
            "A GitLab scope is a project path such as group/project.".into(),
        ))
    }
}

pub(super) fn key_ok(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 9 || !key.chars().all(|c| c.is_ascii_digit()) {
        return Err(CoreError::Invalid("A GitLab issue key is a number.".into()));
    }
    Ok(())
}

/// The path of a GitLab project from a git remote, when the remote is on the connection's host (docs/issues.md,
/// "Scope"). `host` is the stored connection host. The user name, port and a `.git` ending are dropped, and a
/// subgroup path keeps all its segments. A remote of any other host, or a path that names no project, is `None`.
pub(crate) fn gitlab_path_of_remote(url: &str, host: &str) -> Option<String> {
    let wanted = host.trim().strip_prefix("https://")?;
    let (wanted_authority, wanted_prefix) = wanted.split_once('/').unwrap_or((wanted, ""));
    let wanted_name = wanted_authority
        .rsplit_once(':')
        .map_or(wanted_authority, |(name, _)| name);
    if wanted_name.is_empty() {
        return None;
    }
    let url = url.trim();
    let (authority, path, prefixed) = if let Some(rest) = url
        .strip_prefix("https://")
        .map(|r| (r, true))
        .or_else(|| url.strip_prefix("ssh://").map(|r| (r, false)))
    {
        let (authority, path) = rest.0.split_once('/')?;
        (authority, path, rest.1)
    } else if url.contains("://") {
        return None;
    } else {
        let (authority, path) = url.split_once(':')?;
        (authority, path, false)
    };
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let name = authority.rsplit_once(':').map_or(authority, |(h, _)| h);
    if !name.eq_ignore_ascii_case(wanted_name) {
        return None;
    }
    let mut path = path.trim_matches('/');
    if prefixed && !wanted_prefix.is_empty() {
        path = path
            .strip_prefix(wanted_prefix.trim_matches('/'))?
            .strip_prefix('/')?;
    }
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    path_ok(path).then(|| path.to_owned())
}

/// What binds a cursor to its scope and filters: a cursor made for other ones does not verify.
pub(super) fn cursor_tag(scope: &str, query: &IssueQuery, page: u32) -> String {
    let state = match query.state {
        StateFilter::Open => "open",
        StateFilter::Closed => "closed",
        StateFilter::All => "all",
    };
    let labels = query.labels.join("\u{1f}");
    let assignee = format!("{:?}", query.assignee);
    let limit = query.limit.to_string();
    let page = page.to_string();
    // The order is part of the filter: a cursor issued for one order is not accepted for another.
    let sort = format!("{:?}", query.sort);
    let parts: [&str; 9] = [
        "gitlab-cursor",
        scope,
        state,
        &labels,
        &assignee,
        &query.text,
        &sort,
        &limit,
        &page,
    ];
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    hash.finalize()
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(super) fn cursor_for(scope: &str, query: &IssueQuery, page: u32) -> String {
    format!("{page}.{}", cursor_tag(scope, query, page))
}

/// The page this listing asks for: the first, or the one its cursor names. A cursor that was not issued for
/// this scope and these filters is refused.
pub(super) fn page_of(scope: &str, query: &IssueQuery) -> Result<u32> {
    let Some(cursor) = query.cursors.get(&format!("gitlab {scope}")) else {
        return Ok(1);
    };
    let refused = || {
        CoreError::Invalid("That page cursor was not issued for this project and filter.".into())
    };
    let (page, tag) = cursor.split_once('.').ok_or_else(refused)?;
    let page: u32 = page.parse().map_err(|_| refused())?;
    if !(2..=MAX_PAGE).contains(&page) || tag != cursor_tag(scope, query, page) {
        return Err(refused());
    }
    Ok(page)
}

pub(super) fn clip(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

pub(super) fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub(super) fn actor(value: &Value) -> Option<IssueActor> {
    value
        .get("username")
        .and_then(Value::as_str)
        .filter(|l| !l.is_empty())
        .map(|login| IssueActor {
            login: clip(login, MAX_LOGIN),
        })
}

/// The state a GitLab issue is in, in GitLab's own words. GitLab has one closed state and keeps no reason for it,
/// so a closed issue and the closed state its detail offers are the same name.
pub(super) fn named_state(closed: bool) -> IssueState {
    IssueState {
        category: if closed {
            IssueStateCategory::Closed
        } else {
            IssueStateCategory::Open
        },
        name: if closed { "Closed" } else { "Open" }.to_owned(),
        close_reason: None,
    }
}

/// The states a GitLab issue can move to (docs/issues.md, "Issue writes and list controls"): the two names a read
/// reports, so the state a closed issue shows is the one the detail offered.
pub(super) fn gitlab_states() -> Vec<IssueState> {
    vec![named_state(false), named_state(true)]
}

/// Whether this state name closes the issue. A name GitLab does not offer is refused rather than guessed at.
pub(super) fn closing(state: &str) -> Result<bool> {
    match state {
        "Open" => Ok(false),
        "Closed" => Ok(true),
        _ => Err(CoreError::Invalid(
            "That state is not one GitLab offers.".into(),
        )),
    }
}

/// One page of a candidates read, at GitLab's own page size.
pub(super) fn candidate_page(page: u32) -> [(&'static str, String); 2] {
    [
        ("per_page", CANDIDATE_PAGE.to_string()),
        ("page", page.to_string()),
    ]
}

pub(super) fn summary(host: &str, scope: &str, value: &Value) -> Option<IssueSummary> {
    let iid = value.get("iid").and_then(Value::as_u64)?;
    let closed = text(value, "state").eq_ignore_ascii_case("closed");
    let own_url = format!("{host}/{scope}/-/issues/{iid}");
    let web_url = text(value, "web_url");
    // An address the tracker gives is used only when it stays on the connection's host.
    let url = if web_url.len() <= MAX_URL && web_url.starts_with(&format!("{host}/")) {
        web_url
    } else {
        own_url
    };
    Some(IssueSummary {
        tracker: TrackerKind::Gitlab,
        scope: scope.to_owned(),
        key: iid.to_string(),
        display_key: format!("#{iid}"),
        title: clip(&text(value, "title"), MAX_TITLE),
        url,
        author: value.get("author").and_then(actor),
        state: named_state(closed),
        created_at: text(value, "created_at"),
        updated_at: text(value, "updated_at"),
        closed_at: Some(text(value, "closed_at")).filter(|t| !t.is_empty()),
        assignees: value
            .get("assignees")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(actor).take(MAX_ASSIGNEES).collect())
            .unwrap_or_default(),
        labels: value
            .get("labels")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .take(MAX_LABELS)
                    .map(|name| IssueLabel {
                        name: clip(name, MAX_LABEL),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        comment_count: value
            .get("user_notes_count")
            .and_then(Value::as_u64)
            .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX)),
    })
}

/// How many events one issue read keeps (docs/issues.md); a hostile answer is cut here again.
pub(super) const MAX_ACTIVITY: usize = 50;
/// How many state events one page of the read asks for.
pub(super) const ACTIVITY_PAGE: usize = 100;

/// The state changes in one `resource_state_events` answer: a close and a reopen, as GitLab's own timeline dates
/// them, in the order the answer lists them. Anything else GitLab records (merged, locked), an event of another
/// resource and an event nothing dates is not shown. GitLab keeps no reason for a close, so none is carried.
pub(super) fn activity(events: &[Value]) -> Vec<IssueActivity> {
    events
        .iter()
        .filter(|event| event.get("resource_type").and_then(Value::as_str) == Some("Issue"))
        .filter_map(|event| {
            let kind = match event.get("state").and_then(Value::as_str) {
                Some("closed") => IssueActivityKind::Closed,
                Some("reopened") => IssueActivityKind::Reopened,
                _ => return None,
            };
            let at = text(event, "created_at");
            if at.is_empty() {
                return None;
            }
            Some(IssueActivity {
                kind,
                actor: event.get("user").and_then(actor),
                at,
                close_reason: None,
            })
        })
        .collect()
}

/// The people's comments from these notes, oldest first. GitLab's system notes are events, not comments.
pub(super) fn user_comments(notes: &[Value], at_most: usize) -> Vec<IssueComment> {
    notes
        .iter()
        .filter(|n| n.get("system").and_then(Value::as_bool) != Some(true))
        .take(at_most)
        .map(|n| IssueComment {
            id: n
                .get("id")
                .and_then(Value::as_u64)
                .map(|id| id.to_string())
                .unwrap_or_default(),
            author: n.get("author").and_then(actor),
            body: cut(&text(n, "body"), crate::issues::frame::MAX_BODY_BYTES).to_owned(),
            created_at: text(n, "created_at"),
        })
        .collect()
}

pub(super) fn parse_json(body: &[u8]) -> Result<Value> {
    serde_json::from_slice(body).map_err(|_| unreadable())
}

/// GitLab's own name for one reaction, sent as `name=` on an award and returned as the reaction's word.
pub(super) fn award_name(reaction: IssueReaction) -> &'static str {
    match reaction {
        IssueReaction::ThumbsUp => "thumbsup",
        IssueReaction::ThumbsDown => "thumbsdown",
        IssueReaction::Laugh => "laughing",
        IssueReaction::Hooray => "tada",
        IssueReaction::Confused => "confused",
        IssueReaction::Heart => "heart",
        IssueReaction::Rocket => "rocket",
        IssueReaction::Eyes => "eyes",
    }
}

/// The awards in one answer, grouped by GitLab's own award name as counts. An award is listed only while somebody
/// holds it, so the counts are the person's own.
pub(super) fn reaction_counts(rows: &Value) -> Option<Vec<IssueReactionCount>> {
    let rows = rows.as_array()?;
    let mut counts: Vec<IssueReactionCount> = Vec::new();
    for row in rows {
        let Some(name) = row
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
        else {
            continue;
        };
        if let Some(count) = counts.iter_mut().find(|count| count.content == name) {
            count.count = count.count.saturating_add(1);
        } else {
            counts.push(IssueReactionCount {
                content: name.to_owned(),
                count: 1,
            });
        }
    }
    Some(counts)
}

/// A GitLab note id: a 64-bit numeric id, up to 19 digits (note ids are global and already ten digits today),
/// because an award is removed by the note's own award id path.
pub(super) fn note_id_ok(comment: &str) -> Result<()> {
    if comment.is_empty()
        || comment.len() > 19
        || !comment.chars().all(|c| c.is_ascii_digit())
        || comment.parse::<u64>().is_err()
    {
        return Err(CoreError::Invalid(
            "That comment id is not a GitLab note.".into(),
        ));
    }
    Ok(())
}

/// The sets of a stored issue that one read returns only in part, so a write that replaces one of them would drop what
/// lies past the cut.
#[derive(Default)]
pub(super) struct StoredClipped {
    /// The description is longer than [`MAX_BODY_BYTES`].
    pub(super) description: bool,
    /// The issue carries more than [`MAX_LABELS`] labels.
    pub(super) labels: bool,
    /// The issue carries more than [`MAX_ASSIGNEES`] assignees.
    pub(super) assignees: bool,
}

/// The assignee ids a create sends: a candidate id is the numeric user id on GitLab, never a login typed by hand.
pub(super) fn assignee_ids(assignees: &[String]) -> Result<Vec<u64>> {
    assignees
        .iter()
        .map(|id| {
            id.parse::<u64>().map_err(|_| {
                CoreError::Invalid("A GitLab assignee is a numeric candidate id.".into())
            })
        })
        .collect()
}

/// A GitLab template key as one path segment: the tracker's own keys are plain, and anything else is skipped
/// rather than steered into the path.
pub(super) fn template_segment(key: &str) -> Option<String> {
    (!key.is_empty()
        && key.len() <= 100
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)))
    .then(|| key.to_owned())
}
