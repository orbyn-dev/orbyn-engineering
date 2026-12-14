use super::client::unreadable;
use crate::error::{CoreError, Result};
use crate::issues::MAX_SCOPE_BYTES;
use crate::issues::frame::cut;
use crate::issues::query::{IssueQuery, StateFilter};
use orbyn_contracts::{
    IssueActivity, IssueActivityKind, IssueActor, IssueComment, IssueLabel, IssueReaction,
    IssueReactionCount, IssueState, IssueStateCategory, IssueSummary, TrackerKind,
};
use reqwest::Url;
use reqwest::header::HeaderMap;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(super) const MAX_PAGE: u32 = 1000;
/// Forgejo's own default and maximum page size.
pub(super) const PAGE_LIMIT: usize = 50;
pub(super) const MAX_TITLE: usize = 256;
pub(super) const MAX_LABEL: usize = 200;
pub(super) const MAX_LOGIN: usize = 100;
pub(super) const MAX_URL: usize = 2048;
pub(super) const MAX_LABELS: usize = 100;
pub(super) const MAX_ASSIGNEES: usize = 50;
/// The issue body kept (the same as a body the person may write, docs/issues.md). Comments keep the draft's 16 KiB.
pub(super) const MAX_BODY_BYTES: usize = 64 * 1024;
pub(super) const MAX_COMMENTS: usize = 50;
/// Labels are resolved by name against the repository's own, a page at a time.
pub(super) const LABEL_PAGE: usize = 50;
pub(super) const MAX_LABEL_PAGES: u32 = 5;
pub(super) const MAX_REACTION_PAGES: u32 = 2;
/// The folders a repository keeps its issue templates in, in the order Forgejo itself looks: the new `.forgejo`
/// custom folder first, then `.gitea`, `.github` and `docs`, each under either spelling of the folder name it documents
/// (docs/issues.md, "As built (#1548)"). The first one that exists, which is the first whose listing answers, is the
pub(super) const MAX_CANDIDATES: usize = 200;
/// Forgejo's own maximum page size, and the pages one candidates read takes (four cover the 200).
pub(super) const CANDIDATE_PAGE: usize = PAGE_LIMIT;
pub(super) const CANDIDATE_PAGES: u32 = 4;
/// A label colour is a short hex word; anything longer is the tracker's text and is cut like the rest.
pub(super) const MAX_COLOR: usize = 32;
/// The one sentence a write built from a partly read Forgejo issue is refused with, whatever set lies past the cut
/// (docs/issues.md, "Forgejo as built"): a body, a label set and an assignee set are refused the same way.
pub(super) const CLIPPED_READ_REFUSAL: &str = "This Forgejo issue is longer than one read, so Orbyn only has part of it: writing it back would drop the rest. Change it in Forgejo.";

pub(super) const MAX_ACTIVITY: usize = 50;

/// One owner or repository name: plain enough that a request cannot be steered with it.
pub(super) fn segment_ok(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.starts_with(['-', '.'])
        && segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// The `owner` and `repo` path segments of a scope. Forgejo has no subgroups, so it is exactly two segments,
/// and each is validated to plain characters, so nothing needs percent-encoding.
pub(super) fn repository(scope: &str) -> Result<(String, String)> {
    let segments: Vec<&str> = scope.split('/').collect();
    if scope.len() <= MAX_SCOPE_BYTES
        && segments.len() == 2
        && segments.iter().all(|s| segment_ok(s))
    {
        Ok((segments[0].to_owned(), segments[1].to_owned()))
    } else {
        Err(CoreError::Invalid("A Forgejo scope is owner/repo.".into()))
    }
}

pub(super) fn key_ok(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 9 || !key.chars().all(|c| c.is_ascii_digit()) {
        return Err(CoreError::Invalid(
            "A Forgejo issue key is a number.".into(),
        ));
    }
    Ok(())
}

/// The `owner/repo` of a Forgejo project from a git remote, when the remote is on the connection's host
/// (docs/issues.md, "Scope"). `host` is the stored connection host. The user name, port and a `.git` ending are
/// dropped, and Forgejo has no subgroups: only exactly two path segments name a repository. A remote of any
/// other host, or a path that names no repository, is `None`.
pub(crate) fn forgejo_path_of_remote(url: &str, host: &str) -> Option<String> {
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
    let (owner, repo) = path.split_once('/')?;
    if repo.contains('/') || !segment_ok(owner) || !segment_ok(repo) {
        return None;
    }
    Some(format!("{owner}/{repo}"))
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
        "forgejo-cursor",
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
    let Some(cursor) = query.cursors.get(&format!("forgejo {scope}")) else {
        return Ok(1);
    };
    let refused = || {
        CoreError::Invalid("That page cursor was not issued for this repository and filter.".into())
    };
    let (page, tag) = cursor.split_once('.').ok_or_else(refused)?;
    let page: u32 = page.parse().map_err(|_| refused())?;
    if !(2..=MAX_PAGE).contains(&page) || tag != cursor_tag(scope, query, page) {
        return Err(refused());
    }
    Ok(page)
}

/// Where one `Link` entry's parameters end: the first comma outside a quoted string.
pub(super) fn entry_end(params: &str) -> usize {
    let mut in_quotes = false;
    for (index, ch) in params.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => return index,
            _ => {}
        }
    }
    params.len()
}

/// The `<url>; rel="..."` entries of one `Link` header, read independently. A comma inside a URL stays in that
/// entry, and a malformed entry is skipped rather than swallowing a later one.
pub(super) fn link_entries(text: &str) -> Vec<(&str, &str)> {
    let mut entries = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        let close = after.find('>');
        // A second `<` before the `>` means this URL never closed: skip to that later entry.
        if let Some(another) = after.find('<')
            && close.is_none_or(|close| another < close)
        {
            rest = &after[another..];
            continue;
        }
        let Some(close) = close else {
            break;
        };
        let url = &after[..close];
        let tail = &after[close + 1..];
        let end = entry_end(tail);
        entries.push((url, &tail[..end]));
        if end == tail.len() {
            break;
        }
        rest = &tail[end + 1..];
    }
    entries
}

/// The page `Link` names as next, when Forgejo sent one. Only the integer `page` query of that entry is used.
pub(super) fn next_page_from_link(headers: &HeaderMap) -> Option<u32> {
    for header in headers.get_all("link").iter() {
        let Ok(text) = header.to_str() else {
            continue;
        };
        for (target, params) in link_entries(text) {
            let is_next = params.split(';').any(|param| {
                let (name, value) = param.trim().split_once('=').unwrap_or((param.trim(), ""));
                name.trim().eq_ignore_ascii_case("rel")
                    && value
                        .trim()
                        .trim_matches('"')
                        .split_whitespace()
                        .any(|rel| rel.eq_ignore_ascii_case("next"))
            });
            if !is_next {
                continue;
            }
            let Ok(url) = Url::parse(target) else {
                continue;
            };
            if let Some(page) = url
                .query_pairs()
                .find(|(key, _)| key == "page")
                .and_then(|(_, page)| page.parse::<u32>().ok())
            {
                return Some(page);
            }
        }
    }
    None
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
        .get("login")
        .and_then(Value::as_str)
        .filter(|login| !login.is_empty())
        .map(|login| IssueActor {
            login: clip(login, MAX_LOGIN),
        })
}

/// The state a Forgejo issue is in, in Forgejo's own words. Forgejo has one closed state and keeps no reason for it,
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

/// The states a Forgejo issue can move to (docs/issues.md, "Issue writes and list controls"): the two names a read
/// reports, so the state a closed issue shows is the one the detail offered.
pub(super) fn forgejo_states() -> Vec<IssueState> {
    vec![named_state(false), named_state(true)]
}

/// Whether this state name closes the issue. A name Forgejo does not offer is refused rather than guessed at.
pub(super) fn closing(state: &str) -> Result<bool> {
    match state {
        "Open" => Ok(false),
        "Closed" => Ok(true),
        _ => Err(CoreError::Invalid(
            "That state is not one Forgejo offers.".into(),
        )),
    }
}

/// One page of a candidates read, at Forgejo's own page size.
pub(super) fn candidate_page(page: u32) -> [(&'static str, String); 2] {
    [
        ("page", page.to_string()),
        ("limit", CANDIDATE_PAGE.to_string()),
    ]
}

/// The assignee logins an edit sends: Forgejo addresses a person by login, so a candidate id is its login and a
/// value that is not a plain login is refused rather than sent.
pub(super) fn assignee_logins(assignees: &[String]) -> Result<Vec<String>> {
    assignees
        .iter()
        .map(|login| {
            if login.len() > MAX_LOGIN || !segment_ok(login) {
                return Err(CoreError::Invalid(
                    "A Forgejo assignee is a candidate login.".into(),
                ));
            }
            Ok(login.clone())
        })
        .collect()
}

/// The sets of a stored issue that one read returns only in part, so a write that replaces one of them would drop what
/// lies past the cut.
#[derive(Default)]
pub(super) struct StoredClipped {
    /// The body is longer than [`MAX_BODY_BYTES`].
    pub(super) body: bool,
    /// The issue carries more than [`MAX_LABELS`] labels.
    pub(super) labels: bool,
    /// The issue carries more than [`MAX_ASSIGNEES`] assignees.
    pub(super) assignees: bool,
}

pub(super) fn summary(host: &str, scope: &str, value: &Value) -> Option<IssueSummary> {
    // `type=issues` asks Forgejo to leave pull requests out, and a row that carries one anyway is not an issue.
    if value
        .get("pull_request")
        .is_some_and(|pull| !pull.is_null())
    {
        return None;
    }
    let number = value.get("number").and_then(Value::as_u64)?;
    let closed = text(value, "state").eq_ignore_ascii_case("closed");
    let own_url = format!("{host}/{scope}/issues/{number}");
    let web_url = text(value, "html_url");
    // An address the tracker gives is used only when it stays on the connection's host.
    let url = if web_url.len() <= MAX_URL && web_url.starts_with(&format!("{host}/")) {
        web_url
    } else {
        own_url
    };
    Some(IssueSummary {
        tracker: TrackerKind::Forgejo,
        scope: scope.to_owned(),
        key: number.to_string(),
        display_key: format!("#{number}"),
        title: clip(&text(value, "title"), MAX_TITLE),
        url,
        author: value.get("user").and_then(actor),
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
                    .filter_map(|label| label.get("name").and_then(Value::as_str))
                    .take(MAX_LABELS)
                    .map(|name| IssueLabel {
                        name: clip(name, MAX_LABEL),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        comment_count: value
            .get("comments")
            .and_then(Value::as_u64)
            .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX)),
    })
}

/// How many events one issue read keeps (docs/issues.md); a hostile answer is cut here again.
pub(super) fn activity(entries: &[Value]) -> Vec<IssueActivity> {
    entries
        .iter()
        .filter_map(|entry| {
            let kind = match entry.get("type").and_then(Value::as_str) {
                Some("close") => IssueActivityKind::Closed,
                Some("reopen") => IssueActivityKind::Reopened,
                _ => return None,
            };
            let at = text(entry, "created_at");
            if at.is_empty() {
                return None;
            }
            Some(IssueActivity {
                kind,
                actor: entry.get("user").and_then(actor),
                at,
                close_reason: None,
            })
        })
        .collect()
}

/// The people's comments from this answer, oldest first as Forgejo returns them.
pub(super) fn comments_from(rows: &[Value]) -> Vec<IssueComment> {
    rows.iter()
        .take(MAX_COMMENTS)
        .map(|comment| IssueComment {
            id: comment
                .get("id")
                .and_then(Value::as_u64)
                .map(|id| id.to_string())
                .unwrap_or_default(),
            author: comment.get("user").and_then(actor),
            body: cut(&text(comment, "body"), crate::issues::frame::MAX_BODY_BYTES).to_owned(),
            created_at: text(comment, "created_at"),
        })
        .collect()
}

pub(super) fn parse_value(body: &[u8]) -> Result<Value> {
    serde_json::from_slice(body).map_err(|_| unreadable())
}

/// Forgejo's own content word for one reaction, sent as `content` and returned as the reaction's word.
pub(super) fn content_word(reaction: IssueReaction) -> &'static str {
    match reaction {
        IssueReaction::ThumbsUp => "+1",
        IssueReaction::ThumbsDown => "-1",
        IssueReaction::Laugh => "laugh",
        IssueReaction::Hooray => "hooray",
        IssueReaction::Confused => "confused",
        IssueReaction::Heart => "heart",
        IssueReaction::Rocket => "rocket",
        IssueReaction::Eyes => "eyes",
    }
}

/// The reactions in these rows, grouped by Forgejo's own content word as counts. Only the people who reacted are
/// listed, so a word with nobody behind it is never reported.
pub(super) fn reaction_counts(rows: &[Value]) -> Option<Vec<IssueReactionCount>> {
    let mut counts: Vec<IssueReactionCount> = Vec::new();
    for row in rows {
        let Some(word) = row
            .get("content")
            .and_then(Value::as_str)
            .filter(|word| !word.is_empty())
        else {
            continue;
        };
        if let Some(count) = counts.iter_mut().find(|count| count.content == word) {
            count.count = count.count.saturating_add(1);
        } else {
            counts.push(IssueReactionCount {
                content: word.to_owned(),
                count: 1,
            });
        }
    }
    Some(counts)
}

/// A Forgejo comment id: a 64-bit numeric id, up to 19 digits, because that number is what its reaction path
/// takes.
pub(super) fn comment_id(comment: &str) -> Result<u64> {
    let invalid = || CoreError::Invalid("That comment id is not a Forgejo comment.".into());
    if comment.len() > 19 || !comment.bytes().all(|c| c.is_ascii_digit()) {
        return Err(invalid());
    }
    comment.parse::<u64>().map_err(|_| invalid())
}
