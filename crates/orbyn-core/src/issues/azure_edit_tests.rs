//! The Azure DevOps edit tests: the states a detail offers and a create answers with, the edits and state moves
//! that read them, and the candidate lists a write picks from. The shared fixtures live in `azure_tests.rs`.

use super::tests::{base_of, item, reader};
use super::*;
use crate::issues::fake_http::{Reply, Seen, Server};
use crate::issues::{IssueEdit, NewIssue};
use orbyn_contracts::{IssueCloseReason, IssueStateCategory};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The method and address of every write the server saw, without the HTTP version.
fn written_requests(seen: &[Seen]) -> Vec<String> {
    seen.iter()
        .filter(|req| {
            req.line.starts_with("PATCH ")
                || req.line.starts_with("PUT ")
                || req.line.starts_with("DELETE ")
        })
        .map(|req| req.line.split(' ').take(2).collect::<Vec<_>>().join(" "))
        .collect()
}

/// The states a work item type offers, in the `{ count, value }` wrapper the service documents some list
/// answers with.
fn type_states() -> Reply {
    Reply::json(&json!({
        "count": 3,
        "value": [
            { "name": "New", "color": "b2b2b2", "category": "Proposed" },
            { "name": "Active", "color": "007acc", "category": "InProgress" },
            { "name": "Closed", "color": "339933", "category": "Completed" },
        ]
    }))
}

#[test]
fn a_state_category_is_the_types_own_or_the_names_known_one() {
    for (category, name, wanted) in [
        ("Completed", "Shipped", IssueStateCategory::Closed),
        ("Removed", "Won't Fix", IssueStateCategory::Closed),
        ("Proposed", "Closed", IssueStateCategory::Open),
        ("InProgress", "Done", IssueStateCategory::Open),
        ("", "Closed", IssueStateCategory::Closed),
        ("", "Active", IssueStateCategory::Open),
        ("Something new", "Done", IssueStateCategory::Closed),
    ] {
        assert_eq!(
            state_category(category, name),
            wanted,
            "{category:?} {name:?}"
        );
    }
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

/// A create answers with the states of the type the created work item reports, not only the summary a write has.
#[tokio::test]
async fn a_create_answers_with_the_created_work_item_types_states() {
    let server = Server::start(|req| {
        let base = base_of(req);
        let path = req.path();
        if path.ends_with("/workitemtypes") {
            return Reply::json(&json!({
                "value": [{ "name": "Bug" }, { "name": "Task" }, { "name": "Epic" }]
            }));
        }
        if path.ends_with("/states") {
            return type_states();
        }
        assert_eq!(req.line.split(' ').next(), Some("POST"));
        assert_eq!(path, "/org/proj/_apis/wit/workitems/$Task");
        let mut created = item(&base, 21, "Active");
        created["fields"]["System.WorkItemType"] = json!("Task");
        Reply::json(&created)
    })
    .await;
    let detail = reader(&server)
        .create("org/proj", &new_issue("T", "", &[], &[]))
        .await
        .unwrap();
    let states = detail
        .states
        .expect("a new work item's answer offers the states a detail read does");
    assert_eq!(
        states
            .iter()
            .map(|state| state.name.as_str())
            .collect::<Vec<_>>(),
        ["New", "Active", "Closed"]
    );
    let states_request = server
        .seen()
        .into_iter()
        .find(|req| req.path().ends_with("/states"))
        .expect("the created type's states read");
    assert_eq!(
        states_request.path(),
        "/org/proj/_apis/wit/workitemtypes/Task/states"
    );
}

#[tokio::test]
async fn a_detail_offers_the_work_item_types_states_and_a_closed_issue_names_the_one_it_is_in() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/states") {
            return type_states();
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!({ "comments": [] }));
        }
        let mut one = item(&base, 5, "Closed");
        one["fields"]["Microsoft.VSTS.Common.ClosedDate"] = json!("2026-11-06T00:00:00Z");
        Reply::json(&one)
    })
    .await;
    let azure = reader(&server);
    assert!(azure.can_edit(), "Azure DevOps edits in this build");
    let detail = azure.get("org/proj", "5").await.unwrap();
    let states = detail
        .states
        .expect("an Azure DevOps detail offers its type's states");
    assert_eq!(
        states.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["New", "Active", "Closed"],
        "the work item type's own names and order"
    );
    assert_eq!(states[0].category, IssueStateCategory::Open);
    assert_eq!(states[1].category, IssueStateCategory::Open);
    assert_eq!(states[2].category, IssueStateCategory::Closed);
    assert_eq!(
        states[2].close_reason, None,
        "Azure DevOps stores no close reason, so it offers none"
    );
    // A closed issue reports the closed state the detail offers, so a menu marks the row it is in.
    assert_eq!(detail.summary.state.name, states[2].name);
    assert_eq!(detail.summary.state.category, states[2].category);
    let seen = server.seen();
    let states_request = seen
        .iter()
        .find(|r| r.path().ends_with("/states"))
        .expect("the work item type's states read");
    assert_eq!(
        states_request.path(),
        "/org/proj/_apis/wit/workitemtypes/Bug/states"
    );
    assert_eq!(states_request.param("api-version").as_deref(), Some("7.1"));
}

#[tokio::test]
async fn a_custom_closed_state_reads_closed_in_the_detail_it_offers() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/states") {
            return Reply::json(&json!([
                { "name": "New", "color": "b2b2b2", "category": "Proposed" },
                { "name": "Won't Fix", "color": "339933", "category": "Completed" },
            ]));
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!({ "comments": [] }));
        }
        Reply::json(&item(&base, 5, "Won't Fix"))
    })
    .await;
    let detail = reader(&server).get("org/proj", "5").await.unwrap();
    let states = detail.states.expect("the type's states");
    assert_eq!(states[1].name, "Won't Fix");
    assert_eq!(states[1].category, IssueStateCategory::Closed);
    assert_eq!(
        detail.summary.state.name, states[1].name,
        "the detail names the state the type offers"
    );
    assert_eq!(
        detail.summary.state.category,
        IssueStateCategory::Closed,
        "a state whose category is done reads closed even when its name is not one the reader knew"
    );
}

#[tokio::test]
async fn an_edit_writes_only_the_fields_present_and_answers_the_work_item_read_back() {
    let server = Server::start(|req| {
        let base = base_of(req);
        let path = req.path();
        if req.line.starts_with("PATCH ") {
            assert_eq!(path, "/org/proj/_apis/wit/workitems/21");
            assert_eq!(
                req.header("content-type"),
                Some("application/json-patch+json")
            );
            assert_eq!(req.param("api-version").as_deref(), Some("7.1"));
            assert_eq!(
                req.json(),
                Some(json!([
                    { "op": "add", "path": "/fields/System.Title", "value": "Crash on start" },
                    { "op": "add", "path": "/fields/System.Description", "value": "It breaks.<br>Again &amp; again" },
                ])),
                "only the fields present travel, and the body is escaped as HTML"
            );
            return Reply::json(&json!({}));
        }
        if path.ends_with("/states") {
            return type_states();
        }
        if path.ends_with("/comments") {
            return Reply::json(&json!({ "comments": [] }));
        }
        let mut row = item(&base, 21, "Active");
        row["fields"]["System.Title"] = json!("Crash on start");
        row["fields"]["System.Description"] = json!("It breaks.<br>Again &amp; again");
        Reply::json(&row)
    })
    .await;
    let detail = reader(&server)
        .update(
            "org/proj",
            "21",
            &IssueEdit {
                title: Some("Crash on start"),
                body: Some("It breaks.\nAgain & again"),
                labels: None,
                assignees: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(detail.summary.title, "Crash on start");
    assert_eq!(detail.body, "It breaks.\nAgain & again");
    assert!(detail.comments.is_empty());
    assert!(
        detail.states.is_some(),
        "the answer is the work item read back, with the states a detail read has"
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

#[tokio::test]
async fn an_edit_writes_labels_and_assignees_as_the_whole_new_set() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.line.starts_with("PATCH ") {
            let body = req.json().unwrap_or_default();
            let operations = body.as_array().cloned().unwrap_or_default();
            let field = |path: &str| {
                operations
                    .iter()
                    .find(|op| op.get("path").and_then(Value::as_str) == Some(path))
                    .and_then(|op| op.get("value").cloned())
            };
            // The page sends the full set, so a set with nothing in it clears both.
            let clearing = field("/fields/System.AssignedTo") == Some(json!(""));
            let (tags, who) = if clearing {
                (json!(""), json!(""))
            } else {
                (json!("bug; ui"), json!("ann@example.test"))
            };
            assert_eq!(
                field("/fields/System.Tags"),
                Some(tags),
                "labels travel as one semicolon-joined value"
            );
            assert_eq!(
                field("/fields/System.AssignedTo"),
                Some(who),
                "Azure DevOps takes one assignee"
            );
            assert_eq!(
                field("/fields/System.Title"),
                None,
                "only the fields present travel"
            );
            assert_eq!(field("/fields/System.Description"), None);
            return Reply::json(&json!({}));
        }
        if req.path().ends_with("/states") {
            return type_states();
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!({ "comments": [] }));
        }
        Reply::json(&item(&base, 21, "Active"))
    })
    .await;
    let azure = reader(&server);
    let labels = vec!["bug".to_owned(), "ui".to_owned()];
    let assignees = vec!["ann@example.test".to_owned()];
    azure
        .update(
            "org/proj",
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
    azure
        .update(
            "org/proj",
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
}

#[tokio::test]
async fn an_edit_refuses_a_semicolon_in_a_label_and_more_than_one_assignee() {
    let server = Server::start(|_| Reply::json(&json!({}))).await;
    let azure = reader(&server);
    let semicolon = vec!["bug; ui".to_owned()];
    let two_people = vec!["ann@example.test".to_owned(), "bo@example.test".to_owned()];
    for (what, edit) in [
        (
            "a label with a semicolon",
            IssueEdit {
                title: None,
                body: None,
                labels: Some(&semicolon),
                assignees: None,
            },
        ),
        (
            "more than one assignee",
            IssueEdit {
                title: None,
                body: None,
                labels: None,
                assignees: Some(&two_people),
            },
        ),
    ] {
        let error = azure
            .update("org/proj", "21", &edit)
            .await
            .map(|_| ())
            .unwrap_err();
        assert_eq!(
            (error.status(), error.code()),
            (400, "invalid_input"),
            "{what}: {error:?}"
        );
    }
    assert!(
        server.seen().is_empty(),
        "a refused edit sends nothing: {:?}",
        server.seen()
    );
}

/// A description the read cut short reads as complete, so writing it back would drop what Azure DevOps holds past
/// the cut. A body at the cap is refused before the write, and one byte under it still travels.
#[tokio::test]
async fn a_description_at_the_read_cut_is_refused_instead_of_shortening_the_stored_one() {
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
    let at_cut = "b".repeat(MAX_BODY_BYTES);
    let error = azure
        .update(
            "org/proj",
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
        written_requests(&server.seen()).is_empty(),
        "nothing was sent"
    );
    let under = "b".repeat(MAX_BODY_BYTES - 8);
    azure
        .update(
            "org/proj",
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
        vec!["PATCH /org/proj/_apis/wit/workitems/21?api-version=7.1".to_owned()],
        "a body the read could not have cut still travels"
    );
}

/// A stored description longer than one read returns is only ever seen cut, so an edit made against that read,
/// anywhere in the visible text and not only at its end, would replace the whole description with the cut form and
/// drop what lies past the cut. The stored text is read before the write, so the guard covers a clipped
/// description edited below the cap instead of only one still at it.
#[tokio::test]
async fn a_clipped_description_edited_shorter_is_refused_before_the_write() {
    let stored = format!("{}UNSEEN", "d".repeat(MAX_BODY_BYTES + 32));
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
        row["fields"]["System.Description"] = json!(stored.clone());
        Reply::json(&row)
    })
    .await;
    let azure = reader(&server);
    // What the page holds is the read's cut form, so it never sees the suffix Azure DevOps stores.
    let read = azure.get("org/proj", "21").await.unwrap();
    assert_eq!(read.body.len(), MAX_BODY_BYTES);
    assert!(
        !read.body.contains("UNSEEN"),
        "the read never sees the suffix"
    );
    // An edit anywhere in the visible text must still be refused, here one that makes the body shorter.
    let edited = format!("{} edited", &read.body[..read.body.len() - 64]);
    assert!(edited.len() + 4 < MAX_BODY_BYTES);
    let error = azure
        .update(
            "org/proj",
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
        matches!(&error, CoreError::Invalid(message) if message.contains("64 KiB")),
        "a body the read cut is refused whatever its length: {error:?}"
    );
    assert!(
        written_requests(&server.seen()).is_empty(),
        "nothing was written, so the suffix the read never saw survives"
    );
}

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
            let azure = Azure::for_test(&server.base, super::tests::TOKEN, timeout);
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
