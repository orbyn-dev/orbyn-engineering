//! Counterexamples route hardening: the calibration fixture stays selectable through the Person
//! scenario route for demos and tests, but starting a four-version comparison on it is refused
//! through the HTTP route before any runner is consulted.
use serde_json::{Value, json};
use support::{Options, Service, TempDir};

use crate::support;

#[tokio::test]
async fn calibration_fixture_comparison_is_refused_through_the_http_route() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned())],
            ..Options::default()
        },
    );
    let folder = dir.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let project = service.project(&folder, true).await;
    let (status, scenario) = service
        .send(
            &format!("/api/crew/projects/{project}/counterexamples/scenarios"),
            json!({
                "title": "Calibration: broken Reviews page",
                "spec": {
                    "fixture": "reviewsSwitchIdentityFixture",
                    "items": [
                        { "key": "old", "label": "#41", "title": "First review" },
                        { "key": "new", "label": "#42", "title": "Second review" }
                    ],
                    "rule": "identity",
                    "steps": [
                        { "kind": "open" },
                        { "kind": "select", "item": "old" },
                        { "kind": "select", "item": "new" }
                    ],
                    "cache": "cold"
                }
            }),
        )
        .await;
    assert!((200..300).contains(&status), "{status}: {scenario}");
    let scenario_id = scenario["id"].as_str().expect("a scenario id");
    let digest = scenario["digest"].as_str().expect("a scenario digest");
    let (status, reply) = service
        .send(
            &format!("/api/crew/projects/{project}/counterexamples/comparisons"),
            json!({
                "scenarioId": scenario_id,
                "digest": digest,
                "candidates": [
                    {
                        "id": "candidate-a",
                        "label": "Blank while loading",
                        "paths": ["web/src/a.ts"],
                        "behaviors": ["reviews.identity"],
                        "revision": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                    },
                    {
                        "id": "candidate-b",
                        "label": "Keep #41, labelled",
                        "paths": ["web/src/b.ts"],
                        "behaviors": ["reviews.identity"],
                        "revision": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                    }
                ]
            }),
        )
        .await;
    assert_eq!(status, 400, "{reply}");
    assert!(
        reply["message"]
            .as_str()
            .is_some_and(|message| message.contains("calibration")),
        "{reply}"
    );
    let view: Value = service
        .json(&format!("/api/crew/projects/{project}/counterexamples"))
        .await;
    assert_eq!(view["comparisons"], json!([]));
    // The Person DELETE route removes the scenario family through the same HTTP surface.
    let mut request = service
        .client
        .delete(format!(
            "{}/api/crew/projects/{project}/counterexamples/scenarios/{scenario_id}",
            service.url
        ))
        .bearer_auth(&service.token);
    if let Some(key) = &service.person_key {
        request = request.header("x-orbyn-person", key);
    }
    let deleted = request.send().await.unwrap();
    assert!(
        deleted.status().is_success(),
        "{}",
        deleted.status().as_u16()
    );
    let view: Value = service
        .json(&format!("/api/crew/projects/{project}/counterexamples"))
        .await;
    assert_eq!(view["scenarios"], json!([]));
    // Cancel and all DELETE routes are wired through the same Person surfaces.
    for (method, suffix) in [
        ("POST", "comparisons/nope/cancel"),
        ("DELETE", "comparisons/nope"),
        ("DELETE", "runs/nope"),
        ("DELETE", "findings/nope"),
    ] {
        let path = format!("/api/crew/projects/{project}/counterexamples/{suffix}");
        let mut request = if method == "POST" {
            service.post(&path).json(&json!({}))
        } else {
            service
                .client
                .delete(format!("{}{path}", service.url))
                .bearer_auth(&service.token)
        };
        if let Some(key) = &service.person_key {
            request = request.header("x-orbyn-person", key);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status().as_u16(), 404, "{method} {suffix}");
        let body: Value = response.json().await.unwrap_or(Value::Null);
        assert_eq!(body["code"], "not_found", "{method} {suffix}: {body}");
    }
}

#[tokio::test]
async fn retention_route_returns_a_dry_run_report_and_refuses_unknown_fields() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned())],
            ..Options::default()
        },
    );
    let folder = dir.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let project = service.project(&folder, true).await;
    let path = format!("/api/crew/projects/{project}/counterexamples/retention");
    let (status, report) = service
        .send(&path, json!({ "scenarios": 5, "dryRun": true }))
        .await;
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["dryRun"], json!(true));
    assert_eq!(report["removedScenarios"], json!(0));
    let (status, reply) = service.send(&path, json!({ "bogus": 1 })).await;
    assert_eq!(status, 400, "{reply}");
}
