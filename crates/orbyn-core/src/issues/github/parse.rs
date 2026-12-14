use super::payload::{actor, assignees_of, labels_of, state, text};
use super::write::{graphql, run, scope_ok};
use crate::error::CoreError;
use crate::issues::query::{AssigneeFilter, IssueQuery, IssueSort, StateFilter};
use crate::issues::{DependencyUpdate, LabelEvent};
use crate::source_control::forge::github_checks;
use orbyn_contracts::{
    IssueActivity, IssueActivityKind, IssueCloseReason, IssueComment, IssueLinkedPull,
    IssueSummary, LinkedPullState, PullChecks, TrackerKind,
};
use serde_json::Value;

const LIST_FIELDS: &str = "number,title,url,author,state,stateReason,createdAt,updatedAt,closedAt,assignees,labels,comments";
const MAX_COMMENTS: usize = 50;
pub(crate) fn summary(scope: &str, value: &Value) -> Option<IssueSummary> {
    let number = value.get("number").and_then(Value::as_u64)?;
    Some(IssueSummary {
        tracker: TrackerKind::Github,
        scope: scope.to_owned(),
        key: number.to_string(),
        display_key: format!("#{number}"),
        title: text(value, "title"),
        url: text(value, "url"),
        author: value.get("author").and_then(actor),
        state: state(value),
        created_at: text(value, "createdAt"),
        updated_at: text(value, "updatedAt"),
        closed_at: Some(text(value, "closedAt")).filter(|t| !t.is_empty()),
        assignees: assignees_of(value),
        labels: labels_of(value),
        comment_count: value
            .get("comments")
            .and_then(Value::as_array)
            .map_or(0, |c| u32::try_from(c.len()).unwrap_or(u32::MAX)),
    })
}

/// The ecosystem as a crew stores it: GitHub names Rust `rust`, a crew (and the Dependabot config) names it `cargo`.
/// Every other name is GitHub's own, lowercased.
pub(super) fn ecosystem_name(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    if name == "rust" { "cargo".into() } else { name }
}

/// What a `gh api -i` answer's `Link` header says follows the page just read.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum NextPage {
    None,
    After(String),
    /// A `rel="next"` link without a usable `after` cursor: the feed cannot be read to its end.
    Unreadable,
}

/// Splits `gh api -i` output into its header block and its JSON body (the first blank line divides them).
pub(super) fn split_response(out: &str) -> Option<(&str, &str)> {
    let at = out
        .find("\r\n\r\n")
        .map(|at| (at, 4))
        .or_else(|| out.find("\n\n").map(|at| (at, 2)))?;
    Some((&out[..at.0], &out[at.0 + at.1..]))
}

/// The `after` cursor of the `Link: <url>; rel="next"` header, if the alerts have another page.
pub(super) fn next_cursor(headers: &str) -> NextPage {
    let Some(link) = headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim().eq_ignore_ascii_case("link").then_some(value)
    }) else {
        return NextPage::None;
    };
    // No next relation at all: the feed ends here. A next relation whose link cannot be parsed is unreadable, never the end.
    let Some(next) = link.split(',').find(|part| part.contains("rel=\"next\"")) else {
        return NextPage::None;
    };
    let Some(url) = next
        .split('<')
        .nth(1)
        .and_then(|part| part.split('>').next())
    else {
        return NextPage::Unreadable;
    };
    url.split_once('?')
        .and_then(|(_, query)| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix("after="))
        })
        .filter(|cursor| !cursor.is_empty())
        .map_or(NextPage::Unreadable, |cursor| {
            NextPage::After(percent_decode(cursor))
        })
}

pub(super) fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%' && i + 2 < bytes.len())
            .then(|| {
                std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
            })
            .flatten();
        if let Some(byte) = hex {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The open Dependabot alerts in `gh api`'s answer: one update per alert, keyed by the alert's number. Only the
/// number and the package ecosystem are read; no package name, advisory text or title is kept, so no alert text
/// can reach a prompt. A missing or wrong-typed field is skipped or none.
pub(crate) fn dependabot_updates(value: &Value) -> Vec<DependencyUpdate> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|alert| {
            let number = alert.get("number").and_then(Value::as_u64)?;
            let ecosystem = alert
                .get("dependency")
                .and_then(|dependency| dependency.get("package"))
                .and_then(|package| package.get("ecosystem"))
                .and_then(Value::as_str)
                .map(ecosystem_name);
            Some(DependencyUpdate {
                key: number.to_string(),
                ecosystem,
            })
        })
        .collect()
}

/// The label events for one stored label in `gh api`'s answer: one event per issue whose label was added, newest
/// first as GitHub answers it. Only the event id and the issue number are read; no actor, title or url is kept, so no
/// event text can reach a prompt. A missing or wrong-typed field is skipped.
pub(crate) fn label_events_of(value: &Value, label: &str) -> Vec<LabelEvent> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|event| {
            if event.get("event").and_then(Value::as_str) != Some("labeled") {
                return None;
            }
            let named = event
                .get("label")
                .and_then(|label| label.get("name"))
                .and_then(Value::as_str)?;
            if !named.eq_ignore_ascii_case(label) {
                return None;
            }
            let id = event.get("id").and_then(Value::as_u64)?;
            let issue = event.get("issue")?;
            // The feed also carries pull requests' events, and an issue that is already closed is no new work.
            if issue.get("pull_request").is_some()
                || issue.get("state").and_then(Value::as_str) == Some("closed")
            {
                return None;
            }
            let number = issue.get("number").and_then(Value::as_u64)?;
            Some(LabelEvent {
                id: id.to_string(),
                issue: number.to_string(),
            })
        })
        .collect()
}

pub(super) fn comments(value: &Value) -> Vec<IssueComment> {
    value
        .get("comments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_COMMENTS)
        .map(|c| IssueComment {
            id: text(c, "id"),
            author: c.get("author").and_then(actor),
            body: text(c, "body"),
            created_at: text(c, "createdAt"),
        })
        .collect()
}

pub(super) fn linked_pulls(value: &Value) -> Vec<IssueLinkedPull> {
    value
        .get("closedByPullRequestsReferences")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let number = u32::try_from(p.get("number").and_then(Value::as_u64)?).ok()?;
            let repo = p.get("repository");
            let repository = repo
                .and_then(|r| {
                    r.get("nameWithOwner")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .or_else(|| {
                            let owner = r
                                .get("owner")
                                .and_then(|o| o.get("login"))
                                .and_then(Value::as_str)?;
                            Some(format!(
                                "{owner}/{}",
                                r.get("name").and_then(Value::as_str)?
                            ))
                        })
                })
                .unwrap_or_default();
            let state = match text(p, "state").to_ascii_uppercase().as_str() {
                "MERGED" => LinkedPullState::Merged,
                "CLOSED" => LinkedPullState::Closed,
                _ => LinkedPullState::Open,
            };
            Some(IssueLinkedPull {
                repository,
                number,
                title: text(p, "title"),
                url: text(p, "url"),
                state,
                is_draft: p.get("isDraft").and_then(Value::as_bool).unwrap_or(false),
                closes_issue: true,
                // The link list carries no CI: `linked_checks` reads it beside the link, and absent is unknown.
                checks: None,
            })
        })
        .collect()
}

/// How many linked pull requests one issue read asks `gh` about. A link past it is still shown, with no `checks`
/// (unknown, over the read limit): each read is an API call against the account's shared hourly limit.
pub(crate) const LINKED_CHECKS_READ_LIMIT: usize = 20;

/// Where one linked pull request's checks stand, read beside the link: the same rollup counts the pull request
/// list carries. One `gh pr view` per link, best effort — a pull request that is gone, a repository the person
/// cannot read or a `gh` that does not answer leaves `checks` absent (unknown, never zero checks), and the other
/// links are still shown. Nothing here fails the detail read (docs/issues.md).
pub(super) async fn linked_checks(
    cwd: &std::path::Path,
    repository: &str,
    number: u32,
) -> Option<PullChecks> {
    // The repository is the tracker's text: it is checked like a scope before it becomes a `--repo` argument, so a
    // link that names none, or names something that is not `owner/repo`, is not read at all.
    scope_ok(repository).ok()?;
    let number = number.to_string();
    let args: Vec<String> = [
        "pr",
        "view",
        &number,
        "--repo",
        repository,
        "--json",
        "statusCheckRollup",
    ]
    .map(str::to_owned)
    .into();
    let answer = run(cwd, &args).await.ok()?;
    github_checks(&answer)
}

/// How many events one issue read keeps. The timeline read asks for one bounded page (the state changes, newest last),
/// and a hostile answer is cut here again (docs/issues.md).
pub(super) const MAX_ACTIVITY: usize = 50;
/// The state changes on one issue's own timeline: the closed event the activity shows and a reopen after it. `last:`
/// keeps the newest page, so an issue with a long history still answers its state changes in one bounded read, and the
/// item types are named so the answer is these events only — never the labels, assignments and comments GitHub keeps on
/// the same timeline.
pub(super) const ISSUE_ACTIVITY_QUERY: &str = "query OrbynIssueActivity($owner:String!,$name:String!,$number:Int!,$last:Int!){repository(owner:$owner,name:$name){issue(number:$number){timelineItems(last:$last,itemTypes:[CLOSED_EVENT,REOPENED_EVENT]){nodes{__typename ... on ClosedEvent{createdAt actor{login} stateReason} ... on ReopenedEvent{createdAt actor{login}}}}}}}";

/// The events in a GraphQL timeline answer, oldest first. A node that is not a state change, or that the tracker did not
/// date, is not an event. A close whose reason this GitHub does not have keeps the event and leaves the reason off, and a
/// reopen never carries one (docs/issues.md).
pub(super) fn activity(value: &Value) -> Vec<IssueActivity> {
    value
        .pointer("/data/repository/issue/timelineItems/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|node| {
            let kind = match node.get("__typename").and_then(Value::as_str) {
                Some("ClosedEvent") => IssueActivityKind::Closed,
                Some("ReopenedEvent") => IssueActivityKind::Reopened,
                _ => return None,
            };
            let at = text(node, "createdAt");
            // An event nothing dates could not be placed in the activity, so it is not shown.
            if at.is_empty() {
                return None;
            }
            let reason = match node.get("stateReason").and_then(Value::as_str) {
                Some("COMPLETED") => Some(IssueCloseReason::Completed),
                Some("NOT_PLANNED") => Some(IssueCloseReason::NotPlanned),
                _ => None,
            };
            Some(IssueActivity {
                kind,
                actor: node.get("actor").and_then(actor),
                at,
                close_reason: match kind {
                    IssueActivityKind::Closed => reason,
                    IssueActivityKind::Reopened => None,
                },
            })
        })
        .take(MAX_ACTIVITY)
        .collect()
}

/// The state changes on an issue's own timeline, read beside the detail: one bounded GraphQL page through the person's
/// own `gh`, best effort. A timeline the account cannot read, a `gh` that does not answer and an issue that is gone all
/// leave no event known — never "nothing happened" — and none of them fails the detail read (docs/issues.md).
pub(super) async fn activity_events(
    cwd: &std::path::Path,
    scope: &str,
    key: &str,
) -> Vec<IssueActivity> {
    // The scope is checked like every other one before it becomes a GraphQL argument; a scope that is not owner/repo
    // names no repository, so there is no timeline to read.
    let Some((owner, name)) = scope.split_once('/') else {
        return Vec::new();
    };
    let args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "-f".to_owned(),
        format!("query={ISSUE_ACTIVITY_QUERY}"),
        "-f".to_owned(),
        format!("owner={owner}"),
        "-f".to_owned(),
        format!("name={name}"),
        "-F".to_owned(),
        format!("number={key}"),
        "-F".to_owned(),
        format!("last={MAX_ACTIVITY}"),
    ];
    match graphql(cwd, &args).await {
        Ok(answer) => activity(&answer),
        Err(_) => Vec::new(),
    }
}

/// A failure of `gh`, in the service's own words. Raw output is never passed on.
pub(crate) fn classify(error: CoreError) -> CoreError {
    let message = match &error {
        CoreError::Unsupported(_) => {
            return CoreError::TrackerNotConnected(
                "Install gh and sign in to it to read GitHub issues.".into(),
            );
        }
        CoreError::Git(message) => message.to_lowercase(),
        _ => return CoreError::TrackerUnavailable("GitHub did not answer.".into()),
    };
    let any = |phrases: &[&str]| phrases.iter().any(|p| message.contains(p));
    if any(&[
        "gh auth login",
        "not logged in",
        "authentication required",
        "bad credentials",
        "http 401",
    ]) {
        CoreError::TrackerNotConnected("Sign in to gh to read GitHub issues.".into())
    } else if any(&["rate limit", "http 429", "secondary rate"]) {
        CoreError::TrackerRateLimited("GitHub asked us to slow down. Try again in a minute.".into())
    } else if any(&[
        "could not resolve to an issue",
        "could not resolve to a node",
        "http 404",
        "not found",
    ]) {
        CoreError::NotFound("issue".into())
    } else if any(&[
        "http 403",
        "resource not accessible",
        "forbidden",
        "must have admin",
    ]) {
        CoreError::TrackerForbidden("GitHub refused access to this repository.".into())
    } else {
        CoreError::TrackerUnavailable("GitHub did not answer.".into())
    }
}

/// The arguments of `gh issue list` for one scope. No shell reads them.
pub(crate) fn list_args(scope: &str, query: &IssueQuery) -> Vec<String> {
    let mut args: Vec<String> = [
        "issue",
        "list",
        "--repo",
        scope,
        "--json",
        LIST_FIELDS,
        "--limit",
    ]
    .map(str::to_owned)
    .into();
    args.push(query.limit.to_string());
    args.push("--state".into());
    args.push(
        match query.state {
            StateFilter::Open => "open",
            StateFilter::Closed => "closed",
            StateFilter::All => "all",
        }
        .into(),
    );
    for label in &query.labels {
        args.push("--label".into());
        args.push(label.clone());
    }
    // `gh issue list` has no order flag: the order is a search qualifier, so it is spelled out rather than left
    // to gh's own default. The person's own text follows it, and is still one value of `--search`.
    let mut search = format!(
        "sort:{}",
        match query.sort {
            IssueSort::Updated => "updated-desc",
            IssueSort::Created => "created-desc",
        }
    );
    if !query.text.is_empty() {
        search.push(' ');
        search.push_str(&query.text);
    }
    match &query.assignee {
        AssigneeFilter::Any => {}
        AssigneeFilter::Me => args.extend(["--assignee".to_owned(), "@me".to_owned()]),
        AssigneeFilter::Login(login) => args.extend(["--assignee".to_owned(), login.clone()]),
        AssigneeFilter::NoOne => {
            search = format!("{search} no:assignee").trim().to_owned();
        }
    }
    args.push("--search".into());
    args.push(search);
    args
}
