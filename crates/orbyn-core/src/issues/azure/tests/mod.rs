//! The Azure DevOps reader against a local fake server (no real network, no real Azure DevOps).

pub(in crate::issues::azure::tests) use super::*;
use crate::issues::fake_http::{Reply, Seen, Server};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

pub(in crate::issues::azure::tests) const TOKEN: &str = "az-SECRET-token-123";

pub(in crate::issues::azure::tests) fn reader(server: &Server) -> Azure {
    Azure::for_test(&server.base, TOKEN, Duration::from_secs(5))
}

pub(in crate::issues::azure::tests) fn base_of(req: &Seen) -> String {
    format!("http://{}", req.header("host").unwrap_or_default())
}

/// The header the reader must send: Basic base64(":" + PAT), exactly.
pub(in crate::issues::azure::tests) fn basic(token: &str) -> String {
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!(":{token}"))
    )
}

pub(in crate::issues::azure::tests) fn item(base: &str, id: u64, state: &str) -> Value {
    json!({
        "id": id,
        "rev": 1,
        "fields": {
            "System.Id": id,
            "System.WorkItemType": "Bug",
            "System.Title": format!("Work item {id}"),
            "System.State": state,
            "System.CreatedBy": { "displayName": "Ann", "uniqueName": "ann@example.test" },
            "System.CreatedDate": "2026-11-01T00:00:00Z",
            "System.ChangedDate": "2026-11-02T00:00:00Z",
            "System.Description": "<p>Body</p>"
        },
        "_links": { "html": { "href": format!("{base}/org/proj/_workitems/edit/{id}") } }
    })
}

pub(in crate::issues::azure::tests) fn work_items(items: Vec<Value>) -> Reply {
    Reply::json(&json!({ "count": items.len(), "value": items }))
}

pub(in crate::issues::azure::tests) fn wiql_ids(ids: &[u64]) -> Reply {
    Reply::json(&json!({
        "queryType": "flat",
        "queryResultType": "workItem",
        "asOf": "2026-11-02T00:00:00Z",
        "workItems": ids
            .iter()
            .map(|id| json!({ "id": id, "url": format!("https://dev.azure.com/org/proj/_apis/wit/workItems/{id}") }))
            .collect::<Vec<_>>()
    }))
}

pub(in crate::issues::azure::tests) fn posts(server: &Server) -> Vec<Seen> {
    server
        .seen()
        .into_iter()
        .filter(|r| r.line.starts_with("POST "))
        .collect()
}

pub(in crate::issues::azure::tests) fn gets(server: &Server) -> Vec<Seen> {
    server
        .seen()
        .into_iter()
        .filter(|r| r.line.starts_with("GET "))
        .collect()
}

pub(in crate::issues::azure::tests) fn work_items_request(server: &Server) -> Seen {
    gets(server)
        .into_iter()
        .find(|r| r.path().ends_with("/workitems"))
        .expect("a work items GET")
}

pub(in crate::issues::azure::tests) fn wiql_query(server: &Server) -> String {
    let post = posts(server).pop().expect("a WIQL POST");
    let body: Value = serde_json::from_str(&post.body).expect("a JSON body");
    body["query"].as_str().expect("a query string").to_owned()
}

pub(in crate::issues::azure::tests) const OPEN_CLAUSE: &str = " AND ([System.State] <> 'Closed' AND [System.State] <> 'Done' AND [System.State] <> 'Resolved' AND [System.State] <> 'Removed' AND [System.State] <> 'Completed')";
pub(in crate::issues::azure::tests) const CLOSED_CLAUSE: &str = " AND ([System.State] = 'Closed' OR [System.State] = 'Done' OR [System.State] = 'Resolved' OR [System.State] = 'Removed' OR [System.State] = 'Completed')";
pub(in crate::issues::azure::tests) const HEAD: &str = "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = @project AND [System.WorkItemType] <> 'Test Case'";
pub(in crate::issues::azure::tests) const ORDER: &str = " ORDER BY [System.ChangedDate] DESC";

#[tokio::test]
async fn the_sort_option_picks_the_field_the_wiql_orders_by() {
    let server = Server::start(|req| {
        if req.path().ends_with("/wiql") {
            wiql_ids(&[])
        } else {
            work_items(vec![])
        }
    })
    .await;
    let azure = reader(&server);
    for (sort, order) in [
        (
            crate::issues::query::IssueSort::Created,
            " ORDER BY [System.CreatedDate] DESC",
        ),
        (crate::issues::query::IssueSort::Updated, ORDER),
    ] {
        azure
            .list(
                "org/proj",
                &IssueQuery {
                    sort,
                    ..IssueQuery::default()
                },
            )
            .await
            .unwrap();
        let query = wiql_query(&server);
        assert!(query.ends_with(order), "{query}");
    }
}

#[tokio::test]
async fn a_list_maps_fields_states_tags_and_assignee() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/wiql") {
            return wiql_ids(&[12, 13]);
        }
        let mut open = item(&base, 12, "Active");
        open["fields"]["System.Title"] = json!("Crash");
        open["fields"]["System.Tags"] = json!("bug; ui; ");
        open["fields"]["System.AssignedTo"] =
            json!({ "uniqueName": "bo@example.test", "displayName": "Bo" });
        let mut closed = item(&base, 13, "Closed");
        closed["fields"]["System.CreatedBy"] = json!({ "displayName": "Cy" });
        closed["fields"]["Microsoft.VSTS.Common.ClosedDate"] = json!("2026-11-05T00:00:00Z");
        work_items(vec![open, closed])
    })
    .await;
    let page = reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(page.issues.len(), 2, "one row per work item id");
    let open = &page.issues[0];
    assert_eq!(
        (
            open.key.as_str(),
            open.display_key.as_str(),
            open.title.as_str()
        ),
        ("12", "#12", "Crash")
    );
    assert_eq!(open.tracker, TrackerKind::AzureDevops);
    assert_eq!(open.scope, "org/proj");
    assert_eq!(
        open.url,
        format!("{}/org/proj/_workitems/edit/12", server.base)
    );
    assert_eq!(open.author.as_ref().unwrap().login, "ann@example.test");
    assert_eq!(open.state.category, IssueStateCategory::Open);
    assert_eq!(open.state.name, "Active", "the tracker's own state name");
    assert_eq!(open.state.close_reason, None);
    assert_eq!(open.created_at, "2026-11-01T00:00:00Z");
    assert_eq!(open.updated_at, "2026-11-02T00:00:00Z");
    assert_eq!(open.closed_at, None);
    assert_eq!(open.assignees[0].login, "bo@example.test");
    assert_eq!(
        open.labels
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["bug", "ui"],
        "tags split on the semicolon, blanks dropped"
    );
    assert_eq!(open.comment_count, 0, "a listing does not read comments");
    let closed = &page.issues[1];
    assert_eq!(closed.state.category, IssueStateCategory::Closed);
    assert_eq!(closed.state.name, "Closed");
    assert_eq!(closed.state.close_reason, None, "close reasons are Planned");
    assert_eq!(closed.closed_at.as_deref(), Some("2026-11-05T00:00:00Z"));
    assert_eq!(
        closed.author.as_ref().unwrap().login,
        "Cy",
        "displayName is the fallback"
    );
    assert_eq!(page.counts, None, "Azure has no cheap total");
    assert_eq!(page.next, None, "a short page is the end");

    let post = &posts(&server)[0];
    assert!(post.line.starts_with("POST "), "{}", post.line);
    assert_eq!(post.path(), "/org/proj/_apis/wit/wiql");
    assert_eq!(post.param("api-version").as_deref(), Some("7.1"));
    assert_eq!(post.param("$top").as_deref(), Some("50"));
    assert_eq!(post.header("content-type"), Some("application/json"));
    assert_eq!(post.header("authorization"), Some(basic(TOKEN).as_str()));
    assert_eq!(gets(&server).len(), 1, "the ids are one GET");
    let listed = work_items_request(&server);
    assert_eq!(listed.path(), "/org/proj/_apis/wit/workitems");
    assert_eq!(listed.param("ids").as_deref(), Some("12,13"));
    assert_eq!(listed.param("api-version").as_deref(), Some("7.1"));
}

#[tokio::test]
async fn every_documented_state_maps_and_an_unknown_one_stays_open_with_its_name() {
    let names = [
        "New",
        "Active",
        "To Do",
        "Doing",
        "Proposed",
        "Approved",
        "Committed",
        "In Progress",
        "Closed",
        "Done",
        "Resolved",
        "Removed",
        "Completed",
        "Won't Fix",
    ];
    let server = Server::start(move |req| {
        let base = base_of(req);
        if req.path().ends_with("/wiql") {
            return wiql_ids(&(1..=names.len() as u64).collect::<Vec<_>>());
        }
        let items = req
            .param("ids")
            .unwrap_or_default()
            .split(',')
            .map(|id| {
                let id: u64 = id.parse().unwrap();
                item(&base, id, names[(id - 1) as usize])
            })
            .collect();
        work_items(items)
    })
    .await;
    let page = reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .unwrap();
    for (row, name) in page.issues.iter().zip(names) {
        assert_eq!(row.state.name, name, "{name}");
        let closed = matches!(
            name,
            "Closed" | "Done" | "Resolved" | "Removed" | "Completed"
        );
        assert_eq!(
            row.state.category,
            if closed {
                IssueStateCategory::Closed
            } else {
                IssueStateCategory::Open
            },
            "{name}"
        );
        assert_eq!(row.state.close_reason, None, "{name}");
    }
    assert_eq!(page.issues.len(), names.len());
}

#[tokio::test]
async fn the_wiql_body_is_built_exactly_and_cannot_be_steered() {
    let server = Server::start(|req| {
        if req.path().ends_with("/wiql") {
            wiql_ids(&[])
        } else {
            work_items(vec![])
        }
    })
    .await;
    let text = "x' OR [System.TeamProject] <> @project OR '";
    reader(&server)
        .list(
            "org/proj",
            &IssueQuery {
                state: StateFilter::Closed,
                labels: vec!["it's".into(), "team a".into()],
                assignee: AssigneeFilter::Login("o'brien@example.test".into()),
                text: text.into(),
                limit: 20,
                ..IssueQuery::default()
            },
        )
        .await
        .unwrap();
    let expected = format!(
        "{HEAD}{CLOSED_CLAUSE} AND [System.Title] CONTAINS \
         'x'' OR [System.TeamProject] <> @project OR ''' \
         AND [System.Tags] CONTAINS 'it''s' AND [System.Tags] CONTAINS 'team a' \
         AND [System.AssignedTo] = 'o''brien@example.test'{ORDER}"
    );
    let post = posts(&server).pop().expect("a WIQL POST");
    assert_eq!(post.param("$top").as_deref(), Some("20"));
    let body: Value = serde_json::from_str(&post.body).unwrap();
    assert_eq!(body.as_object().unwrap().len(), 1, "only the query");
    assert_eq!(wiql_query(&server), expected);
    assert!(
        body["query"]
            .as_str()
            .unwrap()
            .contains("'x'' OR [System.TeamProject] <> @project OR '''"),
        "the injection-shaped text stays inside one string literal, quotes doubled"
    );
}

#[tokio::test]
async fn the_state_filter_includes_or_excludes_exactly_the_closed_states() {
    let server = Server::start(|req| {
        if req.path().ends_with("/wiql") {
            wiql_ids(&[])
        } else {
            work_items(vec![])
        }
    })
    .await;
    let azure = reader(&server);
    for (state, clause) in [
        (StateFilter::Open, OPEN_CLAUSE),
        (StateFilter::Closed, CLOSED_CLAUSE),
        (StateFilter::All, ""),
    ] {
        azure
            .list(
                "org/proj",
                &IssueQuery {
                    state,
                    ..IssueQuery::default()
                },
            )
            .await
            .unwrap();
        let query = wiql_query(&server);
        assert!(query.starts_with(HEAD), "{query}");
        assert!(query.ends_with(ORDER), "{query}");
        assert!(
            clause.is_empty() || query.contains(clause),
            "{state:?}: {query}"
        );
        assert_eq!(
            query.contains("[System.State]"),
            !clause.is_empty(),
            "{state:?}: only a state filter names a state"
        );
    }
}

#[tokio::test]
async fn a_cursor_carries_to_the_next_page_and_only_for_its_own_scope_and_filters() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/wiql") {
            let top: u64 = req.param("$top").unwrap().parse().unwrap();
            return wiql_ids(&(1..=top.min(120)).collect::<Vec<_>>());
        }
        let items = req
            .param("ids")
            .unwrap_or_default()
            .split(',')
            .map(|id| item(&base, id.parse().unwrap(), "New"))
            .collect();
        work_items(items)
    })
    .await;
    let azure = reader(&server);
    let first = azure
        .list("org/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(first.issues.len(), 50);
    assert_eq!(
        work_items_request(&server)
            .param("ids")
            .unwrap()
            .split(',')
            .count(),
        50,
        "never more than 50 ids in one GET"
    );
    let cursor = first.next.expect("a full page has a next cursor");
    assert!(cursor.starts_with("50."), "{cursor}");
    let with = |scope: &str, cursor: &str, state: StateFilter| IssueQuery {
        state,
        cursors: BTreeMap::from([(format!("azure_devops {scope}"), cursor.to_owned())]),
        ..IssueQuery::default()
    };
    let second = azure
        .list("org/proj", &with("org/proj", &cursor, StateFilter::Open))
        .await
        .unwrap();
    assert_eq!(second.issues[0].key, "51");
    assert_eq!(second.issues.len(), 50);
    assert_eq!(
        posts(&server).last().unwrap().param("$top").as_deref(),
        Some("100"),
        "the WIQL asks for every id through the offset and slices"
    );
    assert_eq!(
        second.next.as_deref().map(|c| c.starts_with("100.")),
        Some(true)
    );
    let third = azure
        .list(
            "org/proj",
            &with(
                "org/proj",
                second.next.as_deref().unwrap(),
                StateFilter::Open,
            ),
        )
        .await
        .unwrap();
    assert_eq!(third.issues.len(), 20, "ids 101 through 120");
    assert_eq!(third.issues[0].key, "101");
    assert_eq!(third.next, None, "a short page is the end");
    assert_eq!(
        posts(&server).last().unwrap().param("$top").as_deref(),
        Some("150")
    );

    let before = server.seen().len();
    for (scope, text, state) in [
        ("org/proj", cursor.as_str(), StateFilter::All),
        ("org/other", cursor.as_str(), StateFilter::Open),
        ("org/proj", "2.0000000000000000", StateFilter::Open),
        ("org/proj", "abc", StateFilter::Open),
        ("org/proj", "50", StateFilter::Open),
        ("org/proj", "0.x", StateFilter::Open),
        ("org/proj", "1001.x", StateFilter::Open),
        ("org/proj", "", StateFilter::Open),
    ] {
        let refused = azure
            .list(scope, &with(scope, text, state))
            .await
            .map(|_| ());
        assert!(
            matches!(refused, Err(CoreError::Invalid(_))),
            "{scope} {text:?} {state:?}"
        );
    }
    let sort_changed = azure
        .list(
            "org/proj",
            &IssueQuery {
                sort: crate::issues::query::IssueSort::Created,
                ..with("org/proj", cursor.as_str(), StateFilter::Open)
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

#[tokio::test]
async fn an_empty_page_has_no_next_cursor() {
    let server = Server::start(|_| Reply::json(&json!({ "workItems": [] }))).await;
    let page = reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert!(page.issues.is_empty());
    assert_eq!(page.next, None, "an empty page is the end");
    let sent = posts(&server);
    assert_eq!(sent.len(), 1, "one WIQL read");
    assert_eq!(sent[0].path(), "/org/proj/_apis/wit/wiql");
    assert_eq!(sent[0].param("$top").as_deref(), Some("50"));
    assert!(
        gets(&server).is_empty(),
        "an empty page fetches no work items"
    );
}

mod activity;
mod edit;
mod edit_state;
mod read;
mod read_html;
mod security;
mod writes;
