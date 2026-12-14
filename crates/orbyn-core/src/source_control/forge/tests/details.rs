use super::*;

#[test]
fn the_details_response_merges_per_pull_request() {
    let details = parse_details(&details_response(), "proj", &[3, 4, 5, 6, 7]);
    // A pull request that is missing, null or incomplete has no entry at all.
    assert_eq!(
        details
            .keys()
            .copied()
            .collect::<std::collections::BTreeSet<_>>(),
        [3, 4].into()
    );
    let three = &details[&3];
    assert_eq!(three.project_id, "proj");
    assert_eq!(three.created_at.as_deref(), Some("2026-01-02T03:04:05Z"));
    // Conversation comments plus every review's comments.
    assert_eq!(three.comment_count, Some(5));
    let reviewers = three.requested_reviewers.as_ref().unwrap();
    assert_eq!(
        reviewers
            .iter()
            .map(|r| (r.name.as_str(), r.kind.as_str()))
            .collect::<Vec<_>>(),
        [("sam", "user"), ("core", "team")]
    );
    // The viewer is matched ignoring case, and a null author is skipped.
    assert_eq!(
        three.viewer_review_state.as_deref(),
        Some("changes_requested")
    );
    // The forge's MERGEABLE/CONFLICTING/UNKNOWN words, in the contract's own spelling.
    assert_eq!(three.mergeable.as_deref(), Some("conflicting"));
    let four = &details[&4];
    assert_eq!(four.requested_reviewers.as_deref(), Some(&[][..]));
    assert_eq!(four.viewer_review_state.as_deref(), Some("none"));
    assert_eq!(four.comment_count, Some(0));
    assert_eq!(four.mergeable.as_deref(), Some("mergeable"));
}

#[test]
fn without_a_viewer_the_review_state_is_absent_not_none() {
    let mut response = details_response();
    response["data"]["viewer"] = Value::Null;
    let details = parse_details(&response, "proj", &[3]);
    assert_eq!(details[&3].viewer_review_state, None);
    assert_eq!(details[&3].comment_count, Some(5));
}

#[test]
fn details_are_absent_when_the_batch_fails_or_the_limit_is_spent() {
    let ok = details_response().to_string();
    assert!(matches!(
        classify_details(true, &ok, "", "p", &[3]),
        DetailsOutcome::Details(found) if found.len() == 1
    ));
    for (success, stdout, stderr) in [
        (false, "", "GraphQL: API rate limit already exceeded"),
        (false, r#"{"errors":[{"type":"RATE_LIMITED"}]}"#, ""),
    ] {
        assert_eq!(
            classify_details(success, stdout, stderr, "p", &[3]),
            DetailsOutcome::RateLimited
        );
    }
    for (success, stdout) in [
        (false, ""),
        (true, "not json"),
        (
            true,
            r#"{"data":{},"errors":[{"message":"Could not resolve"}]}"#,
        ),
    ] {
        assert_eq!(
            classify_details(success, stdout, "", "p", &[3]),
            DetailsOutcome::Unavailable
        );
    }
}

#[test]
fn errors_beside_data_keep_every_row_that_came_back() {
    let mut response = details_response();
    // p5 is null, and an error inside p4 nulled a node of an otherwise whole row.
    response["errors"] = json!([
        { "type": "NOT_FOUND", "path": ["repository", "p5"] },
        { "type": "FORBIDDEN", "path": ["repository", "p4", "reviewRequests", "nodes", 0, "requestedReviewer"] },
    ]);
    let outcome = classify_details(false, &response.to_string(), "", "p", &[3, 4, 5]);
    let DetailsOutcome::Details(found) = outcome else {
        panic!("rows with data are kept: {outcome:?}");
    };
    assert_eq!(found.keys().copied().collect::<Vec<_>>(), [3]);
}

#[test]
fn the_details_query_names_one_alias_per_pull_request() {
    let query = details_query(&[3, 40]);
    assert!(query.contains("viewer{login}"));
    assert!(
        query.contains("p3:pullRequest(number:3)") && query.contains("p40:pullRequest(number:40)")
    );
    assert_eq!(query.matches("pullRequest(").count(), 2);
    assert_eq!(
        query
            .matches(
                "latestOpinionatedReviews(first:100,writersOnly:true){totalCount pageInfo{hasNextPage} nodes{state}}"
            )
            .count(),
        2
    );
    assert!(query.contains("reviews(first:100){totalCount pageInfo{hasNextPage} nodes"));
    // Both review connections name the page after them, so a read can continue instead of
    // stopping at fifty.
    assert!(query.contains("latestReviews(first:50){pageInfo{hasNextPage endCursor} nodes"));
    assert!(query.contains("reviewRequests(first:50){pageInfo{hasNextPage endCursor} nodes"));
    assert_eq!(query.matches("mergeable").count(), 2);
    assert_eq!(super::super::details::DETAILS_BATCH, 25);
    assert_eq!(super::super::details::DETAILS_ROW_LIMIT, 100);
    assert_eq!(
        super::super::details::DETAILS_TIMEOUT,
        Duration::from_secs(20)
    );
    assert_eq!(DETAILS_PAGE_SIZE, 50);
    assert_eq!(DETAILS_PAGE_ROUNDS, 3);
    // The read is bounded: first page plus three follow-ups of fifty each.
    assert_eq!((1 + DETAILS_PAGE_ROUNDS) * DETAILS_PAGE_SIZE, 200);
}

#[test]
fn a_page_query_reads_each_pending_connection_after_its_own_cursor() {
    let pending = vec![
        PendingPage {
            number: 3,
            kind: PageKind::Requests,
            cursor: "r1".into(),
        },
        PendingPage {
            number: 3,
            kind: PageKind::Reviews,
            cursor: "v1".into(),
        },
        PendingPage {
            number: 4,
            kind: PageKind::Reviews,
            cursor: "v4".into(),
        },
    ];
    let query = page_query(&pending);
    assert_eq!(query.matches("pullRequest(").count(), 2);
    assert!(query.contains(
        r#"p3:pullRequest(number:3){reviewRequests(first:50,after:"r1"){pageInfo{hasNextPage endCursor} nodes"#
    ));
    assert!(query.contains(r#"latestReviews(first:50,after:"v1"){pageInfo"#));
    assert!(query.contains(r#"p4:pullRequest(number:4){latestReviews(first:50,after:"v4")"#));
    // An opaque cursor is escaped into the query, never pasted in raw.
    let escaped = page_query(&[PendingPage {
        number: 7,
        kind: PageKind::Requests,
        cursor: "a\"b\\c".into(),
    }]);
    assert!(escaped.contains(r#"after:"a\"b\\c""#));
}

#[test]
fn details_carry_whether_the_forge_can_merge() {
    let details = parse_details(&details_response(), "proj", &[3, 4]);
    assert_eq!(details[&3].mergeable.as_deref(), Some("conflicting"));
    assert_eq!(details[&4].mergeable.as_deref(), Some("mergeable"));
    // A forge that does not say leaves it absent, never a guessed word.
    let mut quiet = details_response();
    for number in [3, 4] {
        quiet["data"]["repository"][format!("p{number}")]
            .as_object_mut()
            .unwrap()
            .remove("mergeable");
    }
    let details = parse_details(&quiet, "proj", &[3, 4]);
    assert_eq!(details[&3].mergeable, None);
    assert_eq!(details[&4].mergeable, None);
    // The list reads it beside the other facts, so a row that only carries it still shows.
    let mut only = details_response();
    only["data"]["repository"]["p3"] = json!({ "mergeable": "UNKNOWN" });
    assert_eq!(
        parse_details(&only, "proj", &[3])[&3].mergeable.as_deref(),
        Some("unknown")
    );
}

#[test]
fn a_truncated_reviewer_connection_withholds_what_it_could_not_name() {
    let mut response = details_response();
    // Both connections report a page after this one, so neither can name everyone.
    response["data"]["repository"]["p3"]["reviewRequests"]["pageInfo"]["hasNextPage"] = true.into();
    response["data"]["repository"]["p3"]["latestReviews"]["pageInfo"]["hasNextPage"] = true.into();
    let details = parse_details(&response, "p", &[3]);
    assert_eq!(details[&3].requested_reviewers, None);
    assert_eq!(details[&3].viewer_review_state, None);
    // The facts that came back whole are still served.
    assert_eq!(details[&3].comment_count, Some(5));
    assert_eq!(
        details[&3].created_at.as_deref(),
        Some("2026-01-02T03:04:05Z")
    );
    assert_eq!(details[&3].mergeable.as_deref(), Some("conflicting"));
    // A connection that does not say whether it continues cannot be read as whole either.
    for bad in [
        Value::Null,
        json!({}),
        json!({"hasNextPage": null}),
        json!({"hasNextPage": "false"}),
    ] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["reviewRequests"]["pageInfo"] = bad.clone();
        response["data"]["repository"]["p3"]["latestReviews"]["pageInfo"] = bad;
        let details = parse_details(&response, "p", &[3]);
        assert_eq!(details[&3].requested_reviewers, None);
        assert_eq!(details[&3].viewer_review_state, None);
        assert_eq!(details[&3].comment_count, Some(5));
    }
}

/// A batched answer whose p3 review connections name a page after their first.

#[test]
fn a_paused_details_request_withholds_the_approval_count_too() {
    assert_eq!(
        super::super::details::DETAIL_FIELDS,
        [
            "created_at",
            "requested_reviewers",
            "viewer_review_state",
            "comment_count",
            "approval_count",
            "mergeable"
        ]
    );
}

#[test]
fn approvals_require_a_complete_latest_opinionated_connection() {
    let mut response = details_response();
    let connection = json!({"totalCount": 3, "pageInfo": {"hasNextPage": false}, "nodes": [
        {"state": "APPROVED"}, {"state": "CHANGES_REQUESTED"}, {"state": "APPROVED"}
    ]});
    response["data"]["repository"]["p3"]["latestOpinionatedReviews"] = connection.clone();
    let read = |response: &Value| {
        let found = parse_details(response, "proj", &[3]);
        let row = serde_json::to_value(&found[&3]).unwrap();
        assert_eq!(row["comment_count"], 5);
        row.get("approval_count").cloned()
    };
    assert_eq!(read(&response), Some(json!(2)));
    for nodes in [
        json!([]),
        json!([{"state":"COMMENTED"}, {"state":"DISMISSED"}, {"state":"PENDING"}]),
    ] {
        response["data"]["repository"]["p3"]["latestOpinionatedReviews"] = json!({
            "totalCount": nodes.as_array().unwrap().len(), "pageInfo": {"hasNextPage":false}, "nodes":nodes
        });
        assert_eq!(read(&response), Some(json!(0)));
    }
    for invalid in [
        Value::Null,
        json!({}),
        json!({"totalCount":0,"nodes":[],"pageInfo":{}}),
        json!({"totalCount":0,"nodes":[],"pageInfo":{"hasNextPage":true}}),
        json!({"totalCount":1,"nodes":[],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":-1,"nodes":[],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":0.0,"nodes":[],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":"0","nodes":[],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":1,"nodes":[null],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":1,"nodes":[{}],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":1,"nodes":[{"state":"FUTURE"}],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":1,"nodes":[{"state":5}],"pageInfo":{"hasNextPage":false}}),
    ] {
        response["data"]["repository"]["p3"]["latestOpinionatedReviews"] = invalid;
        assert_eq!(read(&response), None);
    }
    response["data"]["repository"]["p3"]
        .as_object_mut()
        .unwrap()
        .remove("latestOpinionatedReviews");
    assert_eq!(read(&response), None);
    response["data"]["repository"]["p3"]["latestOpinionatedReviews"] = connection;
    response["errors"] = json!([{"path":["repository","p3","latestOpinionatedReviews","nodes",0]}]);
    assert_eq!(
        classify_details(false, &response.to_string(), "", "proj", &[3]),
        DetailsOutcome::Unavailable
    );
}

#[test]
fn details_comment_count_is_unknown_when_reviews_are_paginated() {
    let mut response = details_response();
    response["data"]["repository"]["p3"]["reviews"] = json!({
        "totalCount": 101, "pageInfo": {"hasNextPage": true},
        "nodes": vec![json!({"comments": {"totalCount": 1}}); 100]
    });
    let details = parse_details(&response, "p", &[3]);
    assert_eq!(details[&3].comment_count, None);
    assert_eq!(
        details[&3].viewer_review_state.as_deref(),
        Some("changes_requested")
    );
    assert_eq!(details[&3].requested_reviewers.as_ref().unwrap().len(), 2);
    // The flag is independently required, even when a stale total matches the page.
    response["data"]["repository"]["p3"]["reviews"]["totalCount"] = 100.into();
    assert_eq!(parse_details(&response, "p", &[3])[&3].comment_count, None);
}

#[test]
fn details_comment_count_requires_consistent_complete_connection_metadata() {
    for bad in [
        Value::Null,
        json!(-1),
        json!(1.5),
        json!("2"),
        json!(1),
        json!(3),
    ] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["reviews"]["totalCount"] = bad;
        assert_eq!(parse_details(&response, "p", &[3])[&3].comment_count, None);
    }
    for bad in [
        Value::Null,
        json!({}),
        json!({"hasNextPage": null}),
        json!({"hasNextPage": "false"}),
    ] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["reviews"]["pageInfo"] = bad;
        assert_eq!(parse_details(&response, "p", &[3])[&3].comment_count, None);
    }
    let mut missing = details_response();
    missing["data"]["repository"]["p3"]["reviews"]
        .as_object_mut()
        .unwrap()
        .remove("totalCount");
    assert_eq!(parse_details(&missing, "p", &[3])[&3].comment_count, None);
}

#[test]
fn details_malformed_review_arrays_leave_other_known_fields_available() {
    for bad in [
        Value::Null,
        json!([]),
        json!({}),
        json!({"nodes": null}),
        json!({"nodes": {}}),
    ] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["reviews"] = bad;
        let details = parse_details(&response, "p", &[3]);
        assert_eq!(details[&3].comment_count, None);
        assert!(details[&3].created_at.is_some());
        assert_eq!(
            details[&3].viewer_review_state.as_deref(),
            Some("changes_requested")
        );
    }
}

#[test]
fn details_missing_or_invalid_comment_counts_are_never_summed_as_zero() {
    for bad in [
        Value::Null,
        json!({}),
        json!({"comments": {}}),
        json!({"comments": {"totalCount": -1}}),
        json!({"comments": {"totalCount": 1.5}}),
        json!({"comments": {"totalCount": "3"}}),
    ] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["reviews"]["nodes"][0] = bad;
        assert_eq!(parse_details(&response, "p", &[3])[&3].comment_count, None);
    }
    for bad in [Value::Null, json!(-1), json!(1.5), json!("2")] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["comments"]["totalCount"] = bad;
        let details = parse_details(&response, "p", &[3]);
        assert_eq!(details[&3].comment_count, None);
        assert!(details[&3].created_at.is_some());
    }
}

#[test]
fn details_comment_count_overflow_is_unknown_instead_of_saturated_or_wrapped() {
    for count in [u64::from(u32::MAX), u64::MAX] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["reviews"]["nodes"][0]["comments"]["totalCount"] =
            count.into();
        assert_eq!(parse_details(&response, "p", &[3])[&3].comment_count, None);
    }
}

#[test]
fn details_complete_hundred_review_boundary_and_known_zero_are_preserved() {
    let mut response = details_response();
    for count in [100, 101] {
        response["data"]["repository"]["p3"]["reviews"] = json!({
            "totalCount": count, "pageInfo": {"hasNextPage": false},
            "nodes": vec![json!({"comments": {"totalCount": 1}}); count]
        });
        assert_eq!(
            parse_details(&response, "p", &[3])[&3].comment_count,
            if count == 100 { Some(102) } else { None }
        );
    }
    assert_eq!(
        parse_details(&response, "p", &[4])[&4].comment_count,
        Some(0)
    );
}

#[tokio::test]
async fn details_core_cache_and_wire_keep_unknown_distinct_from_zero() {
    use orbyn_contracts::{PullDetailsRef, PullDetailsRequest};
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    let dir = crate::testing::TempDir::new();
    let folder = dir.path().join("repo");
    std::fs::create_dir(&folder).unwrap();
    crate::testing::run_git(&folder, &["init", "-q", "-b", "main"]);
    crate::testing::run_git(
        &folder,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/fixture.git",
        ],
    );
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    let core = crate::Core::open(config).unwrap();
    let project = core
        .store
        .add_project(crate::store::NewProject {
            path: folder.to_str().unwrap(),
            name: "fixture",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "fixture").unwrap();
    let answer = Arc::new(Mutex::new(details_response()));
    answer.lock().unwrap()["data"]["repository"]["p3"]["reviews"]["pageInfo"]["hasNextPage"] =
        true.into();
    let calls = Arc::new(AtomicUsize::new(0));
    let (read_answer, read_calls) = (answer.clone(), calls.clone());
    let fixture = Arc::new(move |forge, _cwd: &Path, args: &[&str]| {
        assert_eq!(forge, Forge::GitHub);
        assert_eq!(&args[..2], &["api", "graphql"]);
        assert!(args.last().unwrap().contains("pageInfo{hasNextPage}"));
        read_calls.fetch_add(1, Ordering::SeqCst);
        Ok(read_answer.lock().unwrap().to_string())
    });
    super::super::process::with_crew_fixture(fixture, async {
        let mut request = PullDetailsRequest {
            pulls: [3, 4, 3]
                .into_iter()
                .map(|number| PullDetailsRef {
                    project_id: project.id.clone(),
                    repo_id: None,
                    number,
                    updated_at: Some("unchanged".into()),
                })
                .collect(),
            fresh: false,
        };
        let first = core.pull_details(&request).await.unwrap();
        assert_eq!(first.details.len(), 2);
        let wire = serde_json::to_value(&first).unwrap();
        let rows = wire["details"].as_array().unwrap();
        assert!(
            rows.iter()
                .find(|r| r["number"] == 3)
                .unwrap()
                .get("comment_count")
                .is_none()
        );
        assert_eq!(
            rows.iter().find(|r| r["number"] == 4).unwrap()["comment_count"],
            0
        );
        assert_eq!(
            core.pull_details(&request).await.unwrap().details,
            first.details
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        *answer.lock().unwrap() = details_response();
        request.fresh = true;
        let complete = core.pull_details(&request).await.unwrap();
        assert_eq!(
            complete
                .details
                .iter()
                .find(|r| r.number == 3)
                .unwrap()
                .comment_count,
            Some(5)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    })
    .await;
}
