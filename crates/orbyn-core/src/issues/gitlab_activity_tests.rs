//! The GitLab issue activity: the close and reopen events of `resource_state_events`, read beside the detail against
//! a local fake server (docs/issues.md).

use super::*;
use crate::issues::fake_http::{Reply, Server};
use serde_json::json;
use std::time::Duration;

fn reader(server: &Server) -> GitLab {
    GitLab::for_test(
        &server.base,
        "glpat-SECRET-token-123",
        Duration::from_secs(5),
    )
}

fn event(state: &str, at: &str, user: Option<&str>) -> Value {
    json!({
        "id": 1, "resource_type": "Issue", "state": state, "created_at": at,
        "user": user.map(|login| json!({ "username": login })),
    })
}

fn issue(base: &str) -> Value {
    json!({
        "iid": 5, "id": 9005, "title": "Issue 5", "state": "closed",
        "web_url": format!("{base}/grp/proj/-/issues/5"),
        "author": { "username": "ann" }, "created_at": "2026-11-01T00:00:00Z",
        "updated_at": "2026-11-02T00:00:00Z", "closed_at": "2026-11-02T00:00:00Z", "assignees": [],
        "labels": [], "user_notes_count": 0, "description": "Body"
    })
}

async fn answering(events: Reply) -> Server {
    let events = std::sync::Mutex::new(Some(events));
    let events = std::sync::Arc::new(events);
    Server::start(move |req| {
        let base = format!("http://{}", req.header("host").unwrap_or_default());
        let path = req.path();
        if path.ends_with("/resource_state_events") {
            // A fresh reply per request: the mutex only hands the first one out and then repeats an empty list.
            return events
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
                .unwrap_or_else(|| Reply::json(&json!([])));
        }
        if path.ends_with("/notes") {
            return Reply::json(&json!([]));
        }
        Reply::json(&issue(&base))
    })
    .await
}

#[tokio::test]
async fn a_close_and_a_reopen_are_the_activity_oldest_first() {
    // GitLab is asked newest first, so the answer is newest first and the detail puts it oldest first.
    let server = answering(Reply::json(&json!([
        event("closed", "2026-11-04T00:00:00Z", Some("bo")),
        event("merged", "2026-11-03T12:00:00Z", Some("bo")),
        event("reopened", "2026-11-03T00:00:00Z", None),
        event("closed", "2026-11-02T00:00:00Z", Some("ann")),
    ])))
    .await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    let kinds: Vec<_> = detail
        .activity
        .iter()
        .map(|one| {
            (
                one.kind,
                one.at.as_str(),
                one.actor.as_ref().map(|a| a.login.as_str()),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            (
                IssueActivityKind::Closed,
                "2026-11-02T00:00:00Z",
                Some("ann")
            ),
            (IssueActivityKind::Reopened, "2026-11-03T00:00:00Z", None),
            (
                IssueActivityKind::Closed,
                "2026-11-04T00:00:00Z",
                Some("bo")
            ),
        ]
    );
    // GitLab keeps no reason for a close, so none is invented.
    assert!(detail.activity.iter().all(|one| one.close_reason.is_none()));
}

#[tokio::test]
async fn the_timeline_is_asked_for_the_newest_fifty_and_nothing_else_is_shown() {
    let mut other = event("closed", "2026-11-02T00:00:00Z", Some("ann"));
    other["resource_type"] = json!("MergeRequest");
    let server = answering(Reply::json(&json!([
        event("closed", "", Some("ann")),
        other
    ])))
    .await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    // An event nothing dates and an event of another resource are not shown.
    assert!(detail.activity.is_empty());
    let asked = server
        .seen()
        .into_iter()
        .find(|req| req.path().ends_with("/resource_state_events"))
        .expect("the timeline was read");
    assert_eq!(asked.param("per_page").as_deref(), Some("50"));
    assert_eq!(asked.param("sort").as_deref(), Some("desc"));
}

#[tokio::test]
async fn a_timeline_gitlab_will_not_answer_leaves_the_issue_shown_with_no_event() {
    for reply in [
        Reply::raw(403, b"{}".to_vec()),
        Reply::raw(200, b"not json".to_vec()),
        Reply::json(&json!({ "message": "an object, not a list" })),
    ] {
        let server = answering(reply).await;
        let detail = reader(&server).get("grp/proj", "5").await.unwrap();
        assert_eq!(detail.summary.key, "5");
        assert!(detail.activity.is_empty());
    }
}
