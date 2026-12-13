//! Forgejo's issue writes against the same local fake server: the exact method, address and JSON body they send,
//! the label ids a create resolves, and the reactions a react writes and reads back.

use super::*;
use crate::issues::NewIssue;
use orbyn_contracts::{IssueReaction, IssueReactionCount};
use std::sync::{Arc, Mutex};

/// The method and address of every write the server saw, without the HTTP version.
fn written_requests(seen: &[Seen]) -> Vec<String> {
    seen.iter()
        .filter(|req| req.line.starts_with("POST ") || req.line.starts_with("DELETE "))
        .map(|req| req.line.split(' ').take(2).collect::<Vec<_>>().join(" "))
        .collect()
}

fn new_issue<'a>(
    title: &'a str,
    body: &'a str,
    labels: &'a [String],
    assignees: &'a [String],
) -> NewIssue<'a> {
    NewIssue {
        title,
        body,
        labels,
        assignees,
    }
}

#[tokio::test]
async fn a_create_resolves_label_ids_and_answers_the_new_issue() {
    let server = Server::start(|req| {
        let base = base_of(req);
        let path = req.path();
        if path.ends_with("/labels") {
            return Reply::json(&json!([
                { "id": 2, "name": "bug" },
                { "id": 3, "name": "ui" },
            ]));
        }
        assert_eq!(req.line.split(' ').next(), Some("POST"));
        assert_eq!(path, "/api/v1/repos/grp/proj/issues");
        assert_eq!(
            req.header("authorization"),
            Some("token fj-SECRET-token-123")
        );
        assert_eq!(
            req.json(),
            Some(json!({
                "title": "Crash on start",
                "body": "It breaks.",
                "labels": [2],
                "assignees": ["ann"],
            })),
            "the person's text travels as body fields and labels as ids"
        );
        let mut row = issue(&base, 21);
        row["title"] = json!("Crash on start");
        row["body"] = json!("It breaks.");
        Reply::json(&row)
    })
    .await;
    assert!(reader(&server).can_write(), "Forgejo writes in this build");
    let labels = vec!["bug".to_owned()];
    let assignees = vec!["ann".to_owned()];
    let detail = reader(&server)
        .create(
            "grp/proj",
            &new_issue("Crash on start", "It breaks.", &labels, &assignees),
        )
        .await
        .unwrap();
    assert_eq!(detail.summary.key, "21");
    assert_eq!(detail.summary.title, "Crash on start");
    assert_eq!(detail.body, "It breaks.");
    assert!(detail.comments.is_empty());
    assert_eq!(detail.reactions, None);
}

#[tokio::test]
async fn a_label_the_repository_does_not_have_refuses_the_write_before_it_is_sent() {
    let server = Server::start(|req| {
        if req.path().ends_with("/labels") {
            return Reply::json(&json!([{ "id": 2, "name": "bug" }]));
        }
        Reply::json(&json!({}))
    })
    .await;
    let labels = vec!["missing".to_owned()];
    let refused = reader(&server)
        .create("grp/proj", &new_issue("T", "", &labels, &[]))
        .await
        .map(|_| ());
    assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
    assert!(
        server
            .seen()
            .iter()
            .all(|req| req.path().ends_with("/labels")),
        "only the label read ran: {:?}",
        server.seen()
    );
}

#[tokio::test]
async fn a_comment_sends_the_body_and_answers_the_stored_comment() {
    let server = Server::start(|req| {
        assert_eq!(req.line.split(' ').next(), Some("POST"));
        assert_eq!(req.path(), "/api/v1/repos/grp/proj/issues/21/comments");
        assert_eq!(
            req.header("authorization"),
            Some("token fj-SECRET-token-123")
        );
        assert_eq!(req.json(), Some(json!({ "body": "Looks good." })));
        Reply::json(&json!({
            "id": 9,
            "user": { "login": "ann" },
            "body": "Looks good.",
            "created_at": "2026-11-25T00:00:00Z",
        }))
    })
    .await;
    let comment = reader(&server)
        .comment("grp/proj", "21", "Looks good.")
        .await
        .unwrap();
    assert_eq!(
        (
            comment.id.as_str(),
            comment.body.as_str(),
            comment.created_at.as_str()
        ),
        ("9", "Looks good.", "2026-11-25T00:00:00Z")
    );
    assert_eq!(comment.author.unwrap().login, "ann");
}

#[tokio::test]
async fn a_reaction_is_added_once_taken_back_once_and_answered_with_counts() {
    let present = Arc::new(Mutex::new(false));
    let state = present.clone();
    let server = Server::start(move |req| {
        let base = base_of(req);
        let path = req.path();
        if path == "/api/v1/user" {
            return Reply::json(&json!({ "login": "ann" }));
        }
        if path.ends_with("/reactions") && req.line.starts_with("POST") {
            assert_eq!(req.json(), Some(json!({ "content": "+1" })));
            *state.lock().unwrap() = true;
            return Reply::raw(200, b"{}".to_vec());
        }
        if path.ends_with("/reactions") && req.line.starts_with("DELETE") {
            assert_eq!(req.json(), Some(json!({ "content": "+1" })));
            *state.lock().unwrap() = false;
            return Reply::raw(204, Vec::new());
        }
        if path.ends_with("/reactions") && req.line.starts_with("GET") {
            return Reply::json(&if *state.lock().unwrap() {
                json!([{ "content": "+1", "user": { "login": "ann" } }])
            } else {
                Value::Null
            });
        }
        if path.ends_with("/comments") {
            return Reply::json(&json!([]));
        }
        Reply::json(&issue(&base, 21))
    })
    .await;
    let forgejo = reader(&server);
    let added = forgejo
        .react("grp/proj", "21", None, IssueReaction::ThumbsUp, true)
        .await
        .unwrap();
    assert_eq!(
        added.reactions,
        Some(vec![IssueReactionCount {
            content: "+1".into(),
            count: 1,
        }]),
        "the answer keeps Forgejo's own content word and its count"
    );
    // A second add writes nothing: the reader's own reaction is already there.
    let again = forgejo
        .react("grp/proj", "21", None, IssueReaction::ThumbsUp, true)
        .await
        .unwrap();
    assert_eq!(
        again.reactions,
        Some(vec![IssueReactionCount {
            content: "+1".into(),
            count: 1,
        }])
    );
    let removed = forgejo
        .react("grp/proj", "21", None, IssueReaction::ThumbsUp, false)
        .await
        .unwrap();
    assert_eq!(removed.reactions, Some(vec![]));
    // The same removal again finds nothing to delete and is still a success.
    let again = forgejo
        .react("grp/proj", "21", None, IssueReaction::ThumbsUp, false)
        .await
        .unwrap();
    assert_eq!(again.reactions, Some(vec![]));
    let seen = server.seen();
    let written = written_requests(&seen);
    assert_eq!(
        written,
        vec![
            "POST /api/v1/repos/grp/proj/issues/21/reactions".to_owned(),
            "DELETE /api/v1/repos/grp/proj/issues/21/reactions".to_owned(),
        ],
        "both directions are idempotent: one POST and one DELETE, {seen:?}"
    );
}

#[tokio::test]
async fn malformed_and_failed_reaction_reads_never_authorize_a_write() {
    for (status, body) in [
        (200, ""),
        (200, "nul"),
        (200, "false"),
        (200, r#"{"message":"not a list"}"#),
        (200, "[null]"),
        (200, r#"[{"content":"+1"}]"#),
        (200, r#"[{"user":{"login":"ann"}}]"#),
        (503, "null"),
    ] {
        let server = Server::start(move |req| {
            if req.path() == "/api/v1/user" {
                return Reply::json(&json!({"login":"ann"}));
            }
            Reply::raw(status, body.as_bytes().to_vec())
        })
        .await;
        for on in [true, false] {
            let result = reader(&server)
                .react("grp/proj", "21", None, IssueReaction::ThumbsUp, on)
                .await;
            assert!(
                matches!(result, Err(CoreError::TrackerUnavailable(_))),
                "{status} {body}"
            );
        }
        assert!(written_requests(&server.seen()).is_empty());
    }
}

#[tokio::test]
async fn a_comment_outside_the_issue_is_refused_before_reading_or_writing_reactions() {
    let server = Server::start(|req| {
        assert_eq!(req.path(), "/api/v1/repos/grp/proj/issues/21/comments");
        Reply::json(&json!([{"id":8}]))
    })
    .await;
    for on in [true, false] {
        let result = reader(&server)
            .react("grp/proj", "21", Some("9"), IssueReaction::Heart, on)
            .await;
        assert!(matches!(result, Err(CoreError::NotFound(_))));
    }
    assert!(written_requests(&server.seen()).is_empty());
}

#[tokio::test]
async fn a_comment_reaction_uses_the_comments_reaction_path() {
    let server = Server::start(move |req| {
        let base = base_of(req);
        let path = req.path();
        if path == "/api/v1/user" {
            return Reply::json(&json!({ "login": "ann" }));
        }
        if path == "/api/v1/repos/grp/proj/issues/comments/9/reactions"
            && req.line.starts_with("POST")
        {
            assert_eq!(req.json(), Some(json!({ "content": "eyes" })));
            return Reply::raw(200, b"{}".to_vec());
        }
        if path == "/api/v1/repos/grp/proj/issues/21/comments" {
            return Reply::json(&json!([{ "id": 9 }]));
        }
        if path.ends_with("/reactions") {
            return Reply::json(&Value::Null);
        }
        Reply::json(&issue(&base, 21))
    })
    .await;
    reader(&server)
        .react("grp/proj", "21", Some("9"), IssueReaction::Eyes, true)
        .await
        .unwrap();
    assert!(
        written_requests(&server.seen())
            .iter()
            .any(|line| line == "POST /api/v1/repos/grp/proj/issues/comments/9/reactions"),
        "{:?}",
        server.seen()
    );
}

#[tokio::test]
async fn a_refused_write_keeps_the_contract_error_and_never_its_raw_body() {
    let server = Server::start(|req| {
        if req.path().ends_with("/labels") {
            return Reply::json(&json!([]));
        }
        Reply::status(403)
    })
    .await;
    let error = reader(&server)
        .create("grp/proj", &new_issue("T", "", &[], &[]))
        .await
        .map(|_| ())
        .unwrap_err();
    match error {
        CoreError::TrackerForbidden(message) => assert!(
            !message.contains("raw-tracker-text") && !message.contains("secret-detail"),
            "{message}"
        ),
        other => panic!("a 403 is forbidden, got {other:?}"),
    }
}

#[tokio::test]
async fn a_comment_id_that_is_not_numeric_is_refused_before_a_request() {
    let server = Server::start(|_| Reply::json(&json!({}))).await;
    let refused = reader(&server)
        .react(
            "grp/proj",
            "21",
            Some("not-a-comment"),
            IssueReaction::Heart,
            true,
        )
        .await
        .map(|_| ());
    assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
    assert!(server.seen().is_empty(), "{:?}", server.seen());
}

#[test]
fn every_contract_reaction_has_one_content_word() {
    for (reaction, word) in [
        (IssueReaction::ThumbsUp, "+1"),
        (IssueReaction::ThumbsDown, "-1"),
        (IssueReaction::Laugh, "laugh"),
        (IssueReaction::Hooray, "hooray"),
        (IssueReaction::Confused, "confused"),
        (IssueReaction::Heart, "heart"),
        (IssueReaction::Rocket, "rocket"),
        (IssueReaction::Eyes, "eyes"),
    ] {
        assert_eq!(content_word(reaction), word);
    }
}

#[tokio::test]
async fn a_ten_digit_comment_id_is_accepted() {
    let server = Server::start(|req| {
        let base = base_of(req);
        let path = req.path();
        if path == "/api/v1/user" {
            return Reply::json(&json!({ "login": "ann" }));
        }
        if path == "/api/v1/repos/grp/proj/issues/comments/1234567890/reactions"
            && req.line.starts_with("POST")
        {
            assert_eq!(req.json(), Some(json!({ "content": "heart" })));
            return Reply::raw(200, b"{}".to_vec());
        }
        if path == "/api/v1/repos/grp/proj/issues/21/comments" {
            return Reply::json(&json!([{ "id": 1234567890 }]));
        }
        if path.ends_with("/reactions") {
            return Reply::json(&json!([]));
        }
        Reply::json(&issue(&base, 21))
    })
    .await;
    reader(&server)
        .react(
            "grp/proj",
            "21",
            Some("1234567890"),
            IssueReaction::Heart,
            true,
        )
        .await
        .expect("a ten-digit comment id is a valid Forgejo comment id");
    assert!(
        written_requests(&server.seen())
            .iter()
            .any(|line| line == "POST /api/v1/repos/grp/proj/issues/comments/1234567890/reactions"),
        "{:?}",
        server.seen()
    );
}

#[tokio::test]
async fn a_comment_reaction_removal_deletes_the_readers_own_reaction() {
    let present = Arc::new(Mutex::new(true));
    let state = present.clone();
    let server = Server::start(move |req| {
        let base = base_of(req);
        let path = req.path();
        if path == "/api/v1/user" {
            return Reply::json(&json!({ "login": "ann" }));
        }
        if path == "/api/v1/repos/grp/proj/issues/comments/9/reactions" {
            if req.line.starts_with("GET") {
                return Reply::json(&if *state.lock().unwrap() {
                    json!([{ "content": "eyes", "user": { "login": "ann" } }])
                } else {
                    json!([])
                });
            }
            assert_eq!(req.json(), Some(json!({ "content": "eyes" })));
            *state.lock().unwrap() = false;
            return Reply::raw(204, Vec::new());
        }
        if path == "/api/v1/repos/grp/proj/issues/21/comments" {
            return Reply::json(&json!([{ "id": 9 }]));
        }
        if path.ends_with("/reactions") {
            return Reply::json(&json!([]));
        }
        Reply::json(&issue(&base, 21))
    })
    .await;
    reader(&server)
        .react("grp/proj", "21", Some("9"), IssueReaction::Eyes, false)
        .await
        .unwrap();
    assert!(
        written_requests(&server.seen())
            .iter()
            .any(|line| line == "DELETE /api/v1/repos/grp/proj/issues/comments/9/reactions"),
        "{:?}",
        server.seen()
    );
}

#[tokio::test]
async fn a_create_the_tracker_never_answered_says_it_was_possibly_created() {
    let server = Server::start(|req| {
        if req.path().ends_with("/labels") {
            return Reply::json(&json!([]));
        }
        Reply::status(503)
    })
    .await;
    let error = reader(&server)
        .create("o/r", &new_issue("T", "", &[], &[]))
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(&error, CoreError::TrackerUnavailable(m) if m.contains("possibly created") && !m.contains("secret")),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_create_timeout_and_dropped_connection_stay_possibly_created_and_never_retry() {
    for (kind, timeout, make_reply) in [
        (
            "timeout",
            Duration::from_millis(200),
            Reply::hang as fn() -> Reply,
        ),
        (
            "drop_connection",
            Duration::from_secs(5),
            Reply::drop_connection as fn() -> Reply,
        ),
        (
            "truncated_body",
            Duration::from_secs(5),
            Reply::truncated_body as fn() -> Reply,
        ),
    ] {
        let server = Server::start(move |req| {
            if req.path().ends_with("/labels") {
                return Reply::json(&json!([]));
            }
            make_reply()
        })
        .await;
        let error = Forgejo::for_test(&server.base, TOKEN, timeout)
            .create("o/r", &new_issue("T", "", &[], &[]))
            .await
            .map(|_| ())
            .unwrap_err();
        assert!(
            matches!(
                &error,
                CoreError::TrackerUnavailable(m)
                    if m == "Forgejo did not answer, so the issue was possibly created. Re-read the list before writing it again."
            ),
            "{kind}: {error:?}"
        );
        assert_eq!((error.status(), error.code()), (502, "tracker_unavailable"));
        assert!(!error.public_message().contains(TOKEN));
        assert_eq!(
            written_requests(&server.seen()).len(),
            1,
            "{kind}: one POST only"
        );
    }
}

#[tokio::test]
async fn comment_and_react_timeout_and_drop_without_retrying() {
    for (kind, timeout, make_reply) in [
        (
            "timeout",
            Duration::from_millis(200),
            Reply::hang as fn() -> Reply,
        ),
        (
            "drop_connection",
            Duration::from_secs(5),
            Reply::drop_connection as fn() -> Reply,
        ),
        (
            "truncated_body",
            Duration::from_secs(5),
            Reply::truncated_body as fn() -> Reply,
        ),
    ] {
        for op in ["comment", "react_add", "react_remove"] {
            let server = Server::start(move |req| {
                let path = req.path();
                if path == "/api/v1/user" {
                    return Reply::json(&json!({ "login": "ann" }));
                }
                if path.ends_with("/reactions") && req.line.starts_with("GET ") {
                    return Reply::json(&if op == "react_remove" {
                        json!([{ "content": "+1", "user": { "login": "ann" } }])
                    } else {
                        json!([])
                    });
                }
                make_reply()
            })
            .await;
            let forgejo = Forgejo::for_test(&server.base, TOKEN, timeout);
            let error = match op {
                "comment" => forgejo
                    .comment("grp/proj", "21", "Looks good.")
                    .await
                    .map(|_| ())
                    .unwrap_err(),
                "react_add" => forgejo
                    .react("grp/proj", "21", None, IssueReaction::ThumbsUp, true)
                    .await
                    .map(|_| ())
                    .unwrap_err(),
                "react_remove" => forgejo
                    .react("grp/proj", "21", None, IssueReaction::ThumbsUp, false)
                    .await
                    .map(|_| ())
                    .unwrap_err(),
                _ => unreachable!(),
            };
            assert!(
                matches!(
                    &error,
                    CoreError::TrackerUnavailable(m)
                        if m == "Forgejo did not answer." && !m.contains("possibly created")
                ),
                "{kind} {op}: {error:?}"
            );
            assert_eq!((error.status(), error.code()), (502, "tracker_unavailable"));
            assert!(!error.public_message().contains(TOKEN));
            assert_eq!(
                written_requests(&server.seen()).len(),
                1,
                "{kind} {op}: one write only"
            );
        }
    }
}
