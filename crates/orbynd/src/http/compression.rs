//! Bounded gzip compression for `/api/*` JSON responses, never buffering streams.

use std::io::Write;

use axum::body::{Body, HttpBody};
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse as _, Response};
use flate2::{Compression, write::GzEncoder};

const MIN_COMPRESS_BYTES: usize = 1024;
const MAX_COMPRESS_BYTES: usize = 64 * 1024 * 1024;

pub async fn compress_json(request: Request, next: Next) -> Response {
    let is_api = request.uri().path().starts_with("/api/");
    let wants = is_api && request.method() != Method::HEAD && accepts_gzip(request.headers());
    let mut res = next.run(request).await;
    if !is_api || !is_json(&res) {
        return res;
    }
    let has_vary = res
        .headers()
        .get_all(header::VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|v| v == "*" || v.eq_ignore_ascii_case("accept-encoding"));
    if !has_vary {
        res.headers_mut()
            .append(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    }
    let compressible_len = res
        .body()
        .size_hint()
        .exact()
        .is_some_and(|n| (MIN_COMPRESS_BYTES as u64..=MAX_COMPRESS_BYTES as u64).contains(&n));
    if !wants || !compressible_len {
        return res;
    }
    let (mut parts, body) = res.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, MAX_COMPRESS_BYTES).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    let Ok(encoded) = enc.write_all(&bytes).and_then(|()| enc.finish()) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    if encoded.len() >= bytes.len() {
        return Response::from_parts(parts, Body::from(bytes));
    }
    parts.headers.remove(header::TRANSFER_ENCODING);
    parts
        .headers
        .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    if let Some(tag) = parts
        .headers
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|t| !t.starts_with("W/"))
        .map(|t| format!("W/{t}"))
        && let Ok(val) = HeaderValue::from_str(&tag)
    {
        parts.headers.insert(header::ETAG, val);
    }
    match HeaderValue::from_str(&encoded.len().to_string()) {
        Ok(len) => {
            parts.headers.insert(header::CONTENT_LENGTH, len);
        }
        Err(_) => {
            parts.headers.remove(header::CONTENT_LENGTH);
        }
    }
    Response::from_parts(parts, Body::from(encoded))
}

fn is_json(r: &Response) -> bool {
    let s = r.status();
    s.is_success()
        && !matches!(
            s,
            StatusCode::NO_CONTENT | StatusCode::RESET_CONTENT | StatusCode::PARTIAL_CONTENT
        )
        && !r.headers().contains_key(header::CONTENT_ENCODING)
        && r.headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| {
                let m = ct.split(';').next().unwrap_or_default().trim();
                m.eq_ignore_ascii_case("application/json")
                    || (m.len() >= 5 && m.as_bytes()[m.len() - 5..].eq_ignore_ascii_case(b"+json"))
            })
}

fn accepts_gzip(headers: &HeaderMap) -> bool {
    let (mut gzip, mut wild) = (None, None);
    for text in headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
    {
        for item in text.split(',') {
            let mut parts = item.split(';');
            let name = parts.next().unwrap_or_default().trim();
            let refused = parts.any(|p| {
                p.trim().split_once('=').is_some_and(|(k, v)| {
                    k.trim().eq_ignore_ascii_case("q")
                        && v.trim()
                            .parse::<f32>()
                            .ok()
                            .is_none_or(|q| !q.is_finite() || q <= 0.0 || q > 1.0)
                })
            });
            let q = u8::from(!refused);
            if name.eq_ignore_ascii_case("gzip") {
                gzip = Some(gzip.map_or(q, |old: u8| old.min(q)));
            } else if name == "*" {
                wild = Some(wild.map_or(q, |old: u8| old.min(q)));
            }
        }
    }
    gzip.or(wild) == Some(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::{Body, Bytes},
        http::StatusCode,
        middleware::from_fn,
        response::sse::{Event, Sse},
        routing::get,
    };
    use flate2::read::GzDecoder;
    use futures_util::{StreamExt, stream};
    use std::{
        convert::Infallible,
        future::{IntoFuture, ready},
        io::Read,
        time::Duration,
    };

    #[tokio::test]
    async fn large_api_json_is_gzipped_and_sse_is_unbuffered() {
        let payload = serde_json::json!({ "items": vec!["orbyn-compression-payload"; 128] });
        let expected = payload.clone();
        let app = Router::new()
            .route("/api/test", get(move || async move { axum::Json(payload) }))
            .route(
                "/api/events",
                get(|| async {
                    Sse::new(
                        stream::once(ready(Ok::<_, Infallible>(Event::default().data("first"))))
                            .chain(stream::pending()),
                    )
                }),
            )
            .layer(from_fn(super::compress_json));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(axum::serve(listener, app).into_future());
        let client = reqwest::Client::builder().no_gzip().build().unwrap();

        let resp = client
            .get(format!("http://{addr}/api/test"))
            .header("accept-encoding", "gzip")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.headers()["content-encoding"], "gzip");
        assert_eq!(resp.headers()["vary"], "Accept-Encoding");
        let wire = resp.bytes().await.unwrap();
        let mut out = String::new();
        GzDecoder::new(&wire[..]).read_to_string(&mut out).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&out).unwrap(),
            expected
        );

        let mut sse = client
            .get(format!("http://{addr}/api/events"))
            .header("accept-encoding", "gzip")
            .send()
            .await
            .unwrap();
        assert_eq!(sse.status(), StatusCode::OK);
        assert!(!sse.headers().contains_key("content-encoding"));
        let first = tokio::time::timeout(Duration::from_secs(2), sse.chunk())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(&first).contains("first"));
        srv.abort();
    }

    #[tokio::test]
    async fn compression_edge_cases_and_accept_encoding_matrix() {
        let large = vec![b'a'; 2048];
        let app = Router::new()
            .route(
                "/api/etag",
                get(move || async move {
                    (
                        [
                            (header::CONTENT_TYPE, "application/problem+JSON"),
                            (header::ETAG, "\"strong\""),
                            (header::VARY, "Origin"),
                        ],
                        large,
                    )
                }),
            )
            .route(
                "/api/small",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "application/json")],
                        "{\"ok\":true}",
                    )
                }),
            )
            .route("/api/204", get(|| async { StatusCode::NO_CONTENT }))
            .route(
                "/api/304",
                get(|| async {
                    (
                        StatusCode::NOT_MODIFIED,
                        [(header::CONTENT_TYPE, "application/json")],
                    )
                }),
            )
            .route(
                "/api/stream",
                get(|| async {
                    let s = stream::once(ready(Ok::<_, Infallible>(Bytes::from_static(b"chunk"))))
                        .chain(stream::pending());
                    (
                        [(header::CONTENT_TYPE, "application/json")],
                        Body::from_stream(s),
                    )
                }),
            )
            .route(
                "/api/huge",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "application/json")],
                        vec![b'a'; MAX_COMPRESS_BYTES + 1],
                    )
                }),
            )
            .layer(from_fn(super::compress_json));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(axum::serve(listener, app).into_future());
        let client = reqwest::Client::builder().no_gzip().build().unwrap();
        let url = |p: &str| format!("http://{addr}{p}");

        for bad in ["gzip;q=0", "gzip;q=NaN", "identity", "gzip;q=1.5"] {
            let r = client
                .get(url("/api/etag"))
                .header("accept-encoding", bad)
                .send()
                .await
                .unwrap();
            assert!(!r.headers().contains_key("content-encoding"), "{bad}");
        }
        assert!(
            !client
                .get(url("/api/etag"))
                .send()
                .await
                .unwrap()
                .headers()
                .contains_key("content-encoding")
        );

        let br = client
            .get(url("/api/etag"))
            .header("accept-encoding", "br, gzip")
            .send()
            .await
            .unwrap();
        assert_eq!(br.headers()["content-encoding"], "gzip");
        assert_eq!(br.headers()["etag"], "W/\"strong\"");
        let varies: Vec<_> = br
            .headers()
            .get_all("vary")
            .iter()
            .map(|v| v.to_str().unwrap())
            .collect();
        assert_eq!(varies, vec!["Origin", "Accept-Encoding"]);

        let head = client
            .head(url("/api/etag"))
            .header("accept-encoding", "gzip")
            .send()
            .await
            .unwrap();
        assert!(!head.headers().contains_key("content-encoding"));
        assert!(
            head.headers()
                .get_all("vary")
                .iter()
                .any(|v| v == "Accept-Encoding")
        );

        let mut st = client
            .get(url("/api/stream"))
            .header("accept-encoding", "gzip")
            .send()
            .await
            .unwrap();
        assert_eq!(st.status(), StatusCode::OK);
        assert!(!st.headers().contains_key("content-encoding"));
        let chunk = tokio::time::timeout(Duration::from_secs(2), st.chunk())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(&chunk[..], b"chunk");

        for (p, code) in [
            ("/api/small", StatusCode::OK),
            ("/api/204", StatusCode::NO_CONTENT),
            ("/api/304", StatusCode::NOT_MODIFIED),
            ("/api/huge", StatusCode::OK),
        ] {
            let r = client
                .get(url(p))
                .header("accept-encoding", "gzip")
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), code, "{p}");
            assert!(!r.headers().contains_key("content-encoding"), "{p}");
        }
        srv.abort();
    }
}
