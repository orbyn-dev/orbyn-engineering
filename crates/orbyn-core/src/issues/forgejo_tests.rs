//! The Forgejo reader against a local fake server (no real network, no real Forgejo).

use super::*;
use crate::issues::fake_http::{Reply, Seen, Server};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

pub(crate) const TOKEN: &str = "fj-SECRET-token-123";

pub(crate) fn reader(server: &Server) -> Forgejo {
    Forgejo::for_test(&server.base, TOKEN, Duration::from_secs(5))
}

pub(crate) fn base_of(req: &Seen) -> String {
    format!("http://{}", req.header("host").unwrap_or_default())
}

pub(crate) fn issue(base: &str, number: u64) -> Value {
    json!({
        "number": number, "id": 9000 + number, "title": format!("Issue {number}"), "state": "open",
        "html_url": format!("{base}/grp/proj/issues/{number}"),
        "user": { "login": "ann" }, "created_at": "2026-11-01T00:00:00Z",
        "updated_at": "2026-11-02T00:00:00Z", "closed_at": null, "assignees": [],
        "labels": [], "comments": 0, "body": "Body"
    })
}

/// A list answer one page long; the counts reads answer with a total of one.
pub(crate) async fn answering(items: Vec<u64>) -> Server {
    Server::start(move |req| {
        let base = base_of(req);
        let path = req.path();
        if path.ends_with("/comments") {
            return Reply::json(&json!([]));
        }
        if path.ends_with("/issues") {
            if req.param("limit").as_deref() == Some("1") {
                return Reply::json(&json!([])).header("x-total-count", "1");
            }
            return Reply::json(&Value::Array(
                items.iter().map(|i| issue(&base, *i)).collect(),
            ));
        }
        if let Some(number) = path
            .rsplit_once("/issues/")
            .and_then(|(_, tail)| tail.parse::<u64>().ok())
        {
            return Reply::json(&issue(&base, number));
        }
        Reply::json(&json!([]))
    })
    .await
}

/// The listing request, as opposed to the two `limit=1` reads for the totals.
fn listing(server: &Server) -> Seen {
    server
        .seen()
        .into_iter()
        .rev()
        .find(|r| r.path().ends_with("/issues") && r.param("limit").as_deref() != Some("1"))
        .expect("a listing request")
}

#[tokio::test]
async fn a_list_maps_fields_states_and_totals() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/issues") {
            if req.param("limit").as_deref() == Some("1") {
                let total = if req.param("state").as_deref() == Some("closed") {
                    3
                } else {
                    4
                };
                return Reply::json(&json!([])).header("x-total-count", &total.to_string());
            }
            let mut open = issue(&base, 12);
            open["title"] = json!("Crash");
            open["assignees"] = json!([{ "login": "bo" }]);
            open["labels"] = json!([{ "name": "bug" }, { "name": "ui" }]);
            open["comments"] = json!(3);
            let mut closed = issue(&base, 13);
            closed["state"] = json!("closed");
            closed["closed_at"] = json!("2026-11-05T00:00:00Z");
            return Reply::json(&json!([open, closed, { "title": "no number" }]));
        }
        Reply::json(&json!([]))
    })
    .await;
    let page = reader(&server)
        .list("grp/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(page.issues.len(), 2, "a row without a number is dropped");
    let open = &page.issues[0];
    assert_eq!(
        (
            open.key.as_str(),
            open.display_key.as_str(),
            open.title.as_str()
        ),
        ("12", "#12", "Crash")
    );
    assert_eq!(open.tracker, TrackerKind::Forgejo);
    assert_eq!(open.scope, "grp/proj");
    assert_eq!(open.url, format!("{}/grp/proj/issues/12", server.base));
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
    let listed = listing(&server);
    assert_eq!(listed.param("type").as_deref(), Some("issues"));
    assert_eq!(listed.param("state").as_deref(), Some("open"));
    assert_eq!(listed.param("sort").as_deref(), Some("recentupdate"));
    assert_eq!(listed.param("limit").as_deref(), Some("50"));
    assert_eq!(listed.param("page").as_deref(), Some("1"));
    assert_eq!(
        listed.path(),
        "/api/v1/repos/grp/proj/issues",
        "owner and repo are separate path segments"
    );
}

#[tokio::test]
async fn the_sort_option_picks_the_order_forgejo_lists_in() {
    let server = answering(vec![1]).await;
    let forgejo = reader(&server);
    for (sort, order) in [
        (crate::issues::query::IssueSort::Created, "latest"),
        (crate::issues::query::IssueSort::Updated, "recentupdate"),
    ] {
        forgejo
            .list(
                "grp/proj",
                &IssueQuery {
                    sort,
                    ..IssueQuery::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(listing(&server).param("sort").as_deref(), Some(order));
    }
}

#[tokio::test]
async fn the_filters_become_forgejo_parameters() {
    let server = answering(vec![1]).await;
    let forgejo = reader(&server);
    forgejo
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
    let sent = listing(&server);
    assert_eq!(sent.param("state").as_deref(), Some("closed"));
    assert_eq!(sent.param("labels").as_deref(), Some("bug,ui"));
    assert_eq!(sent.param("assigned_by").as_deref(), Some("bo"));
    assert_eq!(sent.param("assignee"), None, "Forgejo reads assigned_by");
    assert_eq!(sent.param("q").as_deref(), Some("crash & burn"));
    assert_eq!(
        sent.param("limit").as_deref(),
        Some("50"),
        "never above Forgejo's 50"
    );
    forgejo
        .list(
            "grp/proj",
            &IssueQuery {
                state: StateFilter::All,
                ..IssueQuery::default()
            },
        )
        .await
        .unwrap();
    let sent = listing(&server);
    assert_eq!(sent.param("state").as_deref(), Some("all"));
    assert_eq!(sent.param("assigned_by"), None);
    assert_eq!(sent.param("assignee"), None);
    let before = server.seen().len();
    let comma = forgejo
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
async fn the_me_filter_uses_the_signed_in_login_and_none_is_refused() {
    let server = Server::start(|req| {
        if req.path() == "/api/v1/user" {
            return Reply::json(&json!({ "login": "me" }));
        }
        if req.path().ends_with("/issues") && req.param("limit").as_deref() != Some("1") {
            return Reply::json(&json!([]));
        }
        Reply::json(&json!([]))
    })
    .await;
    let forgejo = reader(&server);
    forgejo
        .list(
            "grp/proj",
            &IssueQuery {
                assignee: AssigneeFilter::Me,
                ..IssueQuery::default()
            },
        )
        .await
        .unwrap();
    let sent = listing(&server);
    assert_eq!(sent.param("assigned_by").as_deref(), Some("me"));
    assert_eq!(sent.param("assignee"), None, "Forgejo reads assigned_by");
    assert!(
        server.seen().iter().any(|r| r.path() == "/api/v1/user"),
        "the login came from the authenticated user"
    );
    let before = server.seen().len();
    let none = forgejo
        .list(
            "grp/proj",
            &IssueQuery {
                assignee: AssigneeFilter::NoOne,
                ..IssueQuery::default()
            },
        )
        .await;
    assert!(
        matches!(none, Err(CoreError::Invalid(_))),
        "Forgejo's issue list cannot ask for unassigned issues"
    );
    assert_eq!(server.seen().len(), before, "refused before any request");
}

#[tokio::test]
async fn a_cursor_carries_to_the_next_page_and_only_for_its_own_scope_and_filters() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/issues") {
            if req.param("limit").as_deref() == Some("1") {
                return Reply::status(500);
            }
            let first = req.param("page").as_deref() == Some("1");
            if first {
                let next = format!(
                    "<{}/api/v1/repos/grp/proj/issues?limit=50&page=2>; rel=\"next\", \
                     <{}/api/v1/repos/grp/proj/issues?limit=50&page=9>; rel=\"last\"",
                    base, base
                );
                Reply::json(&json!([issue(&base, 1)])).header("link", &next)
            } else {
                Reply::json(&json!([issue(&base, 2)]))
            }
        } else {
            Reply::json(&json!([]))
        }
    })
    .await;
    let forgejo = reader(&server);
    let first = forgejo
        .list("grp/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(first.counts, None, "a failed count is not a failed list");
    let cursor = first.next.expect("a next page");
    let with = |scope: &str, cursor: &str, state: StateFilter| IssueQuery {
        state,
        cursors: BTreeMap::from([(format!("forgejo {scope}"), cursor.to_owned())]),
        ..IssueQuery::default()
    };
    let second = forgejo
        .list("grp/proj", &with("grp/proj", &cursor, StateFilter::Open))
        .await
        .unwrap();
    assert_eq!(second.issues[0].key, "2");
    assert_eq!(second.next, None, "the last page has no cursor");
    let last = listing(&server);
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
        let refused = forgejo
            .list(scope, &with(scope, text, state))
            .await
            .map(|_| ());
        assert!(
            matches!(refused, Err(CoreError::Invalid(_))),
            "{scope} {text:?} {state:?}"
        );
    }
    let sort_changed = forgejo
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
        if req.path().ends_with("/issues") && req.param("limit").as_deref() != Some("1") {
            return Reply::json(&json!([]));
        }
        Reply::status(500)
    })
    .await;
    let page = reader(&server)
        .list("grp/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert!(page.issues.is_empty());
    assert_eq!(page.counts, None, "a failed count is not a failed list");
    assert_eq!(page.next, None, "an empty page is the end");
    let listed = listing(&server);
    assert_eq!(listed.path(), "/api/v1/repos/grp/proj/issues");
    assert_eq!(listed.param("limit").as_deref(), Some("50"));
    assert_eq!(listed.param("page").as_deref(), Some("1"));
}

#[tokio::test]
async fn a_cursor_minted_by_another_tracker_is_refused_with_no_request() {
    let gitlab_server = Server::start(|req| {
        if req.path().ends_with("/issues_statistics") {
            return Reply::status(500);
        }
        // A cursor is inferred from the page size, so 50 rows of any shape mint one.
        Reply::json(&Value::Array(vec![Value::Null; 50]))
    })
    .await;
    let forged = crate::issues::GitLab::for_test(
        &gitlab_server.base,
        "test-cursor-token",
        Duration::from_secs(5),
    )
    .list("grp/proj", &IssueQuery::default())
    .await
    .unwrap()
    .next
    .expect("a full GitLab page has a next cursor");

    let server = Server::start(|_| Reply::json(&json!([]))).await;
    let refused = reader(&server)
        .list(
            "grp/proj",
            &IssueQuery {
                cursors: BTreeMap::from([("forgejo grp/proj".to_owned(), forged)]),
                ..IssueQuery::default()
            },
        )
        .await
        .map(|_| ());
    assert!(
        matches!(
            refused,
            Err(CoreError::Invalid(m))
                if m == "That page cursor was not issued for this repository and filter."
        ),
        "another tracker's cursor is not ours"
    );
    assert!(server.seen().is_empty(), "a refused cursor sends nothing");
}

#[tokio::test]
async fn a_full_page_without_a_link_header_infers_the_next_cursor() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/issues") {
            if req.param("limit").as_deref() == Some("1") {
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
            return Reply::json(&Value::Array(
                items.iter().map(|i| issue(&base, *i)).collect(),
            ));
        }
        Reply::json(&json!([]))
    })
    .await;
    let forgejo = reader(&server);
    let first = forgejo
        .list("grp/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(first.issues.len(), 50);
    let cursor = first
        .next
        .expect("a full page with no Link header infers page 2");
    assert!(cursor.starts_with("2."), "{cursor}");
    let second = forgejo
        .list(
            "grp/proj",
            &IssueQuery {
                cursors: BTreeMap::from([("forgejo grp/proj".to_owned(), cursor)]),
                ..IssueQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(second.issues.len(), 1);
    assert_eq!(second.next, None, "a short page is the end");
    assert_eq!(listing(&server).param("page").as_deref(), Some("2"));
}

#[tokio::test]
async fn the_real_client_will_not_speak_plain_http() {
    let server = answering(vec![1]).await;
    let client = build_client(true).unwrap();
    let err = client.get(&server.base).send().await.unwrap_err();
    assert!(err.is_request() || err.is_builder(), "{err:?}");
    assert!(server.seen().is_empty(), "nothing reached the server");
}

#[tokio::test]
async fn an_oversized_comments_answer_fails_the_detail_with_fixed_copy() {
    let big = vec![b'a'; MAX_RESPONSE + 1];
    let server = Server::start(move |req| {
        if req.path().ends_with("/comments") {
            return Reply::raw(200, big.clone());
        }
        Reply::json(&issue(&base_of(req), 1))
    })
    .await;
    let error = reader(&server)
        .get("grp/proj", "1")
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(&error, CoreError::TrackerUnavailable(m) if m == "Forgejo answered more than we read."),
        "an oversized comments answer fails the whole detail, never a partial list: {error:?}"
    );
}

#[tokio::test]
async fn pull_requests_in_the_list_are_skipped() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/issues") && req.param("limit").as_deref() != Some("1") {
            let mut pull = issue(&base, 90);
            pull["title"] = json!("A pull request");
            pull["pull_request"] = json!({ "merged": false, "draft": false });
            let mut issue_with_null = issue(&base, 2);
            issue_with_null["pull_request"] = Value::Null;
            return Reply::json(&json!([issue(&base, 1), pull, issue_with_null]));
        }
        Reply::json(&json!([]))
    })
    .await;
    let page = reader(&server)
        .list("grp/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(
        page.issues
            .iter()
            .map(|i| i.key.as_str())
            .collect::<Vec<_>>(),
        ["1", "2"],
        "a pull request row is not an issue; a null pull_request is not one"
    );
}

#[tokio::test]
async fn a_detail_carries_the_body_the_comments_and_no_linked_pulls() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/comments") {
            return Reply::json(&json!([
                { "id": 1, "body": "first", "user": { "login": "bo" }, "created_at": "2026-11-03T00:00:00Z" },
                { "id": 2, "body": "second", "user": { "login": "cy" }, "created_at": "2026-11-04T00:00:00Z" }
            ]));
        }
        let mut one = issue(&base, 5);
        one["state"] = json!("closed");
        one["closed_at"] = json!("2026-11-06T00:00:00Z");
        one["body"] = Value::Null;
        Reply::json(&one)
    })
    .await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(detail.summary.display_key, "#5");
    assert_eq!(detail.summary.state.name, "Closed");
    assert_eq!(detail.summary.state.close_reason, None);
    assert_eq!(detail.body, "", "a missing body is empty");
    assert_eq!(
        detail
            .comments
            .iter()
            .map(|c| c.body.as_str())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    assert_eq!(detail.comments[0].id, "1");
    assert_eq!(detail.comments[1].author.as_ref().unwrap().login, "cy");
    assert!(
        detail.linked_pull_requests.is_empty(),
        "linked pull requests are Planned"
    );
    assert!(detail.linked_threads.is_empty());
    let seen = server.seen();
    let paths: Vec<&str> = seen.iter().map(|r| r.path()).collect();
    assert!(paths.contains(&"/api/v1/repos/grp/proj/issues/5"));
    assert!(paths.contains(&"/api/v1/repos/grp/proj/issues/5/comments"));
}

#[tokio::test]
async fn a_scope_or_key_that_is_not_plain_is_refused_before_a_request() {
    let server = answering(vec![1]).await;
    let forgejo = reader(&server);
    for scope in [
        "",
        "proj",
        "grp/proj/extra",
        "grp//proj",
        "../x/y",
        "grp/proj/",
        "-grp/proj",
        "grp/.proj",
        "grp/pro j",
        "grp/proj?x=1",
        "grp/proj#f",
        "grp/pro%2Fj",
        "grp\\proj",
    ] {
        let listed = forgejo
            .list(scope, &IssueQuery::default())
            .await
            .map(|_| ());
        assert!(matches!(listed, Err(CoreError::Invalid(_))), "{scope:?}");
        let got = forgejo.get(scope, "1").await.map(|_| ());
        assert!(matches!(got, Err(CoreError::Invalid(_))), "{scope:?}");
    }
    for key in ["", "abc", "1/2", "1?x", "1234567890", "-1", "1 "] {
        let got = forgejo.get("grp/proj", key).await.map(|_| ());
        assert!(matches!(got, Err(CoreError::Invalid(_))), "{key:?}");
    }
    assert!(server.seen().is_empty());
}

#[tokio::test]
async fn a_scope_with_a_reserved_segment_is_refused_with_no_request() {
    let server = answering(vec![1]).await;
    let forgejo = reader(&server);
    for scope in [
        "grp/re%2Fpo",
        "grp/re/po",
        "grp/re po",
        "grp/../po",
        "../grp/po",
    ] {
        let listed = forgejo
            .list(scope, &IssueQuery::default())
            .await
            .map(|_| ());
        assert!(matches!(listed, Err(CoreError::Invalid(_))), "{scope:?}");
        let got = forgejo.get(scope, "1").await.map(|_| ());
        assert!(matches!(got, Err(CoreError::Invalid(_))), "{scope:?}");
    }
    assert!(server.seen().is_empty(), "nothing was sent");
}

fn links(value: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("link", HeaderValue::from_str(value).unwrap());
    headers
}

#[test]
fn the_link_header_is_read_entry_by_entry() {
    assert_eq!(
        next_page_from_link(&links(
            "<https://code.example.com/api/v1/repos/a/b/issues?q=a,b&page=2>; rel=\"next\""
        )),
        Some(2),
        "a comma inside the URL does not split the entry"
    );
    assert_eq!(
        next_page_from_link(&links(
            "not a link; rel=\"next\", <https://code.example.com/x?page=3>; rel=\"next\""
        )),
        Some(3),
        "a malformed first entry does not hide a later next"
    );
    assert_eq!(
        next_page_from_link(&links(
            "<never closed; rel=\"next\", <https://code.example.com/x?page=4>; rel=\"next\""
        )),
        Some(4),
        "an unclosed first entry does not hide a later next"
    );
    assert_eq!(
        next_page_from_link(&links(
            "<https://code.example.com/x?page=9>; rel=\"last\", \
             <https://code.example.com/x?page=2>; rel=\"next\""
        )),
        Some(2),
        "last before next is read independently"
    );
    assert_eq!(
        next_page_from_link(&links(
            "<https://code.example.com/x?page=two>; rel=\"next\""
        )),
        None,
        "only an integer page query names a page"
    );
}

#[test]
fn a_remote_gives_owner_and_repo_only_on_the_connections_host() {
    let forgejo = "https://code.example.com";
    for (url, host, path) in [
        (
            "https://code.example.com/owner/repo.git",
            forgejo,
            Some("owner/repo"),
        ),
        (
            "https://code.example.com/owner/repo",
            forgejo,
            Some("owner/repo"),
        ),
        (
            "https://oauth2:tok@code.example.com/owner/repo.git/",
            forgejo,
            Some("owner/repo"),
        ),
        (
            "https://Code.Example.com/Owner/Repo.git",
            forgejo,
            Some("Owner/Repo"),
        ),
        (
            "git@code.example.com:owner/repo.git",
            forgejo,
            Some("owner/repo"),
        ),
        (
            "ssh://git@code.example.com:2222/owner/repo.git",
            forgejo,
            Some("owner/repo"),
        ),
        (
            "https://code.example.com:8443/owner/repo.git",
            "https://code.example.com:8443",
            Some("owner/repo"),
        ),
        (
            "https://example.com/forge/owner/repo.git",
            "https://example.com/forge",
            Some("owner/repo"),
        ),
        (
            "https://example.com/owner/repo.git",
            "https://example.com/forge",
            None,
        ),
        (
            "https://code.example.com.evil.com/owner/repo",
            forgejo,
            None,
        ),
        (
            "https://evil.com/code.example.com/owner/repo",
            forgejo,
            None,
        ),
        ("git@github.com:acme/app.git", forgejo, None),
        ("https://code.example.com/owner", forgejo, None),
        ("https://code.example.com/owner/repo/extra", forgejo, None),
        (
            "https://code.example.com/owner/repo/-/issues",
            forgejo,
            None,
        ),
        ("https://code.example.com/owner/../repo", forgejo, None),
        ("https://code.example.com/owner/repo/issues", forgejo, None),
        ("http://code.example.com/owner/repo", forgejo, None),
        ("/local/path", forgejo, None),
        ("", forgejo, None),
        ("https://code.example.com/owner/repo", "not a host", None),
    ] {
        assert_eq!(
            forgejo_path_of_remote(url, host).as_deref(),
            path,
            "{url} on {host}"
        );
    }
}

#[path = "forgejo_write_tests.rs"]
mod writes;

mod limits {
    //! Forgejo's reaction list has a page bound: when the last page read is full, the answer is no counts rather
    //! than a partial list presented as the totals, and the reader's own reaction that the read did not find is no
    //! proof that it is absent.

    use super::*;
    use orbyn_contracts::IssueReaction;

    #[tokio::test]
    async fn a_full_last_reaction_page_answers_no_counts() {
        let server = Server::start(|req| {
            let base = base_of(req);
            let path = req.path();
            if path == "/api/v1/user" {
                return Reply::json(&json!({ "login": "ann" }));
            }
            if path.ends_with("/reactions") {
                let rows: Vec<Value> = (0..50)
                    .map(|n| {
                        json!({
                            "content": if n == 0 { "+1" } else { "eyes" },
                            "user": { "login": if n == 0 { "ann" } else { "bo" } },
                        })
                    })
                    .collect();
                return Reply::json(&Value::Array(rows));
            }
            if path.ends_with("/comments") {
                return Reply::json(&json!([]));
            }
            Reply::json(&issue(&base, 21))
        })
        .await;
        let detail = reader(&server)
            .react("grp/proj", "21", None, IssueReaction::ThumbsUp, true)
            .await
            .unwrap();
        assert_eq!(
            detail.reactions, None,
            "a full last page may hide more: no counts rather than a partial list"
        );
    }

    /// The lookup that makes both directions idempotent reads the same bounded pages: when they are all full and the
    /// reader's own reaction is not among them, a page this reader does not read may still hold it, so neither
    /// direction may guess. A repeated add would write a second reaction and a removal would answer success with the
    /// reaction still there; the answer is `tracker_unavailable` and nothing is written.
    #[tokio::test]
    async fn a_list_longer_than_the_pages_read_answers_unavailable_instead_of_guessing() {
        let server = Server::start(|req| {
            let base = base_of(req);
            let path = req.path();
            if path == "/api/v1/user" {
                return Reply::json(&json!({ "login": "ann" }));
            }
            if path.ends_with("/reactions") {
                // Every page read is full and none of it is ann's.
                let rows: Vec<Value> = (0..50)
                    .map(|n| json!({ "content": "+1", "user": { "login": format!("bo{n}") } }))
                    .collect();
                return Reply::json(&Value::Array(rows));
            }
            if path.ends_with("/comments") {
                return Reply::json(&json!([]));
            }
            Reply::json(&issue(&base, 21))
        })
        .await;
        for on in [true, false] {
            let error = reader(&server)
                .react("grp/proj", "21", None, IssueReaction::ThumbsUp, on)
                .await
                .map(|_| ())
                .unwrap_err();
            assert!(
                matches!(&error, CoreError::TrackerUnavailable(m)
                    if m == "Forgejo's reaction list is longer than Orbyn reads."),
                "on={on}: {error:?}"
            );
        }
        let seen = server.seen();
        assert!(
            !seen.iter().any(|req| {
                (req.line.starts_with("POST ") || req.line.starts_with("DELETE "))
                    && req.path().ends_with("/reactions")
            }),
            "nothing is written when the read cannot tell: {seen:?}"
        );
    }
}

#[path = "forgejo_template_tests.rs"]
mod templates;
