use super::*;
use serde_json::json;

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
