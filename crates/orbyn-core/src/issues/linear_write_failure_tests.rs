//! How a Linear WRITE that failed is told to the person. An HTTP 200 whose `errors` say the input was invalid means Linear answered
//! and stored nothing: a refusal (`invalid_input`), never the "did not answer, so the issue was possibly created" of a lost reply.
//! A rate limit keeps its own answer, and a timeout, a 5xx and an error kind this reader does not know stay "did not answer" (a
//! create then says it was possibly created). The fake is modelled on Linear's documented error shape, not on a real capture.
//! Linear's own text and the token never reach any message.

use super::tests::{TOKEN, query_of, reader};
use super::*;
use crate::issues::fake_http::{Reply, Seen, Server};
use crate::issues::{IssueEdit, NewIssue};
use orbyn_contracts::IssueReaction;
use serde_json::{Value, json};
use std::time::Duration;

/// A GraphQL error with Linear's own text in it, which must never be passed on.
fn error_reply(extensions: Value) -> Reply {
    Reply::json(&json!({
        "errors": [{ "message": "raw-tracker-text secret-detail", "extensions": extensions }]
    }))
}

/// The reads every write makes first, answered; everything else is the mutation.
fn reads(req: &Seen) -> Option<Reply> {
    let query = query_of(req);
    if query.contains("query OrbynTeamId") {
        return Some(Reply::json(&json!({
            "data": { "teams": { "nodes": [{ "id": "team-1", "key": "ENG" }] } }
        })));
    }
    if query.contains("query OrbynLabels") {
        return Some(Reply::json(
            &json!({ "data": { "issueLabels": { "nodes": [] } } }),
        ));
    }
    if query.contains("query OrbynIssueRef") {
        return Some(Reply::json(&json!({
            "data": { "issue": { "id": "issue-21", "identifier": "ENG-21", "team": { "key": "ENG" } } }
        })));
    }
    if query.contains("query OrbynTeamStates") {
        return Some(Reply::json(&json!({
            "data": { "teams": { "nodes": [{ "states": { "nodes": [
                { "id": "state-1", "name": "In Progress", "type": "started" },
                { "id": "state-3", "name": "Done", "type": "completed" },
            ] } }] } }
        })));
    }
    None
}

fn new_issue() -> NewIssue<'static> {
    NewIssue {
        title: "T",
        body: "",
        labels: &[],
        assignees: &[],
    }
}

fn never_leaks(error: &CoreError) {
    let text = format!("{error:?} {}", error.public_message());
    assert!(!text.contains("raw-tracker-text"), "{text}");
    assert!(!text.contains("secret-detail"), "{text}");
    assert!(!text.contains(TOKEN), "{text}");
}

async fn create_with(answer: impl Fn() -> Reply + Send + Sync + 'static) -> CoreError {
    let server = Server::start(move |req| reads(req).unwrap_or_else(&answer)).await;
    reader(&server)
        .create("ENG", &new_issue())
        .await
        .map(|_| ())
        .unwrap_err()
}

#[tokio::test]
async fn invalid_input_on_a_create_is_a_refusal_and_not_a_possibly_created() {
    for extensions in [
        json!({ "type": "invalid input" }),
        json!({ "type": "InvalidInput" }),
        json!({ "code": "INVALID_INPUT" }),
    ] {
        let shown = extensions.to_string();
        let error = create_with(move || error_reply(extensions.clone())).await;
        assert!(
            matches!(&error, CoreError::Invalid(m) if m == "Linear did not accept the issue."),
            "{shown}: {error:?}"
        );
        never_leaks(&error);
    }
}

#[tokio::test]
async fn a_rate_limit_on_a_create_keeps_its_own_answer() {
    let error = create_with(|| error_reply(json!({ "type": "ratelimited" }))).await;
    assert!(
        matches!(&error, CoreError::TrackerRateLimited(m) if m.starts_with("Linear asked us to slow down.")),
        "{error:?}"
    );
    never_leaks(&error);
}

#[tokio::test]
async fn an_unknown_internal_error_a_5xx_and_a_timeout_stay_possibly_created_on_a_create() {
    let internal = create_with(|| error_reply(json!({ "type": "internal server error" }))).await;
    let unknown = create_with(|| error_reply(json!({ "code": "SOMETHING_NEW" }))).await;
    let no_kind = create_with(|| {
        Reply::json(&json!({ "errors": [{ "message": "raw-tracker-text secret-detail" }] }))
    })
    .await;
    let down = create_with(|| Reply::status(503)).await;
    for error in [&internal, &unknown, &no_kind, &down] {
        assert!(
            matches!(error, CoreError::TrackerUnavailable(m) if m.contains("possibly created")),
            "{error:?}"
        );
        never_leaks(error);
    }

    let server = Server::start(|req| reads(req).unwrap_or_else(Reply::hang)).await;
    let slow = Linear::for_test(&server.base, TOKEN, Duration::from_millis(200));
    let timed_out = slow
        .create("ENG", &new_issue())
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(&timed_out, CoreError::TrackerUnavailable(m) if m.contains("possibly created")),
        "{timed_out:?}"
    );
    assert_eq!(
        (timed_out.status(), timed_out.code()),
        (502, "tracker_unavailable")
    );
    assert_eq!(
        server
            .seen()
            .into_iter()
            .filter(|req| query_of(req).starts_with("mutation "))
            .count(),
        1,
        "a timed-out create sends one mutation and never retries"
    );
    never_leaks(&timed_out);
}

#[tokio::test]
async fn a_dropped_connection_on_a_create_stays_possibly_created_and_never_retries() {
    for (kind, make_reply) in [
        ("drop_connection", Reply::drop_connection as fn() -> Reply),
        ("truncated_body", Reply::truncated_body as fn() -> Reply),
    ] {
        let server = Server::start(move |req| reads(req).unwrap_or_else(make_reply)).await;
        let error = reader(&server)
            .create("ENG", &new_issue())
            .await
            .map(|_| ())
            .unwrap_err();
        assert!(
            matches!(
                &error,
                CoreError::TrackerUnavailable(m)
                    if m == "Linear did not answer, so the issue was possibly created. Re-read the list before writing it again."
            ),
            "{kind}: {error:?}"
        );
        assert_eq!((error.status(), error.code()), (502, "tracker_unavailable"));
        assert_eq!(
            server
                .seen()
                .into_iter()
                .filter(|req| query_of(req).starts_with("mutation "))
                .count(),
            1,
            "{kind}: one mutation only"
        );
        never_leaks(&error);
    }
}

#[tokio::test]
async fn comment_react_update_and_set_state_timeout_and_drop_without_retrying() {
    let edit = IssueEdit {
        title: Some("New title"),
        body: None,
        labels: None,
        assignees: None,
    };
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
        for op in ["comment", "react", "update", "set_state"] {
            let server = Server::start(move |req| reads(req).unwrap_or_else(make_reply)).await;
            let linear = Linear::for_test(&server.base, TOKEN, timeout);
            let error = match op {
                "comment" => linear
                    .comment("ENG", "ENG-21", "Hello.")
                    .await
                    .map(|_| ())
                    .unwrap_err(),
                "react" => linear
                    .react("ENG", "ENG-21", None, IssueReaction::Heart, true)
                    .await
                    .map(|_| ())
                    .unwrap_err(),
                "update" => linear
                    .update("ENG", "ENG-21", &edit)
                    .await
                    .map(|_| ())
                    .unwrap_err(),
                "set_state" => linear
                    .set_state("ENG", "ENG-21", "Done", None)
                    .await
                    .map(|_| ())
                    .unwrap_err(),
                _ => unreachable!(),
            };
            assert!(
                matches!(
                    &error,
                    CoreError::TrackerUnavailable(m)
                        if m == "Linear did not answer." && !m.contains("possibly created")
                ),
                "{kind} {op}: {error:?}"
            );
            assert_eq!((error.status(), error.code()), (502, "tracker_unavailable"));
            assert_eq!(
                server
                    .seen()
                    .into_iter()
                    .filter(|req| query_of(req).starts_with("mutation "))
                    .count(),
                1,
                "{kind} {op}: one mutation only"
            );
            never_leaks(&error);
        }
    }
}

#[tokio::test]
async fn invalid_input_on_a_comment_and_a_reaction_is_a_refusal_too() {
    let server = Server::start(|req| {
        reads(req).unwrap_or_else(|| error_reply(json!({ "type": "invalid input" })))
    })
    .await;
    let linear = reader(&server);
    let comment = linear
        .comment("ENG", "ENG-21", "Hello.")
        .await
        .map(|_| ())
        .unwrap_err();
    let react = linear
        .react("ENG", "ENG-21", None, IssueReaction::Heart, true)
        .await
        .map(|_| ())
        .unwrap_err();
    for error in [&comment, &react] {
        assert!(
            matches!(error, CoreError::Invalid(m) if m == "Linear did not accept the issue."),
            "{error:?}"
        );
        never_leaks(error);
    }
}

#[tokio::test]
async fn a_read_that_hits_invalid_input_is_still_not_found_and_a_rate_limit_on_a_comment_is_unchanged()
 {
    // A read keeps its mapping: invalid input on a detail read means no such issue.
    let server = Server::start(|_| error_reply(json!({ "type": "invalid input" }))).await;
    let read = reader(&server)
        .get("ENG", "ENG-21")
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(matches!(read, CoreError::NotFound(_)), "{read:?}");

    let server = Server::start(|req| {
        reads(req).unwrap_or_else(|| error_reply(json!({ "type": "ratelimited" })))
    })
    .await;
    let limited = reader(&server)
        .comment("ENG", "ENG-21", "Hello.")
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(limited, CoreError::TrackerRateLimited(_)),
        "{limited:?}"
    );
}
