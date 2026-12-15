use super::*;
use crate::http::ApiFailure;
use crate::http::access::Access;
use axum::Router;
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::routing::any;
use std::sync::Arc;

/// Every enforced route behind a stub handler that does nothing: the layer refuses a request with no key or a wrong one and
/// lets the right key through, for routes that must never be called for real in a test (updates, workspace, engines).
#[tokio::test]
async fn the_layer_guards_every_enforced_route() {
    let access = Arc::new(Access::new("secret", Vec::new(), None).with_person_key(Some("the-key")));
    let mut router = Router::new();
    // One route per path: a path with several enforced methods would merge two `any` fallbacks.
    let paths: std::collections::BTreeSet<&str> = ENFORCED.iter().map(|(_, path)| *path).collect();
    for path in paths {
        router = router.route(path, any(|| async { StatusCode::NO_CONTENT }));
    }
    let router = router.route_layer(from_fn_with_state(access, require_person));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    let client = reqwest::Client::new();
    for (method, path) in ENFORCED {
        let uri = format!("{base}{}", path.replace(['{', '}'], ""));
        for (key, want) in [(None, 403), (Some("wrong"), 403), (Some("the-key"), 204)] {
            let mut request = client.request(
                reqwest::Method::from_bytes(method.as_bytes()).unwrap(),
                &uri,
            );
            if let Some(key) = key {
                request = request.header("x-orbyn-person", key);
            }
            let status = request.send().await.unwrap().status().as_u16();
            assert_eq!(status, want, "{method} {path} with {key:?}");
        }
    }
}

use crate::http::access::{CallerClass, PersonRefusal, REFUSAL_WINDOW};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

type Rows = Arc<Mutex<Vec<PersonRefusal>>>;

/// A stub router over every enforced route, with the refusal audit going to `rows` (or failing) and a clock the test moves.
async fn audited(key: Option<&str>, fail: bool) -> (String, Rows, Arc<AtomicU64>, Arc<Access>) {
    let rows: Rows = Arc::default();
    let offset = Arc::new(AtomicU64::new(0));
    let base = Instant::now();
    let sink_rows = rows.clone();
    let clock_offset = offset.clone();
    let access = Arc::new(
        Access::new("secret", Vec::new(), None)
            .with_person_key(key)
            .with_refusal_audit_clock(
                Arc::new(move |refusal| {
                    if fail {
                        return Err("disk full".to_owned());
                    }
                    sink_rows.lock().unwrap().push(refusal.clone());
                    Ok(())
                }),
                Arc::new(move || base + Duration::from_secs(clock_offset.load(Ordering::SeqCst))),
            ),
    );
    let mut router = Router::new();
    let paths: std::collections::BTreeSet<&str> = ENFORCED.iter().map(|(_, path)| *path).collect();
    for path in paths {
        router = router.route(path, any(|| async { StatusCode::NO_CONTENT }));
    }
    let router = router.route_layer(from_fn_with_state(access.clone(), require_person));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    (url, rows, offset, access)
}

const ANSWER: &str = "/api/questions/{id}/answer";

async fn post(base: &str, path: &str, origin: bool) -> reqwest::Response {
    let mut request = reqwest::Client::new()
        .post(format!("{base}{path}"))
        .header("authorization", "Bearer secret-service-token")
        .header("x-secret-header", "header-secret")
        .body("body-secret");
    if origin {
        request = request.header("origin", "http://127.0.0.1:5391");
    }
    request.send().await.unwrap()
}

#[tokio::test]
async fn a_refused_person_call_writes_one_row_with_the_pattern_and_nothing_secret() {
    let (base, rows, _, _) = audited(Some("the-key"), false).await;
    let response = post(&base, "/api/questions/q-123/answer?x=1", false).await;
    assert_eq!(response.status().as_u16(), 403);
    let rows = rows.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].method.as_str(), rows[0].route.as_str()),
        ("POST", ANSWER)
    );
    assert_eq!(rows[0].caller, CallerClass::ServiceToken);
    assert_eq!(rows[0].code, "person_required");
    let text = format!("{:?}", rows[0]);
    for secret in [
        "q-123",
        "x=1",
        "secret-service-token",
        "header-secret",
        "body-secret",
    ] {
        assert!(!text.contains(secret), "{secret} leaked into {text}");
    }
}

#[tokio::test]
async fn a_service_with_no_shell_records_desktop_required() {
    let (base, rows, _, _) = audited(None, false).await;
    assert_eq!(
        post(&base, "/api/questions/q/answer", false).await.status(),
        403
    );
    assert_eq!(rows.lock().unwrap()[0].code, "desktop_required");
}

#[tokio::test]
async fn the_right_key_and_a_local_route_write_no_row() {
    let (base, rows, _, _) = audited(Some("the-key"), false).await;
    let response = reqwest::Client::new()
        .post(format!("{base}/api/questions/q/answer"))
        .header("x-orbyn-person", "the-key")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 204);
    assert!(rows.lock().unwrap().is_empty());
}

#[tokio::test]
async fn repeats_inside_a_minute_coalesce_and_a_new_minute_or_route_or_class_writes_again() {
    let (base, rows, offset, _) = audited(Some("the-key"), false).await;
    for _ in 0..5 {
        assert_eq!(
            post(&base, "/api/questions/a/answer", false).await.status(),
            403
        );
    }
    assert_eq!(rows.lock().unwrap().len(), 1, "a loop writes one row");
    offset.store(REFUSAL_WINDOW.as_secs() - 1, Ordering::SeqCst);
    post(&base, "/api/questions/b/answer", false).await;
    assert_eq!(rows.lock().unwrap().len(), 1, "still inside the minute");
    // Another route, and the same route from a browser, each get a row of their own.
    post(&base, "/api/questions/a/dismiss", false).await;
    post(&base, "/api/questions/a/answer", true).await;
    assert_eq!(rows.lock().unwrap().len(), 3);
    offset.store(REFUSAL_WINDOW.as_secs() + 1, Ordering::SeqCst);
    post(&base, "/api/questions/a/answer", false).await;
    let rows = rows.lock().unwrap();
    assert_eq!(rows.len(), 4, "a new minute writes again");
    assert_eq!(rows[2].caller, CallerClass::Browser);
}

#[tokio::test]
async fn the_memory_of_refusals_stays_bounded() {
    let (_, rows, _, access) = audited(Some("the-key"), false).await;
    for n in 0..5000 {
        access.audit_person_refusal("POST", &format!("/r/{n}"), None, CallerClass::ServiceToken);
    }
    assert!(rows.lock().unwrap().len() <= 1024);
}

/// The status and `code` a refused `person_check_field` answers with.
fn refusal_code(result: Result<(), ApiFailure>) -> (u16, String) {
    use axum::response::IntoResponse;
    let response = result.expect_err("the call is refused").into_response();
    let status = response.status().as_u16();
    let body =
        futures_util::FutureExt::now_or_never(axum::body::to_bytes(response.into_body(), 4096))
            .expect("body is ready")
            .expect("body reads");
    let json: serde_json::Value = serde_json::from_slice(&body).expect("json body");
    (status, json["code"].as_str().expect("code").to_owned())
}

#[tokio::test]
async fn a_handler_level_refusal_is_audited_by_field_and_a_failed_write_still_refuses() {
    let headers = axum::http::HeaderMap::new();
    let (_, rows, offset, access) = audited(Some("the-key"), false).await;
    for _ in 0..3 {
        let refused = access.person_check_field(&headers, "POST", "/r/{id}", "resume");
        assert_eq!(refusal_code(refused), (403, "person_required".to_owned()));
    }
    let _ = access.person_check_field(&headers, "POST", "/r/{id}", "worktree");
    access.audit_person_refusal("POST", "/r/{id}", None, CallerClass::ServiceToken);
    {
        let rows = rows.lock().unwrap();
        let fields: Vec<_> = rows.iter().map(|row| row.field).collect();
        assert_eq!(fields, [Some("resume"), Some("worktree"), None]);
    }
    offset.store(REFUSAL_WINDOW.as_secs() + 1, Ordering::SeqCst);
    let _ = access.person_check_field(&headers, "POST", "/r/{id}", "resume");
    assert_eq!(rows.lock().unwrap().len(), 4);

    let (_, rows, _, failing) = audited(Some("the-key"), true).await;
    let refused = failing.person_check_field(&headers, "POST", "/r/{id}", "resume");
    assert_eq!(
        refusal_code(refused),
        (403, "person_required".to_owned()),
        "a failed audit write still refuses"
    );
    assert!(rows.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_failed_audit_write_still_answers_403() {
    let (base, rows, _, _) = audited(Some("the-key"), true).await;
    let response = post(&base, "/api/questions/q/answer", false).await;
    assert_eq!(response.status().as_u16(), 403);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["code"], "person_required");
    assert!(rows.lock().unwrap().is_empty());
}
