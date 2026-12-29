use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use orbyn_core::conversation::renders::{is_image_name, is_render_id};

use crate::http::ApiFailure;

use super::Access;
use super::session::host_name;

pub(super) fn origin_matches(origin: &str, host: &str) -> bool {
    origin
        .split_once("://")
        .is_some_and(|(_, authority)| authority.eq_ignore_ascii_case(host))
}

/// Applies to every route, static files and MCP included.
pub async fn guard_origin(
    State(access): State<Arc<Access>>,
    request: Request<Body>,
    next: Next,
) -> Result<Response, ApiFailure> {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .or_else(|| {
            request
                .uri()
                .authority()
                .map(|authority| authority.as_str())
        });
    let Some(host) = host.filter(|host| access.host_allowed(host)) else {
        return Err(ApiFailure::forbidden(
            "host_not_allowed",
            "This host is not allowed.",
        ));
    };
    let origin = request.headers().get(header::ORIGIN).cloned();
    // Reject browser preflights too, before the desktop CORS shortcut.
    if request.uri().path() == crate::routes::planner::PROGRESS && origin.is_some() {
        return Err(ApiFailure::forbidden(
            "origin_not_allowed",
            "This origin is not allowed.",
        ));
    }
    let native = access.desktop
        && matches!(host_name(host), "127.0.0.1" | "localhost" | "[::1]")
        && origin
            .as_ref()
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| matches!(value, "tauri://localhost" | "http://tauri.localhost"));
    if let Some(origin) = &origin
        && !native
        && !origin
            .to_str()
            .is_ok_and(|origin| origin_matches(origin, host))
    {
        return Err(ApiFailure::forbidden(
            "origin_not_allowed",
            "This origin is not allowed.",
        ));
    }
    if native && request.method() == Method::OPTIONS {
        if !native_preflight(&request) {
            return Err(ApiFailure::forbidden(
                "origin_not_allowed",
                "This request is not allowed.",
            ));
        }
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NO_CONTENT;
        native_headers(response.headers_mut(), origin.expect("native origin"));
        response.headers_mut().insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, HEAD, POST, PUT, PATCH, DELETE"),
        );
        response.headers_mut().insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static(NATIVE_HEADERS),
        );
        return Ok(response);
    }
    let mut response = next.run(request).await;
    if native {
        native_headers(response.headers_mut(), origin.expect("native origin"));
    }
    Ok(response)
}

/// The headers a desktop page may send across origins. `x-orbyn-confirm` carries the nonce a
/// confirmed account action, or a held command the person approved in the desktop app, sends back; allowing the header grants
/// nothing alone, the nonce is still checked by the account guard or the core's presence grant. `x-orbyn-person` carries the
/// person key a `Person` route checks (`routes/classes.rs`); the key is checked there, not by being allowed here.
const NATIVE_HEADERS: &str = "authorization, content-type, accept, last-event-id, range, if-range, if-none-match, x-orbyn-confirm, x-orbyn-person, idempotency-key, x-orbyn-expected-mode";

fn native_preflight(request: &Request<Body>) -> bool {
    let path = request.uri().path();
    if !(path.starts_with("/api/") || path.starts_with("/ws/")) {
        return false;
    }
    let method = request
        .headers()
        .get(header::ACCESS_CONTROL_REQUEST_METHOD)
        .and_then(|value| value.to_str().ok());
    if !matches!(
        method,
        Some("GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE")
    ) {
        return false;
    }
    request
        .headers()
        .get(header::ACCESS_CONTROL_REQUEST_HEADERS)
        .is_none_or(|value| {
            value.to_str().is_ok_and(|text| {
                text.split(',').all(|name| {
                    NATIVE_HEADERS
                        .split(',')
                        .any(|allowed| allowed.trim().eq_ignore_ascii_case(name.trim()))
                })
            })
        })
}

fn native_headers(headers: &mut HeaderMap, origin: HeaderValue) {
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    headers.append(header::VARY, HeaderValue::from_static("Origin"));
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("content-range, accept-ranges, etag, content-disposition"),
    );
}

/// Applies to `/api`, `/agui` and `/ws`.
pub async fn require_auth(
    State(access): State<Arc<Access>>,
    request: Request<Body>,
    next: Next,
) -> Result<Response, ApiFailure> {
    if authorized(&access, &request) {
        Ok(next.run(request).await)
    } else {
        Err(ApiFailure::unauthorized())
    }
}

pub(super) fn authorized(access: &Access, request: &Request<Body>) -> bool {
    let bearer = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    if bearer.is_some_and(|token| access.token_valid(token)) {
        return true;
    }
    if access.cookie_valid(request.headers()) {
        return true;
    }
    // Browsers cannot set headers on EventSource, WebSocket, an iframe or an image
    // or video element, so only those read routes take a credential in the URL.
    let path = request.uri().path();
    let render = render_path(path);
    let streaming = matches!(*request.method(), Method::GET | Method::HEAD)
        && (path.starts_with("/ws/")
            || path.ends_with("/events")
            || path.ends_with("/files/raw")
            || path == "/api/media/image"
            || render.is_some()
            || project_image_read(path));
    if !streaming {
        return false;
    }
    if query_param(request, "token").is_some_and(|token| access.token_valid(token)) {
        return true;
    }
    // A published page runs in a frame, its scripts can read its own URL, and that URL
    // must never carry the service token. `?render=` is a capability for exactly one
    // render instead, and it opens nothing but that render's page and its images: any
    // other path, another render or another thread is refused here, and core still has
    // to find a folder whose stored digest matches.
    let Some((thread, render_id)) = render else {
        return false;
    };
    let Some(capability) = query_param(request, "render") else {
        return false;
    };
    access
        .frames
        .as_ref()
        .is_some_and(|frames| frames(thread, render_id, capability))
}

/// The thread and render a published page's read path names, or `None` for anything
/// else. Only the page route and the image route with a name this service writes are
/// reads of a render; publishing one is a `POST` on the folder and never is.
fn render_path(path: &str) -> Option<(&str, &str)> {
    let tail = path.strip_prefix("/api/threads/")?;
    let parts: Vec<&str> = tail.split('/').collect();
    match *parts.as_slice() {
        [thread, "renders", render] if !thread.is_empty() && is_render_id(render) => {
            Some((thread, render))
        }
        [thread, "renders", render, file]
            if !thread.is_empty() && is_render_id(render) && is_image_name(file) =>
        {
            Some((thread, render))
        }
        _ => None,
    }
}

/// Image elements may address only these registered-project image capabilities.
fn project_image_read(path: &str) -> bool {
    let Some(tail) = path.strip_prefix("/api/projects/") else {
        return false;
    };
    let mut parts = tail.split('/');
    matches!((parts.next(), parts.next(), parts.next(), parts.next()),
        (Some(id), Some("icon" | "images"), Some("raw"), None) if !id.is_empty())
}

/// One value from the query string, exactly as written. A token is hex, so it needs
/// no decoding, and an encoded spelling simply fails to match.
fn query_param<'a>(request: &'a Request<Body>, name: &str) -> Option<&'a str> {
    let prefix = format!("{name}=");
    request
        .uri()
        .query()?
        .split('&')
        .find_map(|pair| pair.strip_prefix(prefix.as_str()))
}

#[test]
fn native_preflight_accepts_send_guards_and_rejects_unknown_headers() {
    let allowed = |names: &str| {
        let request = Request::builder()
            .uri("/api/threads/example/runs")
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
            .header(header::ACCESS_CONTROL_REQUEST_HEADERS, names)
            .body(Body::empty())
            .unwrap();
        native_preflight(&request)
    };
    assert!(allowed(
        "Authorization, Content-Type, Idempotency-Key, X-Orbyn-Expected-Mode"
    ));
    assert!(!allowed("Idempotency-Key, X-Other-Capability"));
}
