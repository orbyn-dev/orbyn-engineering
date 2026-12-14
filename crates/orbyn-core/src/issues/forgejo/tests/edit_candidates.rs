use super::edit::written_requests;
use super::*;
use crate::issues::IssueEdit;
use crate::issues::fake_http::Reply;
use orbyn_contracts::IssueCloseReason;
use serde_json::json;
use std::sync::{Arc, Mutex};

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
            let forgejo = Forgejo::for_test(&server.base, TOKEN, timeout);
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
            assert!(!error.public_message().contains(TOKEN));
            assert_eq!(
                written_requests(&server.seen()).len(),
                1,
                "{kind} {op}: one PATCH only"
            );
        }
    }
}
