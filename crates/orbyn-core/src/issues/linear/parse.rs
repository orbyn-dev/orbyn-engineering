use super::edit::state_of;
use crate::error::{CoreError, Result};
use crate::issues::frame::{self, cut};
use crate::issues::host::validate_host;
use crate::issues::query::{AssigneeFilter, IssueQuery, IssueSort, StateFilter};
use orbyn_contracts::{
    IssueActivity, IssueActivityKind, IssueActor, IssueComment, IssueReaction, IssueReactionCount,
    IssueStateCategory, IssueSummary, TrackerKind,
};
use reqwest::Url;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The one Linear origin. The API endpoint is `{host}/graphql`.
pub(super) const LINEAR_HOST: &str = "https://api.linear.app";
/// The most issues one page asks for; the service caps a listing at 100.
pub(super) const MAX_PAGE: usize = 100;
pub(super) const MAX_TITLE: usize = 256;
pub(super) const MAX_LABEL: usize = 200;
pub(super) const MAX_LOGIN: usize = 100;
pub(super) const MAX_ID: usize = 100;
pub(super) const MAX_URL: usize = 2048;
pub(super) const MAX_LABELS: usize = 100;
/// The most label names a filter may carry (docs/issues.md, "Filters").
pub(super) const MAX_LABEL_FILTERS: usize = 20;
/// The issue body kept (the same as a body the person may write, docs/issues.md). Comments keep the draft's 16 KiB.
pub(super) const MAX_BODY_BYTES: usize = 64 * 1024;
pub(super) const MAX_COMMENTS: usize = 50;
/// The most teams a connection with no stored scope reads.
pub(super) const MAX_TEAMS: usize = 20;
/// One cursor as `query.rs` accepts it back.
pub(super) const MAX_CURSOR_BYTES: usize = 200;

/// The fields a listing asks for. No description and no comments: up to 100 bodies would blow the 2 MiB cap.
pub(super) const LIST_FIELDS: &str = "identifier title url createdAt updatedAt completedAt canceledAt \
     state { name type } creator { name displayName } assignee { name displayName } \
     labels(first: 100) { nodes { name } }";
/// The fields a detail asks for, including the body. Comments are added by the detail query.
pub(super) const DETAIL_FIELDS: &str = "identifier title description url createdAt updatedAt completedAt canceledAt \
     state { name type } creator { name displayName } assignee { name displayName } \
     labels(first: 100) { nodes { name } } \
     team { states(first: 250) { nodes { id name type } } }";
/// The one read a connection with no stored scope makes (docs/issues.md, "Linear as built").
pub(super) const TEAMS_QUERY: &str = "query OrbynTeams { teams(first: 20) { nodes { key } } }";
/// The writes' GraphQL documents: fixed strings, so the person's text is only ever a variable value.
pub(super) const TEAM_ID_QUERY: &str =
    "query OrbynTeamId($key:String!){teams(first:1,filter:{key:{eq:$key}}){nodes{id key}}}";
pub(super) const LABELS_QUERY: &str =
    "query OrbynLabels{issueLabels(first:250){nodes{id name team{key}}}}";
/// The team's own issue templates: the same fixed document the team read uses, narrowed to the templates.
pub(super) const TEAM_TEMPLATES_QUERY: &str = "query OrbynTeamTemplates($key:String!){teams(first:1,filter:{key:{eq:$key}}){nodes{templates{nodes{id name description content type hasFormFields templateData}}}}}";
pub(super) const ISSUE_REF_QUERY: &str =
    "query OrbynIssueRef($id:String!){issue(id:$id){id identifier team{key}}}";
pub(super) const COMMENT_REF_QUERY: &str =
    "query OrbynCommentRef($id:String!){comment(id:$id){id issue{id}}}";
pub(super) const ISSUE_CREATE_MUTATION: &str = "mutation OrbynIssueCreate($input:IssueCreateInput!){issueCreate(input:$input){success issue{identifier title description url createdAt updatedAt completedAt canceledAt state{name type} creator{name displayName} assignee{name displayName} labels(first:100){nodes{name}} team{states(first:250){nodes{id name type}}}}}}";
pub(super) const COMMENT_CREATE_MUTATION: &str = "mutation OrbynCommentCreate($input:CommentCreateInput!){commentCreate(input:$input){success comment{id body createdAt user{name displayName}}}}";
pub(super) const VIEWER_QUERY: &str = "query OrbynViewer{viewer{id}}";
pub(super) const ISSUE_REACTIONS_QUERY: &str =
    "query OrbynIssueReactions($id:String!){issue(id:$id){reactions{id emoji user{id}}}}";
pub(super) const ISSUE_HISTORY_QUERY: &str = "query OrbynIssueHistory($id:String!,$after:String){issue(id:$id){history(first:50,after:$after){nodes{createdAt fromState{type} toState{type} actor{name displayName}} pageInfo{hasNextPage endCursor}}}}";
pub(super) const COMMENT_REACTIONS_QUERY: &str = "query OrbynCommentReactions($id:String!){comment(id:$id){issue{id} reactions{id emoji user{id}}}}";
pub(super) const REACTION_CREATE_MUTATION: &str = "mutation OrbynReactionCreate($input:ReactionCreateInput!){reactionCreate(input:$input){success}}";
pub(super) const REACTION_DELETE_MUTATION: &str =
    "mutation OrbynReactionDelete($id:String!){reactionDelete(id:$id){success}}";

/// The fixed Linear origin, validated as a person's host and then as the one endpoint. A stored http host, another
/// https host or a host with user info is refused here, before any request.
pub(in crate::issues) fn validate_linear_host(input: &str) -> Result<String> {
    let host = validate_host(input)?;
    if host != LINEAR_HOST {
        return Err(CoreError::Invalid(
            "Linear has one host: https://api.linear.app.".into(),
        ));
    }
    Ok(host)
}

/// A team key: `^[A-Z][A-Z0-9]{1,9}$`.
pub(super) fn team_key_ok(scope: &str) -> bool {
    let bytes = scope.as_bytes();
    (2..=10).contains(&bytes.len())
        && bytes[0].is_ascii_uppercase()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

pub(in crate::issues) fn team_key(scope: &str) -> Result<()> {
    if team_key_ok(scope) {
        Ok(())
    } else {
        Err(CoreError::Invalid(
            "A Linear scope is a team key such as ENG.".into(),
        ))
    }
}

/// An issue identifier: `^[A-Z][A-Z0-9]{1,9}-[0-9]{1,9}$`.
pub(super) fn identifier_ok(key: &str) -> bool {
    let Some((team, number)) = key.split_once('-') else {
        return false;
    };
    team_key_ok(team)
        && !number.is_empty()
        && number.len() <= 9
        && number.bytes().all(|b| b.is_ascii_digit())
}

pub(super) fn uuid_ok(key: &str) -> bool {
    let bytes = key.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| {
            let dash = matches!(index, 8 | 13 | 18 | 23);
            if dash {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

pub(super) fn issue_key(key: &str) -> Result<()> {
    if identifier_ok(key) || uuid_ok(key) {
        Ok(())
    } else {
        Err(CoreError::Invalid(
            "A Linear issue is an identifier such as ENG-123 or its id.".into(),
        ))
    }
}

/// The label filters as the tracker accepts them: a name, at most this reader's 200 characters, and at most 20
/// names per filter. A label outside that is refused before a request.
pub(super) fn check_filters(query: &IssueQuery) -> Result<()> {
    if query.labels.len() > MAX_LABEL_FILTERS {
        return Err(CoreError::Invalid(format!(
            "Filter by at most {MAX_LABEL_FILTERS} labels."
        )));
    }
    if query.labels.iter().any(|label| {
        label.is_empty() || label.chars().count() > MAX_LABEL || label.chars().any(char::is_control)
    }) {
        return Err(CoreError::Invalid(
            "A Linear label filter is a name of at most 200 characters, with no control characters."
                .into(),
        ));
    }
    Ok(())
}

/// What binds a cursor to its team and filters: a cursor made for other ones does not verify.
pub(super) fn cursor_tag(scope: &str, query: &IssueQuery) -> String {
    let state = match query.state {
        StateFilter::Open => "open",
        StateFilter::Closed => "closed",
        StateFilter::All => "all",
    };
    let labels = query.labels.join("\u{1f}");
    let assignee = format!("{:?}", query.assignee);
    let limit = query.limit.to_string();
    // The order is part of the filter: a cursor issued for one order is not accepted for another.
    let sort = format!("{:?}", query.sort);
    let parts: [&str; 8] = [
        "linear-cursor",
        scope,
        state,
        &labels,
        &assignee,
        &query.text,
        &sort,
        &limit,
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

/// Linear's `endCursor` with the tag for this team and filter. A cursor too long for `query.rs` is not emitted.
pub(super) fn cursor_for(scope: &str, query: &IssueQuery, end: &str) -> Option<String> {
    let cursor = format!("{}.{end}", cursor_tag(scope, query));
    (cursor.len() <= MAX_CURSOR_BYTES).then_some(cursor)
}

/// The `after` cursor this listing asks for: none for the first page, or the one its cursor names. A cursor that was
/// not issued for this team and these filters is refused.
pub(super) fn after_of(scope: &str, query: &IssueQuery) -> Result<Option<String>> {
    let Some(cursor) = query.cursors.get(&format!("linear {scope}")) else {
        return Ok(None);
    };
    let refused =
        || CoreError::Invalid("That page cursor was not issued for this team and filter.".into());
    if cursor.len() > MAX_CURSOR_BYTES || cursor.chars().any(char::is_control) {
        return Err(refused());
    }
    let (tag, end) = cursor.split_once('.').ok_or_else(refused)?;
    if end.is_empty() || end.len() > MAX_CURSOR_BYTES || tag != cursor_tag(scope, query) {
        return Err(refused());
    }
    Ok(Some(end.to_owned()))
}

/// A page of issues. Only the filters that are set go in the filter object, so an empty list is not a filter that
/// matches nothing. Every value is a variable; the query text is assembled from the fixed pieces here.
pub(super) fn list_body(scope: &str, query: &IssueQuery, after: Option<&str>) -> Value {
    let mut declared = vec![
        "$team: String!".to_owned(),
        "$first: Int!".to_owned(),
        "$after: String".to_owned(),
    ];
    let mut filter = vec!["team: {key: {eq: $team}}".to_owned()];
    let mut variables = json!({
        "team": scope,
        "first": query.limit.clamp(1, MAX_PAGE),
        "after": after,
    });
    match query.state {
        StateFilter::Open => {
            declared.push("$state: [String!]".to_owned());
            filter.push("state: {type: {in: $state}}".to_owned());
            variables["state"] = json!(["triage", "backlog", "unstarted", "started"]);
        }
        StateFilter::Closed => {
            declared.push("$state: [String!]".to_owned());
            filter.push("state: {type: {in: $state}}".to_owned());
            variables["state"] = json!(["completed", "canceled", "duplicate"]);
        }
        StateFilter::All => {}
    }
    match &query.assignee {
        AssigneeFilter::Any => {}
        AssigneeFilter::Me => filter.push("assignee: {isMe: {eq: true}}".to_owned()),
        AssigneeFilter::NoOne => filter.push("assignee: {null: true}".to_owned()),
        // Linear has no login handle: this filter is the person's name as Linear shows it.
        AssigneeFilter::Login(name) => {
            declared.push("$assignee: String!".to_owned());
            filter.push("assignee: {name: {eq: $assignee}}".to_owned());
            variables["assignee"] = json!(name);
        }
    }
    if !query.labels.is_empty() {
        // One condition per label inside `and`, so every named label must be on the issue (docs/issues.md, "Filters").
        let mut conditions = Vec::with_capacity(query.labels.len());
        for (index, label) in query.labels.iter().enumerate() {
            declared.push(format!("$label{index}: String!"));
            conditions.push(format!("{{labels: {{name: {{eq: $label{index}}}}}}}"));
            variables[format!("label{index}")] = json!(label);
        }
        filter.push(format!("and: [{}]", conditions.join(", ")));
    }
    if !query.text.is_empty() {
        declared.push("$text: String!".to_owned());
        filter.push(
            "or: [{title: {containsIgnoreCase: $text}}, {description: {containsIgnoreCase: $text}}]"
                .to_owned(),
        );
        variables["text"] = json!(query.text);
    }
    let order = match query.sort {
        IssueSort::Updated => "updatedAt",
        IssueSort::Created => "createdAt",
    };
    let query = format!(
        "query OrbynIssues({}) {{ issues(filter: {{{}}}, first: $first, after: $after, orderBy: {order}) \
         {{ nodes {{ {LIST_FIELDS} }} pageInfo {{ hasNextPage endCursor }} }} }}",
        declared.join(", "),
        filter.join(", ")
    );
    json!({ "query": query, "variables": variables })
}

/// The one detail read. The issue and its first 50 comments come back together.
pub(super) fn detail_body(key: &str) -> Value {
    let query = format!(
        "query OrbynIssue($id: String!) {{ issue(id: $id) {{ {DETAIL_FIELDS} \
         comments(first: 50) {{ nodes {{ id body createdAt user {{ name displayName }} }} }} }} }}"
    );
    json!({ "query": query, "variables": { "id": key } })
}

/// Linear reacts with the emoji itself and reports that emoji back, so its own word for the reaction is the emoji.
pub(super) fn reaction_emoji(reaction: IssueReaction) -> &'static str {
    match reaction {
        IssueReaction::ThumbsUp => "👍",
        IssueReaction::ThumbsDown => "👎",
        IssueReaction::Laugh => "😄",
        IssueReaction::Hooray => "🎉",
        IssueReaction::Confused => "😕",
        IssueReaction::Heart => "❤️",
        IssueReaction::Rocket => "🚀",
        IssueReaction::Eyes => "👀",
    }
}

/// The reactions in these rows, grouped by Linear's own emoji word as counts. Only rows the tracker returned are
/// counted, so an emoji nobody used is never reported.
pub(super) fn reaction_counts(rows: &[Value]) -> Option<Vec<IssueReactionCount>> {
    let mut counts: Vec<IssueReactionCount> = Vec::new();
    for row in rows {
        let Some(emoji) = row
            .get("emoji")
            .and_then(Value::as_str)
            .filter(|emoji| !emoji.is_empty())
        else {
            continue;
        };
        if let Some(count) = counts.iter_mut().find(|count| count.content == emoji) {
            count.count = count.count.saturating_add(1);
        } else {
            counts.push(IssueReactionCount {
                content: emoji.to_owned(),
                count: 1,
            });
        }
    }
    Some(counts)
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
    let name = ["displayName", "name"].iter().find_map(|key| {
        value
            .get(*key)
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
    })?;
    Some(IssueActor {
        login: clip(name, MAX_LOGIN),
    })
}

/// The issue's web address: Linear's own `url` when it is an `https://linear.app` address with no user info or
/// port, otherwise the one built from the identifier.
pub(super) fn web_url(identifier: &str, value: &Value) -> String {
    let own = format!("https://linear.app/issue/{identifier}");
    let Some(text) = value.get("url").and_then(Value::as_str) else {
        return own;
    };
    if text.len() > MAX_URL {
        return own;
    }
    let Ok(url) = Url::parse(text) else {
        return own;
    };
    if url.scheme() == "https"
        && url.host_str() == Some("linear.app")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
    {
        text.to_owned()
    } else {
        own
    }
}

pub(super) fn summary(scope: &str, value: &Value, comment_count: u32) -> Option<IssueSummary> {
    let identifier = value.get("identifier")?.as_str()?;
    if !identifier_ok(identifier) {
        return None;
    }
    let state = state_of(value.get("state")?)?;
    let state_type = value.pointer("/state/type")?.as_str()?;
    let closed = state.category == IssueStateCategory::Closed;
    let closed_at = if closed {
        let key = if state_type == "completed" {
            "completedAt"
        } else {
            "canceledAt"
        };
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|time| !time.is_empty())
            .map(str::to_owned)
    } else {
        None
    };
    let labels = value
        .get("labels")
        .and_then(|labels| labels.get("nodes"))
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|label| label.get("name").and_then(Value::as_str))
                .take(MAX_LABELS)
                .map(|name| orbyn_contracts::IssueLabel {
                    name: clip(name, MAX_LABEL),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(IssueSummary {
        tracker: TrackerKind::Linear,
        scope: scope.to_owned(),
        key: identifier.to_owned(),
        display_key: identifier.to_owned(),
        title: clip(&text(value, "title"), MAX_TITLE),
        url: web_url(identifier, value),
        author: value.get("creator").and_then(actor),
        state,
        created_at: text(value, "createdAt"),
        updated_at: text(value, "updatedAt"),
        closed_at,
        assignees: value.get("assignee").and_then(actor).into_iter().collect(),
        labels,
        comment_count,
    })
}

/// How many events one issue read keeps (docs/issues.md); a hostile answer is cut here again.
pub(super) const MAX_ACTIVITY: usize = 50;
/// How many history pages one detail read follows before it gives up: Linear's order is not relied on, so the whole
/// history is read, and a history longer than this leaves the activity unknown rather than stale.
pub(super) const MAX_HISTORY_PAGES: usize = 5;

/// Whether a Linear state type is a closed one, by the same rule as `state_of`; `None` when the state is not
/// there or names no type, because an unavailable state is not known to be open.
pub(super) fn closed_type(state: Option<&Value>) -> Option<bool> {
    let kind = state?.get("type")?.as_str()?;
    Some(matches!(kind, "completed" | "canceled" | "duplicate"))
}

/// The closes and reopens in the rows of an issue's `history`, oldest first: a move into a closed type from one that
/// was not closed is a close, a move out of a closed type into another type is a reopen. A move between two closed
/// types, a row whose previous or new state is unavailable (Linear sends `fromState: null` then, which is not an
/// open state: a completed-to-canceled move must not read as a close), a row with no new state, a row nothing dates and every other kind of change is not shown. Linear keeps no
/// close reason apart from the state type, so none is carried.
pub(super) fn activity(rows: &[Value]) -> Vec<IssueActivity> {
    let mut events: Vec<IssueActivity> = rows
        .iter()
        .filter_map(|row| {
            let kind = match (
                closed_type(row.get("fromState"))?,
                closed_type(row.get("toState"))?,
            ) {
                (false, true) => IssueActivityKind::Closed,
                (true, false) => IssueActivityKind::Reopened,
                _ => return None,
            };
            let at = text(row, "createdAt");
            if at.is_empty() {
                return None;
            }
            Some(IssueActivity {
                kind,
                actor: row.get("actor").and_then(actor),
                at,
                close_reason: None,
            })
        })
        .collect();
    events.sort_by(|a, b| a.at.cmp(&b.at));
    // The newest 50 stay, still oldest first.
    let extra = events.len().saturating_sub(MAX_ACTIVITY);
    events.drain(..extra);
    events
}

/// The newest 50 comments the answer carries, shown oldest first. The sort is stable, so comments with the same
/// `createdAt` keep Linear's order.
pub(super) fn comments_from(rows: &[Value]) -> Vec<IssueComment> {
    let mut comments: Vec<IssueComment> = rows
        .iter()
        .take(MAX_COMMENTS)
        .map(|comment| IssueComment {
            id: clip(&text(comment, "id"), MAX_ID),
            author: comment.get("user").and_then(actor),
            body: cut(&text(comment, "body"), frame::MAX_BODY_BYTES).to_owned(),
            created_at: text(comment, "createdAt"),
        })
        .collect();
    comments.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    comments
}
