//! Shared HTTP ETag matching, weak ETag helpers, and bounded static UI ETag cache.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};

use axum::Json;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::http::ApiResult;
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

fn hex_digest(bytes: &[u8], n: usize) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes)[..n]
        .iter()
        .fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

pub fn weak_etag(seed: &str) -> String {
    format!("W/\"{}\"", hex_digest(seed.as_bytes(), 16))
}

pub fn with_weak_etag(mut resp: Response, etag: &str) -> Response {
    if let Ok(v) = HeaderValue::from_str(etag) {
        resp.headers_mut().insert(header::ETAG, v);
    }
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    let has_vary = resp
        .headers()
        .get_all(header::VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|v| v == "*" || v.eq_ignore_ascii_case("accept-encoding"));
    if !has_vary {
        resp.headers_mut()
            .append(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    }
    resp
}

pub fn store_json<T: Serialize>(
    core: &orbyn_core::Core,
    headers: &HeaderMap,
    domain: &str,
    compute: impl FnOnce() -> ApiResult<T>,
) -> ApiResult<Response> {
    let tag = weak_etag(&format!(
        "{domain}:{}:{}",
        core.store_epoch(),
        core.store_write_revision()
    ));
    if matches_if_none_match(headers, &tag) {
        return Ok(with_weak_etag(
            StatusCode::NOT_MODIFIED.into_response(),
            &tag,
        ));
    }
    Ok(with_weak_etag(Json(compute()?).into_response(), &tag))
}

pub fn list_threads(
    core: &orbyn_core::Core,
    headers: &HeaderMap,
    project_id: Option<&str>,
    archived: Option<bool>,
) -> ApiResult<Response> {
    let arch = archived.unwrap_or(false);
    let dom = match project_id {
        Some(id) => format!("t:{arch}:p:{id}"),
        None => format!("t:{arch}:*"),
    };
    store_json(core, headers, &dom, || {
        Ok(core.list_threads(project_id, arch)?)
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
    use std::{
        future::IntoFuture,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn etag_cache_bounded_and_weak_etags_invalidate_on_mutation() {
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

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv =
            tokio::spawn(axum::serve(listener, crate::routes::router(state.clone())).into_future());
        let client = reqwest::Client::new();
        let get = |uri: &str, inm: Option<&str>| {
            let mut r = client
                .get(format!("http://{addr}{uri}"))
                .bearer_auth("token");
            if let Some(t) = inm {
                r = r.header("if-none-match", t);
            }
            async move {
                let res = r.send().await.unwrap();
                let t = res
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_owned();
                let s = res.status().as_u16();
                let vary_ae = res
                    .headers()
                    .get_all("vary")
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .flat_map(|v| v.split(','))
                    .map(str::trim)
                    .any(|v| v.eq_ignore_ascii_case("accept-encoding"));
                assert!(s != 304 || vary_ae, "304 must carry Vary: Accept-Encoding");
                (s, t, res.text().await.unwrap())
            }
        };
        for p in [
            "/api/info",
            "/api/settings",
            "/api/projects",
            "/api/threads",
        ] {
            let (s1, t1, _) = get(p, None).await;
            let (s2, t2, b2) = get(p, Some(&t1)).await;
            assert_eq!((s1, s2, t2, b2.is_empty()), (200, 304, t1, true), "{p}");
        }
        assert_ne!(
            get("/api/threads?archived=false", None).await.1,
            get("/api/threads?archived=true", None).await.1
        );
        assert_ne!(
            get("/api/threads", None).await.1,
            get("/api/threads?project_id=", None).await.1
        );

        let info_t = get("/api/info", None).await.1;
        state
            .core
            .set_preferences(
                None,
                &std::collections::BTreeMap::from([(
                    "default_theme".into(),
                    serde_json::json!("dusk"),
                )]),
            )
            .unwrap();
        let (s, _, b) = get("/api/info", Some(&info_t)).await;
        assert_eq!((s, b.contains("dusk")), (200, true));

        let set_t = get("/api/settings", None).await.1;
        let mut settings = state.core.settings().unwrap();
        settings.title_instructions = Some("Short".into());
        state.core.save_settings(&settings, "user").unwrap();
        assert_eq!(get("/api/settings", Some(&set_t)).await.0, 200);

        let (proj_t, th_t) = (
            get("/api/projects", None).await.1,
            get("/api/threads", None).await.1,
        );
        let repo = tmp.0.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let project = state
            .core
            .store
            .add_project(orbyn_core::store::NewProject {
                path: repo.to_str().unwrap(),
                name: "repo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        assert_eq!(get("/api/projects", Some(&proj_t)).await.0, 200);
        state
            .core
            .store
            .create_thread(orbyn_core::store::NewThread {
                project_id: project.id,
                title: "t".into(),
                engine: "claude".into(),
                model: None,
                cwd: repo.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        assert_eq!(get("/api/threads", Some(&th_t)).await.0, 200);
        srv.abort();
    }
}
