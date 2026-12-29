//! The three issue writes at the real HTTP edge (docs/issues.md, "Create, comment, react"):
//! `POST /api/issues/item/create`, `/comment` and `/react`. Each is behind the Issues flag, is a Person
//! route, and refuses an unconnected tracker, a scope outside the connection and a body over the caps
//! with its own status and `code`, before anything is sent to a tracker.

use super::issue_tracker_binding::stand_in_gh;
use super::stand_in::{Reply, StandIn, gitlab_issue_json};
use crate::support;

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use support::{Options, Service, TempDir};

const CREATE: &str = "/api/issues/item/create";
const COMMENT: &str = "/api/issues/item/comment";
const REACT: &str = "/api/issues/item/react";
const UPDATE: &str = "/api/issues/item/update";
const STATE: &str = "/api/issues/item/state";

/// One body per write that a connected tracker would accept, so a refusal below names the gate under
/// test rather than a body the route could not read.
fn writes(tracker: &str, scope: &str) -> Vec<(&'static str, Value)> {
    vec![
        (
            CREATE,
            json!({ "tracker": tracker, "scope": scope, "title": "Crash on start" }),
        ),
        (
            COMMENT,
            json!({ "tracker": tracker, "scope": scope, "key": "42", "body": "On it." }),
        ),
        (
            REACT,
            json!({
                "tracker": tracker, "scope": scope, "key": "42",
                "reaction": "thumbs_up", "on": true,
            }),
        ),
    ]
}

/// A service whose PATH starts in the temp dir, so `stand_in_gh` alone decides whether GitHub is
/// connected, and whose Issues flag is the one asked for.
fn options(dir: &TempDir, issues: bool) -> Options {
    let mut paths = vec![dir.path().join("bin")];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let path = std::env::join_paths(paths).unwrap();
    Options {
        args: Vec::new(),
        env: vec![
            ("PATH".into(), path.to_string_lossy().into_owned()),
            ("ORBYN_ISSUES".into(), if issues { "1" } else { "0" }.into()),
        ],
    }
}

/// A service with GitHub connected in the one scope `acme/app`.
async fn connected(dir: &TempDir) -> Service {
    stand_in_gh(dir);
    let service = Service::start(&dir.path().join("data"), options(dir, true));
    let (status, body) = service
        .send(
            "/api/issues/trackers/github/connect",
            json!({ "scope": "acme/app" }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    service
}

#[tokio::test]
async fn every_write_is_behind_the_issues_flag() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), options(&dir, false));
    for (path, body) in writes("github", "acme/app") {
        let (status, answer) = service.send(path, body).await;
        assert_eq!(status, 404, "{path}: {answer}");
        assert_eq!(answer["code"], "not_found", "{path}: {answer}");
    }
}

/// No desktop shell means no person key: the layer refuses the write in the shipped words and the
/// body is never read.
#[tokio::test]
async fn a_service_without_a_desktop_shell_answers_desktop_required() {
    let dir = TempDir::new();
    let mut options = options(&dir, true);
    options
        .env
        .push(("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()));
    let service = Service::start(&dir.path().join("data"), options);
    assert!(service.person_key.is_none(), "no shell, no key");
    for (path, body) in writes("github", "acme/app") {
        let (status, answer) = service.send(path, body).await;
        assert_eq!(status, 403, "{path}: {answer}");
        assert_eq!(answer["code"], "desktop_required", "{path}: {answer}");
        assert_eq!(
            answer["message"], "This action is only available in the desktop app.",
            "{path}: {answer}"
        );
    }
}

/// A tracker with no connection answers the "not connected" refusal and nothing is written. GitLab
/// is used because GitHub's connection follows `gh` being on PATH, which a developer machine may have.
#[tokio::test]
async fn an_unconnected_tracker_is_409_tracker_not_connected() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), options(&dir, true));
    for (path, body) in writes("gitlab", "grp/proj") {
        let (status, answer) = service.send(path, body).await;
        assert_eq!(status, 409, "{path}: {answer}");
        assert_eq!(answer["code"], "tracker_not_connected", "{path}: {answer}");
    }
}

/// A scope outside the connection is refused before anything is read or written.
#[tokio::test]
async fn a_scope_outside_the_connection_is_400_invalid_input() {
    let dir = TempDir::new();
    let service = connected(&dir).await;
    for (path, body) in writes("github", "other/repo") {
        let (status, answer) = service.send(path, body).await;
        assert_eq!(status, 400, "{path}: {answer}");
        assert_eq!(answer["code"], "invalid_input", "{path}: {answer}");
        assert_eq!(
            answer["message"], "That scope is not part of this connection.",
            "{path}: {answer}"
        );
    }
}

/// Every cap docs/issues.md gives the three routes, each refused with its own sentence before the
/// tracker is sent anything (the caps are checked ahead of the write).
#[tokio::test]
async fn a_body_over_the_caps_is_400_invalid_input_before_anything_is_sent() {
    let dir = TempDir::new();
    let service = connected(&dir).await;
    let long_title = "x".repeat(257);
    let long_label = "y".repeat(201);
    let big_body = "z".repeat(64 * 1024 + 1);
    let labels_51 = (0..51).map(|n| format!("label-{n}")).collect::<Vec<_>>();
    let assignees_26 = (0..26).map(|n| n.to_string()).collect::<Vec<_>>();
    let cases = [
        (
            CREATE,
            json!({ "tracker": "github", "scope": "acme/app", "title": "   " }),
            "The issue needs a title.",
        ),
        (
            CREATE,
            json!({ "tracker": "github", "scope": "acme/app", "title": long_title }),
            "The title is over 256 characters.",
        ),
        (
            CREATE,
            json!({ "tracker": "github", "scope": "acme/app", "title": "one\ntwo" }),
            "A title is one line.",
        ),
        (
            CREATE,
            json!({ "tracker": "github", "scope": "acme/app", "title": "Ok", "body": big_body }),
            "The issue body is over 64 KiB.",
        ),
        (
            CREATE,
            json!({ "tracker": "github", "scope": "acme/app", "title": "Ok", "labels": labels_51 }),
            "You can set at most 50 labels.",
        ),
        (
            CREATE,
            json!({ "tracker": "github", "scope": "acme/app", "title": "Ok", "labels": [long_label] }),
            "A label name is empty, too long or has control characters.",
        ),
        (
            CREATE,
            json!({ "tracker": "github", "scope": "acme/app", "title": "Ok", "labels": ["two\nlines"] }),
            "A label name is empty, too long or has control characters.",
        ),
        (
            CREATE,
            json!({ "tracker": "github", "scope": "acme/app", "title": "Ok", "assignees": assignees_26 }),
            "You can assign at most 25 people.",
        ),
        (
            CREATE,
            json!({ "tracker": "github", "scope": "acme/app", "title": "Ok", "assignees": [""] }),
            "That assignee id is not valid.",
        ),
        (
            COMMENT,
            json!({ "tracker": "github", "scope": "acme/app", "key": "42", "body": "   " }),
            "The comment is empty.",
        ),
        (
            COMMENT,
            json!({ "tracker": "github", "scope": "acme/app", "key": "42", "body": big_body }),
            "The comment is over 64 KiB.",
        ),
        (
            REACT,
            json!({
                "tracker": "github", "scope": "acme/app", "key": "42",
                "comment_id": "", "reaction": "heart", "on": true,
            }),
            "That comment id is not valid.",
        ),
        (
            REACT,
            json!({
                "tracker": "github", "scope": "acme/app", "key": "42",
                "comment_id": "c".repeat(201), "reaction": "heart", "on": true,
            }),
            "That comment id is not valid.",
        ),
        (
            REACT,
            json!({
                "tracker": "github", "scope": "acme/app", "key": "42",
                "comment_id": "a\nb", "reaction": "heart", "on": true,
            }),
            "That comment id is not valid.",
        ),
    ];
    for (path, body, message) in cases {
        let (status, answer) = service.send(path, body).await;
        assert_eq!(status, 400, "{path} {message}: {answer}");
        assert_eq!(
            answer["code"], "invalid_input",
            "{path} {message}: {answer}"
        );
        assert_eq!(answer["message"], message, "{path}: {answer}");
    }
}

/// A body the route cannot read is `400 invalid_input` naming the field and never the value sent.
#[tokio::test]
async fn a_body_of_the_wrong_shape_is_400_invalid_input_naming_the_field() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), options(&dir, true));
    for (path, body, message) in [
        (
            CREATE,
            json!({ "tracker": "svn", "scope": "acme/app", "title": "Ok" }),
            "The request body is not valid: the field `tracker` has a value this route does not accept.",
        ),
        (
            CREATE,
            json!({ "tracker": "github", "scope": "acme/app", "title": 48190273 }),
            "The request body is not valid: the field `title` has a value this route does not accept.",
        ),
        (
            CREATE,
            json!({ "tracker": "github", "scope": "acme/app" }),
            "The request body is not valid: it does not match what this route expects.",
        ),
        (
            COMMENT,
            json!({ "tracker": "github", "scope": "acme/app", "key": 48190273, "body": "On it." }),
            "The request body is not valid: the field `key` has a value this route does not accept.",
        ),
        (
            REACT,
            json!({
                "tracker": "github", "scope": "acme/app", "key": "42",
                "reaction": "shrug", "on": true,
            }),
            "The request body is not valid: the field `reaction` has a value this route does not accept.",
        ),
    ] {
        let (status, answer) = service.send(path, body).await;
        assert_eq!(status, 400, "{path}: {answer}");
        assert_eq!(answer["code"], "invalid_input", "{path}: {answer}");
        assert_eq!(answer["message"], message, "{path}: {answer}");
        assert!(
            !answer.to_string().contains("48190273"),
            "the answer echoes a value: {answer}"
        );
    }
}

/// A body with no JSON content type is refused with the fixed sentence on every write route.
#[tokio::test]
async fn a_body_without_a_json_content_type_is_400_invalid_input() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), options(&dir, true));
    for (path, body) in writes("github", "acme/app") {
        let response = service
            .post(path)
            .body(body.to_string())
            .send()
            .await
            .expect("the route answers");
        let status = response.status().as_u16();
        let answer: Value = response.json().await.unwrap_or(Value::Null);
        assert_eq!(status, 400, "{path}: {answer}");
        assert_eq!(answer["code"], "invalid_input", "{path}: {answer}");
        assert_eq!(
            answer["message"], "Expected request with `Content-Type: application/json`",
            "{path}: {answer}"
        );
    }
}

#[derive(Clone, Copy)]
enum WriteFailure {
    DropSocket,
    TruncatedBody,
}

async fn gitlab_stand_in(mode: Arc<Mutex<WriteFailure>>) -> StandIn {
    StandIn::start(move |req| {
        if req.method == "GET" {
            let path = req.path();
            if path == "/api/v4/user" {
                return Reply::json(&json!({ "username": "ann" }));
            }
            if path.ends_with("/notes")
                || path.ends_with("/resource_state_events")
                || path.ends_with("/award_emoji")
            {
                return Reply::json(&json!([]));
            }
            let mut issue = gitlab_issue_json(42, "2026-11-01T00:00:00Z", "2026-11-02T00:00:00Z");
            issue["title"] = json!("Crash on start");
            return Reply::json(&issue);
        }
        match *mode.lock().unwrap() {
            WriteFailure::DropSocket => Reply::DropSocket,
            WriteFailure::TruncatedBody => Reply::TruncatedBody {
                partial: br#"{"iid":"#.to_vec(),
                extra_len: 64,
            },
        }
    })
    .await
}

/// Every write route answers `502 tracker_unavailable` without retrying when the tracker drops
/// the connection or closes early mid-body, and `create` carries the "possibly created" warning.
#[tokio::test]
async fn dropped_connection_and_early_eof_on_write_routes_answer_502_without_retrying() {
    let dir = TempDir::new();
    let mode = Arc::new(Mutex::new(WriteFailure::DropSocket));
    let stand_in = gitlab_stand_in(mode.clone()).await;
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: Vec::new(),
            env: vec![
                ("ORBYN_ISSUES".into(), "1".into()),
                ("ORBYN_E2E_MEMORY_CREDENTIALS".into(), "1".into()),
                (
                    "ORBYN_E2E_TRACKER_ORIGIN_GITLAB".into(),
                    stand_in.origin.clone(),
                ),
            ],
        },
    );
    let secret = "glpat-SECRET-route-token";
    let (status, connect_body) = service
        .send(
            "/api/issues/trackers/gitlab/connect",
            json!({
                "host": "https://gitlab.example.test",
                "scope": "grp/proj",
                "token": secret,
            }),
        )
        .await;
    assert_eq!(status, 200, "{connect_body}");

    let (status, answer) = service
        .send(
            CREATE,
            json!({ "tracker": "gitlab", "scope": "grp/proj", "title": "Crash on start" }),
        )
        .await;
    assert_eq!(status, 502, "{answer}");
    assert_eq!(answer["code"], "tracker_unavailable", "{answer}");
    assert_eq!(
        answer["message"],
        "GitLab did not answer, so the issue was possibly created. Re-read the list before writing it again.",
        "{answer}"
    );
    assert!(!answer.to_string().contains(secret), "{answer}");

    *mode.lock().unwrap() = WriteFailure::TruncatedBody;
    let (status, answer) = service
        .send(
            COMMENT,
            json!({ "tracker": "gitlab", "scope": "grp/proj", "key": "42", "body": "On it." }),
        )
        .await;
    assert_eq!(status, 502, "{answer}");
    assert_eq!(answer["code"], "tracker_unavailable", "{answer}");
    assert_eq!(answer["message"], "GitLab did not answer.", "{answer}");
    assert!(!answer.to_string().contains(secret), "{answer}");

    *mode.lock().unwrap() = WriteFailure::DropSocket;
    let (status, answer) = service
        .send(
            REACT,
            json!({
                "tracker": "gitlab", "scope": "grp/proj", "key": "42",
                "reaction": "thumbs_up", "on": true,
            }),
        )
        .await;
    assert_eq!(status, 502, "{answer}");
    assert_eq!(answer["code"], "tracker_unavailable", "{answer}");
    assert_eq!(answer["message"], "GitLab did not answer.", "{answer}");
    assert!(!answer.to_string().contains(secret), "{answer}");

    let (status, answer) = service
        .send(
            UPDATE,
            json!({
                "tracker": "gitlab", "scope": "grp/proj", "key": "42",
                "title": "New title",
            }),
        )
        .await;
    assert_eq!(status, 502, "{answer}");
    assert_eq!(answer["code"], "tracker_unavailable", "{answer}");
    assert_eq!(answer["message"], "GitLab did not answer.", "{answer}");
    assert!(!answer.to_string().contains(secret), "{answer}");

    *mode.lock().unwrap() = WriteFailure::TruncatedBody;
    let (status, answer) = service
        .send(
            STATE,
            json!({
                "tracker": "gitlab", "scope": "grp/proj", "key": "42",
                "state": "Closed",
            }),
        )
        .await;
    assert_eq!(status, 502, "{answer}");
    assert_eq!(answer["code"], "tracker_unavailable", "{answer}");
    assert_eq!(answer["message"], "GitLab did not answer.", "{answer}");
    assert!(!answer.to_string().contains(secret), "{answer}");

    let writes: Vec<String> = stand_in
        .seen()
        .into_iter()
        .filter(|req| req.method != "GET")
        .map(|req| format!("{} {}", req.method, req.target))
        .collect();
    assert_eq!(
        writes,
        vec![
            "POST /api/v4/projects/grp%2Fproj/issues",
            "POST /api/v4/projects/grp%2Fproj/issues/42/notes",
            "POST /api/v4/projects/grp%2Fproj/issues/42/award_emoji?name=thumbsup",
            "PUT /api/v4/projects/grp%2Fproj/issues/42",
            "PUT /api/v4/projects/grp%2Fproj/issues/42",
        ],
        "each write route sends exactly one tracker write and never retries"
    );
    service.stop().await;
}
