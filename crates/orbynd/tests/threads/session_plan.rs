//! Session plans have local reads, person-authorized writes and explicit null detach.
use crate::support;

use serde_json::json;
use support::{Options, TempDir, setup};

#[tokio::test]
async fn session_plan_routes_keep_history_and_refuse_stale_writes() {
    let dir = TempDir::new();
    let options = Options {
        args: vec!["--parent-stdin".into()],
        env: vec![("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into())],
    };
    let (service, thread) = setup(&dir, options, "codex").await;
    assert!(service.person_key.is_some());
    let project = service.json(&format!("/api/threads/{thread}")).await["project_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let overview = format!("/api/projects/{project}/session-plans");
    let path = format!("/api/threads/{thread}/session-plan");
    let history = format!("{path}/history");
    assert_eq!(service.json(&path).await, json!({"revision":0,"plan":null}));
    assert_eq!(service.json(&history).await, json!([]));
    let request = json!({
        "expected_revision":0,
        "plan":{"id":"","title":"Exports","markdown":"Test CSV","constraints":"","steps":[]}
    });
    // post() carries the service token alone. send() also carries the shell's person key.
    let denied = service.post(&path).json(&request).send().await.unwrap();
    assert_eq!(denied.status(), 403);
    let error: serde_json::Value = denied.json().await.unwrap();
    assert_eq!(error["code"], "person_required");
    assert_eq!(service.json(&history).await, json!([]));
    let (status, saved) = service.send(&path, request.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(saved["revision"], 1);
    let summaries = service.json(&overview).await;
    let row = &summaries[0];
    assert_eq!(row["thread_id"], thread);
    assert_eq!(row["plan_id"], saved["plan"]["id"]);
    assert_eq!(row["revision"], 1);
    assert_eq!(row["title"], "Exports");
    assert_eq!(row["total_steps"], 0);
    assert_eq!(row["completed_steps"], 0);
    assert!(row["updated_at"].is_string());
    assert_eq!(row.as_object().unwrap().len(), 7);
    assert!(!summaries.to_string().contains("Test CSV"));
    assert!(!saved["plan"]["id"].as_str().unwrap().is_empty());
    let (status, error) = service.send(&path, request).await;
    assert_eq!(status, 409);
    assert_eq!(error["code"], "session_plan_conflict");
    assert_eq!(
        service.send(&path, json!({"expected_revision":1})).await.0,
        400
    );
    assert_eq!(service.json(&path).await, saved);
    let detach = json!({"expected_revision":1,"plan":null});
    let denied = service.post(&path).json(&detach).send().await.unwrap();
    assert_eq!(denied.status(), 403);
    assert_eq!(service.json(&path).await, saved);
    let (status, detached) = service.send(&path, detach).await;
    assert_eq!(status, 200);
    assert_eq!(detached, json!({"revision":2,"plan":null}));
    assert_eq!(service.json(&history).await, json!([detached, saved]));
    assert_eq!(service.json(&overview).await, json!([]));
    let missing = service
        .get("/api/threads/missing/session-plan")
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
}

#[tokio::test]
async fn session_plan_assignment_reads_are_local_and_crew_preview_only() {
    for enabled in [false, true] {
        let dir = TempDir::new();
        let (service, thread) = setup(
            &dir,
            Options {
                env: vec![(
                    "ORBYN_CREW_PREVIEW".into(),
                    if enabled { "1" } else { "0" }.into(),
                )],
                ..Options::default()
            },
            "codex",
        )
        .await;
        let path = format!("/api/threads/{thread}/session-plan/assignments");
        let response = service.get(&path).send().await.unwrap();
        if enabled {
            assert_eq!(response.status(), 200);
            assert_eq!(
                response.json::<serde_json::Value>().await.unwrap(),
                json!([])
            );
            let missing = service
                .get("/api/threads/missing/session-plan/assignments")
                .send()
                .await
                .unwrap();
            assert_eq!(missing.status(), 404);
        } else {
            assert_eq!(response.status(), 404);
        }
        service.stop().await;
    }
}

#[tokio::test]
async fn continuing_requires_a_person_and_links_only_the_accepted_revision() {
    let dir = TempDir::new();
    let options = Options {
        args: vec!["--parent-stdin".into()],
        env: vec![("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into())],
    };
    let (service, thread) = setup(&dir, options, "codex").await;
    let path = format!("/api/threads/{thread}/session-plan");
    let write = format!("{path}/continue");
    let links = format!("{path}/continuations");
    let (status, saved) = service.send(&path, json!({
        "expected_revision":0,
        "plan":{"id":"","title":"Exports","markdown":"Test CSV","constraints":"No live data","steps":[]}
    })).await;
    assert_eq!(status, 200);
    let request = json!({"plan_id":saved["plan"]["id"],"expected_revision":1});
    let denied = service.post(&write).json(&request).send().await.unwrap();
    assert_eq!(denied.status(), 403);
    let mut invalid = request.clone();
    invalid["target_thread_id"] = json!("another-session");
    assert_eq!(service.send(&write, invalid).await.0, 400);
    assert_eq!(service.json(&links).await, json!([]));
    let (status, link) = service.send(&write, request.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(link["source_thread_id"], thread);
    assert_eq!(link["source_revision"], 1);
    assert_eq!(link.as_object().unwrap().len(), 6);
    let target = link["target_thread_id"].as_str().unwrap();
    assert_ne!(target, thread);
    let project = service.json(&format!("/api/threads/{thread}")).await["project_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let all = service
        .json(&format!("/api/threads?project_id={project}"))
        .await;
    let row = all
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == target)
        .unwrap();
    assert_eq!(row["title"], "Plan continuation");
    assert_eq!(row["lifecycle"]["permission_mode"], "supervised");
    assert!(row["active_run"].is_null());
    assert_eq!(service.send(&write, request.clone()).await.1, link);
    assert_eq!(service.json(&links).await, json!([link]));
    let destination = format!("/api/threads/{target}/session-plan");
    assert_eq!(
        service.json(&format!("{destination}/continuations")).await,
        json!([link])
    );
    let mut expected = saved.clone();
    expected["plan"]["id"] = link["target_plan_id"].clone();
    assert_eq!(service.json(&destination).await, expected);
    assert_eq!(
        service.json(&format!("{path}/history")).await,
        json!([saved])
    );
    assert_eq!(
        service
            .send(&path, json!({"expected_revision":1,"plan":null}))
            .await
            .0,
        200
    );
    let (status, error) = service.send(&write, request).await;
    assert_eq!(status, 409);
    assert_eq!(error["code"], "session_plan_conflict");
}

#[tokio::test]
async fn step_search_is_a_local_body_only_read_and_never_returns_plan_content() {
    let dir = TempDir::new();
    let (service, thread) = setup(
        &dir,
        Options {
            args: vec!["--parent-stdin".into()],
            env: vec![("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into())],
        },
        "codex",
    )
    .await;
    let project = service.json(&format!("/api/threads/{thread}")).await["project_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("/api/projects/{project}/session-plans/search");
    let plan = format!("/api/threads/{thread}/session-plan");
    let (status, saved) = service
        .send(
            &plan,
            json!({"expected_revision":0,
                "plan":{"id":"","title":"private","markdown":"private","constraints":"private",
                "steps":[{"id":"s1","title":"Check CSV","completed":false}]}
            }),
        )
        .await;
    assert_eq!(status, 200);
    let response = service
        .post(&path)
        .json(&json!({"query":"csv"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let result: serde_json::Value = response.json().await.unwrap();
    assert_eq!(
        result,
        json!({"partial":false,"matches":[{
            "thread_id":thread,"plan_id":saved["plan"]["id"],"revision":1,
            "step_id":"s1","title":"Check CSV","completed":false
        }]})
    );
    let selected = json!({"query":"csv", "selection":result["matches"][0]});
    assert_eq!(service.send(&path, selected.clone()).await.1, result);
    let (status, failure) = service
        .send(&path, json!({"query":"private".repeat(101)}))
        .await;
    assert_eq!(status, 400);
    assert!(!failure.to_string().contains("private"));
    assert_eq!(
        service
            .send(&plan, json!({"expected_revision":1,"plan":null}))
            .await
            .0,
        200
    );
    assert_eq!(
        service.send(&path, selected).await.1,
        json!({"partial":false,"matches":[]})
    );
}

/// Starts the service with the trusted local `ORBYN_KERNEL_READS=registered` selector. This is a
/// parity-only route test: Core tests prove selection and fallback; here the startup env parsing
/// and the unchanged session-plan HTTP contract are exercised together.
#[tokio::test]
async fn registered_env_session_plan_reads_keep_the_route_contract() {
    let dir = TempDir::new();
    let options = Options {
        args: vec!["--parent-stdin".into()],
        env: vec![
            ("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()),
            ("ORBYN_KERNEL_READS".into(), "registered".into()),
        ],
    };
    let (service, thread) = setup(&dir, options, "codex").await;
    let path = format!("/api/threads/{thread}/session-plan");
    let history = format!("{path}/history");
    assert_eq!(service.json(&path).await, json!({"revision":0,"plan":null}));
    let request = json!({
        "expected_revision": 0,
        "plan": {
            "id": "",
            "title": "Registered read",
            "markdown": "Local only",
            "constraints": "",
            "steps": [{"id": "s1", "title": "Check dates", "completed": false}]
        }
    });
    let (status, saved) = service.send(&path, request).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["revision"], 1);
    assert_eq!(saved["plan"]["title"], "Registered read");
    assert_eq!(saved["plan"]["steps"].as_array().unwrap().len(), 1);
    // The registered read returns the same latest snapshot and history as the original route.
    assert_eq!(service.json(&path).await, saved);
    assert_eq!(service.json(&history).await, json!([saved]));
    let missing = service
        .get("/api/threads/missing/session-plan")
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
}

/// Starts the service with the trusted local `ORBYN_KERNEL_READS=legacy` rollback. Parity-only: Core
/// tests prove selection and rollback; here the startup env parsing and unchanged route contract
/// are exercised together.
#[tokio::test]
async fn legacy_env_session_plan_reads_keep_the_route_contract() {
    let dir = TempDir::new();
    let options = Options {
        args: vec!["--parent-stdin".into()],
        env: vec![
            ("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()),
            ("ORBYN_KERNEL_READS".into(), "legacy".into()),
        ],
    };
    let (service, thread) = setup(&dir, options, "codex").await;
    let path = format!("/api/threads/{thread}/session-plan");
    assert_eq!(service.json(&path).await, json!({"revision":0,"plan":null}));
    let request = json!({
        "expected_revision": 0,
        "plan": {
            "id": "",
            "title": "Legacy rollback",
            "markdown": "",
            "constraints": "",
            "steps": []
        }
    });
    let (status, saved) = service.send(&path, request).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["revision"], 1);
    assert_eq!(service.json(&path).await, saved);
}

fn rollback_options(kernel_reads: Option<&str>) -> Options {
    let mut env = vec![
        ("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()),
        ("ORBYN_CREW_PREVIEW".into(), "1".into()),
    ];
    if let Some(selector) = kernel_reads {
        env.push(("ORBYN_KERNEL_READS".into(), selector.into()));
    }
    Options {
        args: vec!["--parent-stdin".into()],
        env,
    }
}

#[test]
fn kernel_restarts_ignore_workstation_selectors_and_honor_explicit_overrides() {
    use std::ffi::OsStr;
    use std::process::Command;

    for selector in [None, Some("legacy"), Some("registered")] {
        let options = rollback_options(selector);
        let mut command = Command::new("orbynd");
        support::daemon_env::configure(&mut command, &[], &options.env);
        for (key, expected) in [
            ("ORBYN_KERNEL_READS", selector),
            ("ORBYN_KERNEL_CONTEXT", None),
            ("ORBYN_KERNEL_DRIVERS", None),
            ("ORBYN_KERNEL_PROVIDERS", None),
        ] {
            // An absent entry would inherit the parent value. None explicitly removes it.
            assert_eq!(
                command.get_envs().find(|(name, _)| *name == key),
                Some((OsStr::new(key), expected.map(OsStr::new))),
                "{key} with selector {selector:?}"
            );
        }
    }
}

#[derive(Debug, PartialEq)]
struct PilotResponse {
    headers: reqwest::header::HeaderMap,
    body: serde_json::Value,
}

#[derive(Debug, PartialEq)]
struct PilotReads {
    briefing: PilotResponse,
    denied: PilotResponse,
    plan: PilotResponse,
    missing: PilotResponse,
}

async fn pilot_read(service: &support::Service, path: &str, status: u16) -> PilotResponse {
    let response = service.get(path).send().await.unwrap();
    assert_eq!(response.status(), status, "{path}");
    assert_eq!(
        response.headers()["content-type"],
        "application/json",
        "{path}"
    );
    // Compare representation and cache policy, excluding per-request and transport metadata.
    let mut headers = reqwest::header::HeaderMap::new();
    for name in [
        "content-type",
        "cache-control",
        "vary",
        "x-content-type-options",
    ] {
        for value in response.headers().get_all(name) {
            headers.append(name, value.clone());
        }
    }
    let body: serde_json::Value = response.json().await.unwrap();
    if status >= 400 {
        assert!(
            body["code"].is_string() && body["message"].is_string(),
            "{path}"
        );
    }
    PilotResponse { headers, body }
}

async fn snapshot_pilot_reads(
    service: &support::Service,
    trusted_project: &str,
    untrusted_project: &str,
    thread: &str,
) -> PilotReads {
    let denied = pilot_read(
        service,
        &format!("/api/crew/projects/{untrusted_project}/briefing"),
        403,
    )
    .await;
    let mut briefing = pilot_read(
        service,
        &format!("/api/crew/projects/{trusted_project}/briefing"),
        200,
    )
    .await;
    assert!(
        briefing.body["generatedAt"]
            .as_str()
            .is_some_and(|at| at.ends_with('Z')),
        "expected UTC generatedAt: {:?}",
        briefing.body
    );
    briefing.body["generatedAt"] = json!("<normalized>");

    let plan = pilot_read(service, &format!("/api/threads/{thread}/session-plan"), 200).await;
    let missing = pilot_read(service, "/api/threads/missing/session-plan", 404).await;
    PilotReads {
        briefing,
        denied,
        plan,
        missing,
    }
}

/// Rehearse the pilot routes on one SQLite database across selector changes and rollback.
#[tokio::test]
async fn kernel_rollback_rehearsal_matches_across_restarts_on_shared_sqlite() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let trusted_dir = dir.path().join("trusted");
    let untrusted_dir = dir.path().join("untrusted");
    std::fs::create_dir_all(&trusted_dir).unwrap();
    std::fs::create_dir_all(&untrusted_dir).unwrap();

    // Step 1: ORBYN_KERNEL_READS=legacy serves both pilot endpoints from original handlers.
    let service = support::Service::start(&data, rollback_options(Some("legacy")));
    let trusted = service.project(&trusted_dir, true).await;
    let untrusted = service.project(&untrusted_dir, false).await;
    let thread = service.thread(&trusted, "codex").await;

    let (plan_status, saved_plan) = service
        .send(
            &format!("/api/threads/{thread}/session-plan"),
            json!({
                "expected_revision": 0,
                "plan": {
                    "id": "",
                    "title": "Rollback rehearsal",
                    "markdown": "Verify parity across selector switches",
                    "constraints": "No schema restore",
                    "steps": [{"id": "s1", "title": "Check parity", "completed": false}]
                }
            }),
        )
        .await;
    assert_eq!(plan_status, 200, "{saved_plan}");

    let (routine_status, routine) = service
        .send(
            &format!("/api/crew/projects/{trusted}/routines"),
            json!({
                "name": "Rollback check",
                "triggerKind": "ci_failure",
                "actionKind": "independent_review",
                "requiresApproval": false
            }),
        )
        .await;
    assert_eq!(routine_status, 201, "{routine}");

    let legacy_snap = snapshot_pilot_reads(&service, &trusted, &untrusted, &thread).await;
    assert_eq!(
        legacy_snap.briefing.body["routines"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(legacy_snap.plan.body, saved_plan);
    service.stop().await;

    // Check both full selections and each key alone before rolling back and returning.
    for (label, selector) in [
        ("default", None),
        ("registered", Some("registered")),
        ("briefing-only", Some("crew.briefing.read.v1")),
        ("plan-only", Some("thread.plan.read.v1")),
        ("rollback-legacy", Some("legacy")),
        ("return-default", None),
    ] {
        let service = support::Service::start(&data, rollback_options(selector));
        let snap = snapshot_pilot_reads(&service, &trusted, &untrusted, &thread).await;
        assert_eq!(snap, legacy_snap, "mismatch during rehearsal step {label}");
        service.stop().await;
    }
}
