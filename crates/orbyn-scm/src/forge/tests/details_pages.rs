use super::*;

fn paged_details_response() -> Value {
    let mut response = details_response();
    response["data"]["repository"]["p3"]["reviewRequests"] = json!({
        "pageInfo": { "hasNextPage": true, "endCursor": "requests-1" },
        "nodes": [
            { "requestedReviewer": { "__typename": "User", "login": "sam" } },
        ],
    });
    response["data"]["repository"]["p3"]["latestReviews"] = json!({
        "pageInfo": { "hasNextPage": true, "endCursor": "reviews-1" },
        "nodes": [
            { "author": { "login": "them" }, "state": "COMMENTED" },
        ],
    });
    response
}

#[tokio::test]
async fn the_next_reviewer_and_review_pages_are_read_and_merged() {
    use std::sync::{Arc, Mutex};
    let first = paged_details_response();
    // The team page repeats sam: a page boundary must not list anyone twice.
    let second = json!({ "data": { "repository": { "p3": {
        "reviewRequests": { "pageInfo": { "hasNextPage": false }, "nodes": [
            { "requestedReviewer": { "__typename": "Team", "slug": "core" } },
            { "requestedReviewer": { "__typename": "User", "login": "sam" } },
        ] },
        "latestReviews": { "pageInfo": { "hasNextPage": false }, "nodes": [
            { "author": { "login": "me" }, "state": "APPROVED" },
        ] },
    } } } });
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked = queries.clone();
    let fixture = Arc::new(move |forge, _cwd: &Path, args: &[&str]| {
        assert_eq!(forge, Forge::GitHub);
        assert_eq!(&args[..2], &["api", "graphql"]);
        let query = args.last().unwrap().to_string();
        asked.lock().unwrap().push(query.clone());
        if query.contains("after:") {
            Ok(second.to_string())
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("both pages were read: {outcome:?}");
    };
    let row = &found[&3];
    assert_eq!(
        row.requested_reviewers
            .as_ref()
            .unwrap()
            .iter()
            .map(|reviewer| (reviewer.name.as_str(), reviewer.kind.as_str()))
            .collect::<Vec<_>>(),
        [("sam", "user"), ("core", "team")]
    );
    assert_eq!(row.viewer_review_state.as_deref(), Some("approved"));
    let seen = queries.lock().unwrap();
    assert_eq!(seen.len(), 2, "{seen:?}");
    let follow = &seen[1];
    assert_eq!(follow.matches("pullRequest(").count(), 1);
    assert!(follow.contains(r#"reviewRequests(first:50,after:"requests-1")"#));
    assert!(follow.contains(r#"latestReviews(first:50,after:"reviews-1")"#));
}

#[tokio::test]
async fn every_later_review_page_is_read_in_cursor_order() {
    use std::sync::{Arc, Mutex};
    let first = paged_details_response();
    let second = json!({ "data": { "repository": { "p3": {
        "reviewRequests": {
            "pageInfo": { "hasNextPage": true, "endCursor": "requests-2" },
            "nodes": [{ "requestedReviewer": { "__typename": "User", "login": "bea" } }],
        },
        "latestReviews": {
            "pageInfo": { "hasNextPage": true, "endCursor": "reviews-2" },
            "nodes": [{ "author": { "login": "them2" }, "state": "COMMENTED" }],
        },
    } } } });
    let third = json!({ "data": { "repository": { "p3": {
        "reviewRequests": { "pageInfo": { "hasNextPage": false }, "nodes": [
            { "requestedReviewer": { "__typename": "Team", "slug": "core" } },
        ] },
        "latestReviews": { "pageInfo": { "hasNextPage": false }, "nodes": [
            { "author": { "login": "me" }, "state": "DISMISSED" },
        ] },
    } } } });
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked = queries.clone();
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap().to_string();
        asked.lock().unwrap().push(query.clone());
        if query.contains("requests-2") {
            Ok(third.to_string())
        } else if query.contains("after:") {
            Ok(second.to_string())
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("three pages were read: {outcome:?}");
    };
    let row = &found[&3];
    assert_eq!(
        row.requested_reviewers
            .as_ref()
            .unwrap()
            .iter()
            .map(|reviewer| reviewer.name.as_str())
            .collect::<Vec<_>>(),
        ["sam", "bea", "core"]
    );
    assert_eq!(row.viewer_review_state.as_deref(), Some("dismissed"));
    assert_eq!(queries.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn a_connection_past_the_page_cap_is_withheld_not_presented_as_complete() {
    use std::sync::{Arc, Mutex};
    let first = paged_details_response();
    let more = json!({ "data": { "repository": { "p3": {
        "reviewRequests": {
            "pageInfo": { "hasNextPage": true, "endCursor": "requests-more" },
            "nodes": [{ "requestedReviewer": { "__typename": "User", "login": "late" } }],
        },
        "latestReviews": {
            "pageInfo": { "hasNextPage": true, "endCursor": "reviews-more" },
            "nodes": [{ "author": { "login": "late" }, "state": "APPROVED" }],
        },
    } } } });
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked = queries.clone();
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap().to_string();
        asked.lock().unwrap().push(query.clone());
        if query.contains("after:") {
            Ok(more.to_string())
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("the first page is still served: {outcome:?}");
    };
    let row = &found[&3];
    // A page past the cap is unknown, never a short list or a guessed state.
    assert_eq!(row.requested_reviewers, None);
    assert_eq!(row.viewer_review_state, None);
    // The facts the cap did not touch are still served.
    assert_eq!(row.comment_count, Some(5));
    assert_eq!(row.created_at.as_deref(), Some("2026-01-02T03:04:05Z"));
    assert_eq!(row.mergeable.as_deref(), Some("conflicting"));
    assert_eq!(
        queries.lock().unwrap().len(),
        1 + DETAILS_PAGE_ROUNDS,
        "the read stops at the cap"
    );
}

#[tokio::test]
async fn a_continuation_without_a_cursor_is_not_followed_and_stays_unknown() {
    use std::sync::{Arc, Mutex};
    let mut first = paged_details_response();
    for field in ["reviewRequests", "latestReviews"] {
        first["data"]["repository"]["p3"][field]["pageInfo"]
            .as_object_mut()
            .unwrap()
            .remove("endCursor");
    }
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked = queries.clone();
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap().to_string();
        asked.lock().unwrap().push(query.clone());
        Ok(first.to_string())
    });
    let outcome = super::super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("the first page is still served: {outcome:?}");
    };
    let row = &found[&3];
    assert_eq!(row.requested_reviewers, None);
    assert_eq!(row.viewer_review_state, None);
    assert_eq!(row.comment_count, Some(5));
    assert_eq!(
        queries.lock().unwrap().len(),
        1,
        "no cursor, no page to ask"
    );
}

#[tokio::test]
async fn a_follow_up_page_with_an_unreadable_node_withholds_the_connection() {
    use std::sync::Arc;
    let first = paged_details_response();
    let second = json!({ "data": { "repository": { "p3": {
        "reviewRequests": { "pageInfo": { "hasNextPage": false }, "nodes": [null] },
        "latestReviews": { "pageInfo": { "hasNextPage": false }, "nodes": [
            { "author": { "login": "me" }, "state": "APPROVED" },
        ] },
    } } } });
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap();
        if query.contains("after:") {
            Ok(second.to_string())
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("the first page is still served: {outcome:?}");
    };
    let row = &found[&3];
    // A nulled node is an unread reviewer, so the whole connection stays unknown.
    assert_eq!(row.requested_reviewers, None);
    assert_eq!(row.viewer_review_state.as_deref(), Some("approved"));
}

#[tokio::test]
async fn a_follow_up_error_withholds_only_the_connection_it_named() {
    use std::sync::Arc;
    let first = paged_details_response();
    let second = json!({
        "data": { "repository": { "p3": {
            "reviewRequests": { "pageInfo": { "hasNextPage": false }, "nodes": [] },
            "latestReviews": { "pageInfo": { "hasNextPage": false }, "nodes": [
                { "author": { "login": "me" }, "state": "APPROVED" },
            ] },
        } } },
        "errors": [
            { "type": "FORBIDDEN",
              "path": ["repository", "p3", "reviewRequests", "nodes", 0, "requestedReviewer"] },
        ],
    });
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap();
        if query.contains("after:") {
            Ok(second.to_string())
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("the answered connection is served: {outcome:?}");
    };
    let row = &found[&3];
    assert_eq!(row.requested_reviewers, None);
    assert_eq!(row.viewer_review_state.as_deref(), Some("approved"));
    assert_eq!(row.comment_count, Some(5));
}

#[tokio::test]
async fn a_failed_follow_up_keeps_the_first_page_facts_and_withholds_the_rest() {
    use std::sync::{Arc, Mutex};
    let first = paged_details_response();
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked = queries.clone();
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap().to_string();
        asked.lock().unwrap().push(query.clone());
        if query.contains("after:") {
            Err(CoreError::Git("boom".into()))
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("the first page is still served: {outcome:?}");
    };
    let row = &found[&3];
    assert_eq!(row.requested_reviewers, None);
    assert_eq!(row.viewer_review_state, None);
    assert_eq!(row.comment_count, Some(5));
    assert_eq!(row.created_at.as_deref(), Some("2026-01-02T03:04:05Z"));
    assert_eq!(queries.lock().unwrap().len(), 2, "one follow-up was tried");
}

#[tokio::test]
async fn a_rate_limited_follow_up_pauses_the_whole_read() {
    use std::sync::{Arc, Mutex};
    // The first page names a page after it, so the read has to ask for more.
    let first = paged_details_response();
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked = queries.clone();
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap().to_string();
        asked.lock().unwrap().push(query.clone());
        if query.contains("after:") {
            // The words a spent limit comes back with, on the follow-up request.
            Ok("GraphQL: API rate limit already exceeded".to_string())
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    // A pause is not a details answer, so the row's first-page facts are never shown as
    // complete.
    assert!(
        matches!(outcome, DetailsOutcome::RateLimited),
        "a spent limit on a follow-up pauses the read: {outcome:?}"
    );
    assert_eq!(queries.lock().unwrap().len(), 2, "one follow-up was tried");
}
