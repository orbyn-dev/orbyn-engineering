//! Shared HTTP ETag matching and bounded static UI ETag cache.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};

use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};

use crate::routes::precompressed::{Negotiated, file_meta};

const MAX_ETAG_CACHE: usize = 512;
type CacheKey = (PathBuf, u8, u128, u64);
type CacheVal = (String, usize, Option<&'static str>);
type EtagCache = (HashMap<CacheKey, CacheVal>, VecDeque<CacheKey>);
static CACHE: LazyLock<RwLock<EtagCache>> = LazyLock::new(RwLock::default);

pub fn matches_if_none_match(headers: &HeaderMap, etag: &str) -> bool {
    let target = etag.strip_prefix("W/").unwrap_or(etag);
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|v| v == "*" || v.strip_prefix("W/").unwrap_or(v) == target)
}

pub(crate) fn hex_digest(bytes: &[u8], n: usize) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes)[..n]
        .iter()
        .fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

pub async fn ui_lookup(
    target: &Path,
    neg: Option<&Negotiated>,
    try_gzip: bool,
    id_q: u16,
) -> (Option<CacheKey>, Option<CacheVal>) {
    let key = if let Some(neg) = neg {
        let kind = u8::from(neg.encoding != "br") + 1;
        neg.mtime_ns.map(|ns| (neg.path.clone(), kind, ns, neg.len))
    } else {
        let kind = if !try_gzip { 0 } else { 3 + u8::from(id_q > 0) };
        file_meta(target)
            .await
            .map(|(ns, len)| (target.to_path_buf(), kind, ns, len))
    };
    let hit = key
        .as_ref()
        .and_then(|k| CACHE.read().unwrap().0.get(k).cloned());
    (key, hit)
}

pub fn ui_hit(
    headers: &HeaderMap,
    method: &Method,
    hit: &CacheVal,
    ct: &'static str,
    cc: &'static str,
    csp: &'static str,
) -> Option<Response> {
    let resp = if matches_if_none_match(headers, &hit.0) {
        StatusCode::NOT_MODIFIED.into_response()
    } else if *method == Method::HEAD {
        let mut r = StatusCode::OK.into_response();
        if let Ok(v) = HeaderValue::from_str(&hit.1.to_string()) {
            r.headers_mut().insert(header::CONTENT_LENGTH, v);
        }
        r
    } else {
        return None;
    };
    Some(apply_ui_headers(resp, ct, cc, csp, &hit.0, hit.2))
}

pub fn apply_ui_headers(
    mut resp: Response,
    ct: &'static str,
    cc: &'static str,
    csp: &'static str,
    etag: &str,
    enc: Option<&'static str>,
) -> Response {
    let h = resp.headers_mut();
    h.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    if let Some(enc) = enc {
        h.insert(header::CONTENT_ENCODING, HeaderValue::from_static(enc));
    }
    if let Ok(v) = HeaderValue::from_str(etag) {
        h.insert(header::ETAG, v);
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cc));
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(csp),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    resp
}

pub fn ui_finish(
    key: Option<CacheKey>,
    hit: Option<CacheVal>,
    bytes: &[u8],
    enc: Option<&'static str>,
) -> String {
    if let Some((tag, len, e)) = hit
        && len == bytes.len()
        && e == enc
    {
        return tag;
    }
    let tag = format!("\"{}\"", hex_digest(bytes, 32));
    if let Some(key) = key {
        let mut c = CACHE.write().unwrap();
        if !c.0.contains_key(&key) {
            while c.1.len() >= MAX_ETAG_CACHE {
                if let Some(old) = c.1.pop_front() {
                    c.0.remove(&old);
                }
            }
            c.1.push_back(key.clone());
        }
        c.0.insert(key, (tag.clone(), bytes.len(), enc));
    }
    tag
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{AppState, access::Access};
    use crate::routes::ui::{read_observer::WATCH, serve};
    use axum::{body::Body, extract::State, http::Request};
    use orbyn_core::{Core, CoreConfig};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn ui_etag_cache_bounded_and_avoids_rereads() {
        let p = std::env::temp_dir().join(format!("orbyn-etag-{}", orbyn_core::util::new_id()));
        std::fs::create_dir_all(&p).unwrap();
        let tmp = Tmp(orbyn_core::util::canonicalize(&p).unwrap());
        for i in 0..(MAX_ETAG_CACHE + 8) {
            ui_finish(
                Some((tmp.0.join(format!("{i}.js")), 0, 1, 5)),
                None,
                b"hello",
                None,
            );
        }
        assert!(CACHE.read().unwrap().0.len() <= MAX_ETAG_CACHE);

        let ui = tmp.0.join("ui");
        std::fs::create_dir_all(ui.join("assets")).unwrap();
        let js = ui.join("assets/bundle.js");
        std::fs::write(&js, b"console.log('cached');").unwrap();
        let mut cfg = CoreConfig::new(tmp.0.join("data"), "http://127.0.0.1:1".into());
        cfg.engines.known_engine_ids = Some(Vec::new());
        cfg.engines.lookup_latest = false;
        let state = AppState {
            core: Arc::new(Core::open(cfg).unwrap()),
            claude_auth: Arc::new(
                orbyn_core::agents::driver::claude::account::auth::ClaudeAuthManager::new(),
            ),
            access: Arc::new(Access::new("token", vec![], None)),
            remote: false,
            ui_dir: Some(ui),
            images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
        };

        let reads = Arc::new(AtomicUsize::new(0));
        *WATCH.lock().unwrap() = Some((js, reads.clone()));
        let uget = |m, inm: Option<&str>| {
            let mut b = Request::builder().method(m).uri("/assets/bundle.js");
            if let Some(t) = inm {
                b = b.header(header::IF_NONE_MATCH, t);
            }
            serve(State(state.clone()), b.body(Body::empty()).unwrap())
        };
        let r1 = uget(Method::GET, None).await;
        let tag = r1.headers()[header::ETAG].to_str().unwrap().to_owned();
        assert_eq!(
            uget(Method::GET, Some(&tag)).await.status(),
            StatusCode::NOT_MODIFIED
        );
        let head = uget(Method::HEAD, None).await;
        assert_eq!(
            head.headers()[header::CONTENT_LENGTH].to_str().unwrap(),
            "22"
        );
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        *WATCH.lock().unwrap() = None;
    }
}
