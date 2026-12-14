//! The Linear reader against a local fake server (no real network, no real Linear).

pub(in crate::issues::linear::tests) use super::*;
pub(in crate::issues::linear::tests) use crate::issues::fake_http::{Reply, Seen, Server};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

pub(in crate::issues::linear::tests) const TOKEN: &str = "lin-SECRET-token-123";
pub(in crate::issues::linear::tests) const UUID: &str = "01234567-89ab-cdef-0123-456789abcdef";

pub(in crate::issues::linear::tests) fn reader(server: &Server) -> Linear {
    Linear::for_test(&server.base, TOKEN, Duration::from_secs(5))
}

pub(in crate::issues::linear::tests) fn body_of(req: &Seen) -> Value {
    req.json()
        .unwrap_or_else(|| panic!("a JSON request body, got {:?}", req.body))
}

pub(in crate::issues::linear::tests) fn query_of(req: &Seen) -> String {
    body_of(req)
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub(in crate::issues::linear::tests) fn variables_of(req: &Seen) -> Value {
    body_of(req)
        .get("variables")
        .cloned()
        .unwrap_or(Value::Null)
}

pub(in crate::issues::linear::tests) fn list_request(server: &Server) -> Seen {
    server
        .seen()
        .into_iter()
        .rev()
        .find(|r| query_of(r).contains("query OrbynIssues("))
        .expect("a list request")
}

pub(in crate::issues::linear::tests) fn detail_request(server: &Server) -> Seen {
    server
        .seen()
        .into_iter()
        .rev()
        .find(|r| query_of(r).contains("query OrbynIssue("))
        .expect("a detail request")
}

pub(in crate::issues::linear::tests) fn teams_request(server: &Server) -> Seen {
    server
        .seen()
        .into_iter()
        .rev()
        .find(|r| query_of(r).contains("query OrbynTeams"))
        .expect("a teams request")
}

/// One issue as Linear sends it in a listing.
pub(in crate::issues::linear::tests) fn row(identifier: &str) -> Value {
    json!({
        "identifier": identifier,
        "title": format!("Issue {identifier}"),
        "description": "Body",
        "url": format!("https://linear.app/orbyn/issue/{identifier}/issue-{identifier}"),
        "createdAt": "2026-11-01T00:00:00Z",
        "updatedAt": "2026-11-02T00:00:00Z",
        "completedAt": null,
        "canceledAt": null,
        "state": { "name": "In Progress", "type": "started" },
        "creator": { "name": "ann", "displayName": "Ann" },
        "assignee": { "name": "bo", "displayName": "Bo" },
        "labels": { "nodes": [{ "name": "bug" }] }
    })
}

pub(in crate::issues::linear::tests) fn comment_at(id: u64, body: &str, created_at: &str) -> Value {
    json!({
        "id": id.to_string(),
        "body": body,
        "createdAt": created_at,
        "user": { "name": "bo", "displayName": "Bo" }
    })
}

pub(in crate::issues::linear::tests) fn comment(id: u64, body: &str) -> Value {
    comment_at(id, body, "2026-11-03T00:00:00Z")
}

pub(in crate::issues::linear::tests) fn list_reply(
    nodes: Vec<Value>,
    has_next: bool,
    end: Option<&str>,
) -> Reply {
    Reply::json(&json!({
        "data": {
            "issues": {
                "nodes": nodes,
                "pageInfo": { "hasNextPage": has_next, "endCursor": end }
            }
        }
    }))
}

pub(in crate::issues::linear::tests) fn detail_reply(
    mut node: Value,
    comments: Vec<Value>,
) -> Reply {
    node["comments"] = json!({ "nodes": comments });
    Reply::json(&json!({ "data": { "issue": node } }))
}

pub(in crate::issues::linear::tests) fn graphql_error(code: &str) -> Reply {
    Reply::json(&json!({
        "errors": [{
            "message": "raw-tracker-text secret-detail",
            "extensions": { "code": code }
        }]
    }))
}

pub(in crate::issues::linear::tests) fn graphql_error_type(kind: &str) -> Reply {
    Reply::json(&json!({
        "errors": [{
            "message": "raw-tracker-text secret-detail",
            "extensions": { "type": kind }
        }]
    }))
}

pub(in crate::issues::linear::tests) async fn list_error(
    reply: impl Fn() -> Reply + Send + Sync + 'static,
) -> CoreError {
    let server = Server::start(move |_| reply()).await;
    reader(&server)
        .list("ENG", &IssueQuery::default())
        .await
        .map(|_| ())
        .unwrap_err()
}

pub(in crate::issues::linear::tests) async fn detail_error(
    reply: impl Fn() -> Reply + Send + Sync + 'static,
) -> CoreError {
    let server = Server::start(move |_| reply()).await;
    reader(&server)
        .get("ENG", "ENG-1")
        .await
        .map(|_| ())
        .unwrap_err()
}

#[test]
fn the_sort_option_picks_the_field_linear_orders_by() {
    for (sort, order) in [
        (
            crate::issues::query::IssueSort::Created,
            "orderBy: createdAt",
        ),
        (
            crate::issues::query::IssueSort::Updated,
            "orderBy: updatedAt",
        ),
    ] {
        let body = list_body(
            "ENG",
            &IssueQuery {
                sort,
                ..IssueQuery::default()
            },
            None,
        );
        let query = body["query"].as_str().unwrap();
        assert!(query.contains(order), "{query}");
    }
}

#[tokio::test]
async fn a_listing_sends_the_sort_order_in_the_graphql_post_body() {
    let server = Server::start(|_| list_reply(Vec::new(), false, None)).await;
    let linear = reader(&server);
    for (sort, order) in [
        (
            crate::issues::query::IssueSort::Created,
            "orderBy: createdAt",
        ),
        (
            crate::issues::query::IssueSort::Updated,
            "orderBy: updatedAt",
        ),
    ] {
        linear
            .list(
                "ENG",
                &IssueQuery {
                    sort,
                    ..IssueQuery::default()
                },
            )
            .await
            .unwrap();
        let sent = list_request(&server);
        assert_eq!(sent.line, "POST /graphql HTTP/1.1");
        let query = query_of(&sent);
        assert!(query.contains(order), "{query}");
    }
}

#[tokio::test]
async fn a_list_maps_fields_states_labels_and_assignee() {
    let server = Server::start(|_| {
        let mut open = row("ENG-12");
        open["title"] = json!("Crash on start");
        open["state"] = json!({ "name": "In Progress", "type": "started" });
        let mut closed = row("ENG-7");
        closed["state"] = json!({ "name": "Done", "type": "completed" });
        closed["completedAt"] = json!("2026-11-05T00:00:00Z");
        let mut canceled = row("ENG-13");
        canceled["state"] = json!({ "name": "Cancelled", "type": "canceled" });
        canceled["canceledAt"] = json!("2026-11-06T00:00:00Z");
        let other_team = row("OPS-9");
        let broken = row("not a key");
        list_reply(
            vec![open, closed, canceled, other_team, broken],
            false,
            None,
        )
    })
    .await;
    let page = reader(&server)
        .list("ENG", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(
        page.issues.len(),
        3,
        "another team's row and a row without a valid identifier are dropped"
    );
    let open = &page.issues[0];
    assert_eq!(
        (
            open.key.as_str(),
            open.display_key.as_str(),
            open.scope.as_str()
        ),
        ("ENG-12", "ENG-12", "ENG")
    );
    assert_eq!(open.tracker, TrackerKind::Linear);
    assert_eq!(open.title, "Crash on start");
    assert_eq!(
        open.url,
        "https://linear.app/orbyn/issue/ENG-12/issue-ENG-12"
    );
    assert_eq!(open.author.as_ref().unwrap().login, "Ann");
    assert_eq!(open.state.category, IssueStateCategory::Open);
    assert_eq!(open.state.name, "In Progress");
    assert_eq!(open.state.close_reason, None);
    assert_eq!(open.closed_at, None);
    assert_eq!(open.assignees.len(), 1);
    assert_eq!(open.assignees[0].login, "Bo");
    assert_eq!(
        open.labels
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["bug"]
    );
    assert_eq!(open.comment_count, 0);
    let closed = &page.issues[1];
    assert_eq!(closed.state.category, IssueStateCategory::Closed);
    assert_eq!(closed.state.name, "Done");
    assert_eq!(closed.closed_at.as_deref(), Some("2026-11-05T00:00:00Z"));
    let canceled = &page.issues[2];
    assert_eq!(canceled.state.category, IssueStateCategory::Closed);
    assert_eq!(canceled.closed_at.as_deref(), Some("2026-11-06T00:00:00Z"));
    assert_eq!(page.counts, None, "Linear's totals are Planned");
    assert_eq!(page.next, None);

    let sent = list_request(&server);
    assert_eq!(sent.line, "POST /graphql HTTP/1.1");
    assert_eq!(sent.header("authorization"), Some(TOKEN));
    assert_eq!(sent.header("content-type"), Some("application/json"));
    let query = query_of(&sent);
    assert!(query.starts_with("query OrbynIssues("), "{query}");
    assert!(query.contains("team: {key: {eq: $team}}"), "{query}");
    assert!(query.contains("orderBy: updatedAt"), "{query}");
    assert!(
        query.contains("pageInfo { hasNextPage endCursor }"),
        "{query}"
    );
    assert_eq!(variables_of(&sent)["team"], "ENG");
    assert_eq!(variables_of(&sent)["first"], 50);
}

#[tokio::test]
async fn the_filters_become_graphql_variables_and_fixed_branches() {
    let server = Server::start(|_| list_reply(Vec::new(), false, None)).await;
    let linear = reader(&server);
    linear
        .list(
            "ENG",
            &IssueQuery {
                state: StateFilter::Closed,
                labels: vec!["bug".into(), "ui".into()],
                assignee: AssigneeFilter::Login("bo".into()),
                text: "crash & burn".into(),
                limit: 500,
                ..IssueQuery::default()
            },
        )
        .await
        .unwrap();
    let sent = list_request(&server);
    let query = query_of(&sent);
    let variables = variables_of(&sent);
    assert!(query.contains("state: {type: {in: $state}}"), "{query}");
    assert!(
        query.contains("assignee: {name: {eq: $assignee}}"),
        "{query}"
    );
    assert!(
        query.contains("and: [{labels: {name: {eq: $label0}}}, {labels: {name: {eq: $label1}}}]"),
        "{query}"
    );
    assert!(
        query.contains("title: {containsIgnoreCase: $text}"),
        "{query}"
    );
    assert!(
        query.contains("description: {containsIgnoreCase: $text}"),
        "{query}"
    );
    assert_eq!(
        variables["state"],
        json!(["completed", "canceled", "duplicate"])
    );
    assert_eq!(variables["label0"], "bug");
    assert_eq!(variables["label1"], "ui");
    assert_eq!(variables["assignee"], "bo");
    assert_eq!(variables["text"], "crash & burn");
    assert_eq!(variables["first"], 100, "never above the reader's 100");

    linear
        .list(
            "ENG",
            &IssueQuery {
                state: StateFilter::Open,
                ..IssueQuery::default()
            },
        )
        .await
        .unwrap();
    let sent = list_request(&server);
    assert_eq!(
        variables_of(&sent)["state"],
        json!(["triage", "backlog", "unstarted", "started"])
    );

    linear
        .list(
            "ENG",
            &IssueQuery {
                state: StateFilter::All,
                ..IssueQuery::default()
            },
        )
        .await
        .unwrap();
    let sent = list_request(&server);
    let query = query_of(&sent);
    let variables = variables_of(&sent);
    assert!(
        !query.contains("state:"),
        "all leaves the state out: {query}"
    );
    assert!(variables.get("state").is_none(), "{variables}");
    assert!(!query.contains("assignee:"), "{query}");
    assert!(!query.contains("labels:"), "{query}");
    assert!(!query.contains("$text"), "{query}");

    linear
        .list(
            "ENG",
            &IssueQuery {
                assignee: AssigneeFilter::Me,
                ..IssueQuery::default()
            },
        )
        .await
        .unwrap();
    assert!(
        query_of(&list_request(&server)).contains("assignee: {isMe: {eq: true}}"),
        "me is Linear's own viewer"
    );
    linear
        .list(
            "ENG",
            &IssueQuery {
                assignee: AssigneeFilter::NoOne,
                ..IssueQuery::default()
            },
        )
        .await
        .unwrap();
    assert!(
        query_of(&list_request(&server)).contains("assignee: {null: true}"),
        "none is Linear's null comparator"
    );
}

#[tokio::test]
async fn a_bad_label_or_an_over_long_label_filter_is_refused_before_a_request() {
    let server = Server::start(|_| list_reply(Vec::new(), false, None)).await;
    let linear = reader(&server);
    let many = (0..=MAX_LABEL_FILTERS)
        .map(|i| format!("l{i}"))
        .collect::<Vec<_>>();
    for labels in [
        vec!["a\nb".to_owned()],
        vec!["l".repeat(MAX_LABEL + 1)],
        vec![String::new()],
        many,
    ] {
        let refused = linear
            .list(
                "ENG",
                &IssueQuery {
                    labels,
                    ..IssueQuery::default()
                },
            )
            .await
            .map(|_| ());
        assert!(matches!(refused, Err(CoreError::Invalid(_))));
    }
    assert!(server.seen().is_empty(), "refused before any request");
}

#[tokio::test]
async fn a_cursor_carries_to_the_next_page_and_only_for_its_own_team_and_filters() {
    let server = Server::start(|req| {
        if variables_of(req)["after"] == "end-1" {
            list_reply(vec![row("ENG-2")], false, None)
        } else {
            list_reply(vec![row("ENG-1")], true, Some("end-1"))
        }
    })
    .await;
    let linear = reader(&server);
    let first = linear.list("ENG", &IssueQuery::default()).await.unwrap();
    let cursor = first.next.expect("a next page");
    assert_eq!(first.issues[0].key, "ENG-1");
    let with = |scope: &str, text: &str, state: StateFilter, cursor: &str| IssueQuery {
        state,
        text: text.into(),
        cursors: BTreeMap::from([(format!("linear {scope}"), cursor.to_owned())]),
        ..IssueQuery::default()
    };
    let second = linear
        .list("ENG", &with("ENG", "", StateFilter::Open, cursor.as_str()))
        .await
        .unwrap();
    assert_eq!(second.issues[0].key, "ENG-2");
    assert_eq!(second.next, None, "the last page has no cursor");
    assert_eq!(variables_of(&list_request(&server))["after"], "end-1");

    let before = server.seen().len();
    for (scope, text, state, text_cursor) in [
        ("ENG", "crash", StateFilter::Open, cursor.as_str()),
        ("ENG", "", StateFilter::All, cursor.as_str()),
        ("ENG", "", StateFilter::Open, "not-a-cursor"),
        ("ENG", "", StateFilter::Open, "0000000000000000.end-1"),
        ("ENG", "", StateFilter::Open, ".end-1"),
        ("ENG", "", StateFilter::Open, "abc."),
        ("ENG", "", StateFilter::Open, ""),
        ("OPS", "", StateFilter::Open, cursor.as_str()),
    ] {
        let refused = linear
            .list(scope, &with(scope, text, state, text_cursor))
            .await
            .map(|_| ());
        assert!(
            matches!(refused, Err(CoreError::Invalid(_))),
            "{scope} {text:?} {state:?} {text_cursor:?}"
        );
    }
    let sort_changed = linear
        .list(
            "ENG",
            &IssueQuery {
                sort: crate::issues::query::IssueSort::Created,
                ..with("ENG", "", StateFilter::Open, cursor.as_str())
            },
        )
        .await
        .map(|_| ());
    assert!(
        matches!(sort_changed, Err(CoreError::Invalid(_))),
        "a cursor from Updated must be rejected when queried with Created"
    );
    assert_eq!(
        server.seen().len(),
        before,
        "a refused cursor sends nothing"
    );
}

mod activity;
mod edit;
mod edit_candidates;
mod limits;
mod read;
mod templates;
mod write_failure;
mod writes;
