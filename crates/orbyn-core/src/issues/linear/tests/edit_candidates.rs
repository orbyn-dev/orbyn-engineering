use super::edit::row;
use super::*;
use crate::issues::fake_http::{Reply, Server};
use crate::issues::linear::edit::{TEAM_LABELS_QUERY, TEAM_MEMBERS_QUERY, TEAM_STATES_QUERY};
use crate::issues::{IssueEdit, NewIssue};
use orbyn_contracts::IssueCloseReason;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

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
