//! The GitLab reader against a local fake server (no real network, no real GitLab).

pub(in crate::issues::gitlab::tests) use super::*;
use crate::issues::fake_http::{Reply, Server};
use serde_json::json;
use std::collections::BTreeMap;
use std::time::Duration;

pub(in crate::issues::gitlab::tests) const TOKEN: &str = "glpat-SECRET-token-123";

pub(in crate::issues::gitlab::tests) fn reader(server: &Server) -> GitLab {
    GitLab::for_test(&server.base, TOKEN, Duration::from_secs(5))
}

pub(in crate::issues::gitlab::tests) fn base_of(req: &crate::issues::fake_http::Seen) -> String {
    format!("http://{}", req.header("host").unwrap_or_default())
}

pub(in crate::issues::gitlab::tests) fn issue(base: &str, iid: u64) -> Value {
    json!({
        "iid": iid, "id": 9000 + iid, "title": format!("Issue {iid}"), "state": "opened",
        "web_url": format!("{base}/grp/proj/-/issues/{iid}"),
        "author": { "username": "ann" }, "created_at": "2026-11-01T00:00:00Z",
        "updated_at": "2026-11-02T00:00:00Z", "closed_at": null, "assignees": [],
        "labels": [], "user_notes_count": 0, "description": "Body"
    })
}

pub(in crate::issues::gitlab::tests) async fn answering(items: Vec<u64>) -> Server {
    Server::start(move |req| {
        let base = base_of(req);
        let path = req.path();
        if path.ends_with("/notes") {
            return Reply::json(&json!([]));
        }
        if path.ends_with("/issues_statistics") {
            return Reply::json(
                &json!({ "statistics": { "counts": { "all": 1, "closed": 0, "opened": 1 } } }),
            );
        }
        // One issue is read at `.../issues/<iid>`; the list is everything else.
        if let Some(iid) = path
            .rsplit_once("/issues/")
            .and_then(|(_, tail)| tail.parse::<u64>().ok())
        {
            return Reply::json(&issue(&base, iid));
        }
        Reply::json(&Value::Array(
            items.iter().map(|i| issue(&base, *i)).collect(),
        ))
    })
    .await
}

#[tokio::test]
async fn a_list_maps_fields_states_and_totals() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/issues_statistics") {
            return Reply::json(
                &json!({ "statistics": { "counts": { "all": 7, "closed": 3, "opened": 4 } } }),
            );
        }
        let mut open = issue(&base, 12);
        open["title"] = json!("Crash");
        open["assignees"] = json!([{ "username": "bo" }]);
        open["labels"] = json!(["bug", "ui"]);
        open["user_notes_count"] = json!(3);
        let mut closed = issue(&base, 13);
        closed["state"] = json!("closed");
        closed["closed_at"] = json!("2026-11-05T00:00:00Z");
        Reply::json(&json!([open, closed, { "title": "no iid" }]))
    })
    .await;
    let page = reader(&server)
        .list("grp/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(page.issues.len(), 2, "a row without an iid is dropped");
    let open = &page.issues[0];
    assert_eq!(
        (
            open.key.as_str(),
            open.display_key.as_str(),
            open.title.as_str()
        ),
        ("12", "#12", "Crash")
    );
    assert_eq!(open.tracker, TrackerKind::Gitlab);
    assert_eq!(open.scope, "grp/proj");
    assert_eq!(open.url, format!("{}/grp/proj/-/issues/12", server.base));
    assert_eq!(open.author.as_ref().unwrap().login, "ann");
    assert_eq!(open.state.category, IssueStateCategory::Open);
    assert_eq!(open.state.name, "Open");
    assert_eq!(open.state.close_reason, None);
    assert_eq!(open.closed_at, None);
    assert_eq!(open.assignees[0].login, "bo");
    assert_eq!(
        open.labels
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["bug", "ui"]
    );
    assert_eq!(open.comment_count, 3);
    let closed = &page.issues[1];
    assert_eq!(closed.state.category, IssueStateCategory::Closed);
    assert_eq!(closed.state.name, "Closed");
    assert_eq!(closed.state.close_reason, None, "not planned is Planned");
    assert_eq!(closed.closed_at.as_deref(), Some("2026-11-05T00:00:00Z"));
    assert_eq!(page.counts, Some(IssueCounts { open: 4, closed: 3 }));
    assert_eq!(page.next, None);
    let listing = server
        .seen()
        .into_iter()
        .find(|r| r.path().ends_with("/issues"))
        .unwrap();
    assert_eq!(listing.param("state").as_deref(), Some("opened"));
    assert_eq!(listing.param("order_by").as_deref(), Some("updated_at"));
    assert_eq!(listing.param("sort").as_deref(), Some("desc"));
    assert_eq!(listing.param("per_page").as_deref(), Some("50"));
    assert_eq!(listing.param("page").as_deref(), Some("1"));
}

#[tokio::test]
async fn the_sort_option_picks_the_field_gitlab_orders_by() {
    let server = answering(vec![1]).await;
    let gitlab = reader(&server);
    for (sort, field) in [
        (crate::issues::query::IssueSort::Created, "created_at"),
        (crate::issues::query::IssueSort::Updated, "updated_at"),
    ] {
        gitlab
            .list(
                "grp/proj",
                &IssueQuery {
                    sort,
                    ..IssueQuery::default()
                },
            )
            .await
            .unwrap();
        let listing = server
            .seen()
            .into_iter()
            .rev()
            .find(|r| r.path().ends_with("/issues"))
            .unwrap();
        assert_eq!(listing.param("order_by").as_deref(), Some(field));
        assert_eq!(listing.param("sort").as_deref(), Some("desc"));
    }
}

#[tokio::test]
async fn the_four_filters_become_gitlab_parameters() {
    let server = answering(vec![1]).await;
    let gitlab = reader(&server);
    let listing = |server: &Server| {
        server
            .seen()
            .into_iter()
            .rev()
            .find(|r| r.path().ends_with("/issues"))
            .unwrap()
    };
    gitlab
        .list(
            "grp/proj",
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
    let seen = listing(&server);
    assert_eq!(seen.param("state").as_deref(), Some("closed"));
    assert_eq!(seen.param("labels").as_deref(), Some("bug,ui"));
    assert_eq!(seen.param("assignee_username").as_deref(), Some("bo"));
    assert_eq!(seen.param("search").as_deref(), Some("crash & burn"));
    assert_eq!(
        seen.param("per_page").as_deref(),
        Some("100"),
        "never above 100"
    );
    for (assignee, name, value) in [
        (AssigneeFilter::Me, "scope", "assigned_to_me"),
        (AssigneeFilter::NoOne, "assignee_id", "None"),
    ] {
        gitlab
            .list(
                "grp/proj",
                &IssueQuery {
                    state: StateFilter::All,
                    assignee,
                    ..IssueQuery::default()
                },
            )
            .await
            .unwrap();
        let seen = listing(&server);
        assert_eq!(seen.param("state").as_deref(), Some("all"));
        assert_eq!(seen.param(name).as_deref(), Some(value));
    }
    let before = server.seen().len();
    let comma = gitlab
        .list(
            "grp/proj",
            &IssueQuery {
                labels: vec!["a,b".into()],
                ..IssueQuery::default()
            },
        )
        .await;
    assert!(matches!(comma, Err(CoreError::Invalid(_))));
    assert_eq!(server.seen().len(), before, "refused before any request");
}

#[tokio::test]
async fn a_cursor_carries_to_the_next_page_and_only_for_its_own_scope_and_filters() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/issues_statistics") {
            return Reply::status(500);
        }
        let first = req.param("page").as_deref() == Some("1");
        let reply = Reply::json(&json!([issue(&base, if first { 1 } else { 2 })]));
        if first {
            reply.header("x-next-page", "2")
        } else {
            reply.header("x-next-page", "")
        }
    })
    .await;
    let gitlab = reader(&server);
    let first = gitlab
        .list("grp/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(first.counts, None, "a failed count is not a failed list");
    let cursor = first.next.expect("a next page");
    let with = |scope: &str, cursor: &str, state: StateFilter| IssueQuery {
        state,
        cursors: BTreeMap::from([(format!("gitlab {scope}"), cursor.to_owned())]),
        ..IssueQuery::default()
    };
    let second = gitlab
        .list("grp/proj", &with("grp/proj", &cursor, StateFilter::Open))
        .await
        .unwrap();
    assert_eq!(second.issues[0].key, "2");
    assert_eq!(second.next, None, "the last page has no cursor");
    let last = server
        .seen()
        .into_iter()
        .rev()
        .find(|r| r.path().ends_with("/issues"))
        .unwrap();
    assert_eq!(last.param("page").as_deref(), Some("2"));
    let before = server.seen().len();
    for (scope, text, state) in [
        ("grp/proj", cursor.as_str(), StateFilter::All),
        ("grp/other", cursor.as_str(), StateFilter::Open),
        ("grp/proj", "2.0000000000000000", StateFilter::Open),
        ("grp/proj", "abc", StateFilter::Open),
        ("grp/proj", "1.x", StateFilter::Open),
        ("grp/proj", "99999999.x", StateFilter::Open),
        ("grp/proj", "", StateFilter::Open),
    ] {
        let refused = gitlab
            .list(scope, &with(scope, text, state))
            .await
            .map(|_| ());
        assert!(
            matches!(refused, Err(CoreError::Invalid(_))),
            "{scope} {text:?} {state:?}"
        );
    }
    let sort_changed = gitlab
        .list(
            "grp/proj",
            &IssueQuery {
                sort: crate::issues::query::IssueSort::Created,
                ..with("grp/proj", cursor.as_str(), StateFilter::Open)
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
    let server = Server::start(|req| {
        if req.path().ends_with("/issues_statistics") {
            return Reply::status(500);
        }
        Reply::json(&json!([]))
    })
    .await;
    let page = reader(&server)
        .list("grp/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert!(page.issues.is_empty());
    assert_eq!(page.counts, None, "a failed count is not a failed list");
    assert_eq!(page.next, None, "an empty page is the end");
    let listings: Vec<_> = server
        .seen()
        .into_iter()
        .filter(|r| r.path().ends_with("/issues"))
        .collect();
    assert_eq!(listings.len(), 1);
    assert_eq!(listings[0].path(), "/api/v4/projects/grp%2Fproj/issues");
    assert_eq!(listings[0].param("per_page").as_deref(), Some("50"));
    assert_eq!(listings[0].param("page").as_deref(), Some("1"));
}

#[tokio::test]
async fn a_cursor_minted_by_another_tracker_is_refused_with_no_request() {
    let forgejo_server = Server::start(|req| {
        if req.path().ends_with("/issues") && req.param("limit").as_deref() == Some("1") {
            return Reply::status(500);
        }
        // A cursor is inferred from the page size, so 50 rows of any shape mint one.
        Reply::json(&Value::Array(vec![Value::Null; 50]))
    })
    .await;
    let forged = crate::issues::Forgejo::for_test(
        &forgejo_server.base,
        "test-cursor-token",
        Duration::from_secs(5),
    )
    .list("grp/proj", &IssueQuery::default())
    .await
    .unwrap()
    .next
    .expect("a full Forgejo page has a next cursor");

    let server = Server::start(|_| Reply::json(&json!([]))).await;
    let refused = reader(&server)
        .list(
            "grp/proj",
            &IssueQuery {
                cursors: BTreeMap::from([("gitlab grp/proj".to_owned(), forged)]),
                ..IssueQuery::default()
            },
        )
        .await
        .map(|_| ());
    assert!(
        matches!(
            refused,
            Err(CoreError::Invalid(m))
                if m == "That page cursor was not issued for this project and filter."
        ),
        "another tracker's cursor is not ours"
    );
    assert!(server.seen().is_empty(), "a refused cursor sends nothing");
}

#[tokio::test]
async fn a_full_page_without_x_next_page_infers_the_next_cursor() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/issues_statistics") {
            return Reply::status(500);
        }
        let page = req
            .param("page")
            .and_then(|p| p.parse::<u64>().ok())
            .unwrap_or(1);
        let items: Vec<u64> = if page == 1 {
            (1..=50).collect()
        } else {
            vec![51]
        };
        Reply::json(&Value::Array(
            items.iter().map(|i| issue(&base, *i)).collect(),
        ))
    })
    .await;
    let gitlab = reader(&server);
    let first = gitlab
        .list("grp/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(first.issues.len(), 50);
    let cursor = first
        .next
        .expect("a full page with no x-next-page header infers page 2");
    assert!(cursor.starts_with("2."), "{cursor}");
    let second = gitlab
        .list(
            "grp/proj",
            &IssueQuery {
                cursors: BTreeMap::from([("gitlab grp/proj".to_owned(), cursor)]),
                ..IssueQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(second.issues.len(), 1);
    assert_eq!(second.next, None, "a short page is the end");
    assert!(
        server
            .seen()
            .iter()
            .any(|r| r.path().ends_with("/issues") && r.param("page").as_deref() == Some("2")),
        "the inferred cursor was followed"
    );
}

#[tokio::test]
async fn the_real_client_will_not_speak_plain_http() {
    let server = answering(vec![1]).await;
    let client = build_client(true).unwrap();
    let err = client.get(&server.base).send().await.unwrap_err();
    assert!(err.is_request() || err.is_builder(), "{err:?}");
    assert!(server.seen().is_empty(), "nothing reached the server");
}

mod activity;
mod candidates;
mod edits;
mod limits;
mod origin;
mod read;
mod templates;
mod writes;
