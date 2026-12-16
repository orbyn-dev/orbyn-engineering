use super::*;
use serde_json::json;

#[tokio::test]
async fn an_empty_page_has_no_next_cursor() {
    let server = Server::start(|_| list_reply(Vec::new(), false, Some("end-of-list"))).await;
    let page = reader(&server)
        .list("ENG", &IssueQuery::default())
        .await
        .unwrap();
    assert!(page.issues.is_empty());
    assert_eq!(
        page.next, None,
        "hasNextPage decides, not an endCursor on the last page"
    );
    let sent = list_request(&server);
    assert_eq!(sent.line, "POST /graphql HTTP/1.1");
    assert_eq!(variables_of(&sent)["after"], Value::Null);
    assert_eq!(variables_of(&sent)["first"], 50);
}

#[tokio::test]
async fn the_request_is_a_fixed_query_with_the_values_only_in_variables() {
    let evil = "\"; } { issues { nodes { identifier } } } #";
    let server = Server::start(|_| list_reply(vec![row("ENG-1")], false, None)).await;
    reader(&server)
        .list(
            "ENG",
            &IssueQuery {
                state: StateFilter::Closed,
                labels: vec!["bug".into(), "ui\"; }".into()],
                assignee: AssigneeFilter::Login("bo".into()),
                text: evil.into(),
                ..IssueQuery::default()
            },
        )
        .await
        .unwrap();
    let sent = list_request(&server);
    let body = body_of(&sent);
    let query = body["query"].as_str().unwrap();
    assert!(query.starts_with("query OrbynIssues("), "{query}");
    assert!(!query.contains(evil), "no text is spliced into the query");
    assert!(!query.contains("ui\"; }"), "no label is spliced");
    assert!(query.contains("$text") && query.contains("$label0"));
    assert!(query.contains("$label1") && !query.contains("$labels"));
    assert!(query.contains("$assignee") && query.contains("$state"));
    assert_eq!(body["variables"]["text"], evil);
    assert_eq!(body["variables"]["label0"], "bug");
    assert_eq!(body["variables"]["label1"], "ui\"; }");
    assert_eq!(body["variables"]["assignee"], "bo");
    assert_eq!(
        body["variables"]["state"],
        json!(["completed", "canceled", "duplicate"])
    );
    assert_eq!(body.as_object().unwrap().len(), 2);
    for seen in server.seen() {
        assert!(
            seen.line.starts_with("POST "),
            "queries only: {}",
            seen.line
        );
        assert!(
            !seen.body.to_ascii_lowercase().contains("mutation"),
            "no mutation ever: {}",
            seen.body
        );
        assert!(seen.body.contains("\"query\""), "{}", seen.body);
    }
}

#[tokio::test]
async fn a_scope_or_key_that_is_not_plain_is_refused_before_a_request() {
    let server = Server::start(|_| list_reply(vec![row("ENG-1")], false, None)).await;
    let linear = reader(&server);
    for scope in [
        "",
        "eng",
        "E",
        "ENG-1",
        "ENG_1",
        "ENG 1",
        "ENG\n1",
        "ENG123456789",
        "ÉNG",
        "ENG/1",
    ] {
        let listed = linear.list(scope, &IssueQuery::default()).await.map(|_| ());
        assert!(matches!(listed, Err(CoreError::Invalid(_))), "{scope:?}");
        let got = linear.get(scope, "ENG-1").await.map(|_| ());
        assert!(matches!(got, Err(CoreError::Invalid(_))), "{scope:?}");
    }
    for key in [
        "",
        "ENG",
        "eng-1",
        "ENG-",
        "ENG-1234567890",
        "ENG-1-2",
        "not-a-uuid",
        "00000000-0000-0000-0000-00000000000g",
        "0123456789abcdef0123456789abcdef",
    ] {
        let got = linear.get("ENG", key).await.map(|_| ());
        assert!(matches!(got, Err(CoreError::Invalid(_))), "{key:?}");
    }
    assert!(server.seen().is_empty(), "nothing was sent");
    for scope in ["ENG", "A1", "ABCDEFGHIJ"] {
        assert!(team_key(scope).is_ok(), "{scope}");
    }
    for key in ["ENG-1", "ENG-123", UUID] {
        assert!(issue_key(key).is_ok(), "{key}");
    }
    assert!(issue_key(&UUID.to_ascii_uppercase()).is_ok());
}

#[tokio::test]
async fn the_real_client_will_not_speak_plain_http() {
    let server = Server::start(|_| list_reply(vec![row("ENG-1")], false, None)).await;
    let client = build_client(true).unwrap();
    let err = client
        .post(format!("{}/graphql", server.base))
        .body("{}")
        .send()
        .await
        .unwrap_err();
    assert!(err.is_request() || err.is_builder(), "{err:?}");
    assert!(server.seen().is_empty(), "nothing reached the server");
}

#[tokio::test]
async fn each_graphql_error_maps_to_fixed_copy_and_never_leaks_the_token() {
    for code in ["AUTHENTICATION_ERROR", "FORBIDDEN", "RATELIMITED", "OTHER"] {
        let error = list_error(move || graphql_error(code)).await;
        for text in [
            error.to_string(),
            error.public_message(),
            format!("{error:?}"),
        ] {
            assert!(
                !text.contains("SECRET") && !text.contains("secret-detail"),
                "{code}: {text}"
            );
        }
    }
    assert!(matches!(
        list_error(|| graphql_error("AUTHENTICATION_ERROR")).await,
        CoreError::TrackerNotConnected(m)
            if m == "Linear did not accept the saved token. Connect again with a new one."
    ));
    assert!(matches!(
        list_error(|| graphql_error("FORBIDDEN")).await,
        CoreError::TrackerForbidden(m) if m == "Linear refused access to this team."
    ));
    assert!(matches!(
        list_error(|| graphql_error("SOMETHING_ELSE")).await,
        CoreError::TrackerUnavailable(m) if m == "Linear did not answer."
    ));
    assert!(matches!(
        list_error(|| graphql_error("RATELIMITED").header("retry-after", "42")).await,
        CoreError::TrackerRateLimited(m) if m.contains("42 seconds") && !m.contains("raw-tracker-text")
    ));
    assert!(matches!(
        detail_error(|| graphql_error_type("authentication error")).await,
        CoreError::TrackerNotConnected(m)
            if m == "Linear did not accept the saved token. Connect again with a new one."
    ));
    assert!(matches!(
        detail_error(|| graphql_error_type("AuthenticationError")).await,
        CoreError::TrackerNotConnected(m)
            if m == "Linear did not accept the saved token. Connect again with a new one."
    ));
    assert!(matches!(
        detail_error(|| graphql_error_type("forbidden")).await,
        CoreError::TrackerForbidden(m) if m == "Linear refused access to this team."
    ));
    assert!(matches!(
        detail_error(|| graphql_error_type("ratelimited").header("retry-after", "42")).await,
        CoreError::TrackerRateLimited(m) if m.contains("42 seconds")
    ));
    assert!(matches!(
        detail_error(|| graphql_error_type("RATE_LIMITED")).await,
        CoreError::TrackerRateLimited(m) if m.contains("in a minute")
    ));
    for (kind, not_found) in [
        ("invalid input", true),
        ("not found", true),
        ("entity not found", true),
        ("feature not accessible", false),
    ] {
        let error = detail_error(move || graphql_error_type(kind)).await;
        if not_found {
            assert!(
                matches!(&error, CoreError::NotFound(m) if m == "issue"),
                "{kind}: {error:?}"
            );
        } else {
            assert!(
                matches!(&error, CoreError::TrackerUnavailable(m) if m == "Linear did not answer."),
                "{kind}: {error:?}"
            );
        }
    }
    assert!(matches!(
        list_error(|| graphql_error_type("invalid input")).await,
        CoreError::TrackerUnavailable(m) if m == "Linear did not answer."
    ));
    let both = Server::start(|_| {
        Reply::json(&json!({
            "errors": [{
                "message": "raw",
                "extensions": { "type": "forbidden", "code": "AUTHENTICATION_ERROR" }
            }]
        }))
    })
    .await;
    assert!(matches!(
        reader(&both).get("ENG", "ENG-1").await.map(|_| ()),
        Err(CoreError::TrackerForbidden(m)) if m == "Linear refused access to this team."
    ));
    let null = Server::start(|_| Reply::json(&json!({ "data": { "issue": null } }))).await;
    assert!(matches!(
        reader(&null).get("ENG", "ENG-1").await.map(|_| ()),
        Err(CoreError::NotFound(m)) if m == "issue"
    ));
    let empty = Server::start(|_| {
        Reply::json(&json!({
            "errors": [],
            "data": { "issues": {
                "nodes": [],
                "pageInfo": { "hasNextPage": false, "endCursor": null }
            } }
        }))
    })
    .await;
    let page = reader(&empty)
        .list("ENG", &IssueQuery::default())
        .await
        .unwrap();
    assert!(
        page.issues.is_empty(),
        "an empty errors array is not a failure"
    );
}

#[tokio::test]
async fn an_oversized_teams_or_comments_answer_is_refused() {
    let big = vec![b'a'; MAX_RESPONSE + 1];
    let server = Server::start(move |_| Reply::raw(200, big.clone())).await;
    let teams = reader(&server).scopes().await.map(|_| ()).unwrap_err();
    assert!(
        matches!(&teams, CoreError::TrackerUnavailable(m) if m == "Linear answered more than we read."),
        "teams: {teams:?}"
    );
    let server = Server::start(|_| {
        let mut one = row("ENG-1");
        one["comments"] = json!({ "nodes": [comment(1, &"n".repeat(MAX_RESPONSE))] });
        Reply::json(&json!({ "data": { "issue": one } }))
    })
    .await;
    let comments = reader(&server)
        .get("ENG", "ENG-1")
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(&comments, CoreError::TrackerUnavailable(m) if m == "Linear answered more than we read."),
        "comments answer: {comments:?}"
    );
}

#[tokio::test]
async fn a_detail_carries_the_description_the_comments_and_no_linked_pulls() {
    let server = Server::start(|_| {
        let mut one = row("ENG-5");
        one["state"] = json!({ "name": "In Review", "type": "started" });
        one["description"] = json!("The body");
        detail_reply(one, vec![comment(1, "first"), comment(2, "second")])
    })
    .await;
    let detail = reader(&server).get("ENG", "ENG-5").await.unwrap();
    assert_eq!(detail.summary.display_key, "ENG-5");
    assert_eq!(detail.summary.state.name, "In Review");
    assert_eq!(detail.summary.state.close_reason, None);
    assert_eq!(detail.body, "The body");
    assert_eq!(
        detail
            .comments
            .iter()
            .map(|c| c.body.as_str())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    assert_eq!(detail.comments[0].id, "1");
    assert_eq!(detail.comments[1].author.as_ref().unwrap().login, "Bo");
    assert!(
        detail.linked_pull_requests.is_empty(),
        "linked pull requests are Planned"
    );
    assert!(detail.linked_threads.is_empty());
    let sent = detail_request(&server);
    assert_eq!(variables_of(&sent)["id"], "ENG-5");
    assert!(query_of(&sent).contains("comments(first: 50)"));
    assert!(query_of(&sent).contains("issue(id: $id)"));
    reader(&server).get("ENG", UUID).await.unwrap();
    assert_eq!(variables_of(&detail_request(&server))["id"], UUID);
}

#[tokio::test]
async fn teams_the_key_can_see_fill_in_for_a_connection_with_no_scope() {
    let server = Server::start(|_| {
        let mut nodes: Vec<Value> = (0..25)
            .map(|i| json!({ "key": format!("T{i:02}") }))
            .collect();
        nodes.push(json!({ "key": "bad" }));
        nodes.push(json!({ "key": "T00" }));
        Reply::json(&json!({ "data": { "teams": { "nodes": nodes } } }))
    })
    .await;
    let keys = reader(&server).scopes().await.unwrap();
    assert_eq!(keys.len(), MAX_TEAMS);
    assert_eq!(keys[0], "T00");
    assert!(keys.iter().all(|key| team_key(key).is_ok()));
    let sent = teams_request(&server);
    assert_eq!(sent.line, "POST /graphql HTTP/1.1");
    assert_eq!(sent.header("authorization"), Some(TOKEN));
    let query = query_of(&sent);
    assert!(query.contains("teams(first: 20)"), "{query}");
    assert!(query.contains("nodes { key }"), "{query}");
    assert!(
        !sent.body.to_ascii_lowercase().contains("mutation"),
        "{}",
        sent.body
    );
}

#[test]
fn a_scope_is_a_team_key_and_nothing_longer() {
    for good in ["ENG", "A1", "ABCDEFGHIJ", "OPS2"] {
        assert!(team_key(good).is_ok(), "{good}");
    }
    for bad in [
        "",
        "E",
        "eng",
        "Eng",
        "ENG_1",
        "ENG-1",
        "ENG 1",
        "ABCDEFGHIJK",
        "1ENG",
        "ÉNG",
    ] {
        assert!(matches!(team_key(bad), Err(CoreError::Invalid(_))), "{bad}");
    }
    assert!(matches!(
        team_key(&"A".repeat(200)),
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn a_list_drops_rows_from_another_team() {
    let server = Server::start(|_| {
        list_reply(
            vec![row("ENG-1"), row("OPS-2"), row("NOTATEAM-3"), row("eng-4")],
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
        page.issues
            .iter()
            .map(|issue| issue.key.as_str())
            .collect::<Vec<_>>(),
        ["ENG-1"]
    );
}

#[tokio::test]
async fn a_duplicate_state_is_closed_with_the_canceled_time() {
    let server = Server::start(|_| {
        let mut duplicate = row("ENG-4");
        duplicate["state"] = json!({ "name": "Duplicate", "type": "duplicate" });
        duplicate["canceledAt"] = json!("2026-11-07T00:00:00Z");
        list_reply(vec![duplicate], false, None)
    })
    .await;
    let page = reader(&server)
        .list("ENG", &IssueQuery::default())
        .await
        .unwrap();
    let issue = &page.issues[0];
    assert_eq!(issue.state.category, IssueStateCategory::Closed);
    assert_eq!(issue.state.name, "Duplicate");
    assert_eq!(issue.closed_at.as_deref(), Some("2026-11-07T00:00:00Z"));
}

#[tokio::test]
async fn a_cross_team_identifier_is_not_found_before_a_request() {
    let server = Server::start(|_| list_reply(vec![row("OPS-7")], false, None)).await;
    let error = reader(&server)
        .get("ENG", "OPS-7")
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(&error, CoreError::NotFound(m) if m == "issue"),
        "{error:?}"
    );
    assert!(server.seen().is_empty(), "nothing was sent");
}

#[tokio::test]
async fn a_cross_team_uuid_is_not_found_after_the_lookup() {
    let server = Server::start(|_| detail_reply(row("OPS-9"), vec![])).await;
    let error = reader(&server)
        .get("ENG", UUID)
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(&error, CoreError::NotFound(m) if m == "issue"),
        "{error:?}"
    );
    assert_eq!(
        server.seen().len(),
        1,
        "the uuid names no team, so the lookup happens"
    );
}

#[tokio::test]
async fn comments_are_shown_oldest_first() {
    let server = Server::start(|_| {
        detail_reply(
            row("ENG-1"),
            vec![
                comment_at(3, "third", "2026-11-05T00:00:00Z"),
                comment_at(1, "first", "2026-11-03T00:00:00Z"),
                comment_at(2, "second", "2026-11-04T00:00:00Z"),
            ],
        )
    })
    .await;
    let detail = reader(&server).get("ENG", "ENG-1").await.unwrap();
    assert_eq!(
        detail
            .comments
            .iter()
            .map(|comment| comment.body.as_str())
            .collect::<Vec<_>>(),
        ["first", "second", "third"]
    );
    assert_eq!(detail.summary.comment_count, 3);
}

#[tokio::test]
async fn a_page_info_without_a_boolean_has_next_page_is_unreadable() {
    for page_info in [
        json!({ "endCursor": null }),
        json!({ "hasNextPage": null, "endCursor": null }),
        json!({ "hasNextPage": "yes", "endCursor": null }),
    ] {
        let page_info = page_info.clone();
        let server = Server::start(move |_| {
            Reply::json(&json!({
                "data": { "issues": { "nodes": [], "pageInfo": page_info } }
            }))
        })
        .await;
        let error = reader(&server)
            .list("ENG", &IssueQuery::default())
            .await
            .map(|_| ())
            .unwrap_err();
        assert!(
            matches!(&error, CoreError::TrackerUnavailable(m) if m == "Linear answered something unreadable."),
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn a_page_that_has_a_next_but_no_cursor_is_unreadable() {
    for page_info in [
        json!({ "hasNextPage": true }),
        json!({ "hasNextPage": true, "endCursor": null }),
        json!({ "hasNextPage": true, "endCursor": "" }),
        json!({ "hasNextPage": true, "endCursor": "a\u{1}b" }),
    ] {
        let page_info = page_info.clone();
        let server = Server::start(move |_| {
            Reply::json(&json!({
                "data": { "issues": { "nodes": [], "pageInfo": page_info } }
            }))
        })
        .await;
        let error = reader(&server)
            .list("ENG", &IssueQuery::default())
            .await
            .map(|_| ())
            .unwrap_err();
        assert!(
            matches!(&error, CoreError::TrackerUnavailable(m) if m == "Linear answered something unreadable."),
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn a_list_does_not_ask_for_descriptions_and_parses_a_hundred_issues() {
    let server = Server::start(|_| {
        list_reply(
            (1..=100)
                .map(|number| row(&format!("ENG-{number}")))
                .collect(),
            false,
            None,
        )
    })
    .await;
    let page = reader(&server)
        .list("ENG", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(page.issues.len(), 100);
    let list = list_request(&server);
    assert!(
        !query_of(&list).contains("description"),
        "the list must not ask for up to 100 bodies: {}",
        query_of(&list)
    );

    let server = Server::start(|_| detail_reply(row("ENG-1"), vec![])).await;
    reader(&server).get("ENG", "ENG-1").await.unwrap();
    assert!(
        query_of(&detail_request(&server)).contains("description"),
        "the detail still reads the body"
    );
}

#[tokio::test]
async fn a_label_filter_is_counted_in_characters_not_bytes() {
    let server = Server::start(|_| list_reply(Vec::new(), false, None)).await;
    let linear = reader(&server);
    for chars in [100, 101] {
        let label = "\u{e9}".repeat(chars);
        linear
            .list(
                "ENG",
                &IssueQuery {
                    labels: vec![label.clone()],
                    ..IssueQuery::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(variables_of(&list_request(&server))["label0"], label);
    }
    let before = server.seen().len();
    let refused = linear
        .list(
            "ENG",
            &IssueQuery {
                labels: vec!["\u{e9}".repeat(201)],
                ..IssueQuery::default()
            },
        )
        .await
        .map(|_| ());
    assert!(matches!(refused, Err(CoreError::Invalid(_))));
    assert_eq!(server.seen().len(), before, "refused before a request");
}
