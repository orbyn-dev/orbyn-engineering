use std::sync::Arc;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, Method, header};
use orbyn_core::util::sha256_hex;

use crate::http::ApiFailure;

use super::middleware::{authorized, origin_matches};
use super::{Access, PERSON_HEADER};

fn access() -> Access {
    Access::new(
        "secret",
        vec!["box.tailnet.ts.net".into(), "proxy.test:8443".into()],
        Some(sha256_hex(b"key")),
    )
}

#[test]
fn loopback_and_configured_hosts_pass_and_others_fail() {
    let access = access();
    for host in [
        "127.0.0.1:1234",
        "localhost:1",
        "LOCALHOST",
        "[::1]:9",
        "box.tailnet.ts.net:80",
        "proxy.test:8443",
    ] {
        assert!(access.host_allowed(host), "{host}");
    }
    for host in [
        "evil.test",
        "127.0.0.1.evil.test",
        "localhost.evil.test:1",
        "proxy.test:9999",
    ] {
        assert!(!access.host_allowed(host), "{host}");
    }
}

#[test]
fn image_query_tokens_are_only_for_exact_read_routes() {
    let access = access();
    for path in [
        "/api/projects/p/icon/raw",
        "/api/projects/p/images/raw",
        "/api/media/image",
    ] {
        for method in [Method::GET, Method::HEAD] {
            let request = Request::builder()
                .method(method)
                .uri(format!("{path}?token=secret"))
                .body(Body::empty())
                .unwrap();
            assert!(authorized(&access, &request), "{path}");
        }
        let request = Request::builder()
            .method(Method::POST)
            .uri(format!("{path}?token=secret"))
            .body(Body::empty())
            .unwrap();
        assert!(!authorized(&access, &request), "{path}");
    }
    for path in [
        "/api/projects/p/icon/resource",
        "/api/settings/projects/image",
        "/api/projects/p/nested/icon/raw",
        "/api/projects//images/raw",
        "/other/projects/p/icon/raw",
        "/api/media/image/extra",
        "/api/media/images",
    ] {
        let request = Request::builder()
            .uri(format!("{path}?token=secret"))
            .body(Body::empty())
            .unwrap();
        assert!(!authorized(&access, &request), "{path}");
    }
}

#[test]
fn render_query_tokens_are_only_for_reads_of_that_render() {
    let access = access();
    let id = "01jc8xw9kq0000000000000000";
    for path in [
        format!("/api/threads/t1/renders/{id}"),
        format!("/api/threads/t1/renders/{id}/image-1.png"),
    ] {
        for method in [Method::GET, Method::HEAD] {
            let request = Request::builder()
                .method(method)
                .uri(format!("{path}?token=secret"))
                .body(Body::empty())
                .unwrap();
            assert!(authorized(&access, &request), "{path}");
        }
        let published = Request::builder()
            .method(Method::POST)
            .uri(format!("{path}?token=secret"))
            .body(Body::empty())
            .unwrap();
        assert!(!authorized(&access, &published), "{path}");
    }
    for path in [
        "/api/threads/t1/renders".to_owned(),
        "/api/threads/t1/renders/../secret".to_owned(),
        format!("/api/threads/t1/renders/{id}/index.html"),
        format!("/api/threads/t1/renders/{id}/image-1.png/extra"),
        format!("/api/threads//renders/{id}"),
    ] {
        let request = Request::builder()
            .uri(format!("{path}?token=secret"))
            .body(Body::empty())
            .unwrap();
        assert!(!authorized(&access, &request), "{path}");
    }
}

#[test]
fn a_frame_token_opens_its_own_render_and_nothing_else() {
    const ID: &str = "01jc8xw9kq0000000000000000";
    let other = "01jc8xw9kq0000000000000001";
    // Stands in for core: only t1's ID was published with "frame".
    let access = access().with_frames(Arc::new(|thread: &str, render: &str, token: &str| {
        thread == "t1" && render == ID && token == "frame"
    }));
    let call = |method: Method, path: &str, credential: &str| {
        let request = Request::builder()
            .method(method)
            .uri(format!("{path}?{credential}"))
            .body(Body::empty())
            .unwrap();
        authorized(&access, &request)
    };
    for path in [
        format!("/api/threads/t1/renders/{ID}"),
        format!("/api/threads/t1/renders/{ID}/image-1.png"),
    ] {
        for method in [Method::GET, Method::HEAD] {
            assert!(
                call(method.clone(), &path, "render=frame"),
                "{path} {method}"
            );
        }
        // The service token still works where it always did.
        assert!(call(Method::GET, &path, "token=secret"), "{path}");
    }
    for (method, path, credential) in [
        // A wrong token, and no token at all.
        (
            Method::GET,
            format!("/api/threads/t1/renders/{ID}"),
            "render=wrong",
        ),
        (
            Method::GET,
            format!("/api/threads/t1/renders/{ID}"),
            "render=",
        ),
        (Method::GET, format!("/api/threads/t1/renders/{ID}"), "x=1"),
        // Another render of the same thread, and another thread's render id.
        (
            Method::GET,
            format!("/api/threads/t1/renders/{other}"),
            "render=frame",
        ),
        (
            Method::GET,
            format!("/api/threads/t2/renders/{ID}"),
            "render=frame",
        ),
        // A write, a publish, and a file name this service does not write.
        (
            Method::POST,
            format!("/api/threads/t1/renders/{ID}"),
            "render=frame",
        ),
        (
            Method::POST,
            "/api/threads/t1/renders".to_owned(),
            "render=frame",
        ),
        (
            Method::GET,
            format!("/api/threads/t1/renders/{ID}/index.html"),
            "render=frame",
        ),
        (
            Method::GET,
            format!("/api/threads/t1/renders/{ID}/frame.sha256"),
            "render=frame",
        ),
        // The same token anywhere else.
        (Method::GET, "/api/settings".to_owned(), "render=frame"),
        (
            Method::GET,
            "/api/threads/t1/files/raw".to_owned(),
            "render=frame",
        ),
        (
            Method::GET,
            "/api/projects/p/icon/raw".to_owned(),
            "render=frame",
        ),
        (Method::GET, "/ws/threads/t1".to_owned(), "render=frame"),
        // The service token is not a frame token.
        (
            Method::GET,
            format!("/api/threads/t1/renders/{ID}"),
            "render=secret",
        ),
    ] {
        assert!(
            !call(method.clone(), &path, credential),
            "{method} {path} {credential}"
        );
    }
}

#[test]
fn a_frame_token_opens_nothing_when_core_is_not_wired_in() {
    const ID: &str = "01jc8xw9kq0000000000000000";
    let access = access();
    let request = Request::builder()
        .uri(format!("/api/threads/t1/renders/{ID}?render=frame"))
        .body(Body::empty())
        .unwrap();
    assert!(!authorized(&access, &request));
    // The matching service token still opens the same route.
    let request = Request::builder()
        .uri(format!("/api/threads/t1/renders/{ID}?token=secret"))
        .body(Body::empty())
        .unwrap();
    assert!(authorized(&access, &request));
}

#[test]
fn origin_must_match_host_exactly() {
    assert!(origin_matches("http://127.0.0.1:5", "127.0.0.1:5"));
    assert!(!origin_matches("http://127.0.0.1:6", "127.0.0.1:5"));
    assert!(!origin_matches("http://evil.test", "127.0.0.1:5"));
    assert!(!origin_matches("null", "127.0.0.1:5"));
}

#[test]
fn session_needs_the_key_and_is_stored_hashed() {
    let access = access();
    assert!(access.open_session("wrong").is_none());
    let session = access.open_session("key").unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        format!("a=b; orbyn_session={session}").parse().unwrap(),
    );
    assert!(access.cookie_valid(&headers));
    headers.insert(header::COOKIE, "orbyn_session=forged".parse().unwrap());
    assert!(!access.cookie_valid(&headers));
}

#[test]
fn a_credential_is_identified_by_what_was_accepted_not_by_what_the_request_carries() {
    let access = access();
    let (first, second) = (
        access.open_session("key").unwrap(),
        access.open_session("key").unwrap(),
    );
    let cookie = |session: &str, extra: Option<&str>| {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("orbyn_session={session}").parse().unwrap(),
        );
        if let Some(extra) = extra {
            headers.insert(header::AUTHORIZATION, extra.parse().unwrap());
        }
        headers
    };
    let plain = access.credential_id(&cookie(&first, None)).unwrap();
    // A made-up Authorization header beside a valid cookie does not make a new identity.
    assert_eq!(
        access.credential_id(&cookie(&first, Some("junk-1"))),
        Some(plain.clone())
    );
    assert_eq!(
        access.credential_id(&cookie(&first, Some("Bearer not-the-token"))),
        Some(plain.clone())
    );
    assert_ne!(access.credential_id(&cookie(&second, None)), Some(plain));
    assert_eq!(access.credential_id(&cookie("forged", None)), None);
    assert_eq!(access.credential_id(&HeaderMap::new()), None);
}

fn with_person(value: Option<&str>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Some(value) = value {
        headers.insert(PERSON_HEADER, value.parse().unwrap());
    }
    headers
}

fn code(result: Result<(), ApiFailure>) -> Option<String> {
    use axum::response::IntoResponse;
    let failure = result.err()?;
    let body = futures_util::FutureExt::now_or_never(axum::body::to_bytes(
        failure.into_response().into_body(),
        4096,
    ))?
    .ok()?;
    serde_json::from_slice::<serde_json::Value>(&body).ok()?["code"]
        .as_str()
        .map(str::to_owned)
}

#[test]
fn a_person_route_needs_this_launchs_key() {
    let access = access().with_person_key(Some("the-key"));
    assert!(access.person_check(&with_person(Some("the-key"))).is_ok());
    for wrong in [
        None,
        Some(""),
        Some("the-ke"),
        Some("the-keyy"),
        Some("secret"),
    ] {
        assert_eq!(
            code(access.person_check(&with_person(wrong))).as_deref(),
            Some("person_required"),
            "{wrong:?}"
        );
    }
}

#[test]
fn a_socket_upgrade_may_offer_the_key_as_a_subprotocol_and_nothing_else_may() {
    let access = access().with_person_key(Some("the-key"));
    let socket = |protocols: &str, upgrade: bool| {
        let mut headers = HeaderMap::new();
        headers.insert(header::SEC_WEBSOCKET_PROTOCOL, protocols.parse().unwrap());
        if upgrade {
            headers.insert(header::UPGRADE, "websocket".parse().unwrap());
        }
        headers
    };
    assert!(
        access
            .person_check(&socket("orbyn.v1, orbyn.person.the-key", true))
            .is_ok()
    );
    for refused in [
        socket("orbyn.v1, orbyn.person.the-ke", true),
        socket("orbyn.v1", true),
        // The offer counts on an upgrade only, so a plain request cannot use it.
        socket("orbyn.v1, orbyn.person.the-key", false),
    ] {
        assert_eq!(
            code(access.person_check(&refused)).as_deref(),
            Some("person_required")
        );
    }
}

#[test]
fn without_a_shell_there_is_no_key_to_match() {
    let access = access();
    for sent in [None, Some("the-key"), Some("")] {
        assert_eq!(
            code(access.person_check(&with_person(sent))).as_deref(),
            Some("desktop_required"),
            "{sent:?}"
        );
    }
}

#[cfg(debug_assertions)]
#[test]
fn the_development_override_is_the_only_way_through_without_a_key() {
    assert_eq!(
        code(access().person_check(&with_person(None))).as_deref(),
        Some("desktop_required")
    );
    let open = access().with_dev_person_override(true);
    assert!(open.person_check(&with_person(None)).is_ok());
    let off = access().with_dev_person_override(false);
    assert_eq!(
        code(off.person_check(&with_person(None))).as_deref(),
        Some("desktop_required")
    );
}

#[test]
fn local_mode_has_no_sessions() {
    let access = Access::new("secret", Vec::new(), None);
    assert!(access.open_session("anything").is_none());
}

#[test]
fn cookie_attributes_match_the_contract() {
    let cookie = Access::session_cookie("v", false);
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Strict"));
    assert!(!cookie.contains("Secure"));
    assert!(Access::session_cookie("v", true).contains("Secure"));
}
