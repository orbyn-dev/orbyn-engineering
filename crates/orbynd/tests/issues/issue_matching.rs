//! Real HTTP service tests for issue matching (`GET /api/issues/matches`,
//! `POST /api/issues/matches/dismiss`, `POST /api/issues/matches/undismiss`).

use super::stand_in::{Reply, StandIn, gitlab_issue_json};
use crate::support;

use serde_json::{Value, json};
use support::{Options, Service, TempDir};

fn gitlab_stand_in() -> impl std::future::Future<Output = StandIn> {
    StandIn::start(|req| {
        let path = req.path();
        if path == "/api/v4/projects/grp%2Fproj/issues" {
            let mut i1 = gitlab_issue_json(10, "2026-12-01T00:00:00Z", "2026-12-10T00:00:00Z");
            i1["title"] = json!("Workspace save blocked on startup");
            i1["description"] = json!(
                "Repro `/api/projects/{id}/trust` on macOS 2.4.1 fails with `409 repo_untrusted` in `crates/orbyn-core/src/issues/read.rs`."
            );
            let mut i2 = gitlab_issue_json(8, "2026-12-01T00:00:00Z", "2026-12-09T00:00:00Z");
            i2["title"] = json!("Save action refuses workspace trust");
            i2["description"] = json!(
                "Same `409 repo_untrusted` via `/api/projects/{id}/trust` on macOS 2.4.1 (`crates/orbyn-core/src/issues/read.rs`)."
            );
            return Reply::json(&json!([i1, i2]));
        }
        if path == "/api/v4/projects/grp%2Fproj/issues/10" {
            let mut i1 = gitlab_issue_json(10, "2026-12-01T00:00:00Z", "2026-12-10T00:00:00Z");
            i1["title"] = json!("Workspace save blocked on startup");
            i1["description"] = json!(
                "Repro `/api/projects/{id}/trust` on macOS 2.4.1 fails with `409 repo_untrusted` in `crates/orbyn-core/src/issues/read.rs`."
            );
            return Reply::json(&i1);
        }
        if path == "/api/v4/projects/grp%2Fproj/issues/8" {
            let mut i2 = gitlab_issue_json(8, "2026-12-01T00:00:00Z", "2026-12-09T00:00:00Z");
            i2["title"] = json!("Save action refuses workspace trust");
            i2["description"] = json!(
                "Same `409 repo_untrusted` via `/api/projects/{id}/trust` on macOS 2.4.1 (`crates/orbyn-core/src/issues/read.rs`)."
            );
            return Reply::json(&i2);
        }
        if path.ends_with("/notes") || path.ends_with("/resource_state_events") {
            return Reply::json(&json!([]));
        }
        Reply::Response {
            status: 404,
            body: br#"{"message":"404 Not found"}"#.to_vec(),
        }
    })
}

fn env_options(
    origin: Option<&str>,
    issues: bool,
    matching: bool,
    disable_person: bool,
) -> Options {
    let mut env = vec![
        ("ORBYN_ISSUES".into(), if issues { "1" } else { "0" }.into()),
        (
            "ORBYN_ISSUE_MATCHING".into(),
            if matching { "1" } else { "0" }.into(),
        ),
        ("ORBYN_E2E_MEMORY_CREDENTIALS".into(), "1".into()),
    ];
    if let Some(origin) = origin {
        env.push(("ORBYN_E2E_TRACKER_ORIGIN_GITLAB".into(), origin.into()));
    }
    if !disable_person {
        env.push(("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()));
    }
    Options {
        args: Vec::new(),
        env,
    }
}

#[tokio::test]
async fn matches_and_local_dismiss_round_trip_with_zero_tracker_writes() {
    let dir = TempDir::new();
    let stand_in = gitlab_stand_in().await;
    let service = Service::start(
        &dir.path().join("data"),
        env_options(Some(&stand_in.origin), true, true, true),
    );
    let (status, _) = service
        .send(
            "/api/issues/trackers/gitlab/connect",
            json!({
                "host": "https://gitlab.example.test",
                "scope": "grp/proj",
                "token": "glpat-secret-test",
            }),
        )
        .await;
    assert_eq!(status, 200);

    let result = service
        .json("/api/issues/matches?tracker=gitlab&scope=grp%2Fproj&key=10")
        .await;
    assert_eq!(result["source"]["key"], "10");
    assert_eq!(result["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(result["candidates"][0]["issue"]["key"], "8");
    assert_eq!(result["candidates"][0]["confidence"], "high");

    let payload = json!({
        "source": { "tracker": "gitlab", "scope": "grp/proj", "key": "10" },
        "candidate": { "tracker": "gitlab", "scope": "grp/proj", "key": "8" }
    });
    let (status, _) = service
        .send("/api/issues/matches/dismiss", payload.clone())
        .await;
    assert_eq!(status, 204);

    let after_dismiss = service
        .json("/api/issues/matches?tracker=gitlab&scope=grp%2Fproj&key=10")
        .await;
    assert!(after_dismiss["candidates"].as_array().unwrap().is_empty());
    assert_eq!(after_dismiss["dismissed_count"], 1);

    let (status, _) = service.send("/api/issues/matches/undismiss", payload).await;
    assert_eq!(status, 204);

    let after_undismiss = service
        .json("/api/issues/matches?tracker=gitlab&scope=grp%2Fproj&key=10")
        .await;
    assert_eq!(after_undismiss["candidates"].as_array().unwrap().len(), 1);

    // Every match, including one with all candidates dismissed, freshly
    // revalidates the source after candidate reads.
    let source_reads = stand_in
        .seen()
        .into_iter()
        .filter(|r| r.path() == "/api/v4/projects/grp%2Fproj/issues/10")
        .count();
    assert_eq!(source_reads, 6);
    let (status, _) = service
        .send(
            "/api/issues/matches/dismiss",
            json!({
                "source": { "tracker": "gitlab", "scope": "grp/proj", "key": "10" },
                "candidate": { "tracker": "gitlab", "scope": "another/proj", "key": "8" }
            }),
        )
        .await;
    assert_eq!(status, 400);

    // Zero POST/PUT/PATCH/DELETE calls hit the tracker stand-in.
    let tracker_writes: Vec<_> = stand_in
        .seen()
        .into_iter()
        .filter(|r| r.method != "GET")
        .collect();
    assert!(tracker_writes.is_empty(), "tracker received writes!");

    service.stop().await;
}

#[tokio::test]
async fn flag_off_returns_404_while_normal_issue_reads_keep_working() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("data"),
        env_options(None, true, false, true),
    );
    let get_resp = service
        .client
        .get(format!(
            "{}/api/issues/matches?tracker=gitlab&scope=grp%2Fproj&key=10",
            service.url
        ))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(get_resp.status(), 404);
    let body: Value = get_resp.json().await.unwrap();
    assert_eq!(body["code"], "not_found");
    assert_eq!(body["message"], "issue_matching not found");

    let (status, dismiss_body) = service
        .send(
            "/api/issues/matches/dismiss",
            json!({
                "source": { "tracker": "gitlab", "scope": "grp/proj", "key": "10" },
                "candidate": { "tracker": "gitlab", "scope": "grp/proj", "key": "8" }
            }),
        )
        .await;
    assert_eq!(status, 404);
    assert_eq!(dismiss_body["code"], "not_found");

    // Normal issue routes remain active.
    let trackers_resp = service
        .client
        .get(format!("{}/api/issues/trackers", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(trackers_resp.status(), 200);

    service.stop().await;
}

#[tokio::test]
async fn dismiss_and_undismiss_enforce_person_key() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("data"),
        env_options(None, true, true, false),
    );
    assert!(service.person_key.is_none());
    for path in [
        "/api/issues/matches/dismiss",
        "/api/issues/matches/undismiss",
    ] {
        let (status, answer) = service
            .send(
                path,
                json!({
                    "source": { "tracker": "gitlab", "scope": "grp/proj", "key": "10" },
                    "candidate": { "tracker": "gitlab", "scope": "grp/proj", "key": "8" }
                }),
            )
            .await;
        assert_eq!(status, 403, "{path}: {answer}");
        assert_eq!(answer["code"], "desktop_required", "{path}: {answer}");
    }
    service.stop().await;
}
