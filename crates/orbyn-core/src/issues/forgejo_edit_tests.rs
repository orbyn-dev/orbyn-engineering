//! The Forgejo edit backend (update, set_state, candidates) against a local fake server.

use super::tests::{base_of, issue, reader};
use super::*;
use crate::issues::IssueEdit;
use crate::issues::fake_http::{Reply, Seen, Server};
use orbyn_contracts::IssueCloseReason;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The method and address of every write the server saw, edits included.
fn written_requests(seen: &[Seen]) -> Vec<String> {
    seen.iter()
        .filter(|req| !req.line.starts_with("GET "))
        .map(|req| req.line.split(' ').take(2).collect::<Vec<_>>().join(" "))
        .collect()
}

#[tokio::test]
async fn a_detail_offers_both_states_and_a_closed_issue_names_the_one_it_is_in() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/comments") {
            return Reply::json(&json!([]));
        }
        let mut one = issue(&base, 5);
        one["state"] = json!("closed");
        one["closed_at"] = json!("2026-11-06T00:00:00Z");
        Reply::json(&one)
    })
    .await;
    let forgejo = reader(&server);
    assert!(forgejo.can_edit(), "Forgejo edits in this build");
    let detail = forgejo.get("grp/proj", "5").await.unwrap();
    let states = detail.states.expect("a Forgejo detail offers its states");
    assert_eq!(
        states.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["Open", "Closed"],
        "Forgejo has one closed state and stores no reason, so it offers two names"
    );
    assert_eq!(states[0].category, IssueStateCategory::Open);
    assert_eq!(states[1].category, IssueStateCategory::Closed);
    assert_eq!(
        states[1].close_reason, None,
        "Forgejo keeps no close reason, so it offers none"
    );
    // A closed issue reports the closed state the detail offers, so a menu marks the row it is in.
    assert_eq!(detail.summary.state.name, states[1].name);
    assert_eq!(detail.summary.state.category, states[1].category);
}

#[tokio::test]
async fn an_edit_writes_only_the_fields_present_and_answers_the_issue_read_back() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.line.starts_with("PATCH ") {
            assert_eq!(req.path(), "/api/v1/repos/grp/proj/issues/21");
            assert_eq!(
                req.header("authorization"),
                Some("token fj-SECRET-token-123")
            );
            assert_eq!(
                req.json(),
                Some(json!({ "title": "Crash on start", "body": "It breaks." })),
                "only the fields present travel, and the body is Forgejo's body field"
            );
            return Reply::json(&issue(&base, 21));
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!([]));
        }
        let mut row = issue(&base, 21);
        row["title"] = json!("Crash on start");
        row["body"] = json!("It breaks.");
        Reply::json(&row)
    })
    .await;
    let detail = reader(&server)
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: Some("Crash on start"),
                body: Some("It breaks."),
                labels: None,
                assignees: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(detail.summary.title, "Crash on start");
    assert_eq!(detail.body, "It breaks.");
    assert!(detail.comments.is_empty());
    assert!(
        detail.states.is_some(),
        "the answer is the issue read back, with the states a detail read has"
    );
    assert_eq!(
        server
            .seen()
            .into_iter()
            .filter(|r| r.line.starts_with("PATCH "))
            .count(),
        1,
        "one write, nothing repeated"
    );
}

/// A body the read cut short reads as complete, so writing it back would drop what Forgejo holds past the cut. A
/// body at the cap is refused before the write, and one byte under it still travels.
#[tokio::test]
async fn a_body_at_the_read_cut_is_refused_instead_of_shortening_the_stored_one() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.line.starts_with("PATCH ") {
            return Reply::json(&issue(&base, 21));
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!([]));
        }
        Reply::json(&issue(&base, 21))
    })
    .await;
    let forgejo = reader(&server);
    let at_cut = "b".repeat(MAX_BODY_BYTES);
    let error = forgejo
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: None,
                body: Some(&at_cut),
                labels: None,
                assignees: None,
            },
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, CoreError::Invalid(_)),
        "a body at the read cut is refused: {error:?}"
    );
    assert!(
        server.seen().is_empty(),
        "a body at the cut is refused before anything is sent: {:?}",
        server.seen()
    );
    let under = "b".repeat(MAX_BODY_BYTES - 8);
    forgejo
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: None,
                body: Some(&under),
                labels: None,
                assignees: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        written_requests(&server.seen()),
        vec!["PATCH /api/v1/repos/grp/proj/issues/21".to_owned()],
        "a body the read could not have cut still travels"
    );
}

/// A stored body longer than one read returns is only ever seen cut, so an edit made against that read, anywhere
/// in the visible text and not only at its end, would replace the whole body with the cut form and drop what lies
/// past the cut. The stored text is read before the write, so the guard covers a clipped body edited below the cap
/// instead of only one still at it.
#[tokio::test]
async fn a_clipped_body_edited_shorter_is_refused_before_the_write() {
    let stored = format!("{}UNSEEN", "d".repeat(MAX_BODY_BYTES + 32));
    let server = Server::start(move |req| {
        let base = base_of(req);
        if req.line.starts_with("PATCH ") {
            return Reply::json(&issue(&base, 21));
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!([]));
        }
        let mut row = issue(&base, 21);
        row["body"] = json!(stored.clone());
        Reply::json(&row)
    })
    .await;
    let forgejo = reader(&server);
    // What the page holds is the read's cut form, so it never sees the suffix Forgejo stores.
    let read = forgejo.get("grp/proj", "21").await.unwrap();
    assert_eq!(read.body.len(), MAX_BODY_BYTES);
    assert!(
        !read.body.contains("UNSEEN"),
        "the read never sees the suffix"
    );
    // An edit anywhere in the visible text must still be refused, here one that makes the body shorter.
    let edited = format!("{} edited", &read.body[..read.body.len() - 64]);
    assert!(edited.len() + 4 < MAX_BODY_BYTES);
    let error = forgejo
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: None,
                body: Some(&edited),
                labels: None,
                assignees: None,
            },
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&error, CoreError::Invalid(message) if message == CLIPPED_READ_REFUSAL),
        "a body the read cut is refused whatever its length: {error:?}"
    );
    assert!(
        !server.seen().iter().any(|r| r.line.starts_with("PATCH ")),
        "nothing was written, so the suffix the read never saw survives"
    );
}

/// The read cuts a longer label name to 200 characters and the picker seeds itself from those names, so a name at
/// that length may be the cut form of the label Forgejo really holds.
#[tokio::test]
async fn a_label_at_the_read_cut_is_refused_instead_of_replacing_the_stored_one() {
    let under = "c".repeat(MAX_LABEL - 1);
    let server = Server::start(move |req| {
        let base = base_of(req);
        if req.path().ends_with("/labels") && req.line.starts_with("GET ") {
            return Reply::json(&json!([{ "id": 2, "name": under.clone() }]));
        }
        if req.line.starts_with("PUT ") {
            return Reply::json(&json!([]));
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!([]));
        }
        Reply::json(&issue(&base, 21))
    })
    .await;
    let forgejo = reader(&server);
    let at_cut = vec!["c".repeat(MAX_LABEL)];
    let error = forgejo
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: None,
                body: None,
                labels: Some(&at_cut),
                assignees: None,
            },
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, CoreError::Invalid(_)),
        "a label at the read cut is refused: {error:?}"
    );
    assert!(
        server.seen().is_empty(),
        "a label at the cut is refused before anything is sent: {:?}",
        server.seen()
    );
    let shorter = vec!["c".repeat(MAX_LABEL - 1)];
    forgejo
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: None,
                body: None,
                labels: Some(&shorter),
                assignees: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        written_requests(&server.seen()),
        vec!["PUT /api/v1/repos/grp/proj/issues/21/labels".to_owned()],
        "a name the read could not have cut still travels"
    );
}

/// The read keeps the first 50 assignees of an issue, so a picker seeded from it never sees the rest: replacing the
/// set with what the read showed, however many entries were removed, would drop the assignees past the cut. The
/// stored issue is read before the write, so the set is only replaced when the read returned it whole.
#[tokio::test]
async fn a_clipped_assignee_read_is_refused_instead_of_replacing_the_stored_set() {
    let stored = |count: usize| {
        (1..=count)
            .map(|id| json!({ "id": id, "login": format!("person{id}") }))
            .collect::<Vec<_>>()
    };
    let clipped = stored(MAX_ASSIGNEES + 1);
    let server = Server::start(move |req| {
        let base = base_of(req);
        if req.line.starts_with("PATCH ") {
            return Reply::json(&issue(&base, 21));
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!([]));
        }
        let mut row = issue(&base, 21);
        row["assignees"] = json!(clipped.clone());
        Reply::json(&row)
    })
    .await;
    let forgejo = reader(&server);
    // The picker shows the read's first 50, so the person removes 26 of them and sends the 24 that are left.
    let sent: Vec<String> = (1..=24).map(|id| format!("person{id}")).collect();
    let error = forgejo
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: None,
                body: None,
                labels: None,
                assignees: Some(&sent),
            },
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&error, CoreError::Invalid(message) if message == CLIPPED_READ_REFUSAL),
        "a set the read cut is refused: {error:?}"
    );
    assert!(
        !server
            .seen()
            .iter()
            .any(|r| r.line.starts_with("PATCH ") || r.line.starts_with("PUT ")),
        "nothing was written, so the assignee the read never saw survives"
    );
}

/// A stored issue with more labels than one read keeps them all; a replacement built from the read's first 100
/// would drop the rest, so it is refused before anything is written.
#[tokio::test]
async fn a_clipped_label_read_is_refused_instead_of_replacing_the_stored_set() {
    let clipped = (1..=MAX_LABELS + 1)
        .map(|n| json!({ "id": n, "name": format!("label-{n}") }))
        .collect::<Vec<_>>();
    let server = Server::start(move |req| {
        let base = base_of(req);
        if req.path().ends_with("/labels") && req.line.starts_with("GET ") {
            return Reply::json(&json!([{ "id": 1, "name": "label-1" }]));
        }
        if req.line.starts_with("PUT ") {
            return Reply::json(&json!([]));
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!([]));
        }
        let mut row = issue(&base, 21);
        row["labels"] = json!(clipped.clone());
        Reply::json(&row)
    })
    .await;
    let forgejo = reader(&server);
    let sent = vec!["label-1".to_owned()];
    let error = forgejo
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: None,
                body: None,
                labels: Some(&sent),
                assignees: None,
            },
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&error, CoreError::Invalid(message) if message == CLIPPED_READ_REFUSAL),
        "a set the read cut is refused: {error:?}"
    );
    assert!(
        !server
            .seen()
            .iter()
            .any(|r| r.line.starts_with("PATCH ") || r.line.starts_with("PUT ")),
        "nothing was written, so the labels the read never saw survive"
    );
}

#[tokio::test]
async fn an_edit_writes_labels_and_assignees_as_the_whole_new_set() {
    let server = Server::start(|req| {
        let base = base_of(req);
        let path = req.path();
        if path.ends_with("/labels") && req.line.starts_with("GET ") {
            return Reply::json(&json!([
                { "id": 2, "name": "bug" },
                { "id": 3, "name": "ui" },
            ]));
        }
        if req.line.starts_with("PATCH ") {
            let body = req.json().unwrap_or_default();
            // The page sends the full set, so a set with nothing in it clears it.
            let clearing = body
                .get("assignees")
                .and_then(Value::as_array)
                .map(|logins| logins.is_empty())
                .unwrap_or(true);
            let wanted = if clearing {
                json!({ "assignees": [] })
            } else {
                json!({ "assignees": ["bo", "cy"] })
            };
            assert_eq!(body, wanted, "assignees travel by login, the whole set");
            return Reply::json(&issue(&base, 21));
        }
        if req.line.starts_with("PUT ") {
            assert_eq!(path, "/api/v1/repos/grp/proj/issues/21/labels");
            let body = req.json().unwrap_or_default();
            let clearing = body
                .get("labels")
                .and_then(Value::as_array)
                .map(|ids| ids.is_empty())
                .unwrap_or(true);
            let wanted = if clearing {
                json!({ "labels": [] })
            } else {
                json!({ "labels": [2, 3] })
            };
            assert_eq!(body, wanted, "labels travel by id, the whole set");
            return Reply::json(&json!([]));
        }
        if path.ends_with("/comments") {
            return Reply::json(&json!([]));
        }
        Reply::json(&issue(&base, 21))
    })
    .await;
    let forgejo = reader(&server);
    let labels = vec!["bug".to_owned(), "ui".to_owned()];
    let assignees = vec!["bo".to_owned(), "cy".to_owned()];
    forgejo
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: None,
                body: None,
                labels: Some(&labels),
                assignees: Some(&assignees),
            },
        )
        .await
        .unwrap();
    let cleared: Vec<String> = Vec::new();
    forgejo
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: None,
                body: None,
                labels: Some(&cleared),
                assignees: Some(&cleared),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        written_requests(&server.seen()),
        vec![
            "PATCH /api/v1/repos/grp/proj/issues/21".to_owned(),
            "PUT /api/v1/repos/grp/proj/issues/21/labels".to_owned(),
            "PATCH /api/v1/repos/grp/proj/issues/21".to_owned(),
            "PUT /api/v1/repos/grp/proj/issues/21/labels".to_owned(),
        ],
        "each edit is one issue write and one whole label set, nothing repeated"
    );
}

#[tokio::test]
async fn a_label_the_repository_does_not_have_refuses_the_edit_before_it_is_sent() {
    let server = Server::start(|req| {
        if req.path().ends_with("/labels") {
            return Reply::json(&json!([{ "id": 2, "name": "bug" }]));
        }
        Reply::json(&json!({}))
    })
    .await;
    let labels = vec!["missing".to_owned()];
    let refused = reader(&server)
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: Some("T"),
                body: None,
                labels: Some(&labels),
                assignees: None,
            },
        )
        .await
        .map(|_| ());
    assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
    assert!(
        written_requests(&server.seen()).is_empty(),
        "nothing is written: {:?}",
        server.seen()
    );
    assert!(
        server
            .seen()
            .iter()
            .any(|req| req.path().ends_with("/labels")),
        "the missing label was looked up: {:?}",
        server.seen()
    );
}

#[tokio::test]
async fn an_edit_refuses_an_assignee_that_is_not_a_login_before_a_request() {
    let server = Server::start(|_| Reply::json(&json!({}))).await;
    let not_a_login = vec!["bo the person".to_owned()];
    let error = reader(&server)
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: None,
                body: None,
                labels: None,
                assignees: Some(&not_a_login),
            },
        )
        .await
        .map(|_| ())
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (400, "invalid_input"));
    assert!(
        server.seen().is_empty(),
        "a refused edit sends nothing: {:?}",
        server.seen()
    );
}

#[tokio::test]
async fn a_state_write_closes_and_reopens_and_answers_the_issue_read_back() {
    let closed = Arc::new(Mutex::new(false));
    let state = closed.clone();
    let server = Server::start(move |req| {
        let base = base_of(req);
        if req.line.starts_with("PATCH ") {
            assert_eq!(req.path(), "/api/v1/repos/grp/proj/issues/21");
            let wanted = req
                .json()
                .and_then(|body| body.get("state").cloned())
                .unwrap_or_default();
            assert!(
                wanted == json!("closed") || wanted == json!("open"),
                "Forgejo takes state, got {wanted}"
            );
            *state.lock().unwrap_or_else(|error| error.into_inner()) = wanted == json!("closed");
            return Reply::json(&json!({}));
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!([]));
        }
        let mut row = issue(&base, 21);
        if *closed.lock().unwrap_or_else(|error| error.into_inner()) {
            row["state"] = json!("closed");
            row["closed_at"] = json!("2026-11-06T00:00:00Z");
        }
        Reply::json(&row)
    })
    .await;
    let forgejo = reader(&server);
    let shut = forgejo
        .set_state(
            "grp/proj",
            "21",
            "Closed",
            Some(IssueCloseReason::Completed),
        )
        .await
        .unwrap();
    assert_eq!(shut.summary.state.category, IssueStateCategory::Closed);
    assert_eq!(
        shut.summary.state.close_reason, None,
        "Forgejo stores no close reason, and the answer says what it stored"
    );
    let open = forgejo
        .set_state("grp/proj", "21", "Open", None)
        .await
        .unwrap();
    assert_eq!(open.summary.state.name, "Open");
    assert_eq!(open.summary.state.category, IssueStateCategory::Open);
    assert_eq!(
        written_requests(&server.seen()),
        vec![
            "PATCH /api/v1/repos/grp/proj/issues/21".to_owned(),
            "PATCH /api/v1/repos/grp/proj/issues/21".to_owned(),
        ],
        "one PATCH each way"
    );
}

#[tokio::test]
async fn a_state_name_forgejo_does_not_offer_is_refused_before_a_request() {
    let server = Server::start(|_| Reply::json(&json!({}))).await;
    let error = reader(&server)
        .set_state(
            "grp/proj",
            "21",
            "Closed as not planned",
            Some(IssueCloseReason::NotPlanned),
        )
        .await
        .map(|_| ())
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (400, "invalid_input"));
    assert!(
        server.seen().is_empty(),
        "a state Forgejo does not offer sends nothing"
    );
}

#[tokio::test]
async fn candidates_are_the_repositorys_labels_and_assignees_with_the_logins_a_write_takes() {
    let server = Server::start(|req| match req.path() {
        "/api/v1/repos/grp/proj/labels" => {
            assert_eq!(req.param("limit").as_deref(), Some("50"));
            assert_eq!(req.param("page").as_deref(), Some("1"));
            Reply::json(&json!([
                { "id": 1, "name": "bug", "color": "d9534f" },
                { "id": 2, "name": "ui", "color": "5bc0de" },
            ]))
        }
        "/api/v1/repos/grp/proj/assignees" => {
            assert_eq!(req.param("limit").as_deref(), Some("50"));
            assert_eq!(req.param("page").as_deref(), Some("1"));
            Reply::json(&json!([
                { "id": 12, "login": "bo", "full_name": "Bo D" },
                { "id": 13, "login": "cy" },
            ]))
        }
        other => panic!("a candidates read asked for {other}"),
    })
    .await;
    let candidates = reader(&server).candidates("grp/proj").await.unwrap();
    assert_eq!(
        candidates
            .labels
            .iter()
            .map(|label| label.name.as_str())
            .collect::<Vec<_>>(),
        ["bug", "ui"]
    );
    assert_eq!(candidates.labels[0].color.as_deref(), Some("d9534f"));
    assert_eq!(candidates.assignees[0].login, "bo");
    assert_eq!(candidates.assignees[0].name.as_deref(), Some("Bo D"));
    assert_eq!(
        candidates.assignees[0].id, "bo",
        "Forgejo takes the login on a write"
    );
    assert_eq!(
        candidates.assignees[1].name, None,
        "a name it lacks is absent"
    );
    assert!(!candidates.truncated, "two of each is the whole answer");
}

#[tokio::test]
async fn more_than_two_hundred_candidates_are_cut_and_said_to_be_truncated() {
    let server = Server::start(|req| {
        let page = req
            .param("page")
            .and_then(|page| page.parse::<u32>().ok())
            .unwrap_or(1);
        let labels = req.path().ends_with("/labels");
        let rows: Vec<Value> = (0..50u32)
            .map(|n| {
                if labels {
                    json!({ "name": format!("label-{page}-{n}") })
                } else {
                    json!({ "login": format!("user-{page}-{n}") })
                }
            })
            .collect();
        Reply::json(&Value::Array(rows))
    })
    .await;
    let candidates = reader(&server).candidates("grp/proj").await.unwrap();
    assert_eq!(candidates.labels.len(), 200);
    assert_eq!(candidates.assignees.len(), 200);
    assert!(
        candidates.truncated,
        "a full fourth page may have more behind it"
    );
    let pages: Vec<String> = server
        .seen()
        .into_iter()
        .filter(|r| r.path().ends_with("/labels"))
        .filter_map(|r| r.param("page"))
        .collect();
    assert_eq!(pages, ["1", "2", "3", "4"], "four pages, then the 200 cap");
}

#[tokio::test]
async fn a_refused_edit_maps_to_the_contract_error_and_never_its_raw_body() {
    let server = Server::start(|req| {
        if req.line.starts_with("PATCH ") {
            return Reply::status(403);
        }
        Reply::json(&json!({}))
    })
    .await;
    let error = reader(&server)
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: Some("T"),
                body: None,
                labels: None,
                assignees: None,
            },
        )
        .await
        .map(|_| ())
        .unwrap_err();
    match &error {
        CoreError::TrackerForbidden(message) => {
            assert_eq!(message, "Forgejo refused access to this repository.");
            assert!(!message.contains("raw-tracker-text") && !message.contains("secret-detail"));
        }
        other => panic!("a 403 is forbidden, got {other:?}"),
    }
    for text in [
        error.to_string(),
        error.public_message(),
        format!("{error:?}"),
    ] {
        assert!(
            !text.contains("raw-tracker-text") && !text.contains("secret-detail"),
            "{text}"
        );
    }
    let missing = Server::start(|_| Reply::status(404)).await;
    let error = reader(&missing)
        .set_state(
            "grp/proj",
            "21",
            "Closed",
            Some(IssueCloseReason::Completed),
        )
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(matches!(&error, CoreError::NotFound(_)), "{error:?}");
    for text in [
        error.to_string(),
        error.public_message(),
        format!("{error:?}"),
    ] {
        assert!(
            !text.contains("raw-tracker-text") && !text.contains("secret-detail"),
            "{text}"
        );
    }
    let unavailable = Server::start(|_| Reply::status(500)).await;
    let error = reader(&unavailable)
        .candidates("grp/proj")
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(&error, CoreError::TrackerUnavailable(m) if m == "Forgejo did not answer."),
        "{error:?}"
    );
    for text in [
        error.to_string(),
        error.public_message(),
        format!("{error:?}"),
    ] {
        assert!(
            !text.contains("raw-tracker-text") && !text.contains("secret-detail"),
            "{text}"
        );
    }
}

#[tokio::test]
async fn update_and_set_state_timeout_and_drop_without_retrying() {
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
        for op in ["update", "set_state"] {
            let server = Server::start(move |_| make_reply()).await;
            let forgejo = Forgejo::for_test(&server.base, super::tests::TOKEN, timeout);
            let error = match op {
                "update" => forgejo
                    .update("grp/proj", "21", &edit)
                    .await
                    .map(|_| ())
                    .unwrap_err(),
                "set_state" => forgejo
                    .set_state("grp/proj", "21", "Closed", None)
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
            assert!(!error.public_message().contains(super::tests::TOKEN));
            assert_eq!(
                written_requests(&server.seen()).len(),
                1,
                "{kind} {op}: one PATCH only"
            );
        }
    }
}
