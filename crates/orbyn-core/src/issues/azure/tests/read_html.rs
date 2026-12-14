use super::*;
use crate::issues::fake_http::{Reply, Server};
use serde_json::json;
use std::time::Duration;

#[tokio::test]
async fn a_cloud_host_keeps_the_organization_and_a_visualstudio_host_does_not() {
    for (host_org, legacy, prefix) in [
        (None, false, "/org/proj"),
        (Some("org"), false, "/org/proj"),
        (Some("org"), true, "/proj"),
    ] {
        let server = Server::start(|req| {
            let base = base_of(req);
            if req.path().ends_with("/wiql") {
                return wiql_ids(&[1]);
            }
            let mut one = item(&base, 1, "New");
            one.as_object_mut().unwrap().remove("_links");
            work_items(vec![one])
        })
        .await;
        let azure = Azure::for_test_host(
            &server.base,
            host_org,
            legacy,
            TOKEN,
            Duration::from_secs(5),
        );
        let page = azure
            .list("org/proj", &IssueQuery::default())
            .await
            .unwrap();
        assert_eq!(
            page.issues[0].url,
            format!("{}{prefix}/_workitems/edit/1", server.base),
            "host_org={host_org:?} legacy={legacy}"
        );
        for seen in server.seen() {
            assert!(
                seen.path().starts_with(&format!("{prefix}/_apis/")),
                "host_org={host_org:?} legacy={legacy}: {}",
                seen.path()
            );
        }
        if host_org.is_some() {
            let before = server.seen().len();
            let outside = azure
                .list("other/proj", &IssueQuery::default())
                .await
                .map(|_| ());
            assert!(
                matches!(outside, Err(CoreError::Invalid(_))),
                "host_org={host_org:?}: {outside:?}"
            );
            assert_eq!(server.seen().len(), before, "nothing was sent");
        }
    }
}

#[tokio::test]
async fn a_listing_asks_only_for_the_fields_it_maps() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/wiql") {
            return wiql_ids(&[1]);
        }
        let fields = req.param("fields").unwrap_or_default();
        let mut one = item(&base, 1, "New");
        one["fields"]["System.Description"] = json!("d".repeat(MAX_RESPONSE + 1));
        if !fields.is_empty() {
            let wanted: Vec<&str> = fields.split(',').collect();
            one["fields"]
                .as_object_mut()
                .unwrap()
                .retain(|key, _| wanted.contains(&key.as_str()));
        }
        work_items(vec![one])
    })
    .await;
    let page = reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(
        page.issues.len(),
        1,
        "a >2 MiB description is never read for a listing"
    );
    let listed = work_items_request(&server);
    assert_eq!(listed.param("fields").as_deref(), Some(LIST_FIELDS));
    assert_eq!(
        listed.param("fields").unwrap().split(',').count(),
        9,
        "only the nine fields a summary maps"
    );
}

#[tokio::test]
async fn a_missing_comments_endpoint_is_an_empty_comment_list() {
    let server = Server::start(|req| {
        if req.path().ends_with("/comments") {
            return Reply::status(404);
        }
        Reply::json(&item(&base_of(req), 1, "New"))
    })
    .await;
    let detail = reader(&server).get("org/proj", "1").await.unwrap();
    assert!(detail.comments.is_empty(), "an absent preview endpoint");
    assert_eq!(detail.summary.comment_count, 0);
    assert_eq!(detail.body, "Body");
}

#[tokio::test]
async fn the_comments_request_asks_for_oldest_first() {
    let server = Server::start(|req| {
        if req.path().ends_with("/comments") {
            return Reply::json(&json!({
                "count": 2,
                "comments": [
                    { "id": 2, "text": "newer", "createdBy": { "uniqueName": "b" },
                      "createdDate": "2026-11-04T00:00:00Z" },
                    { "id": 1, "text": "older", "createdBy": { "uniqueName": "a" },
                      "createdDate": "2026-11-03T00:00:00Z" }
                ]
            }));
        }
        Reply::json(&item(&base_of(req), 1, "New"))
    })
    .await;
    let detail = reader(&server).get("org/proj", "1").await.unwrap();
    let comments = server
        .seen()
        .into_iter()
        .find(|r| r.path().ends_with("/comments"))
        .expect("the comments read");
    assert_eq!(comments.param("$top").as_deref(), Some("50"));
    assert_eq!(comments.param("order").as_deref(), Some("asc"));
    assert_eq!(
        detail
            .comments
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        ["2", "1"],
        "the reader keeps the answer's order; order=asc asks for oldest first"
    );
}

#[test]
fn a_huge_html_body_is_stripped_in_bounded_time() {
    let started = std::time::Instant::now();
    let amps = "&".repeat(1024 * 1024);
    assert_eq!(html_to_text(&amps), amps);
    let scripts = "<script></script>".repeat(1024 * 1024 / 17 + 1);
    assert!(html_to_text(&scripts).is_empty());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_less_than_that_does_not_start_a_tag_is_text() {
    assert_eq!(
        html_to_text("1 < 2 and 3 > 0 and <3 and <b>bold</b>"),
        "1 < 2 and 3 > 0 and <3 and bold"
    );
    assert_eq!(html_to_text("a <= b < c"), "a <= b < c");
}

#[tokio::test]
async fn an_identity_falls_back_to_display_name_and_strips_an_address() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/wiql") {
            return wiql_ids(&[1, 2, 3, 4]);
        }
        let items = req
            .param("ids")
            .unwrap_or_default()
            .split(',')
            .map(|id| {
                let id: u64 = id.parse().unwrap();
                let mut one = item(&base, id, "New");
                match id {
                    1 => {
                        one["fields"]["System.CreatedBy"] =
                            json!({ "uniqueName": "", "displayName": "Ann Display" })
                    }
                    2 => one["fields"]["System.CreatedBy"] = json!("Cy <cy@example.test>"),
                    3 => {
                        one["fields"]["System.AssignedTo"] =
                            json!({ "uniqueName": "", "displayName": "Dee" })
                    }
                    _ => one["fields"]["System.CreatedBy"] = json!("Plain Name"),
                }
                one
            })
            .collect();
        work_items(items)
    })
    .await;
    let page = reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(
        page.issues[0].author.as_ref().unwrap().login,
        "Ann Display",
        "an empty uniqueName falls back to displayName"
    );
    assert_eq!(
        page.issues[1].author.as_ref().unwrap().login,
        "cy@example.test",
        "Name <email> keeps only the address"
    );
    assert_eq!(
        page.issues[2].assignees[0].login, "Dee",
        "the assignee falls back too"
    );
    assert_eq!(
        page.issues[3].author.as_ref().unwrap().login,
        "Plain Name",
        "a plain string without an address stays as it is"
    );
}

#[tokio::test]
async fn a_state_name_is_trimmed_before_it_is_compared() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/wiql") {
            return wiql_ids(&[1, 2]);
        }
        let states = [" Closed ", " Active "];
        let items = req
            .param("ids")
            .unwrap_or_default()
            .split(',')
            .map(|id| {
                let id: u64 = id.parse().unwrap();
                item(&base, id, states[(id - 1) as usize])
            })
            .collect();
        work_items(items)
    })
    .await;
    let page = reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(page.issues[0].state.category, IssueStateCategory::Closed);
    assert_eq!(page.issues[0].state.name, "Closed");
    assert_eq!(page.issues[1].state.category, IssueStateCategory::Open);
    assert_eq!(page.issues[1].state.name, "Active");
}

#[tokio::test]
async fn wiql_values_cannot_leave_the_literal() {
    let server = Server::start(|req| {
        if req.path().ends_with("/wiql") {
            wiql_ids(&[])
        } else {
            work_items(vec![])
        }
    })
    .await;
    let azure = reader(&server);
    for value in [
        r"a\b",
        "[System.Tags] = 'x'",
        "@Me @CurrentIteration",
        "naïve ☃",
    ] {
        azure
            .list(
                "org/proj",
                &IssueQuery {
                    text: value.into(),
                    ..IssueQuery::default()
                },
            )
            .await
            .unwrap();
        let query = wiql_query(&server);
        let literal = format!("'{}'", value.replace('\'', "''"));
        assert_eq!(
            query.matches("[System.Title] CONTAINS").count(),
            1,
            "{value:?}: {query}"
        );
        assert!(
            query.contains(&format!("[System.Title] CONTAINS {literal}")),
            "{value:?}: {query}"
        );
        assert!(
            query.ends_with(&format!("{literal}{ORDER}")),
            "{value:?}: {query}"
        );
    }
}

#[tokio::test]
async fn the_templates_read_answers_none_without_a_request() {
    let server = Server::start(|_| Reply::json(&json!({}))).await;
    assert!(
        reader(&server)
            .templates("org/proj")
            .await
            .unwrap()
            .is_empty()
    );
    assert!(server.seen().is_empty());
}
