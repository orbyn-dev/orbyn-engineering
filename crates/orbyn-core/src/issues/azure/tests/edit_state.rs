use super::edit::{type_states, written_requests};
use super::*;
use crate::issues::IssueEdit;
use crate::issues::fake_http::{Reply, Server};
use orbyn_contracts::IssueCloseReason;
use serde_json::json;
use std::sync::{Arc, Mutex};

/// The read cuts a longer label name to 200 characters and the picker seeds itself from those names, so a name at
/// that length may be the cut form of the label Azure DevOps really holds.
#[tokio::test]
async fn a_label_at_the_read_cut_is_refused_instead_of_replacing_the_stored_one() {
    let server = Server::start(|req| {
        let base = base_of(req);
        let path = req.path();
        if path.ends_with("/states") {
            return type_states();
        }
        if path.ends_with("/comments") {
            return Reply::json(&json!({ "comments": [] }));
        }
        Reply::json(&item(&base, 21, "Active"))
    })
    .await;
    let azure = reader(&server);
    let at_cut = vec!["c".repeat(MAX_LABEL)];
    let error = azure
        .update(
            "org/proj",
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
        written_requests(&server.seen()).is_empty(),
        "nothing was sent"
    );
    let shorter = vec!["c".repeat(MAX_LABEL - 1)];
    azure
        .update(
            "org/proj",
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
        vec!["PATCH /org/proj/_apis/wit/workitems/21?api-version=7.1".to_owned()],
        "a name the read could not have cut still travels"
    );
}

/// A stored work item with more labels than one read keeps them all; a replacement built from the read's first 100
/// would drop the rest, so it is refused before anything is written.
#[tokio::test]
async fn a_clipped_label_read_is_refused_instead_of_replacing_the_stored_set() {
    let clipped = (1..=MAX_LABELS + 1)
        .map(|n| format!("label-{n}"))
        .collect::<Vec<_>>()
        .join("; ");
    let server = Server::start(move |req| {
        let base = base_of(req);
        let path = req.path();
        if path.ends_with("/states") {
            return type_states();
        }
        if path.ends_with("/comments") {
            return Reply::json(&json!({ "comments": [] }));
        }
        let mut row = item(&base, 21, "Active");
        row["fields"]["System.Tags"] = json!(clipped.clone());
        Reply::json(&row)
    })
    .await;
    let azure = reader(&server);
    let sent = vec!["label-1".to_owned()];
    let error = azure
        .update(
            "org/proj",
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
    let CoreError::Invalid(message) = &error else {
        panic!("a set the read cut is refused: {error:?}");
    };
    assert!(
        message.contains("labels than one read"),
        "a set the read cut is refused: {error:?}"
    );
    assert!(
        written_requests(&server.seen()).is_empty(),
        "nothing was written, so the labels the read never saw survive"
    );
}

#[tokio::test]
async fn a_state_write_closes_and_reopens_and_answers_the_work_item_read_back() {
    let closed = Arc::new(Mutex::new(false));
    let state = closed.clone();
    let server = Server::start(move |req| {
        let base = base_of(req);
        let path = req.path();
        if req.line.starts_with("PATCH ") {
            assert_eq!(path, "/org/proj/_apis/wit/workitems/21");
            assert_eq!(
                req.header("content-type"),
                Some("application/json-patch+json")
            );
            let body = req.json().unwrap_or_default();
            assert_eq!(body[0]["op"], json!("add"));
            assert_eq!(body[0]["path"], json!("/fields/System.State"));
            let value = body[0]["value"].clone();
            assert!(
                value == json!("Closed") || value == json!("Active"),
                "Azure DevOps takes System.State, got {value}"
            );
            *state.lock().unwrap_or_else(|error| error.into_inner()) = value == json!("Closed");
            return Reply::json(&json!({}));
        }
        if path.ends_with("/states") {
            return type_states();
        }
        if path.ends_with("/comments") {
            return Reply::json(&json!({ "comments": [] }));
        }
        let current = if *state.lock().unwrap_or_else(|error| error.into_inner()) {
            "Closed"
        } else {
            "Active"
        };
        Reply::json(&item(&base, 21, current))
    })
    .await;
    let azure = reader(&server);
    let shut = azure
        .set_state(
            "org/proj",
            "21",
            "Closed",
            Some(IssueCloseReason::Completed),
        )
        .await
        .unwrap();
    assert_eq!(shut.summary.state.category, IssueStateCategory::Closed);
    assert_eq!(shut.summary.state.name, "Closed");
    assert_eq!(
        shut.summary.state.close_reason, None,
        "Azure DevOps stores no close reason, and the answer says what it stored"
    );
    let open = azure
        .set_state("org/proj", "21", "Active", None)
        .await
        .unwrap();
    assert_eq!(open.summary.state.name, "Active");
    assert_eq!(open.summary.state.category, IssueStateCategory::Open);
    assert_eq!(
        written_requests(&server.seen()),
        vec![
            "PATCH /org/proj/_apis/wit/workitems/21?api-version=7.1".to_owned(),
            "PATCH /org/proj/_apis/wit/workitems/21?api-version=7.1".to_owned(),
        ],
        "one write per move, nothing repeated"
    );
}

#[tokio::test]
async fn a_state_name_the_type_does_not_offer_is_refused_before_a_write() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/states") {
            return type_states();
        }
        Reply::json(&item(&base, 21, "Active"))
    })
    .await;
    let error = reader(&server)
        .set_state("org/proj", "21", "Shipped", None)
        .await
        .map(|_| ())
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (400, "invalid_input"));
    assert!(
        written_requests(&server.seen()).is_empty(),
        "a state the type does not offer writes nothing: {:?}",
        server.seen()
    );
}

#[tokio::test]
async fn an_empty_state_name_is_refused_without_a_request() {
    let server = Server::start(|_| Reply::json(&json!({}))).await;
    let error = reader(&server)
        .set_state("org/proj", "21", " ", None)
        .await
        .map(|_| ())
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (400, "invalid_input"));
    assert!(server.seen().is_empty(), "{:?}", server.seen());
}

#[tokio::test]
async fn candidates_are_the_projects_tags_and_team_members_with_the_ids_a_write_takes() {
    let server = Server::start(|req| match req.path() {
        "/org/proj/_apis/wit/tags" => {
            assert_eq!(req.param("api-version").as_deref(), Some("7.1"));
            Reply::json(&json!([
                { "id": "1", "name": "bug", "url": "https://dev.azure.com/org/proj/_apis/wit/tags/1" },
                { "id": "2", "name": "ui", "url": "https://dev.azure.com/org/proj/_apis/wit/tags/2" },
            ]))
        }
        "/org/_apis/projects/proj/teams" => {
            assert_eq!(req.param("api-version").as_deref(), Some("7.1"));
            assert_eq!(req.param("$top").as_deref(), Some("20"));
            Reply::json(&json!({
                "count": 1,
                "value": [{ "id": "564e8204-a90b-4432-883b-d4363c6125ca", "name": "Project Team" }]
            }))
        }
        "/org/_apis/projects/proj/teams/564e8204-a90b-4432-883b-d4363c6125ca/members" => {
            assert_eq!(req.param("api-version").as_deref(), Some("7.1"));
            assert_eq!(req.param("$top").as_deref(), Some("100"));
            assert_eq!(req.param("$skip").as_deref(), Some("0"));
            Reply::json(&json!({
                "count": 2,
                "value": [
                    { "isTeamAdmin": false, "identity": {
                        "id": "3b5f0c34-4aec-4bf4-8708-1d36f0dbc468",
                        "displayName": "Bo D",
                        "uniqueName": "bo@example.test"
                    }},
                    { "isTeamAdmin": true, "identity": {
                        "id": "8c8c7d32-6b1b-47f4-b2e9-30b477b5ab3d",
                        "displayName": "Cy",
                        "uniqueName": "cy@example.test"
                    }},
                ]
            }))
        }
        other => panic!("a candidates read asked for {other}"),
    })
    .await;
    let candidates = reader(&server).candidates("org/proj").await.unwrap();
    assert_eq!(
        candidates
            .labels
            .iter()
            .map(|label| label.name.as_str())
            .collect::<Vec<_>>(),
        ["bug", "ui"]
    );
    assert_eq!(
        candidates.labels[0].color, None,
        "Azure DevOps tags carry no colour"
    );
    assert_eq!(candidates.assignees[0].login, "bo@example.test");
    assert_eq!(candidates.assignees[0].name.as_deref(), Some("Bo D"));
    assert_eq!(
        candidates.assignees[0].id, "bo@example.test",
        "a write takes the uniqueName, not the identity GUID"
    );
    assert_eq!(candidates.assignees[1].login, "cy@example.test");
    assert_eq!(candidates.assignees[1].name.as_deref(), Some("Cy"));
    assert!(!candidates.truncated, "two of each is the whole answer");
}

#[tokio::test]
async fn more_than_two_hundred_candidates_are_cut_and_said_to_be_truncated() {
    let server = Server::start(|req| {
        let path = req.path();
        if path == "/org/proj/_apis/wit/tags" {
            let rows: Vec<Value> = (0..250)
                .map(|n| json!({ "name": format!("tag-{n}") }))
                .collect();
            return Reply::json(&Value::Array(rows));
        }
        if path == "/org/_apis/projects/proj/teams" {
            return Reply::json(&json!({
                "count": 1,
                "value": [{ "id": "564e8204-a90b-4432-883b-d4363c6125ca", "name": "Project Team" }]
            }));
        }
        if path.ends_with("/members") {
            let skip = req
                .param("$skip")
                .and_then(|skip| skip.parse::<usize>().ok())
                .unwrap_or(0);
            let rows: Vec<Value> = (0..100)
                .map(|n| {
                    json!({
                        "identity": {
                            "displayName": format!("User {}", skip + n),
                            "uniqueName": format!("user-{}-{n}@example.test", skip / 100 + 1),
                        }
                    })
                })
                .collect();
            return Reply::json(&json!({ "count": rows.len(), "value": rows }));
        }
        panic!("a candidates read asked for {path}");
    })
    .await;
    let candidates = reader(&server).candidates("org/proj").await.unwrap();
    assert_eq!(candidates.labels.len(), 200);
    assert_eq!(candidates.assignees.len(), 200);
    assert!(
        candidates.truncated,
        "a full second member page may have more behind it"
    );
    let skips: Vec<String> = server
        .seen()
        .into_iter()
        .filter(|r| r.path().ends_with("/members"))
        .filter_map(|r| r.param("$skip"))
        .collect();
    assert_eq!(skips, ["0", "100"], "two member pages, then the 200 cap");
}

#[tokio::test]
async fn a_refused_edit_keeps_the_contract_error_and_never_its_raw_body() {
    let server = Server::start(|_| Reply::status(403)).await;
    let error = reader(&server)
        .update(
            "org/proj",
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
    match error {
        CoreError::TrackerForbidden(message) => assert!(
            !message.contains("raw-tracker-text") && !message.contains("secret-detail"),
            "{message}"
        ),
        other => panic!("a 403 is forbidden, got {other:?}"),
    }
}

#[tokio::test]
async fn an_edit_of_a_missing_work_item_is_not_found() {
    let server = Server::start(|_| Reply::status(404)).await;
    let error = reader(&server)
        .update(
            "org/proj",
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
    assert!(
        matches!(&error, CoreError::NotFound(what) if what == "work item"),
        "{error:?}"
    );
    assert!(
        !error.to_string().contains("raw-tracker-text")
            && !error.to_string().contains("secret-detail"),
        "{error:?}"
    );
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
            let server = Server::start(move |req| {
                let base = base_of(req);
                let path = req.path();
                if req.line.starts_with("GET ") && path.ends_with("/states") {
                    return type_states();
                }
                if req.line.starts_with("GET ") {
                    return Reply::json(&item(&base, 21, "Active"));
                }
                make_reply()
            })
            .await;
            let azure = Azure::for_test(&server.base, TOKEN, timeout);
            let error = match op {
                "update" => azure
                    .update("org/proj", "21", &edit)
                    .await
                    .map(|_| ())
                    .unwrap_err(),
                "set_state" => azure
                    .set_state("org/proj", "21", "Closed", None)
                    .await
                    .map(|_| ())
                    .unwrap_err(),
                _ => unreachable!(),
            };
            assert!(
                matches!(
                    &error,
                    CoreError::TrackerUnavailable(m)
                        if m == "Azure DevOps did not answer." && !m.contains("possibly created")
                ),
                "{kind} {op}: {error:?}"
            );
            assert_eq!((error.status(), error.code()), (502, "tracker_unavailable"));
            assert_eq!(
                written_requests(&server.seen()).len(),
                1,
                "{kind} {op}: one PATCH only"
            );
        }
    }
}
