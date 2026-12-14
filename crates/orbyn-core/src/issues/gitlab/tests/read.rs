use super::*;
use crate::issues::fake_http::{Reply, Server};
use serde_json::json;

#[tokio::test]
async fn system_notes_do_not_hide_user_comments_on_later_note_pages() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/notes") {
            let page = req
                .param("page")
                .and_then(|p| p.parse::<u64>().ok())
                .unwrap_or(1);
            let notes = if page == 1 {
                Value::Array(
                    (0..100)
                        .map(|i| {
                            json!({ "id": i, "body": "changed the description", "system": true })
                        })
                        .collect(),
                )
            } else {
                json!([
                    { "id": 101, "body": "first", "system": false,
                      "author": { "username": "bo" }, "created_at": "2026-11-03T00:00:00Z" },
                    { "id": 102, "body": "second", "system": false,
                      "author": { "username": "cy" }, "created_at": "2026-11-04T00:00:00Z" }
                ])
            };
            return Reply::json(&notes);
        }
        Reply::json(&issue(&base, 5))
    })
    .await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(
        detail
            .comments
            .iter()
            .map(|c| c.body.as_str())
            .collect::<Vec<_>>(),
        ["first", "second"],
        "system notes on the first page do not hide comments on the next"
    );
    let seen = server.seen();
    let first_page = seen
        .iter()
        .find(|r| r.path().ends_with("/notes"))
        .expect("a notes page");
    assert_eq!(first_page.param("per_page").as_deref(), Some("100"));
    let pages: Vec<String> = seen
        .into_iter()
        .filter(|r| r.path().ends_with("/notes"))
        .map(|r| r.param("page").unwrap_or_else(|| "1".to_owned()))
        .collect();
    assert_eq!(pages, ["1", "2"]);
}

#[tokio::test]
async fn note_pages_stop_at_fifty_comments() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/notes") {
            let mut notes: Vec<Value> = (0..50)
                .map(|i| {
                    json!({ "id": i, "body": format!("comment {i}"), "system": false,
                            "author": { "username": "ann" }, "created_at": "2026-11-01T00:00:00Z" })
                })
                .collect();
            notes
                .extend((50..100).map(
                    |i| json!({ "id": i, "body": "changed the description", "system": true }),
                ));
            return Reply::json(&Value::Array(notes));
        }
        Reply::json(&issue(&base, 5))
    })
    .await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(detail.comments.len(), MAX_COMMENTS);
    assert_eq!(
        server
            .seen()
            .iter()
            .filter(|r| r.path().ends_with("/notes"))
            .count(),
        1,
        "the reader stops once it has fifty comments"
    );
}

#[tokio::test]
async fn note_pages_are_bounded_to_five() {
    let server = Server::start(|req| {
        if req.path().ends_with("/notes") {
            let notes: Vec<Value> = (0..100)
                .map(|i| json!({ "id": i, "body": "changed the description", "system": true }))
                .collect();
            return Reply::json(&Value::Array(notes));
        }
        Reply::json(&issue(&base_of(req), 5))
    })
    .await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert!(detail.comments.is_empty());
    assert_eq!(
        server
            .seen()
            .iter()
            .filter(|r| r.path().ends_with("/notes"))
            .count(),
        5,
        "at most five notes pages are read"
    );
}

#[tokio::test]
async fn a_subgroup_path_is_one_encoded_segment() {
    let server = answering(vec![1]).await;
    let gitlab = reader(&server);
    gitlab
        .list("grp/sub/deep/proj", &IssueQuery::default())
        .await
        .unwrap();
    gitlab.get("grp/sub/deep/proj", "5").await.unwrap();
    let paths: Vec<String> = server.seen().iter().map(|r| r.path().to_owned()).collect();
    for want in [
        "/api/v4/projects/grp%2Fsub%2Fdeep%2Fproj/issues",
        "/api/v4/projects/grp%2Fsub%2Fdeep%2Fproj/issues_statistics",
        "/api/v4/projects/grp%2Fsub%2Fdeep%2Fproj/issues/5",
        "/api/v4/projects/grp%2Fsub%2Fdeep%2Fproj/issues/5/notes",
    ] {
        assert!(paths.iter().any(|p| p == want), "{want} in {paths:?}");
    }
    assert!(paths.iter().all(|p| !p.contains("grp/")), "{paths:?}");
}

#[tokio::test]
async fn a_scope_or_key_that_is_not_plain_is_refused_before_a_request() {
    let server = answering(vec![1]).await;
    let gitlab = reader(&server);
    for scope in [
        "",
        "proj",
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
        let listed = gitlab.list(scope, &IssueQuery::default()).await.map(|_| ());
        assert!(matches!(listed, Err(CoreError::Invalid(_))), "{scope:?}");
        let got = gitlab.get(scope, "1").await.map(|_| ());
        assert!(matches!(got, Err(CoreError::Invalid(_))), "{scope:?}");
    }
    for key in ["", "abc", "1/2", "1?x", "1234567890", "-1", "1 "] {
        let got = gitlab.get("grp/proj", key).await.map(|_| ());
        assert!(matches!(got, Err(CoreError::Invalid(_))), "{key:?}");
    }
    assert!(server.seen().is_empty());
}

#[tokio::test]
async fn a_detail_carries_the_body_the_comments_and_no_linked_pulls() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/notes") {
            return Reply::json(&json!([
                { "id": 1, "body": "first", "system": false, "author": { "username": "bo" }, "created_at": "2026-11-03T00:00:00Z" },
                { "id": 2, "body": "closed", "system": true, "author": { "username": "bo" }, "created_at": "2026-11-04T00:00:00Z" },
                { "id": 3, "body": "second", "author": { "username": "cy" }, "created_at": "2026-11-05T00:00:00Z" }
            ]));
        }
        let mut one = issue(&base, 5);
        one["state"] = json!("closed");
        one["closed_at"] = json!("2026-11-06T00:00:00Z");
        one["description"] = Value::Null;
        Reply::json(&one)
    })
    .await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(detail.summary.display_key, "#5");
    assert_eq!(detail.summary.state.name, "Closed");
    assert_eq!(detail.summary.state.close_reason, None);
    assert_eq!(detail.body, "", "a missing description is empty");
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
        "merge requests are Planned"
    );
    assert!(detail.linked_threads.is_empty());
    let notes = server
        .seen()
        .into_iter()
        .find(|r| r.path().ends_with("/notes"))
        .unwrap();
    assert_eq!(notes.param("sort").as_deref(), Some("asc"));
}

#[test]
fn a_remote_gives_the_project_path_only_on_the_connections_host() {
    let gitlab = "https://gitlab.example.com";
    for (url, host, path) in [
        (
            "https://gitlab.example.com/grp/sub/proj.git",
            gitlab,
            Some("grp/sub/proj"),
        ),
        (
            "https://gitlab.example.com/grp/proj",
            gitlab,
            Some("grp/proj"),
        ),
        (
            "https://oauth2:tok@gitlab.example.com/grp/proj.git/",
            gitlab,
            Some("grp/proj"),
        ),
        (
            "https://GitLab.Example.com/Grp/Proj.git",
            gitlab,
            Some("Grp/Proj"),
        ),
        (
            "git@gitlab.example.com:grp/sub/proj.git",
            gitlab,
            Some("grp/sub/proj"),
        ),
        (
            "ssh://git@gitlab.example.com:2222/grp/proj.git",
            gitlab,
            Some("grp/proj"),
        ),
        (
            "https://gitlab.example.com:8443/grp/proj.git",
            "https://gitlab.example.com:8443",
            Some("grp/proj"),
        ),
        (
            "https://example.com/forge/grp/proj.git",
            "https://example.com/forge",
            Some("grp/proj"),
        ),
        (
            "https://example.com/grp/proj.git",
            "https://example.com/forge",
            None,
        ),
        ("https://gitlab.example.com.evil.com/grp/proj", gitlab, None),
        ("https://evil.com/gitlab.example.com/grp/proj", gitlab, None),
        ("git@github.com:acme/app.git", gitlab, None),
        ("https://github.com/acme/app", gitlab, None),
        ("https://gitlab.example.com/grp", gitlab, None),
        ("https://gitlab.example.com/grp/proj/-/issues", gitlab, None),
        ("https://gitlab.example.com/grp/../proj", gitlab, None),
        ("http://gitlab.example.com/grp/proj", gitlab, None),
        ("/local/path", gitlab, None),
        ("", gitlab, None),
        ("https://gitlab.example.com/grp/proj", "not a host", None),
    ] {
        assert_eq!(
            gitlab_path_of_remote(url, host).as_deref(),
            path,
            "{url} on {host}"
        );
    }
}
