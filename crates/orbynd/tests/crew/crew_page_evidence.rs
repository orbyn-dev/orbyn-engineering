//! What a page check saw (#2189), read back through the Run page's route (`GET /api/crew/flow/tasks/{id}/run`) of the real
//! `orbynd` process: the stored detail of a preview, an accessibility audit, a performance budget and a visual compare comes
//! back on its check, in the order of the verification round's gate; a skipped page check says its limit and carries no
//! detail; a row stored without a detail and a command check carry none; a task that is not final shows no check text and
//! no detail; the page lists at most 50 checks; and a read writes nothing.
//!
//! The evidence rows are SEEDED, not produced by a real host. A page check needs a desktop or browser host, which does not
//! exist on this box, and Crew workers run on macOS only. So this case starts the real service, stops it, writes the rows
//! with the core's own store (`Store::add_crew_object`, the same call the verifier makes: it validates the object, its
//! caps and its content id), then restarts the service and reads through the real route. What the core's normalizer does to
//! a live page's text (query stripping, redaction, cutting) runs in the core's own tests; here every stored detail is
//! already within the contract's caps, and the contract is shown to refuse one that is not.
//!
//! The route is a read: it is in `orbyn_core::crew::changes::READS`, so a remote viewer reads it too, and with Crew Preview
//! off it is not there.

#![cfg(unix)]

use crate::support;

use orbyn_contracts as wire;
use orbyn_contracts::{CrewObject, object_id};
use orbyn_core::crew::Stamper;
use orbyn_core::store::Store;
use serde_json::{Value, json};
use support::{Options, Service, TempDir};

fn preview_on() -> Options {
    Options {
        env: vec![("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned())],
        ..Options::default()
    }
}

fn hash(byte: char) -> String {
    format!("sha256:{}", byte.to_string().repeat(64))
}

const COMMIT: &str = "dddddddddddddddddddddddddddddddddddddddd";

/// A task with a stored brief and answer key, as the Crew queue leaves one. Returns its id and its run.
fn seed_task(store: &Store, label: &str) -> (String, String) {
    let stamper = Stamper {
        crew_id: wire::CrewId::new("crew-1").unwrap(),
        engine: wire::CrewToken::new("claude").unwrap(),
        member: wire::CrewMember::new("lead-01").unwrap(),
        now: wire::CrewTimestamp::new("2026-12-02T10:00:00Z").unwrap(),
    };
    let brief = stamper
        .brief(&json!({
            "kind": "implement",
            "outcome": format!("Task {label}."),
            "inputs": [],
            "files": [{ "path": "src/**", "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["Done."],
            "budget": { "turns": 20, "minutes": 30 }
        }))
        .unwrap();
    let key = stamper
        .answer_key(
            &json!({
                "checks": [{ "id": "chk-run", "kind": "command", "params": { "run": "echo key-check" },
                    "proves": "It runs." }],
                "protected_paths": ["tests/**"]
            }),
            &brief.id,
        )
        .unwrap();
    let run = format!("run-{label}");
    let task = store.create_crew_task(&brief, &key, &run).unwrap().id;
    (task, run)
}

/// One core-written object, hashed and parsed the way the store checks it.
fn object(kind: &str, run: &str, fields: Value) -> CrewObject {
    let mut value = json!({
        "type": kind,
        "v": 0,
        "id": hash('0'),
        "crew_id": "crew-1",
        "author": { "role": "core", "engine": "orbyn" },
        "created_at": "2026-12-02T10:00:01Z",
        "run_id": run,
    });
    for (key, field) in fields.as_object().unwrap() {
        value[key] = field.clone();
    }
    value["id"] = json!(object_id(&value).unwrap());
    CrewObject::parse(&value).unwrap()
}

/// One Evidence row; `exit_code` and `page` only when given.
fn evidence(
    run: &str,
    check: &str,
    command: &str,
    outcome: &str,
    exit_code: Option<u32>,
    page: Option<Value>,
) -> CrewObject {
    let mut fields = json!({
        "check": check,
        "command": command,
        "outcome": outcome,
        "duration_ms": 120,
        "commit": COMMIT,
        "log_hash": hash('1'),
        "excerpt": "",
        "artifacts": [],
        "proves": format!("{check} proves its own thing."),
        "does_not_prove": "Anything else.",
    });
    if let Some(code) = exit_code {
        fields["exit_code"] = json!(code);
    }
    if let Some(page) = page {
        fields["page"] = page;
    }
    object("evidence", run, fields)
}

/// The round's checks gate and its result, citing `rows` in this order; then the task's lifecycle up to `passed`, or to
/// `needs_person` when `finish` is false.
fn finish_round(store: &Store, task: &str, run: &str, rows: &[CrewObject], finish: bool) {
    for row in rows {
        store.add_crew_object(task, row).unwrap();
    }
    let ids: Vec<Value> = rows.iter().map(|row| json!(row.id().as_str())).collect();
    store
        .add_crew_object(
            task,
            &object(
                "gate",
                run,
                json!({
                    "stage": "checks", "subject": task, "decision": "pass", "decided_by": "code",
                    "evidence": ids, "reason": "The checks ran.",
                }),
            ),
        )
        .unwrap();
    let checks: Vec<Value> = rows
        .iter()
        .map(|row| {
            let value = row.to_value();
            json!({ "check": value["check"], "evidence": value["id"], "outcome": value["outcome"] })
        })
        .collect();
    store
        .add_crew_object(
            task,
            &object(
                "result",
                run,
                json!({
                    "brief": task,
                    "state": if finish { "passed" } else { "needs_person" },
                    "final": finish,
                    "summary": "The round ended.",
                    "branch": null, "commit": COMMIT,
                    "checks": checks,
                    "not_verified": ["Real pointer input."],
                    "attempts": 1, "usage": {}, "route": null, "report": null,
                }),
            ),
        )
        .unwrap();
    if finish {
        store.move_crew_task(task, "routed", None).unwrap();
        store.move_crew_task(task, "running", None).unwrap();
        store.move_crew_task(task, "verifying", None).unwrap();
        let ids: Vec<String> = rows
            .iter()
            .map(|row| row.id().as_str().to_owned())
            .collect();
        store.pass_crew_task(task, &ids).unwrap();
    } else {
        store.move_crew_task(task, "needs_person", None).unwrap();
    }
}

fn preview_page() -> Value {
    json!({
        "kind": "preview", "status": 500, "console_errors": 7,
        "first_errors": [
            "TypeError: x is undefined at http://127.0.0.1:4173/app.js",
            "Failed to load resource: the server responded with a status of 404",
            "Uncaught ReferenceError: y is not defined",
        ],
        "truncated": true,
    })
}

fn a11y_page() -> Value {
    json!({
        "kind": "accessibility", "violations": 5, "minor": 1, "moderate": 1, "serious": 2, "critical": 1,
        "rules": ["color-contrast", "image-alt", "label"], "truncated": false,
    })
}

fn perf_page(measured: u64) -> Value {
    json!({
        "kind": "performance", "metric": "largest_contentful_paint", "measured": measured, "limit": 2500,
        "unit": "ms", "truncated": false,
    })
}

fn visual_page() -> Value {
    json!({
        "kind": "visual", "differing_pixels": 1234, "total_pixels": 2_073_600, "limit_ppm": 500,
        "baseline": hash('b'), "truncated": false,
    })
}

/// Everything a read must leave as it found it: the task row and its stored objects.
fn snapshot(store: &Store, tasks: &[&str]) -> String {
    tasks
        .iter()
        .map(|task| {
            format!(
                "{:?}\n{}\n{}\n{}",
                store.crew_task(task).unwrap(),
                serde_json::to_string(&store.crew_evidence(task).unwrap()).unwrap(),
                serde_json::to_string(&store.crew_gates(task).unwrap()).unwrap(),
                serde_json::to_string(&store.crew_results(task).unwrap()).unwrap(),
            )
        })
        .collect::<Vec<_>>()
        .join("\n--\n")
}

async fn read(service: &Service, task: &str) -> (u16, Value) {
    let response = service
        .get(&format!("/api/crew/flow/tasks/{task}/run"))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn read_ok(service: &Service, task: &str) -> Value {
    let (status, body) = read(service, task).await;
    assert_eq!(status, 200, "{body}");
    body
}

#[tokio::test]
async fn a_finished_task_reads_what_each_page_check_saw_in_the_order_of_its_gate() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    Service::start(&data, preview_on()).stop().await;

    // The seeded rows: a page check that observed the page (four kinds), a skipped page check, a page check stored before the
    // detail existed, and a command check. Stored in one order, cited by the gate in another.
    let store = Store::open(&data.join("orbyn.sqlite3"), "fixture").unwrap();
    let (task, run) = seed_task(&store, "main");
    let preview = evidence(
        &run,
        "chk-page-preview",
        "preview: chk-page-preview",
        "fail",
        None,
        Some(preview_page()),
    );
    let a11y = evidence(
        &run,
        "chk-page-a11y",
        "accessibility_audit: chk-page-a11y",
        "fail",
        None,
        Some(a11y_page()),
    );
    let perf = evidence(
        &run,
        "chk-page-perf",
        "performance_budget: chk-page-perf",
        "fail",
        None,
        Some(perf_page(3400)),
    );
    let visual = evidence(
        &run,
        "chk-page-visual",
        "visual_compare: chk-page-visual",
        "fail",
        None,
        Some(visual_page()),
    );
    let skipped = evidence(
        &run,
        "chk-page-shot",
        "screenshot_only: not run by this version. Needs a desktop browser host.",
        "skipped",
        None,
        None,
    );
    let old = evidence(
        &run,
        "chk-page-old",
        "preview: chk-page-old",
        "pass",
        None,
        None,
    );
    let command = evidence(&run, "chk-cmd", "npm test", "pass", Some(0), None);

    // The contract holds its caps: an object with a detail past them does not parse, so it can never reach the store.
    let mut over = evidence(
        &run,
        "chk-too-many",
        "preview: chk-too-many",
        "fail",
        None,
        None,
    )
    .to_value();
    over["page"] = json!({ "kind": "preview", "console_errors": 4, "first_errors": ["a", "b", "c", "d"], "truncated": false });
    over["id"] = json!(object_id(&over).unwrap());
    let refused = CrewObject::parse(&over).unwrap_err().to_string();
    assert!(refused.contains("first_errors"), "{refused}");

    // Insertion order is not the gate's order.
    let in_gate_order = [visual, perf, a11y, preview, skipped, command, old];
    for row in [
        &in_gate_order[3],
        &in_gate_order[2],
        &in_gate_order[1],
        &in_gate_order[0],
    ] {
        store.add_crew_object(&task, row).unwrap();
    }
    finish_round(&store, &task, &run, &in_gate_order, true);
    assert_eq!(
        store.crew_evidence(&task).unwrap().len(),
        7,
        "only the seven seeded rows are stored"
    );

    // A second task that is not final: needs_person, with the same kind of rows.
    let (waiting, waiting_run) = seed_task(&store, "waiting");
    let waiting_rows = [
        evidence(
            &waiting_run,
            "chk-page-preview",
            "preview: chk-page-preview",
            "fail",
            None,
            Some(preview_page()),
        ),
        evidence(
            &waiting_run,
            "chk-page-perf",
            "performance_budget: chk-page-perf",
            "fail",
            None,
            Some(perf_page(3400)),
        ),
    ];
    finish_round(&store, &waiting, &waiting_run, &waiting_rows, false);
    let before = snapshot(&store, &[&task, &waiting]);
    drop(store);

    let service = Service::start(&data, preview_on());
    let page = read_ok(&service, &task).await;
    assert_eq!(page["task"], task.as_str(), "{page}");
    assert_eq!(page["state"], "passed", "{page}");
    assert_eq!(page["finished"], true, "{page}");
    assert_eq!(page["truncated"], false, "{page}");
    assert_eq!(page["prompt"]["text"], "Task main.", "{page}");
    assert_eq!(
        page["not_verified"],
        json!(["Real pointer input."]),
        "{page}"
    );
    assert_eq!(page["commit"], COMMIT, "{page}");

    let checks = page["checks"].as_array().unwrap();
    let labels: Vec<&str> = checks
        .iter()
        .map(|c| c["label"].as_str().unwrap())
        .collect();
    assert_eq!(
        labels,
        [
            "visual_compare: chk-page-visual",
            "performance_budget: chk-page-perf",
            "accessibility_audit: chk-page-a11y",
            "preview: chk-page-preview",
            "screenshot_only: not run by this version. Needs a desktop browser host.",
            "npm test",
            "preview: chk-page-old",
        ],
        "the gate's order, not the order the rows were stored in: {page}"
    );

    // Each observed page check carries exactly the stored detail, and its kind comes from its label.
    assert_eq!(checks[0]["kind"], "visual_compare", "{page}");
    assert_eq!(checks[0]["page"], visual_page(), "{page}");
    assert_eq!(checks[1]["kind"], "performance_budget", "{page}");
    assert_eq!(checks[1]["page"], perf_page(3400), "{page}");
    assert_eq!(checks[2]["kind"], "accessibility_audit", "{page}");
    assert_eq!(checks[2]["page"], a11y_page(), "{page}");
    assert_eq!(checks[3]["kind"], "preview", "{page}");
    assert_eq!(checks[3]["page"], preview_page(), "{page}");
    for check in checks.iter().take(4) {
        assert_eq!(check["outcome"], "fail", "{page}");
        assert!(check["exit_code"].is_null(), "{page}");
        assert_eq!(check["duration_ms"], 120, "{page}");
        assert_eq!(check["commit"], COMMIT, "{page}");
    }
    assert_eq!(
        checks[3]["proves"], "chk-page-preview proves its own thing.",
        "{page}"
    );

    // A skipped page check says what it needed and has no detail.
    assert_eq!(checks[4]["kind"], "screenshot_only", "{page}");
    assert_eq!(checks[4]["outcome"], "skipped", "{page}");
    assert_eq!(
        checks[4]["limit"], "Needs a desktop browser host.",
        "{page}"
    );
    assert!(checks[4]["page"].is_null(), "{page}");

    // A command check has an exit code, no page kind and no detail.
    assert_eq!(checks[5]["exit_code"], 0, "{page}");
    assert!(checks[5]["kind"].is_null(), "{page}");
    assert!(checks[5]["page"].is_null(), "{page}");

    // A page check stored without a detail is still read as a page check, and has none.
    assert_eq!(checks[6]["kind"], "preview", "{page}");
    assert_eq!(checks[6]["outcome"], "pass", "{page}");
    assert!(checks[6]["page"].is_null(), "{page}");

    // A read is repeatable: the same rows give the same answer.
    assert_eq!(read_ok(&service, &task).await, page);

    // A task that is not final shows the rows, but neither the check's text nor what the page check saw.
    let waiting_page = read_ok(&service, &waiting).await;
    assert_eq!(waiting_page["state"], "needs_person", "{waiting_page}");
    assert_eq!(waiting_page["finished"], false, "{waiting_page}");
    let held = waiting_page["checks"].as_array().unwrap();
    assert_eq!(held.len(), 2, "{waiting_page}");
    for check in held {
        assert_eq!(check["label"], "", "{waiting_page}");
        assert_eq!(check["proves"], "", "{waiting_page}");
        assert!(check["page"].is_null(), "{waiting_page}");
        assert!(check["kind"].is_null(), "{waiting_page}");
        assert_eq!(check["outcome"], "fail", "{waiting_page}");
    }
    assert_eq!(waiting_page["not_verified"], json!([]), "{waiting_page}");
    let text = waiting_page.to_string();
    for seen in [
        "TypeError",
        "Uncaught",
        "color-contrast",
        "largest_contentful_paint",
    ] {
        assert!(
            !text.contains(seen),
            "{seen} reached a task that is not final: {text}"
        );
    }

    // The route is a read: a method that writes is not the route.
    let post = service
        .post(&format!("/api/crew/flow/tasks/{task}/run"))
        .send()
        .await
        .unwrap();
    assert_eq!(post.status(), 405);

    // Nothing was written by any of the reads.
    service.stop().await;
    let store = Store::open(&data.join("orbyn.sqlite3"), "fixture").unwrap();
    assert_eq!(snapshot(&store, &[&task, &waiting]), before);
}

#[tokio::test]
async fn the_page_lists_the_last_fifty_checks_and_says_it_cut_the_rest() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    Service::start(&data, preview_on()).stop().await;

    let store = Store::open(&data.join("orbyn.sqlite3"), "fixture").unwrap();
    let (task, run) = seed_task(&store, "many");
    let rows: Vec<CrewObject> = (0..52u64)
        .map(|n| {
            evidence(
                &run,
                &format!("chk-{n:02}"),
                &format!("performance_budget: chk-{n:02}"),
                "fail",
                None,
                Some(perf_page(3000 + n)),
            )
        })
        .collect();
    finish_round(&store, &task, &run, &rows, true);
    drop(store);

    let service = Service::start(&data, preview_on());
    let page = read_ok(&service, &task).await;
    assert_eq!(page["truncated"], true, "{page}");
    let checks = page["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 50, "{}", checks.len());
    // The oldest two are the ones left out; the rest keep the gate's order and each its own detail.
    assert_eq!(checks[0]["label"], "performance_budget: chk-02", "{page}");
    assert_eq!(checks[49]["label"], "performance_budget: chk-51", "{page}");
    for (index, check) in checks.iter().enumerate() {
        assert_eq!(
            check["page"],
            perf_page(3002 + index as u64),
            "{index}: {check}"
        );
    }
}

#[tokio::test]
async fn an_unknown_or_malformed_task_is_refused_and_the_route_is_a_read_that_preview_hides() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    Service::start(&data, preview_on()).stop().await;
    let store = Store::open(&data.join("orbyn.sqlite3"), "fixture").unwrap();
    let (task, run) = seed_task(&store, "gated");
    let rows = [evidence(
        &run,
        "chk-page-preview",
        "preview: chk-page-preview",
        "fail",
        None,
        Some(preview_page()),
    )];
    finish_round(&store, &task, &run, &rows, true);
    drop(store);

    let service = Service::start(&data, preview_on());
    let want = read_ok(&service, &task).await;

    // A task nobody stored is not found; an id that cannot be one is invalid.
    let (status, body) = read(&service, &hash('9')).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (404, Some("not_found")),
        "{body}"
    );
    let (status, body) = read(&service, "bad%21id").await;
    assert_eq!(
        (status, body["code"].as_str()),
        (400, Some("invalid_input")),
        "{body}"
    );

    // A call with no credential is not the service's.
    let anonymous = service
        .client
        .get(format!("{}/api/crew/flow/tasks/{task}/run", service.url))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
    service.stop().await;

    // Crew Preview off: the route is not there.
    let off = Service::start(
        &data,
        Options {
            env: vec![("ORBYN_CREW_PREVIEW".into(), "0".into())],
            ..Options::default()
        },
    );
    let (status, _) = read(&off, &task).await;
    assert_eq!(status, 404);
    off.stop().await;

    // A remote viewer reads it too: the route is a read, not a local-only write.
    let remote = Service::start(
        &data,
        Options {
            args: vec!["--remote".into(), "--tls-terminated".into()],
            env: vec![
                ("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "1".into()),
                ("ORBYN_CREW_PREVIEW".into(), "1".into()),
            ],
        },
    );
    let access_key = remote
        .access_key
        .clone()
        .expect("a remote start shows the access key");
    let session = remote
        .client
        .post(format!("{}/auth/session", remote.url))
        .json(&json!({ "key": access_key }))
        .send()
        .await
        .unwrap();
    assert_eq!(session.status(), 204, "the access key opens a session");
    let cookie = session.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let response = remote
        .client
        .get(format!("{}/api/crew/flow/tasks/{task}/run", remote.url))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let seen: Value = response.json().await.unwrap();
    assert_eq!(seen, want, "a remote viewer sees what the local read sees");
}
