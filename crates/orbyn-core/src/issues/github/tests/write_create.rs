//! The GitHub issue writes against a scripted `gh`: no real GitHub, no network, every call recorded. The fixture
//! answers each `gh` invocation the write makes, so the exact arguments and the exact JSON field values can be
//! asserted, and the read-backs are the JSON shapes GitHub documents (UNVERIFIED against a real repository).

use super::*;
use crate::source_control::forge::{Forge, with_crew_input_fixture};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub(super) type Calls = Arc<Mutex<Vec<(Vec<String>, Option<String>)>>>;
/// One scripted `gh` call: its arguments and, when it reads one, the JSON body it sent.
pub(super) type GhAnswer =
    Arc<dyn Fn(Forge, &Path, &[&str], Option<&str>) -> Result<String> + Send + Sync>;
/// One named failure-or-truncation reply factory for a scripted `gh` write case.
pub(super) type ReplyCase = (&'static str, fn() -> Result<String>);

pub(super) fn calls() -> Calls {
    Arc::new(Mutex::new(Vec::new()))
}

pub(super) fn seen(calls: &Calls) -> Vec<(Vec<String>, Option<String>)> {
    calls.lock().unwrap().clone()
}

pub(super) fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

/// The timeline a detail read asks for when the issue had no state change: one empty GraphQL page.
pub(super) fn empty_timeline() -> String {
    json!({ "data": { "repository": { "issue": { "timelineItems": { "nodes": [] } } } } })
        .to_string()
}

pub(super) fn github() -> GitHub {
    GitHub {
        cwd: std::env::temp_dir(),
    }
}

/// The REST issue `POST /repos/{owner}/{repo}/issues` answers with.
pub(super) fn rest_issue() -> Value {
    json!({
        "number": 42,
        "html_url": "https://github.com/acme/app/issues/42",
        "title": "Crash on start",
        "body": "It breaks.",
        "state": "open",
        "user": { "login": "ann" },
        "created_at": "2026-11-24T00:00:00Z",
        "updated_at": "2026-11-24T00:00:00Z",
        "closed_at": null,
        "assignees": [{ "login": "octocat" }],
        "labels": [{ "name": "bug" }],
        "comments": 0,
    })
}

/// A `gh issue view --json DETAIL_FIELDS` answer for issue 7. The detail read names no reaction field: counts are
/// the react answer's own optional read.
pub(super) fn detail_json() -> Value {
    json!({
        "number": 7,
        "title": "Crash on start",
        "url": "https://github.com/acme/app/issues/7",
        "author": { "login": "ann" },
        "state": "OPEN",
        "createdAt": "2026-11-01T00:00:00Z",
        "updatedAt": "2026-11-02T00:00:00Z",
        "closedAt": "",
        "assignees": [],
        "labels": [],
        "comments": [],
        "body": "It breaks.",
    })
}

#[tokio::test]
async fn a_create_sends_the_persons_text_as_json_values_and_answers_the_new_issue() {
    let calls = calls();
    let record = calls.clone();
    let fixture = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], input: Option<&str>| -> Result<String> {
            let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
            record
                .lock()
                .unwrap()
                .push((args.clone(), input.map(str::to_owned)));
            assert_eq!(
                args,
                strings(&["api", "-X", "POST", "repos/acme/app/issues", "--input", "-"]),
                "the create is one REST call with a JSON body on stdin"
            );
            let body: Value = serde_json::from_str(input.expect("a JSON body on stdin")).unwrap();
            assert_eq!(
                body,
                json!({
                    "title": "Crash on start",
                    "body": "It breaks.",
                    "labels": ["bug"],
                    "assignees": ["octocat"],
                }),
                "the person's text travels as field values, never as an argument"
            );
            Ok(rest_issue().to_string())
        },
    );
    let labels = vec!["bug".to_owned()];
    let assignees = vec!["octocat".to_owned()];
    let new = NewIssue {
        title: "Crash on start",
        body: "It breaks.",
        labels: &labels,
        assignees: &assignees,
    };
    let detail =
        with_crew_input_fixture(fixture, async { github().create("acme/app", &new).await })
            .await
            .unwrap();
    assert_eq!(
        detail.summary.key, "42",
        "the answer is built from the create's own reply"
    );
    assert_eq!(detail.summary.display_key, "#42");
    assert_eq!(detail.summary.title, "Crash on start");
    assert_eq!(detail.summary.url, "https://github.com/acme/app/issues/42");
    assert_eq!(detail.summary.author.unwrap().login, "ann");
    assert_eq!(detail.summary.labels[0].name, "bug");
    assert_eq!(detail.summary.assignees[0].login, "octocat");
    assert_eq!(detail.comments, vec![], "a new issue has no comments");
    assert_eq!(detail.reactions, None);
    assert_eq!(
        seen(&calls).len(),
        1,
        "a create reads nothing back: a create's success cannot be reported as a failure"
    );
}

#[tokio::test]
async fn a_create_that_gets_no_answer_says_the_issue_was_possibly_created() {
    let calls = calls();
    let record = calls.clone();
    let fixture = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], input: Option<&str>| -> Result<String> {
            record
                .lock()
                .unwrap()
                .push((strings(args), input.map(str::to_owned)));
            Err(CoreError::Git("gh did not finish in time.".into()))
        },
    );
    let error = with_crew_input_fixture(fixture, async {
        let new = NewIssue {
            title: "T",
            body: "",
            labels: &[],
            assignees: &[],
        };
        github().create("acme/app", &new).await.map(|_| ())
    })
    .await
    .unwrap_err();
    match &error {
        CoreError::TrackerUnavailable(message) => {
            assert!(
                message.contains("possibly created"),
                "a create's unknown outcome says the issue may exist: {message}"
            );
            assert!(
                !message.contains("did not finish"),
                "the raw gh text is never passed on: {message}"
            );
        }
        other => panic!("a create with no answer is tracker_unavailable, got {other:?}"),
    }
    assert_eq!((error.status(), error.code()), (502, "tracker_unavailable"));
    assert_eq!(seen(&calls).len(), 1, "a timed-out create never retries");
}

#[tokio::test]
async fn a_create_with_a_dropped_connection_or_truncated_reply_fails_safely_and_never_retries() {
    type ReplyCase = (&'static str, fn() -> Result<String>, &'static str);
    const POSSIBLY_CREATED: &str = "GitHub did not answer, so the issue was possibly created. Re-read the list before writing it again.";
    let cases: [ReplyCase; 4] = [
        (
            "eof",
            || {
                Err(CoreError::Git(
                    "Post \"https://api.github.com/repos/acme/app/issues\": unexpected EOF secret-detail"
                        .into(),
                ))
            },
            POSSIBLY_CREATED,
        ),
        (
            "reset",
            || {
                Err(CoreError::Git(
                    "read tcp 127.0.0.1:1234: connection reset by peer secret-detail".into(),
                ))
            },
            POSSIBLY_CREATED,
        ),
        (
            "io_eof",
            || {
                Err(CoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "secret-detail",
                )))
            },
            POSSIBLY_CREATED,
        ),
        (
            "truncated_json",
            || Ok("{\"number\":".to_owned()),
            "GitHub answered something unreadable.",
        ),
    ];
    let new = NewIssue {
        title: "T",
        body: "",
        labels: &[],
        assignees: &[],
    };
    for (kind, answer, expected) in cases {
        let calls = calls();
        let record = calls.clone();
        let fixture = Arc::new(
            move |_forge: Forge,
                  _cwd: &Path,
                  args: &[&str],
                  input: Option<&str>|
                  -> Result<String> {
                record
                    .lock()
                    .unwrap()
                    .push((strings(args), input.map(str::to_owned)));
                answer()
            },
        );
        let error =
            with_crew_input_fixture(fixture, async { github().create("acme/app", &new).await })
                .await
                .map(|_| ())
                .unwrap_err();
        assert!(
            matches!(
                &error,
                CoreError::TrackerUnavailable(m) if m == expected
            ),
            "{kind}: {error:?}"
        );
        assert_eq!((error.status(), error.code()), (502, "tracker_unavailable"));
        let msg = error.public_message();
        assert!(
            !msg.contains("secret-detail")
                && !msg.contains("EOF")
                && !msg.contains("reset")
                && !msg.contains("number"),
            "{kind}: {msg}"
        );
        assert_eq!(seen(&calls).len(), 1, "{kind}: one gh call only");
    }
}

#[tokio::test]
async fn a_create_that_is_refused_keeps_the_refusals_meaning() {
    let fixture = Arc::new(
        |_forge: Forge, _cwd: &Path, _args: &[&str], _input: Option<&str>| -> Result<String> {
            Err(CoreError::Git(
                "HTTP 403: Resource not accessible by integration secret-detail".into(),
            ))
        },
    );
    let error = with_crew_input_fixture(fixture, async {
        let new = NewIssue {
            title: "T",
            body: "",
            labels: &[],
            assignees: &[],
        };
        github().create("acme/app", &new).await.map(|_| ())
    })
    .await
    .unwrap_err();
    match error {
        CoreError::TrackerForbidden(message) => {
            assert!(
                !message.contains("secret-detail"),
                "the raw gh text is never passed on: {message}"
            );
        }
        other => panic!("a 403 is forbidden, got {other:?}"),
    }
}

#[tokio::test]
async fn a_comment_answers_the_comments_node_id_so_a_client_can_react_to_it() {
    let calls = calls();
    let record = calls.clone();
    let fixture = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], input: Option<&str>| -> Result<String> {
            let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
            record
                .lock()
                .unwrap()
                .push((args.clone(), input.map(str::to_owned)));
            assert_eq!(
                args,
                strings(&[
                    "api",
                    "-X",
                    "POST",
                    "repos/acme/app/issues/7/comments",
                    "--input",
                    "-"
                ])
            );
            let body: Value = serde_json::from_str(input.expect("a JSON body on stdin")).unwrap();
            assert_eq!(body, json!({ "body": "Looks good." }));
            Ok(json!({
                "id": 99,
                "node_id": "IC_kw99",
                "user": { "login": "ann" },
                "body": "Looks good.",
                "created_at": "2026-11-24T01:00:00Z",
            })
            .to_string())
        },
    );
    let comment = with_crew_input_fixture(fixture, async {
        github().comment("acme/app", "7", "Looks good.").await
    })
    .await
    .unwrap();
    assert_eq!(
        (comment.id.as_str(), comment.body.as_str()),
        ("IC_kw99", "Looks good."),
        "the answer carries the node id a reaction takes, not the numeric id"
    );
    assert_eq!(comment.author.unwrap().login, "ann");
    assert_eq!(comment.created_at, "2026-11-24T01:00:00Z");
    assert_eq!(seen(&calls).len(), 1);
}

#[tokio::test]
async fn a_comment_answer_without_a_node_id_falls_back_to_its_numeric_id() {
    let fixture = Arc::new(
        |_forge: Forge, _cwd: &Path, _args: &[&str], _input: Option<&str>| -> Result<String> {
            Ok(json!({
                "id": 99,
                "user": { "login": "ann" },
                "body": "Looks good.",
                "created_at": "2026-11-24T01:00:00Z",
            })
            .to_string())
        },
    );
    let comment = with_crew_input_fixture(fixture, async {
        github().comment("acme/app", "7", "Looks good.").await
    })
    .await
    .unwrap();
    assert_eq!(comment.id, "99");
}
