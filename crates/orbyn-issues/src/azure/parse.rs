use super::client::unreadable;
use super::edit::state_of;
use crate::frame::{self, cut};
use crate::query::{AssigneeFilter, IssueQuery, IssueSort, StateFilter};
use orbyn_contracts::{
    IssueActivity, IssueActivityKind, IssueActor, IssueComment, IssueLabel, IssueReaction,
    IssueSummary, TrackerKind,
};
use orbyn_util::error::{CoreError, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The work items one listing page asks for, and the ids one `/workitems?ids=` read may name.
pub(super) const PAGE_LIMIT: usize = 50;
/// The deepest offset a cursor may name. WIQL has no offset, so a page is sliced from the first
/// `offset + page` ids; this bounds the offset only, not the number of pages a listing may walk.
pub(super) const MAX_OFFSET: u32 = 1000;
pub(super) const MAX_TITLE: usize = 256;
pub(super) const MAX_LABEL: usize = 200;
pub(super) const MAX_LOGIN: usize = 100;
pub(super) const MAX_STATE: usize = 100;
/// The timestamp fields are opaque text; the contract shows them, so they are cut like any other text.
pub(super) const MAX_DATE: usize = 64;
pub(super) const MAX_URL: usize = 2048;
pub(super) const MAX_LABELS: usize = 100;
/// The issue body kept (the same as a body the person may write, docs/issues.md). Comments keep the draft's 16 KiB.
pub(super) const MAX_BODY_BYTES: usize = 64 * 1024;
pub(super) const MAX_COMMENTS: usize = 50;
/// The most of a filter value WIQL embeds.
pub(super) const MAX_TEXT: usize = 200;
pub(super) const MAX_ASSIGNEE: usize = 320;
/// The closed `System.State` names, and the open ones for the record: an unknown state is open.
pub(super) const CLOSED_STATES: [&str; 5] = ["Closed", "Done", "Resolved", "Removed", "Completed"];
pub(super) const HEAD: &str = "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = @project AND [System.WorkItemType] <> 'Test Case'";
/// The WIQL ordering for each `sort` value, newest first.
pub(super) const fn order(sort: IssueSort) -> &'static str {
    match sort {
        IssueSort::Updated => " ORDER BY [System.ChangedDate] DESC",
        IssueSort::Created => " ORDER BY [System.CreatedDate] DESC",
    }
}
/// The only fields a listing asks for: exactly what `summary` maps, so a large description is never read.
pub(super) const LIST_FIELDS: &str = "System.Id,System.Title,System.State,System.CreatedBy,System.AssignedTo,System.CreatedDate,System.ChangedDate,System.Tags,Microsoft.VSTS.Common.ClosedDate";

/// The types a new work item is filed as, in the order a project that has them is preferred.
pub(super) const CREATE_TYPES: [&str; 3] = ["Issue", "Task", "Bug"];

/// The reactions Azure DevOps has, in the contract's words: it has six of the eight, on comments only.
pub(super) const REACTION_SET: &str = "thumbs_up, thumbs_down, laugh, hooray, confused, heart";

/// The work item ids one `/workitems?ids=` read may name, in order.
pub(super) fn id_batches(ids: &[u64]) -> Vec<&[u64]> {
    ids.chunks(PAGE_LIMIT).collect()
}

/// What binds a cursor to its scope and filters: a cursor made for other ones does not verify.
pub(super) fn cursor_tag(scope: &str, query: &IssueQuery, offset: u32) -> String {
    let state = match query.state {
        StateFilter::Open => "open",
        StateFilter::Closed => "closed",
        StateFilter::All => "all",
    };
    let labels = query.labels.join("\u{1f}");
    let assignee = format!("{:?}", query.assignee);
    let limit = query.limit.to_string();
    let offset = offset.to_string();
    // The order is part of the filter: a cursor issued for one order is not accepted for another.
    let sort = format!("{:?}", query.sort);
    let parts: [&str; 9] = [
        "azure-cursor",
        scope,
        state,
        &labels,
        &assignee,
        &query.text,
        &sort,
        &limit,
        &offset,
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

pub(super) fn cursor_for(scope: &str, query: &IssueQuery, offset: u32) -> String {
    format!("{offset}.{}", cursor_tag(scope, query, offset))
}

/// The offset this listing asks from: zero for the first page, or the one its cursor names. A cursor that was
/// not issued for this scope, these filters and this page size is refused, and so is one past the cap.
pub(super) fn offset_of(scope: &str, query: &IssueQuery) -> Result<u32> {
    let Some(cursor) = query.cursors.get(&format!("azure_devops {scope}")) else {
        return Ok(0);
    };
    let refused = || {
        CoreError::Invalid("That page cursor was not issued for this project and filter.".into())
    };
    let (offset, tag) = cursor.split_once('.').ok_or_else(refused)?;
    let offset: u32 = offset.parse().map_err(|_| refused())?;
    let page = query.limit.clamp(1, PAGE_LIMIT) as u32;
    if offset == 0
        || offset > MAX_OFFSET
        || !offset.is_multiple_of(page)
        || tag != cursor_tag(scope, query, offset)
    {
        return Err(refused());
    }
    Ok(offset)
}

/// A filter value as WIQL text: length-capped, with each single quote doubled, so it cannot leave the string
/// literal. The route already caps text at 200 bytes, a label at 200 and a login at 320 (`query.rs`); the
/// character cap here is a second guard for a source called directly. A control character is refused because
/// no filter this side builds carries one.
pub(super) fn filter_value(value: &str, max: usize, what: &str) -> Result<String> {
    if value.chars().any(char::is_control) {
        return Err(CoreError::Invalid(format!(
            "The {what} has control characters."
        )));
    }
    Ok(value
        .chars()
        .take(max)
        .collect::<String>()
        .replace('\'', "''"))
}

/// The WIQL for one listing: fixed text plus the filters, never a fragment from the tracker.
pub(super) fn wiql(query: &IssueQuery) -> Result<String> {
    let state = match query.state {
        StateFilter::Open => {
            let mut clauses = Vec::with_capacity(CLOSED_STATES.len());
            for closed in CLOSED_STATES {
                clauses.push(format!("[System.State] <> '{closed}'"));
            }
            format!(" AND ({})", clauses.join(" AND "))
        }
        StateFilter::Closed => {
            let mut clauses = Vec::with_capacity(CLOSED_STATES.len());
            for closed in CLOSED_STATES {
                clauses.push(format!("[System.State] = '{closed}'"));
            }
            format!(" AND ({})", clauses.join(" OR "))
        }
        StateFilter::All => String::new(),
    };
    let mut rest = String::new();
    if !query.text.is_empty() {
        let text = filter_value(&query.text, MAX_TEXT, "search text")?;
        // `System.Title` is a String field, so word search (`CONTAINS WORDS`) does not apply.
        rest.push_str(&format!(" AND [System.Title] CONTAINS '{text}'"));
    }
    for label in &query.labels {
        if label.trim().is_empty() {
            return Err(CoreError::Invalid(
                "An Azure DevOps label filter is empty.".into(),
            ));
        }
        let label = filter_value(label, MAX_LABEL, "label")?;
        rest.push_str(&format!(" AND [System.Tags] CONTAINS '{label}'"));
    }
    match &query.assignee {
        AssigneeFilter::Any => {}
        AssigneeFilter::Me => rest.push_str(" AND [System.AssignedTo] = @Me"),
        AssigneeFilter::Login(login) => {
            let login = filter_value(login, MAX_ASSIGNEE, "assignee")?;
            rest.push_str(&format!(" AND [System.AssignedTo] = '{login}'"));
        }
        AssigneeFilter::NoOne => {
            return Err(CoreError::Invalid(
                "Azure DevOps cannot filter for unassigned work items.".into(),
            ));
        }
    }
    Ok(format!("{HEAD}{state}{rest}{}", order(query.sort)))
}

pub(super) fn clip(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

/// How many events one work item read keeps (docs/issues.md), and how many revisions are read to find them.
pub(super) const MAX_ACTIVITY: usize = 50;
/// One revisions page, and the most pages one read walks (2000 revisions).
pub(super) const REVISIONS_PAGE: usize = 200;
pub(super) const MAX_REVISION_PAGES: usize = 10;

/// The close and reopen events in a work item's revisions, which Azure DevOps lists oldest first: an event is a
/// revision whose `System.State` is closed where the one before it was open, or open where it was closed. Closed
/// is the reader's own rule (the work item type's state categories, then the state name); the first revision has
/// nothing before it, so it is no event. Actor and time are the revision's `System.ChangedBy` and
/// `System.ChangedDate`; Azure DevOps keeps no close reason, so none is carried. The newest 50 are kept, oldest
/// first.
pub(super) fn activity(revisions: &[Value], closed: impl Fn(&str) -> bool) -> Vec<IssueActivity> {
    let mut events = Vec::new();
    let mut was_closed: Option<bool> = None;
    for revision in revisions {
        let fields = revision.get("fields");
        let Some(state) = fields
            .and_then(|fields| fields.get("System.State"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let now_closed = closed(state);
        let before = was_closed.replace(now_closed);
        let at = fields
            .map(|fields| clip(&text(fields, "System.ChangedDate"), MAX_DATE))
            .unwrap_or_default();
        if before.is_none_or(|before| before == now_closed) || at.is_empty() {
            continue;
        }
        events.push(IssueActivity {
            kind: if now_closed {
                IssueActivityKind::Closed
            } else {
                IssueActivityKind::Reopened
            },
            actor: fields
                .and_then(|fields| fields.get("System.ChangedBy"))
                .and_then(actor),
            at,
            close_reason: None,
        });
    }
    let skip = events.len().saturating_sub(MAX_ACTIVITY);
    events.drain(..skip);
    events
}

pub(super) fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// The login of a plain-string identity: `Name <email>` keeps only the address, and anything else is kept as
/// it is.
pub(super) fn address_of(text: &str) -> &str {
    let text = text.trim();
    if let Some(open) = text.rfind('<')
        && let Some(close) = text[open..].find('>').map(|end| open + end)
        && open + 1 < close
    {
        let inside = text[open + 1..close].trim();
        if !inside.is_empty() {
            return inside;
        }
    }
    text
}

/// The identity in an Azure DevOps field: `uniqueName` (the login), `displayName` as its fallback, or a plain
/// string on an older or proxied answer. An empty `uniqueName` falls back too.
pub(super) fn actor(value: &Value) -> Option<IssueActor> {
    let raw = if let Some(text) = value.as_str() {
        address_of(text)
    } else {
        value
            .get("uniqueName")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .or_else(|| value.get("displayName").and_then(Value::as_str))?
    };
    (!raw.is_empty()).then(|| IssueActor {
        login: clip(raw, MAX_LOGIN),
    })
}

pub(super) fn labels(fields: &Value) -> Vec<IssueLabel> {
    fields
        .get("System.Tags")
        .and_then(Value::as_str)
        .map(|tags| {
            tags.split(';')
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .take(MAX_LABELS)
                .map(|tag| IssueLabel {
                    name: clip(tag, MAX_LABEL),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn assignees(fields: &Value) -> Vec<IssueActor> {
    // Azure DevOps has one `System.AssignedTo`, not a list.
    fields
        .get("System.AssignedTo")
        .and_then(actor)
        .into_iter()
        .collect()
}

/// A work item object with exactly the fields the reader uses: a numeric `id` and a `fields` object. Anything
/// else is refused, so a wrong shape is not half read.
pub(super) fn checked_item(value: &Value) -> Result<&Value> {
    if value.get("id").and_then(Value::as_u64).is_none()
        || !value.get("fields").is_some_and(Value::is_object)
    {
        return Err(unreadable());
    }
    Ok(value)
}

pub(super) fn summary(host: &str, base: &str, scope: &str, value: &Value) -> Result<IssueSummary> {
    let item = checked_item(value)?;
    let id = item
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(unreadable)?;
    let fields = item.get("fields").ok_or_else(unreadable)?;
    let state = fields
        .get("System.State")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let own_url = format!("{host}{base}/_workitems/edit/{id}");
    let web_url = item
        .get("_links")
        .and_then(|links| links.get("html"))
        .and_then(|html| html.get("href"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    // An address the tracker gives is used only when it stays on the connection's host.
    let url = if web_url.len() <= MAX_URL && web_url.starts_with(&format!("{host}/")) {
        web_url.to_owned()
    } else {
        own_url
    };
    Ok(IssueSummary {
        tracker: TrackerKind::AzureDevops,
        scope: scope.to_owned(),
        key: id.to_string(),
        display_key: format!("#{id}"),
        title: clip(&text(fields, "System.Title"), MAX_TITLE),
        url,
        author: fields.get("System.CreatedBy").and_then(actor),
        state: state_of(state),
        created_at: clip(&text(fields, "System.CreatedDate"), MAX_DATE),
        updated_at: clip(&text(fields, "System.ChangedDate"), MAX_DATE),
        closed_at: Some(clip(
            &text(fields, "Microsoft.VSTS.Common.ClosedDate"),
            MAX_DATE,
        ))
        .filter(|closed| !closed.is_empty()),
        assignees: assignees(fields),
        labels: labels(fields),
        comment_count: 0,
    })
}

/// The people's comments from this answer, first 50. `text` is plain text or markdown, not HTML, so it is
/// kept as it is and only cut; `id` falls back to `commentId` in the preview shape.
pub(super) fn comments_from(value: &Value) -> Result<Vec<IssueComment>> {
    let rows = value
        .get("comments")
        .and_then(Value::as_array)
        .ok_or_else(unreadable)?;
    Ok(rows
        .iter()
        .take(MAX_COMMENTS)
        .map(|comment| IssueComment {
            id: comment
                .get("id")
                .and_then(Value::as_u64)
                .or_else(|| comment.get("commentId").and_then(Value::as_u64))
                .map(|id| id.to_string())
                .unwrap_or_default(),
            author: comment.get("createdBy").and_then(actor),
            body: cut(
                comment
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                frame::MAX_BODY_BYTES,
            )
            .to_owned(),
            created_at: clip(&text(comment, "createdDate"), MAX_DATE),
        })
        .collect())
}

/// The tag name of one `<...>` body, lower case, without attributes or a closing slash.
pub(super) fn tag_name(tag: &str) -> String {
    tag.trim_start_matches('/')
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

pub(super) fn decode_entities(text: &str, out: &mut String) {
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp..];
        // Look ahead at most ten bytes for the `;`; never rescan the rest of the answer.
        let bytes = after.as_bytes();
        let limit = (bytes.len() - 1).min(10);
        let decoded = (1..=limit).find(|at| bytes[*at] == b';').and_then(|end| {
            let ch = match &after[1..end] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" | "#39" | "#x27" => '\'',
                "nbsp" => ' ',
                _ => return None,
            };
            Some((end, ch))
        });
        match decoded {
            Some((end, ch)) => {
                out.push(ch);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
}

/// A small, safe HTML-to-text reduction for descriptions: tags are dropped, `<br>` and the ends of blocks
/// become line breaks, `script`/`style` bodies and comments are dropped, and the few entities above are decoded.
/// It never interprets the result again, so an entity that spells `<script` stays text. A `<` that is not
/// followed by an ASCII letter, `/` or `!` is text (so `1 < 2 and 3 > 0` survives); a `<` without a `>` is
/// text too. The scan is linear: the input is lowercased once, entity lookahead is capped, and each search
/// advances past the part it consumed.
pub(super) fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len().min(4096));
    // ASCII lowercasing keeps byte offsets, so this copy can be searched while `html` is still read.
    let lower = html.to_ascii_lowercase();
    let mut rest = html;
    let mut from = 0;
    while let Some(offset) = rest.find('<') {
        decode_entities(&rest[..offset], &mut out);
        let at = from + offset;
        let after = &rest[offset..];
        let starts_tag = after
            .as_bytes()
            .get(1)
            .is_some_and(|next| next.is_ascii_alphabetic() || matches!(next, b'/' | b'!'));
        if !starts_tag {
            out.push('<');
            rest = &after[1..];
            from = at + 1;
            continue;
        }
        if let Some(comment) = after.strip_prefix("<!--") {
            match comment.find("-->") {
                Some(end) => {
                    rest = &comment[end + 3..];
                    from = at + 4 + end + 3;
                }
                None => return finish_text(out),
            }
            continue;
        }
        let Some(gt) = after.find('>') else {
            decode_entities(after, &mut out);
            return finish_text(out);
        };
        let tag = &after[1..gt];
        let name = tag_name(tag);
        if name == "script" || name == "style" {
            let close = if name == "script" {
                "</script"
            } else {
                "</style"
            };
            if let Some(start) = lower[at..].find(close)
                && let Some(end) = lower[at + start..].find('>')
            {
                rest = &html[at + start + end + 1..];
                from = at + start + end + 1;
                continue;
            }
            return finish_text(out);
        }
        let line_break = name == "br"
            || matches!(
                name.as_str(),
                "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
            ) && tag.trim_start().starts_with('/');
        if line_break {
            out.push('\n');
        }
        rest = &after[gt + 1..];
        from = at + gt + 1;
    }
    decode_entities(rest, &mut out);
    finish_text(out)
}

pub(super) fn finish_text(mut out: String) -> String {
    while out.ends_with('\n') {
        out.pop();
    }
    out.trim().to_owned()
}

/// Azure DevOps' own reaction name for one contract reaction, when it has it. None is mapped to a near one.
pub(super) fn reaction_type(reaction: IssueReaction) -> Option<&'static str> {
    match reaction {
        IssueReaction::ThumbsUp => Some("like"),
        IssueReaction::ThumbsDown => Some("dislike"),
        IssueReaction::Laugh => Some("smile"),
        IssueReaction::Hooray => Some("hooray"),
        IssueReaction::Confused => Some("confused"),
        IssueReaction::Heart => Some("heart"),
        IssueReaction::Rocket | IssueReaction::Eyes => None,
    }
}

/// The comment a comment-create reply stored: its numeric id, the person who wrote it, the text Azure kept and when.
pub(super) fn stored_comment(value: &Value) -> Result<IssueComment> {
    let id = value
        .get("id")
        .and_then(Value::as_u64)
        .map(|id| id.to_string())
        .ok_or_else(unreadable)?;
    let author = value.get("createdBy").and_then(|who| {
        who.get("uniqueName")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .or_else(|| who.get("displayName").and_then(Value::as_str))
            .filter(|name| !name.is_empty())
            .map(|name| IssueActor {
                login: clip(address_of(name), MAX_LOGIN),
            })
    });
    Ok(IssueComment {
        id,
        author,
        body: cut(&text(value, "text"), frame::MAX_BODY_BYTES).to_owned(),
        created_at: clip(&text(value, "createdDate"), MAX_DATE),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stored_comment_clips_body_to_16kib_and_created_at_to_max_date() {
        let body = "a".repeat(frame::MAX_BODY_BYTES + 10_000);
        let date = "2026-12-04T10:00:00Z".to_owned() + &"x".repeat(MAX_DATE);
        let parsed = stored_comment(&json!({
            "id": 7,
            "text": body,
            "createdDate": date,
            "createdBy": { "displayName": "Ada" }
        }))
        .unwrap();
        assert_eq!(parsed.body.len(), frame::MAX_BODY_BYTES);
        assert_eq!(parsed.created_at.len(), MAX_DATE);
    }
}
