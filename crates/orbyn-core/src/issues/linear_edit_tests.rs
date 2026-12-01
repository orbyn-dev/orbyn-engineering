//! The Linear editor against the same local fake server as the reader tests: edits, state moves and the candidate
//! reads they use, over the shared fixture plus the team and workflow states a detail read offers.

use super::tests::{
    TOKEN, UUID, detail_reply, graphql_error, query_of, reader, row as base_row, variables_of,
};
use super::*;
use crate::issues::fake_http::{Reply, Server};
use crate::issues::{IssueEdit, NewIssue};
use orbyn_contracts::IssueCloseReason;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// The old listing fixture plus the team and workflow states a detail read offers, so an edit's answer carries the
/// states a read does without changing the shared fixture.
fn row(identifier: &str) -> Value {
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
fn ref_reply() -> Reply {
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
fn stored_reply(description: &str, next_label_page: bool) -> Reply {
    Reply::json(&json!({
        "data": { "issue": {
            "description": description,
            "labels": { "pageInfo": { "hasNextPage": next_label_page } },
        } }
    }))
}

mod writes {
    //! Linear's issue edits against the same local fake server: the fixed GraphQL documents and the variable values
    //! they send, the issue an edit answers, state moves and the candidates a write picks from.

    use super::*;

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

    #[tokio::test]
    async fn a_state_write_moves_between_workflow_states_and_answers_the_issue_read_back() {
        let state = Arc::new(Mutex::new(false));
        let server = Server::start(move |req| {
            let query = query_of(req);
            if query.contains("query OrbynTeamStates") {
                return Reply::json(&json!({
                    "data": { "teams": { "nodes": [{ "states": { "nodes": [
                        { "id": "state-1", "name": "In Progress", "type": "started" },
                        { "id": "state-3", "name": "Done", "type": "completed" },
                    ] } }] } }
                }));
            }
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
                let id = variables_of(req)
                    .pointer("/input/stateId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                assert!(
                    matches!(id.as_str(), "state-1" | "state-3"),
                    "Linear takes a workflow state id, got {id}"
                );
                *state.lock().unwrap_or_else(|error| error.into_inner()) = id == "state-3";
                return Reply::json(&json!({ "data": { "issueUpdate": { "success": true } } }));
            }
            let mut one = row("ENG-21");
            if *state.lock().unwrap_or_else(|error| error.into_inner()) {
                one["state"] = json!({ "name": "Done", "type": "completed" });
                one["completedAt"] = json!("2026-11-06T00:00:00Z");
            } else {
                one["state"] = json!({ "name": "In Progress", "type": "started" });
            }
            detail_reply(one, vec![])
        })
        .await;
        let linear = reader(&server);
        let shut = linear
            .set_state("ENG", "ENG-21", "Done", Some(IssueCloseReason::Completed))
            .await
            .unwrap();
        assert_eq!(shut.summary.state.name, "Done");
        assert_eq!(shut.summary.state.category, IssueStateCategory::Closed);
        assert_eq!(
            shut.summary.state.close_reason, None,
            "Linear stores no close reason apart from the state type"
        );
        let open = linear
            .set_state("ENG", "ENG-21", "In Progress", None)
            .await
            .unwrap();
        assert_eq!(open.summary.state.name, "In Progress");
        assert_eq!(open.summary.state.category, IssueStateCategory::Open);
    }

    #[tokio::test]
    async fn a_state_name_linear_does_not_offer_is_refused_before_the_mutation() {
        let server = Server::start(|req| {
            assert!(
                query_of(req).contains("query OrbynTeamStates"),
                "the only call is the team's state list"
            );
            Reply::json(&json!({
                "data": { "teams": { "nodes": [{ "states": { "nodes": [
                    { "id": "state-1", "name": "In Progress", "type": "started" },
                ] } }] } }
            }))
        })
        .await;
        let error = reader(&server)
            .set_state(
                "ENG",
                "ENG-21",
                "Closed as not planned",
                Some(IssueCloseReason::NotPlanned),
            )
            .await
            .map(|_| ())
            .unwrap_err();
        assert_eq!((error.status(), error.code()), (400, "invalid_input"));
        assert!(
            !server
                .seen()
                .iter()
                .any(|req| query_of(req).contains("mutation OrbynIssueUpdate")),
            "a state Linear does not offer writes nothing"
        );
    }

    #[tokio::test]
    async fn candidates_are_the_teams_labels_and_members_with_the_ids_a_write_takes() {
        let server = Server::start(|req| {
            let query = query_of(req);
            if query.contains("query OrbynTeamLabels") {
                assert!(query.contains("labels(first:100"), "{query}");
                assert_eq!(variables_of(req)["after"], Value::Null);
                return Reply::json(&json!({
                    "data": { "teams": { "nodes": [{ "labels": {
                        "nodes": [
                            { "id": "label-1", "name": "bug", "color": "#d9534f" },
                            { "id": "label-2", "name": "ui", "color": "#5bc0de" },
                        ],
                        "pageInfo": { "hasNextPage": false, "endCursor": null },
                    } }] } }
                }));
            }
            if query.contains("query OrbynTeamMembers") {
                assert!(query.contains("members(first:100"), "{query}");
                return Reply::json(&json!({
                    "data": { "teams": { "nodes": [{ "members": {
                        "nodes": [
                            { "id": UUID, "name": "Bo D", "displayName": "bo" },
                            { "id": "fedcba98-7654-3210-fedc-ba9876543210", "displayName": "cy" },
                            { "id": "not-a-user-id", "displayName": "dee" },
                        ],
                        "pageInfo": { "hasNextPage": false, "endCursor": null },
                    } }] } }
                }));
            }
            panic!("a candidates read asked for {query}");
        })
        .await;
        let candidates = reader(&server).candidates("ENG").await.unwrap();
        assert_eq!(
            candidates
                .labels
                .iter()
                .map(|label| label.name.as_str())
                .collect::<Vec<_>>(),
            ["bug", "ui"]
        );
        assert_eq!(candidates.labels[0].color.as_deref(), Some("#d9534f"));
        assert_eq!(
            candidates.assignees.len(),
            2,
            "a member without a user id is not offered"
        );
        assert_eq!(candidates.assignees[0].login, "bo");
        assert_eq!(candidates.assignees[0].name.as_deref(), Some("Bo D"));
        assert_eq!(
            candidates.assignees[0].id, UUID,
            "a write takes the user id, not the display name"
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
            let query = query_of(req);
            let labels = query.contains("query OrbynTeamLabels");
            let members = query.contains("query OrbynTeamMembers");
            assert!(labels || members, "a candidates read asked for {query}");
            let second = variables_of(req)["after"].as_str().is_some();
            let rows: Vec<Value> = (0..100u32)
                .map(|n| {
                    if labels {
                        json!({
                            "id": format!("label-{second}-{n}"),
                            "name": format!("label-{second}-{n}"),
                            "color": "#fff",
                        })
                    } else {
                        json!({
                            "id": format!(
                                "00000000-0000-0000-0000-{:012x}",
                                n + (if second { 200 } else { 0 })
                            ),
                            "displayName": format!("user-{second}-{n}"),
                        })
                    }
                })
                .collect();
            let connection = json!({
                "nodes": rows,
                "pageInfo": { "hasNextPage": true, "endCursor": "next-page" },
            });
            if labels {
                Reply::json(&json!({
                    "data": { "teams": { "nodes": [{ "labels": connection }] } }
                }))
            } else {
                Reply::json(&json!({
                    "data": { "teams": { "nodes": [{ "members": connection }] } }
                }))
            }
        })
        .await;
        let candidates = reader(&server).candidates("ENG").await.unwrap();
        assert_eq!(candidates.labels.len(), 200);
        assert_eq!(candidates.assignees.len(), 200);
        assert!(
            candidates.truncated,
            "a second full page with another cursor behind it is truncated"
        );
        assert_eq!(
            server
                .seen()
                .iter()
                .filter(|r| query_of(r).contains("query OrbynTeamLabels"))
                .count(),
            2,
            "two label pages, then the 200 cap"
        );
        assert_eq!(
            server
                .seen()
                .iter()
                .filter(|r| query_of(r).contains("query OrbynTeamMembers"))
                .count(),
            2,
            "two member pages, then the 200 cap"
        );
    }

    #[tokio::test]
    async fn an_edit_refuses_a_second_assignee_and_an_assignee_that_is_not_a_user_id() {
        let server = Server::start(|_| Reply::json(&json!({}))).await;
        let linear = reader(&server);
        let two = vec!["user-1".to_owned(), "user-2".to_owned()];
        let not_a_user = vec!["bo".to_owned()];
        for (what, edit) in [
            (
                "a second assignee",
                IssueEdit {
                    title: None,
                    body: None,
                    labels: None,
                    assignees: Some(&two),
                },
            ),
            (
                "an assignee that is not a user id",
                IssueEdit {
                    title: None,
                    body: None,
                    labels: None,
                    assignees: Some(&not_a_user),
                },
            ),
        ] {
            let error = linear
                .update("ENG", "ENG-21", &edit)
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

    #[tokio::test]
    async fn a_scope_or_key_that_is_not_plain_is_refused_before_an_edit_or_candidates_read() {
        let server = Server::start(|_| Reply::json(&json!({}))).await;
        let linear = reader(&server);
        let edit = IssueEdit {
            title: Some("T"),
            body: None,
            labels: None,
            assignees: None,
        };
        for (what, refused) in [
            (
                "a scope that is not a team key",
                linear.update("eng", "ENG-21", &edit).await.map(|_| ()),
            ),
            (
                "a key that is not an identifier or id",
                linear.update("ENG", "bad", &edit).await.map(|_| ()),
            ),
            (
                "a candidates scope that is not a team key",
                linear.candidates("eng").await.map(|_| ()),
            ),
            (
                "a state key that is not an identifier or id",
                linear
                    .set_state("ENG", "bad", "Done", None)
                    .await
                    .map(|_| ()),
            ),
        ] {
            let error = refused.unwrap_err();
            assert!(matches!(error, CoreError::Invalid(_)), "{what}: {error:?}");
        }
        assert!(
            server.seen().is_empty(),
            "a refused scope or key sends nothing: {:?}",
            server.seen()
        );
    }

    #[tokio::test]
    async fn a_refused_edit_keeps_the_contract_error_and_never_its_raw_body() {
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
            assert!(
                query.contains("mutation OrbynIssueUpdate"),
                "the refused call is the update mutation: {query}"
            );
            Reply::status(403)
        })
        .await;
        let error = reader(&server)
            .update(
                "ENG",
                "ENG-21",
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
    async fn a_graphql_error_is_the_fixed_sentence_and_never_the_trackers_message() {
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
            assert!(query.contains("mutation OrbynIssueUpdate"), "{query}");
            graphql_error("FORBIDDEN")
        })
        .await;
        let error = reader(&server)
            .update(
                "ENG",
                "ENG-21",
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
            other => panic!("a FORBIDDEN GraphQL error is forbidden, got {other:?}"),
        }
    }

    /// A create's answer offers the states a detail read does, so the new issue can be moved without a second read.
    #[tokio::test]
    async fn a_create_answers_the_states_a_detail_read_has() {
        let server = Server::start(|req| {
            let query = query_of(req);
            if query.contains("query OrbynTeamId") {
                return Reply::json(&json!({
                    "data": { "teams": { "nodes": [{ "id": "team-1", "key": "ENG" }] } }
                }));
            }
            assert!(
                query.contains("mutation OrbynIssueCreate"),
                "only the create mutation follows the team read: {query}"
            );
            Reply::json(&json!({
                "data": { "issueCreate": { "success": true, "issue": row("ENG-7") } }
            }))
        })
        .await;
        let detail = reader(&server)
            .create(
                "ENG",
                &NewIssue {
                    title: "T",
                    body: "",
                    labels: &[],
                    assignees: &[],
                },
            )
            .await
            .unwrap();
        assert!(
            detail.states.is_some(),
            "a new issue's answer offers the states a detail read does"
        );
    }

    /// The edit work's fixed GraphQL documents are balanced and have no empty selection, so real Linear parses them
    /// (the fake does not).
    #[test]
    fn every_edit_fixed_graphql_document_is_well_formed() {
        for (name, document) in [
            ("team states", TEAM_STATES_QUERY),
            ("team labels", TEAM_LABELS_QUERY),
            ("team members", TEAM_MEMBERS_QUERY),
            ("issue stored", ISSUE_STORED_QUERY),
            ("issue update", ISSUE_UPDATE_MUTATION),
        ] {
            let mut depth = 0i32;
            for character in document.chars() {
                match character {
                    '{' | '(' => depth += 1,
                    '}' | ')' => depth -= 1,
                    _ => {}
                }
                assert!(depth >= 0, "{name}: a closing bracket with no opener");
            }
            assert_eq!(depth, 0, "{name}: unbalanced brackets");
            assert!(
                !document.replace(' ', "").contains("{}"),
                "{name}: an empty selection set"
            );
        }
    }
}
