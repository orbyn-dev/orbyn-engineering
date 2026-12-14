//! `POST /api/crew/autopilot/digest/claim` through the real `orbynd` process: the daily digest goes to the first window that
//! asks on a local day and to no later one, and the route answers by its class.
//!
//! The route takes no body and no key. What identifies a digest is the local day in the offset the person saved with the
//! digest's send time (`POST /api/crew/autopilot/digest/schedule/set`), so "another digest" is another local day. A claim
//! is given only after the stored send time has passed and only when the digest is not quiet, so a quiet day is not used
//! up. The route table lists it as `local`: the service token alone opens it, a remote viewer is refused `local_only`, and
//! with Crew Preview off it is not there.
//!
//! Crew workers run on macOS only, so a task cannot be merged here. The digest reads only the store's rows, so this case
//! writes one merge row with the core's own store between two starts of the service (the service is stopped while the row
//! is written); that row makes the digest non-quiet. Nothing else is faked.

#![cfg(unix)]

use crate::support;

use orbyn_contracts as wire;
use orbyn_core::crew::{Stamper, fixtures};
use orbyn_core::store::{MergeRecord, Store};
use serde_json::{Value, json};
use support::{Options, Service, TempDir};

const CLAIM: &str = "/api/crew/autopilot/digest/claim";
const SCHEDULE: &str = "/api/crew/autopilot/digest/schedule/set";
const PERSON_HEADER: &str = "x-orbyn-person";

fn preview() -> Options {
    Options {
        env: vec![("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned())],
        ..Options::default()
    }
}

/// A task with a stored brief and answer key, as the Crew queue leaves one.
fn seed_task(store: &Store) -> String {
    let stamper = Stamper {
        crew_id: wire::CrewId::new("crew-1").unwrap(),
        engine: wire::CrewToken::new("claude").unwrap(),
        member: wire::CrewMember::new("lead-01").unwrap(),
        now: wire::CrewTimestamp::new("2026-11-12T10:00:00Z").unwrap(),
    };
    let brief = stamper
        .brief(&json!({
            "kind": "implement",
            "outcome": "A merged task.",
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
    store
        .create_crew_task(&brief, &key, "run-digest")
        .unwrap()
        .id
}

/// One claim, as the service token alone sends it.
async fn claim(service: &Service) -> Value {
    let response = service.post(CLAIM).send().await.unwrap();
    let status = response.status().as_u16();
    let body: Value = response.json().await.unwrap();
    assert_eq!(status, 200, "{body}");
    body
}

async fn save_schedule(service: &Service, offset: i32) {
    let (status, body) = service
        .send(
            SCHEDULE,
            json!({ "time": "00:00", "utc_offset_minutes": offset }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
}

fn assert_not_claimed(body: &Value) {
    assert_eq!(body["claimed"], false, "{body}");
    assert!(body["digest"].is_null(), "{body}");
}

#[tokio::test]
async fn the_first_claim_of_a_local_day_gets_the_digest_and_every_later_one_gets_nothing() {
    let dir = TempDir::new();
    let data = dir.path().join("data");

    // The first start only registers the project and its lead thread through the service's own routes, and shows that a
    // day with nothing to say is not used up: a send time is saved, the digest is quiet, and nothing is claimed.
    let first = Service::start(&data, preview());
    let project = first.project(&dir.path().join("project"), true).await;
    let thread = first.thread(&project, "codex").await;
    save_schedule(&first, 0).await;
    assert_not_claimed(&claim(&first).await);
    first.stop().await;

    // A merge in the last day makes the digest worth sending.
    let store = Store::open(&data.join("orbyn.sqlite3"), "fixture").unwrap();
    let task = seed_task(&store);
    store.add_crew_run(&task, &thread, "member-01").unwrap();
    let record: MergeRecord =
        fixtures::merge_record(&task, "/no/such/repo", "main", "A Crew merge.");
    store.add_crew_merge(&record).unwrap();
    drop(store);

    let service = Service::start(&data, preview());
    // 00:00 has always passed, so a claim is due whatever the clock says; UTC-12 names the local day.
    save_schedule(&service, -720).await;

    let first_claim = claim(&service).await;
    assert_eq!(first_claim["claimed"], true, "{first_claim}");
    let digest = &first_claim["digest"];
    assert_eq!(digest["quiet"], false, "{first_claim}");
    assert_eq!(digest["merged_count"], 1, "{first_claim}");
    assert_eq!(
        digest["merged"][0]["task_id"],
        task.as_str(),
        "{first_claim}"
    );

    // A second window the same day, and a third, are told nothing.
    assert_not_claimed(&claim(&service).await);
    assert_not_claimed(&claim(&service).await);

    // A restart keeps the claim: the day is in the store, not in the process.
    let service = service.restart();
    assert_not_claimed(&claim(&service).await);

    // Another digest is another local day. UTC+14 and UTC-12 are 26 hours apart, so the saved offset names a different
    // local day whatever the clock says; that day has not been claimed.
    save_schedule(&service, 840).await;
    let other_day = claim(&service).await;
    assert_eq!(other_day["claimed"], true, "{other_day}");
    assert_eq!(other_day["digest"]["quiet"], false, "{other_day}");
    assert_not_claimed(&claim(&service).await);

    // The claim is the whole story of the route: it answers 200 to a call with no body only. A GET is not the route.
    let response = service.get(CLAIM).send().await.unwrap();
    assert_eq!(response.status(), 405);
}

#[tokio::test]
async fn nothing_is_claimed_before_a_send_time_is_saved_even_when_the_digest_has_something_to_say()
{
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let first = Service::start(&data, preview());
    let project = first.project(&dir.path().join("project"), true).await;
    let thread = first.thread(&project, "codex").await;
    first.stop().await;

    let store = Store::open(&data.join("orbyn.sqlite3"), "fixture").unwrap();
    let task = seed_task(&store);
    store.add_crew_run(&task, &thread, "member-01").unwrap();
    let record: MergeRecord =
        fixtures::merge_record(&task, "/no/such/repo", "main", "A Crew merge.");
    store.add_crew_merge(&record).unwrap();
    drop(store);

    let service = Service::start(&data, preview());
    // The merge is in the digest's window, so the digest is not quiet, and still no offset is stored.
    let digest = service.json("/api/crew/autopilot/digest").await;
    assert_eq!(digest["merged_count"], 1, "{digest}");
    assert_not_claimed(&claim(&service).await);
    assert_not_claimed(&claim(&service).await);

    // The refusals did not use the day up: once a send time is saved the first claim is given.
    save_schedule(&service, 0).await;
    let given = claim(&service).await;
    assert_eq!(given["claimed"], true, "{given}");
}

#[tokio::test]
async fn the_claim_is_local_class_and_hidden_without_crew_preview() {
    let dir = TempDir::new();

    // With the desktop shell's key enforced, a person write is refused without it and the claim, a `local` route, answers
    // the service token alone.
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--parent-stdin".into()],
            env: vec![
                ("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()),
                ("ORBYN_CREW_PREVIEW".into(), "1".into()),
            ],
        },
    );
    let key = service.person_key.clone().expect("the shell gets a key");
    let refused = service
        .post(SCHEDULE)
        .json(&json!({ "time": "00:00", "utc_offset_minutes": 0 }))
        .send()
        .await
        .unwrap();
    let status = refused.status().as_u16();
    let body: Value = refused.json().await.unwrap();
    assert_eq!(
        (status, body["code"].as_str()),
        (403, Some("person_required")),
        "{body}"
    );
    assert_not_claimed(&claim(&service).await);

    // A call with no credential at all is not the service's.
    let anonymous = service
        .client
        .post(format!("{}{CLAIM}", service.url))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);

    // The key opens the person write; the claim is still the token's.
    let saved = service
        .post(SCHEDULE)
        .header(PERSON_HEADER, &key)
        .json(&json!({ "time": "00:00", "utc_offset_minutes": 0 }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    service.stop().await;

    // Crew Preview off: the route is not there.
    let off = Service::start(
        &dir.path().join("off"),
        Options {
            env: vec![("ORBYN_CREW_PREVIEW".into(), "0".into())],
            ..Options::default()
        },
    );
    let response = off.post(CLAIM).send().await.unwrap();
    assert_eq!(response.status(), 404);
}

/// A remote viewer reads; only the person at the computer the app runs on claims.
#[tokio::test]
async fn a_remote_viewer_is_refused_local_only() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--remote".into(), "--tls-terminated".into()],
            env: vec![
                ("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "1".into()),
                ("ORBYN_CREW_PREVIEW".into(), "1".into()),
            ],
        },
    );
    let access_key = service
        .access_key
        .clone()
        .expect("a remote start shows the access key");
    let session = service
        .client
        .post(format!("{}/auth/session", service.url))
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

    let response = service
        .client
        .post(format!("{}{CLAIM}", service.url))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        (status, body["code"].as_str()),
        (403, Some("local_only")),
        "{body}"
    );
}
