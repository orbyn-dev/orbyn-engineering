//! How a Linear WRITE that failed is told to the person. An HTTP 200 whose `errors` say the input was invalid means Linear answered
//! and stored nothing: a refusal (`invalid_input`), never the "did not answer, so the issue was possibly created" of a lost reply.
//! A rate limit keeps its own answer, and a timeout, a 5xx and an error kind this reader does not know stay "did not answer" (a
//! create then says it was possibly created). The fake is modelled on Linear's documented error shape, not on a real capture.
//! Linear's own text and the token never reach any message.

use super::tests::{TOKEN, query_of, reader};
use super::*;
use crate::issues::NewIssue;
use crate::issues::fake_http::{Reply, Seen, Server};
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
    let slow = Linear::for_test(&server.base, TOKEN, Duration::from_millis(300));
    let timed_out = slow
        .create("ENG", &new_issue())
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(&timed_out, CoreError::TrackerUnavailable(m) if m.contains("possibly created")),
        "{timed_out:?}"
    );
    never_leaks(&timed_out);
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
