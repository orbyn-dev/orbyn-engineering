//! The Linear editor against the same local fake server as the reader tests: edits, state moves and the candidate
//! reads they use, over the shared fixture plus the team and workflow states a detail read offers.

use super::*;
use super::{TOKEN, UUID, detail_reply, query_of, reader, row as base_row, variables_of};
use crate::issues::IssueEdit;
use crate::issues::fake_http::{Reply, Server};
use serde_json::{Value, json};

/// The old listing fixture plus the team and workflow states a detail read offers, so an edit's answer carries the
/// states a read does without changing the shared fixture.
pub(super) fn row(identifier: &str) -> Value {
    let mut row = base_row(identifier);
    row["team"] = json!({
        "key": "ENG",
        "states": { "nodes": [
            { "id": "state-1", "name": "In Progress", "type": "started" },
            { "id": "state-2", "name": "In Review", "type": "started" },
            { "id": "state-3", "name": "Done", "type": "completed" },
            { "id": "state-4", "name": "Canceled", "type": "canceled" },
        ] }
    });
    row
}

/// The issue id every write resolves first.
pub(super) fn ref_reply() -> Reply {
    Reply::json(&json!({
        "data": { "issue": {
            "id": "issue-21",
            "identifier": "ENG-21",
            "team": { "key": "ENG" },
        } }
    }))
}

/// The stored issue as the guard's own re-read sees it: the whole description and whether one label page holds
/// every label.
pub(super) fn stored_reply(description: &str, next_label_page: bool) -> Reply {
    Reply::json(&json!({
        "data": { "issue": {
            "description": description,
            "labels": { "pageInfo": { "hasNextPage": next_label_page } },
        } }
    }))
}

#[tokio::test]
async fn a_detail_offers_the_teams_workflow_states_and_a_closed_issue_names_the_one_it_is_in() {
    let server = Server::start(|_| {
        let mut one = row("ENG-5");
        one["state"] = json!({ "name": "Done", "type": "completed" });
        one["completedAt"] = json!("2026-11-06T00:00:00Z");
        detail_reply(one, vec![])
    })
    .await;
    let linear = reader(&server);
    assert!(linear.can_edit(), "Linear edits in this build");
    let detail = linear.get("ENG", "ENG-5").await.unwrap();
    let states = detail.states.expect("a Linear detail offers its states");
    assert_eq!(
        states
            .iter()
            .map(|state| state.name.as_str())
            .collect::<Vec<_>>(),
        ["In Progress", "In Review", "Done", "Canceled"],
        "the states are the team's own workflow states, not a fixed pair"
    );
    assert_eq!(states[0].category, IssueStateCategory::Open);
    assert_eq!(states[2].category, IssueStateCategory::Closed);
    assert_eq!(states[3].category, IssueStateCategory::Closed);
    assert_eq!(
        states[2].close_reason, None,
        "Linear keeps no close reason, so it offers none"
    );
    // A closed issue reports the closed state the detail offers, so a menu marks the row it is in.
    assert_eq!(detail.summary.state.name, states[2].name);
    assert_eq!(detail.summary.state.category, states[2].category);
}

#[tokio::test]
async fn an_edit_writes_only_the_fields_present_and_answers_the_issue_read_back() {
    let server = Server::start(|req| {
        let query = query_of(req);
        if query.contains("query OrbynIssueRef") {
            return Reply::json(&json!({
                "data": { "issue": {
                    "id": "issue-21",
                    "identifier": "ENG-21",
                    "team": { "key": "ENG" },
                } }
            }));
        }
        if query.contains("mutation OrbynIssueUpdate") {
            assert_eq!(req.header("authorization"), Some(TOKEN));
            assert_eq!(
                variables_of(req),
                json!({ "id": "issue-21", "input": {
                    "title": "Crash on start",
                    "description": "It breaks.",
                } }),
                "only the fields present travel, and the body is Linear's description"
            );
            return Reply::json(&json!({ "data": { "issueUpdate": { "success": true } } }));
        }
        let mut one = row("ENG-21");
        one["title"] = json!("Crash on start");
        one["description"] = json!("It breaks.");
        detail_reply(one, vec![])
    })
    .await;
    let detail = reader(&server)
        .update(
            "ENG",
            "ENG-21",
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
            .filter(|r| query_of(r).contains("mutation OrbynIssueUpdate"))
            .count(),
        1,
        "one write, nothing repeated"
    );
}

#[tokio::test]
async fn an_edit_writes_labels_by_id_and_one_assignee_as_the_whole_set() {
    let server = Server::start(|req| {
        let query = query_of(req);
        if query.contains("query OrbynIssueRef") {
            return Reply::json(&json!({
                "data": { "issue": {
                    "id": "issue-21",
                    "identifier": "ENG-21",
                    "team": { "key": "ENG" },
                } }
            }));
        }
        if query.contains("query OrbynLabels") {
            return Reply::json(&json!({
                "data": { "issueLabels": { "nodes": [
                    { "id": "label-1", "name": "bug", "team": { "key": "ENG" } },
                    { "id": "label-2", "name": "ui", "team": { "key": "ENG" } },
                ] } }
            }));
        }
        if query.contains("mutation OrbynIssueUpdate") {
            let input = variables_of(req).get("input").cloned().unwrap_or_default();
            // The page sends the full set, so a set with nothing in it clears both.
            let clearing = input.get("assigneeId").is_some_and(Value::is_null);
            let wanted = if clearing {
                json!({ "labelIds": [], "assigneeId": null })
            } else {
                json!({ "labelIds": ["label-1", "label-2"], "assigneeId": UUID })
            };
            assert_eq!(
                input, wanted,
                "labels travel by looked-up id, the person by user id"
            );
            return Reply::json(&json!({ "data": { "issueUpdate": { "success": true } } }));
        }
        detail_reply(row("ENG-21"), vec![])
    })
    .await;
    let linear = reader(&server);
    let labels = vec!["bug".to_owned(), "ui".to_owned()];
    let assignees = vec![UUID.to_owned()];
    linear
        .update(
            "ENG",
            "ENG-21",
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
    linear
        .update(
            "ENG",
            "ENG-21",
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

/// A description the read cut short reads as complete, so writing it back would drop what Linear holds past the
/// cut. A body at the cap is refused before a request, and one byte under it still travels.
#[tokio::test]
async fn a_description_at_the_read_cut_is_refused_instead_of_shortening_the_stored_one() {
    let server = Server::start(|req| {
        let query = query_of(req);
        if query.contains("query OrbynIssueRef") {
            return ref_reply();
        }
        if query.contains("query OrbynIssueStored") {
            return stored_reply("Body", false);
        }
        if query.contains("mutation OrbynIssueUpdate") {
            return Reply::json(&json!({ "data": { "issueUpdate": { "success": true } } }));
        }
        detail_reply(row("ENG-21"), vec![])
    })
    .await;
    let linear = reader(&server);
    let at_cut = "b".repeat(MAX_BODY_BYTES);
    let error = linear
        .update(
            "ENG",
            "ENG-21",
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
        "the length check is before any request: {:?}",
        server.seen()
    );
    let under = "b".repeat(MAX_BODY_BYTES - 8);
    linear
        .update(
            "ENG",
            "ENG-21",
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
        server
            .seen()
            .into_iter()
            .filter(|r| query_of(r).contains("mutation OrbynIssueUpdate"))
            .count(),
        1,
        "a body the read could not have cut still travels"
    );
}

/// A stored description longer than one read returns is only ever seen cut, so an edit made against that read,
/// anywhere in the visible text and not only at its end, would replace the whole description with the cut form
/// and drop what lies past the cut. The stored text is read before the write, so the guard covers a clipped
/// description edited below the cap instead of only one still at it.
#[tokio::test]
async fn a_clipped_description_edited_shorter_is_refused_before_the_write() {
    let stored = format!("{}UNSEEN", "d".repeat(MAX_BODY_BYTES + 32));
    let read_back = stored.clone();
    let server = Server::start(move |req| {
        let query = query_of(req);
        if query.contains("query OrbynIssueRef") {
            return ref_reply();
        }
        if query.contains("query OrbynIssueStored") {
            return stored_reply(&read_back, false);
        }
        if query.contains("mutation OrbynIssueUpdate") {
            return Reply::json(&json!({ "data": { "issueUpdate": { "success": true } } }));
        }
        let mut one = row("ENG-21");
        one["description"] = json!(stored.clone());
        detail_reply(one, vec![])
    })
    .await;
    let linear = reader(&server);
    // What the page holds is the read's cut form, so it never sees the suffix Linear stores.
    let read = linear.get("ENG", "ENG-21").await.unwrap();
    assert_eq!(read.body.len(), MAX_BODY_BYTES);
    assert!(
        !read.body.contains("UNSEEN"),
        "the read never sees the suffix"
    );
    // An edit anywhere in the visible text must still be refused, here one that makes the body shorter.
    let edited = format!("{} edited", &read.body[..read.body.len() - 64]);
    assert!(edited.len() + 4 < MAX_BODY_BYTES);
    let error = linear
        .update(
            "ENG",
            "ENG-21",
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
        !server
            .seen()
            .iter()
            .any(|req| query_of(req).contains("mutation OrbynIssueUpdate")),
        "nothing was written, so the suffix the read never saw survives"
    );
}

/// The read cuts a longer label name to 200 characters and the picker seeds itself from those names, so a name
/// at that length may be the cut form of the label Linear really holds.
#[tokio::test]
async fn a_label_at_the_read_cut_is_refused_instead_of_replacing_the_stored_one() {
    let shorter = "c".repeat(MAX_LABEL - 1);
    let looked_up = shorter.clone();
    let server = Server::start(move |req| {
        let query = query_of(req);
        if query.contains("query OrbynIssueRef") {
            return ref_reply();
        }
        if query.contains("query OrbynIssueStored") {
            return stored_reply("Body", false);
        }
        if query.contains("query OrbynLabels") {
            return Reply::json(&json!({
                "data": { "issueLabels": { "nodes": [
                    { "id": "label-1", "name": looked_up.clone(), "team": { "key": "ENG" } },
                ] } }
            }));
        }
        if query.contains("mutation OrbynIssueUpdate") {
            return Reply::json(&json!({ "data": { "issueUpdate": { "success": true } } }));
        }
        detail_reply(row("ENG-21"), vec![])
    })
    .await;
    let linear = reader(&server);
    let at_cut = vec!["c".repeat(MAX_LABEL)];
    let error = linear
        .update(
            "ENG",
            "ENG-21",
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
        "the length check is before any request: {:?}",
        server.seen()
    );
    let accepted = vec![shorter];
    linear
        .update(
            "ENG",
            "ENG-21",
            &IssueEdit {
                title: None,
                body: None,
                labels: Some(&accepted),
                assignees: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        server
            .seen()
            .into_iter()
            .filter(|r| query_of(r).contains("mutation OrbynIssueUpdate"))
            .count(),
        1,
        "a name the read could not have cut still travels"
    );
}

/// A stored issue with more labels than one read keeps them all; a replacement built from the read's first 100
/// would drop the rest, so it is refused before anything is written.
#[tokio::test]
async fn a_clipped_label_read_is_refused_instead_of_replacing_the_stored_set() {
    let server = Server::start(|req| {
        let query = query_of(req);
        if query.contains("query OrbynIssueRef") {
            return ref_reply();
        }
        if query.contains("query OrbynIssueStored") {
            return stored_reply("Body", true);
        }
        if query.contains("mutation OrbynIssueUpdate") {
            return Reply::json(&json!({ "data": { "issueUpdate": { "success": true } } }));
        }
        detail_reply(row("ENG-21"), vec![])
    })
    .await;
    let linear = reader(&server);
    let sent = vec!["bug".to_owned()];
    let error = linear
        .update(
            "ENG",
            "ENG-21",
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
        matches!(&error, CoreError::Invalid(message) if message.contains("labels than one read")),
        "a set the read cut is refused: {error:?}"
    );
    assert!(
        !server
            .seen()
            .iter()
            .any(|req| query_of(req).contains("mutation OrbynIssueUpdate")),
        "nothing was written, so the labels the read never saw survive"
    );
    assert!(
        !server
            .seen()
            .iter()
            .any(|req| query_of(req).contains("query OrbynLabels")),
        "the stored set is refused before any label is looked up"
    );
}
