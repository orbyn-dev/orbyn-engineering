//! The Azure DevOps reader against a local fake server (no real network, no real Azure DevOps).

use super::*;
use crate::issues::fake_http::{Reply, Seen, Server};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

pub(super) const TOKEN: &str = "az-SECRET-token-123";

pub(crate) fn reader(server: &Server) -> Azure {
    Azure::for_test(&server.base, TOKEN, Duration::from_secs(5))
}

pub(crate) fn base_of(req: &Seen) -> String {
    format!("http://{}", req.header("host").unwrap_or_default())
}

/// The header the reader must send: Basic base64(":" + PAT), exactly.
pub(super) fn basic(token: &str) -> String {
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!(":{token}"))
    )
}

pub(crate) fn item(base: &str, id: u64, state: &str) -> Value {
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

pub(super) fn work_items(items: Vec<Value>) -> Reply {
    Reply::json(&json!({ "count": items.len(), "value": items }))
}

pub(super) fn wiql_ids(ids: &[u64]) -> Reply {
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

pub(super) fn posts(server: &Server) -> Vec<Seen> {
    server
        .seen()
        .into_iter()
        .filter(|r| r.line.starts_with("POST "))
        .collect()
}

pub(super) fn gets(server: &Server) -> Vec<Seen> {
    server
        .seen()
        .into_iter()
        .filter(|r| r.line.starts_with("GET "))
        .collect()
}

pub(super) fn work_items_request(server: &Server) -> Seen {
    gets(server)
        .into_iter()
        .find(|r| r.path().ends_with("/workitems"))
        .expect("a work items GET")
}

pub(super) fn wiql_query(server: &Server) -> String {
    let post = posts(server).pop().expect("a WIQL POST");
    let body: Value = serde_json::from_str(&post.body).expect("a JSON body");
    body["query"].as_str().expect("a query string").to_owned()
}

pub(super) const OPEN_CLAUSE: &str = " AND ([System.State] <> 'Closed' AND [System.State] <> 'Done' AND [System.State] <> 'Resolved' AND [System.State] <> 'Removed' AND [System.State] <> 'Completed')";
pub(super) const CLOSED_CLAUSE: &str = " AND ([System.State] = 'Closed' OR [System.State] = 'Done' OR [System.State] = 'Resolved' OR [System.State] = 'Removed' OR [System.State] = 'Completed')";
pub(super) const HEAD: &str = "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = @project AND [System.WorkItemType] <> 'Test Case'";
pub(super) const ORDER: &str = " ORDER BY [System.ChangedDate] DESC";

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

#[tokio::test]
async fn the_offset_stops_at_one_thousand() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/wiql") {
            let top: u64 = req.param("$top").unwrap().parse().unwrap();
            return wiql_ids(&(1..=top).collect::<Vec<_>>());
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
    let mut query = IssueQuery::default();
    let mut pages = 0;
    loop {
        let page = azure.list("org/proj", &query).await.unwrap();
        pages += 1;
        match page.next {
            Some(cursor) => {
                query.cursors = BTreeMap::from([("azure_devops org/proj".to_owned(), cursor)]);
            }
            None => break,
        }
        assert!(pages < 30, "the offset cap must stop the listing");
    }
    assert_eq!(pages, 21, "offsets 0 through 1000, then no next page");
    let tops: Vec<u32> = posts(&server)
        .iter()
        .map(|r| r.param("$top").unwrap().parse().unwrap())
        .collect();
    assert_eq!(tops.last(), Some(&1050));
    assert!(tops.iter().all(|top| *top <= 1050), "{tops:?}");
}

#[test]
fn ids_are_fetched_in_batches_of_fifty() {
    let ids: Vec<u64> = (1..=120).collect();
    let sizes: Vec<usize> = id_batches(&ids).iter().map(|batch| batch.len()).collect();
    assert_eq!(sizes, [50, 50, 20]);
    assert_eq!(id_batches(&ids)[0].first(), Some(&1));
    assert_eq!(id_batches(&ids)[2].last(), Some(&120));
    assert!(id_batches(&[]).is_empty());
}

#[tokio::test]
async fn a_scope_or_key_that_is_not_plain_is_refused_before_a_request() {
    let server = Server::start(|_| Reply::json(&json!({ "workItems": [] }))).await;
    let azure = reader(&server);
    for scope in [
        "",
        "org",
        "org/proj/extra",
        "org//proj",
        "../x/y",
        "/org/proj",
        "org/proj/",
        "-org/proj",
        "org/.proj",
        "org/pro\tj",
        "org/pro%2Fj",
        "org\\proj",
        "org/proj?x=1",
        "org/proj#f",
    ] {
        let listed = azure.list(scope, &IssueQuery::default()).await.map(|_| ());
        assert!(matches!(listed, Err(CoreError::Invalid(_))), "{scope:?}");
        let got = azure.get(scope, "1").await.map(|_| ());
        assert!(matches!(got, Err(CoreError::Invalid(_))), "{scope:?}");
    }
    for key in ["", "abc", "1/2", "1?x", "-1", "1 ", "12345678901"] {
        let got = azure.get("org/proj", key).await.map(|_| ());
        assert!(matches!(got, Err(CoreError::Invalid(_))), "{key:?}");
    }
    assert!(server.seen().is_empty());
}

#[tokio::test]
async fn a_project_with_a_space_is_percent_encoded_in_every_path() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/wiql") {
            return wiql_ids(&[1]);
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!({ "count": 0, "comments": [] }));
        }
        if req.path().ends_with("/workitems") {
            return work_items(vec![item(&base, 1, "New")]);
        }
        Reply::json(&item(&base, 1, "New"))
    })
    .await;
    let azure = reader(&server);
    let page = azure
        .list("org/My Project", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(page.issues[0].scope, "org/My Project");
    azure.get("org/My Project", "1").await.unwrap();
    let paths: Vec<String> = server.seen().iter().map(|r| r.path().to_owned()).collect();
    assert!(
        paths
            .iter()
            .all(|p| p.contains("/org/My%20Project/") && !p.contains("My Project")),
        "{paths:?}"
    );
    assert!(paths.contains(&"/org/My%20Project/_apis/wit/workitems/1".to_owned()));
    assert!(paths.contains(&"/org/My%20Project/_apis/wit/workItems/1/comments".to_owned()));
}

#[test]
fn a_host_that_is_not_https_is_refused_before_anything_is_sent() {
    for bad in [
        "http://dev.azure.com",
        "https://user:pw@dev.azure.com",
        "dev.azure.com",
        "https://dev.azure.com?x=1",
        "",
    ] {
        assert!(
            Azure::new(bad, Zeroizing::new(TOKEN.to_owned())).is_err(),
            "{bad:?}"
        );
    }
    assert!(Azure::new("https://dev.azure.com", Zeroizing::new(TOKEN.to_owned())).is_ok());
    assert!(
        Azure::new(
            "https://acme.visualstudio.com/",
            Zeroizing::new(TOKEN.to_owned())
        )
        .is_ok()
    );
}

#[tokio::test]
async fn a_port_on_a_cloud_host_is_refused_before_anything_is_sent() {
    // A server that would record any request; the refused readers never exist, so none can reach it.
    let server = Server::start(|_| Reply::json(&json!({ "workItems": [] }))).await;
    for bad in [
        "https://dev.azure.com:8443",
        "https://dev.azure.com:8443/org",
        "https://acme.visualstudio.com:8443",
        "https://acme.visualstudio.com:443",
    ] {
        assert!(
            matches!(
                Azure::new(bad, Zeroizing::new(TOKEN.to_owned())),
                Err(CoreError::Invalid(_))
            ),
            "{bad:?} was accepted"
        );
        assert!(check_connect_host(bad).unwrap_err().code() == "invalid_input");
    }
    assert!(check_connect_host("https://dev.azure.com").is_ok());
    assert!(check_connect_host("https://dev.azure.com/org").is_ok());
    assert!(check_connect_host("https://acme.visualstudio.com").is_ok());
    assert!(server.seen().is_empty(), "nothing reached any server");
}

#[test]
fn another_https_host_is_not_an_azure_devops_host() {
    assert!(matches!(
        Azure::new(
            "https://azure.example.com",
            Zeroizing::new(TOKEN.to_owned())
        ),
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn the_real_client_will_not_speak_plain_http() {
    let server = Server::start(|_| Reply::json(&json!({ "workItems": [] }))).await;
    let client = build_client(true).unwrap();
    assert!(matches!(client.get(&server.base).send().await, Err(e) if e.is_builder()));
    assert!(server.seen().is_empty(), "nothing reached the server");
}

#[tokio::test]
async fn the_token_travels_only_in_its_basic_header_and_never_in_a_log_or_an_error() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/wiql") {
            return wiql_ids(&[1]);
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!({ "count": 0, "comments": [] }));
        }
        if req.path().ends_with("/workitems") {
            return work_items(vec![item(&base, 1, "New")]);
        }
        Reply::json(&item(&base, 1, "New"))
    })
    .await;
    let azure = reader(&server);
    azure
        .list("org/proj", &IssueQuery::default())
        .await
        .unwrap();
    azure.get("org/proj", "1").await.unwrap();
    assert!(!server.seen().is_empty());
    let expected = basic(TOKEN);
    for seen in server.seen() {
        assert_eq!(
            seen.header("authorization"),
            Some(expected.as_str()),
            "{seen:?}"
        );
        assert!(seen.header("private-token").is_none(), "{seen:?}");
        assert!(!seen.line.contains(TOKEN), "not in the address");
        for (name, value) in &seen.headers {
            assert!(name == "authorization" || !value.contains(TOKEN), "{name}");
        }
        assert!(!seen.body.contains(TOKEN), "not in a body: {:?}", seen.body);
    }
    for post in posts(&server) {
        assert!(
            !post.body.contains(TOKEN),
            "not in the WIQL body: {:?}",
            post.body
        );
    }
    assert!(!format!("{azure:?}").contains("SECRET"));
    for code in [400, 401, 403, 404, 429, 500, 502] {
        let error = list_error(move || {
            Reply::raw(
                code,
                format!(r#"{{"message":"bad token {TOKEN}"}}"#).into_bytes(),
            )
        })
        .await;
        for text in [
            error.to_string(),
            error.public_message(),
            format!("{error:?}"),
        ] {
            assert!(
                !text.contains("SECRET") && !text.contains("bad token"),
                "{code}: {text}"
            );
        }
    }
}

async fn list_error(reply: impl Fn() -> Reply + Send + Sync + 'static) -> CoreError {
    let server = Server::start(move |_| reply()).await;
    reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .map(|_| ())
        .unwrap_err()
}

#[tokio::test]
async fn each_failure_maps_to_the_contracts_code_with_fixed_copy() {
    assert!(matches!(
        list_error(|| Reply::status(401)).await,
        CoreError::TrackerNotConnected(m) if m == "Azure DevOps did not accept the saved token. Connect again with a new one."
    ));
    assert!(matches!(
        list_error(|| Reply::status(403)).await,
        CoreError::TrackerForbidden(m) if m == "Azure DevOps refused access to this project."
    ));
    assert!(matches!(
        list_error(|| Reply::status(404)).await,
        CoreError::NotFound(what) if what == "project"
    ));
    for code in [400, 500, 502, 503] {
        assert!(
            matches!(
                list_error(move || Reply::status(code)).await,
                CoreError::TrackerUnavailable(m) if m == "Azure DevOps did not answer."
            ),
            "{code}"
        );
    }
    let server = Server::start(|_| Reply::status(404)).await;
    let missing = reader(&server).get("org/proj", "9").await.map(|_| ());
    assert!(matches!(
        missing,
        Err(CoreError::NotFound(what)) if what == "work item"
    ));
    let unreadable = Server::start(|_| Reply::raw(200, b"not json".to_vec())).await;
    assert!(matches!(
        reader(&unreadable).get("org/proj", "9").await.map(|_| ()),
        Err(CoreError::TrackerUnavailable(m)) if m == "Azure DevOps answered something unreadable."
    ));
}

#[tokio::test]
async fn a_rate_limit_says_when_to_try_again_when_the_tracker_said_so() {
    let wait = list_error(|| Reply::status(429).header("retry-after", "42")).await;
    assert!(
        matches!(&wait, CoreError::TrackerRateLimited(m) if m.contains("42 seconds") && !m.contains("raw-tracker-text")),
        "{wait:?}"
    );
    let unknown = list_error(|| Reply::status(429)).await;
    assert!(matches!(&unknown, CoreError::TrackerRateLimited(m) if m.contains("in a minute")));
    let junk = list_error(|| Reply::status(429).header("retry-after", "soon")).await;
    assert!(matches!(&junk, CoreError::TrackerRateLimited(m) if m.contains("in a minute")));
    let date =
        list_error(|| Reply::status(429).header("retry-after", "Wed, 21 Oct 2015 07:28:00 GMT"))
            .await;
    assert!(
        matches!(&date, CoreError::TrackerRateLimited(m) if m.contains("in a minute")),
        "only integer seconds are read: {date:?}"
    );
}

#[tokio::test]
async fn a_tracker_that_never_answers_times_out_with_fixed_copy() {
    let server = Server::start(|_| Reply::hang()).await;
    let azure = Azure::for_test(&server.base, TOKEN, Duration::from_millis(200));
    let started = std::time::Instant::now();
    let error = azure
        .list("org/proj", &IssueQuery::default())
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(error, CoreError::TrackerUnavailable(m) if m == "Azure DevOps did not answer.")
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn an_answer_over_the_size_cap_is_refused_on_every_endpoint() {
    let big = vec![b'a'; MAX_RESPONSE + 1];
    let sized = list_error({
        let big = big.clone();
        move || Reply::raw(200, big.clone())
    })
    .await;
    assert!(
        matches!(&sized, CoreError::TrackerUnavailable(m) if m == "Azure DevOps answered more than we read."),
        "{sized:?}"
    );
    let unsized_body = list_error(move || Reply::raw(200, big.clone()).unsized_body()).await;
    assert!(
        matches!(&unsized_body, CoreError::TrackerUnavailable(m) if m == "Azure DevOps answered more than we read."),
        "{unsized_body:?}"
    );

    let big = vec![b'a'; MAX_RESPONSE + 1];
    let server = Server::start(move |req| {
        if req.path().ends_with("/wiql") {
            wiql_ids(&[1])
        } else {
            Reply::raw(200, big.clone())
        }
    })
    .await;
    let work_items_big = reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(&work_items_big, CoreError::TrackerUnavailable(m) if m == "Azure DevOps answered more than we read."),
        "the work items answer is capped: {work_items_big:?}"
    );

    let big = vec![b'a'; MAX_RESPONSE + 1];
    let server = Server::start(move |req| {
        if req.path().ends_with("/comments") {
            Reply::raw(200, big.clone())
        } else {
            Reply::json(&item(&base_of(req), 1, "New"))
        }
    })
    .await;
    let comments_big = reader(&server)
        .get("org/proj", "1")
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(&comments_big, CoreError::TrackerUnavailable(m) if m == "Azure DevOps answered more than we read."),
        "an oversized comments answer fails the whole detail: {comments_big:?}"
    );
}

#[tokio::test]
async fn a_redirect_to_another_host_is_refused_and_never_followed() {
    let elsewhere = Server::start(|_| Reply::json(&json!({ "workItems": [] }))).await;
    let target = format!("{}/org/proj/_apis/wit/wiql", elsewhere.base);
    let server =
        Server::start(move |_| Reply::raw(302, Vec::new()).header("location", &target)).await;
    let error = reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(error, CoreError::TrackerUnavailable(_)),
        "{error:?}"
    );
    assert!(elsewhere.seen().is_empty(), "the other host saw nothing");
}

#[tokio::test]
async fn a_same_host_redirect_is_followed_with_the_header_and_keeps_the_wiql_post() {
    let server = Server::start(|req| {
        if req.path().ends_with("/wiql") && req.param("moved").is_none() {
            let sep = if req.target.contains('?') { '&' } else { '?' };
            let location = format!("{}{}{sep}moved=1", base_of(req), req.target);
            return Reply::raw(307, Vec::new()).header("location", &location);
        }
        wiql_ids(&[])
    })
    .await;
    reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .unwrap();
    let posts = posts(&server);
    assert_eq!(posts.len(), 2);
    assert!(posts[1].target.contains("moved=1"), "{:?}", posts[1].target);
    assert_eq!(posts[1].body, posts[0].body, "the WIQL body is resent");
    assert_eq!(
        posts[1].header("authorization"),
        Some(basic(TOKEN).as_str())
    );
}
