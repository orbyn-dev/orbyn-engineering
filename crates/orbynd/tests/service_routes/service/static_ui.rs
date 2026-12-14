//! Static UI serving: CSP, SPA fallback, precompressed assets and cache validators.

use super::*;

#[tokio::test]
async fn static_ui_has_csp_and_spa_fallback() {
    let dir = TempDir::new();
    let ui = dir.path().join("ui");
    write(&ui.join("index.html"), "<!doctype html><title>app</title>");
    write(&ui.join("assets/app.js"), "console.log(1)");
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--ui-dir".into(), ui.to_string_lossy().into_owned()],
            ..Options::default()
        },
    );
    let client = reqwest::Client::new();
    let page = client
        .get(format!("{}/threads/abc", service.url))
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), 200);
    let csp = page
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(csp.contains("default-src 'self'"));
    assert!(csp.contains("frame-ancestors 'none'"));
    let directive = |name: &str| {
        csp.split(';')
            .map(str::trim)
            .find(|value| value.starts_with(&format!("{name} ")))
            .unwrap()
    };
    assert_eq!(directive("img-src"), "img-src 'self' data:");
    assert_eq!(directive("connect-src"), "connect-src 'self'");
    assert_eq!(directive("script-src"), "script-src 'self'");
    assert_eq!(page.headers()["referrer-policy"], "no-referrer");
    assert_eq!(page.headers()["cache-control"], "no-cache");
    let page_etag = page.headers()["etag"].to_str().unwrap().to_owned();
    assert!(page.text().await.unwrap().contains("<title>app</title>"));
    let not_modified = client
        .get(format!("{}/threads/abc", service.url))
        .header("if-none-match", format!("\"other\", W/{page_etag}"))
        .send()
        .await
        .unwrap();
    assert_eq!(not_modified.status(), 304);
    assert_eq!(not_modified.headers()["etag"], page_etag);
    assert_eq!(not_modified.headers()["cache-control"], "no-cache");
    assert!(
        not_modified
            .headers()
            .contains_key("content-security-policy")
    );
    assert_eq!(not_modified.headers()["referrer-policy"], "no-referrer");
    assert_eq!(not_modified.headers()["x-content-type-options"], "nosniff");
    assert!(not_modified.bytes().await.unwrap().is_empty());
    let wildcard = client
        .get(format!("{}/threads/abc", service.url))
        .header("if-none-match", "*")
        .send()
        .await
        .unwrap();
    assert_eq!(wildcard.status(), 304);
    let script = client
        .get(format!("{}/assets/app.js", service.url))
        .send()
        .await
        .unwrap();
    assert!(
        script.headers()["content-type"]
            .to_str()
            .unwrap()
            .contains("javascript")
    );
    assert_eq!(
        script.headers()["cache-control"],
        "public, max-age=31536000, immutable"
    );
    let script_etag = script.headers()["etag"].to_str().unwrap().to_owned();
    let plain_head = client
        .head(format!("{}/assets/app.js", service.url))
        .send()
        .await
        .unwrap();
    assert_eq!(plain_head.status(), 200);
    assert_eq!(plain_head.headers()["content-length"], "14");
    assert!(plain_head.bytes().await.unwrap().is_empty());
    let head = client
        .head(format!("{}/assets/app.js", service.url))
        .header("if-none-match", &script_etag)
        .send()
        .await
        .unwrap();
    assert_eq!(head.status(), 304);
    assert_eq!(head.headers()["etag"], script_etag);
    assert_eq!(
        head.headers()["cache-control"],
        "public, max-age=31536000, immutable"
    );
    assert!(head.headers().contains_key("content-security-policy"));
    assert!(head.bytes().await.unwrap().is_empty());
    let unmatched = client
        .get(format!("{}/assets/app.js", service.url))
        .header("if-none-match", "\"not-the-etag\"")
        .send()
        .await
        .unwrap();
    assert_eq!(unmatched.status(), 200);
    assert_eq!(unmatched.text().await.unwrap(), "console.log(1)");
    write(&ui.join("assets/app.js"), "console.log(2)");
    let changed = client
        .get(format!("{}/assets/app.js", service.url))
        .header("if-none-match", &script_etag)
        .send()
        .await
        .unwrap();
    assert_eq!(changed.status(), 200);
    assert_ne!(changed.headers()["etag"], script_etag);
    assert_eq!(changed.text().await.unwrap(), "console.log(2)");
    for path in [
        "/assets/missing.js",
        "/assets/missing.css",
        "/%61ssets/missing.js",
        "/assets/%FF.js",
        "/assets%2F%FF.js",
    ] {
        for method in [reqwest::Method::GET, reqwest::Method::HEAD] {
            let response = client
                .request(method.clone(), format!("{}{path}", service.url))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 404, "{method} {path}");
        }
    }
    let missing_api = service.get("/api/nothing").send().await.unwrap();
    assert_eq!(missing_api.status(), 404);
    assert!(!missing_api.headers().contains_key("etag"));
    let body: Value = missing_api.json().await.unwrap();
    assert_eq!(body["code"], "not_found");
}

/// What `web/scripts/precompress.mjs` writes for the body below: brotli and gzip of the
/// same 600 bytes. The service must serve these bytes untouched.
const BROTLI_FIXTURE: &str = "G1cC+I3DuJlbxJtmd5T0ZKm+dNOCmWSwkwoxeEFhoPD8eIcPn75HGTMIRQI=";
const GZIP_FIXTURE: &str =
    "H4sIAAAAAAACCkutKMgvKlFIzs8rLlHITSzKTi1SsFUwtOZKHZUYlSBfAgDjy5AIWAIAAA==";

async fn static_get(
    client: &reqwest::Client,
    url: &str,
    accept: Option<&str>,
) -> reqwest::Response {
    let mut request = client.get(url);
    if let Some(accept) = accept {
        request = request.header("accept-encoding", accept);
    }
    request.send().await.unwrap()
}

#[tokio::test]
async fn static_precompressed_assets_are_served_in_the_encoding_the_client_accepts() {
    let dir = TempDir::new();
    let ui = dir.path().join("ui");
    let identity = "export const marker = 1;\n".repeat(24);
    let brotli = B64.decode(BROTLI_FIXTURE).unwrap();
    let gzip = B64.decode(GZIP_FIXTURE).unwrap();
    write(&ui.join("assets/app-abc123.js"), &identity);
    write_bytes(&ui.join("assets/app-abc123.js.br"), &brotli);
    write_bytes(&ui.join("assets/app-abc123.js.gz"), &gzip);
    // An image is already compressed: a sibling is never written for one, and one that
    // is there must not be served either.
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    write_bytes(&ui.join("assets/logo-abc123.png"), png);
    write_bytes(&ui.join("assets/logo-abc123.png.br"), b"not a png");
    // A file whose only sibling is brotli, for a client that accepts only gzip.
    write(&ui.join("assets/only-br-abc.js"), &identity);
    write_bytes(&ui.join("assets/only-br-abc.js.br"), &brotli);
    write(&ui.join("index.html"), "<!doctype html><title>app</title>");
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--ui-dir".into(), ui.to_string_lossy().into_owned()],
            ..Options::default()
        },
    );
    let client = reqwest::Client::new();
    let url = |path: &str| format!("{}{path}", service.url);

    // A client that accepts brotli gets the bytes the build compressed, not a body the
    // service compressed for this one request.
    let response = static_get(&client, &url("/assets/app-abc123.js"), Some("gzip, br")).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-encoding"], "br");
    assert_eq!(response.headers()["vary"], "Accept-Encoding");
    assert_eq!(response.content_length(), Some(brotli.len() as u64));
    // The whole point: fewer bytes on the wire than the file it replaces.
    assert!(
        brotli.len() < identity.len(),
        "brotli {} vs identity {}",
        brotli.len(),
        identity.len()
    );
    assert_eq!(response.bytes().await.unwrap().as_ref(), brotli.as_slice());

    // A client that accepts gzip only gets the gzip sibling, unchanged.
    let response = static_get(&client, &url("/assets/app-abc123.js"), Some("gzip")).await;
    assert_eq!(response.headers()["content-encoding"], "gzip");
    assert_eq!(response.headers()["vary"], "Accept-Encoding");
    assert_eq!(response.bytes().await.unwrap().as_ref(), gzip.as_slice());

    // A client that sends no `Accept-Encoding` still gets the file itself.
    let response = static_get(&client, &url("/assets/app-abc123.js"), None).await;
    assert_eq!(response.status(), 200);
    assert!(response.headers().get("content-encoding").is_none());
    assert_eq!(response.headers()["vary"], "Accept-Encoding");
    assert_eq!(response.content_length(), Some(identity.len() as u64));
    assert_eq!(response.text().await.unwrap(), identity);

    // The shell is served through the same fallback route, and a file with no sibling
    // (a shell this small never gets one) still answers with its own bytes.
    let response = static_get(&client, &url("/threads/abc"), Some("br")).await;
    assert_eq!(response.status(), 200);
    assert!(response.headers().get("content-encoding").is_none());
    assert_eq!(response.headers()["vary"], "Accept-Encoding");

    // A compressed sibling is not a resource: naming one must not hand back coded bytes
    // as a download.
    let response = static_get(&client, &url("/assets/app-abc123.js.br"), Some("br")).await;
    assert_eq!(
        response.status(),
        404,
        "the sibling must never be served as a file"
    );
    assert!(response.headers().get("content-encoding").is_none());

    // A type that is already compressed is never encoded, even with a sibling present.
    let response = static_get(&client, &url("/assets/logo-abc123.png"), Some("br")).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "image/png");
    assert!(response.headers().get("content-encoding").is_none());
    assert_eq!(response.bytes().await.unwrap().as_ref(), png.as_slice());

    // A client that accepts only gzip must never receive brotli, even when brotli is
    // the only sibling this file has.
    let response = static_get(&client, &url("/assets/only-br-abc.js"), Some("gzip")).await;
    assert_eq!(response.status(), 200);
    assert_ne!(
        response
            .headers()
            .get("content-encoding")
            .and_then(|value| value.to_str().ok()),
        Some("br"),
        "an encoding the client did not accept must never be sent"
    );

    // HEAD carries the representation's headers without a body.
    let head = client
        .head(url("/assets/app-abc123.js"))
        .header("accept-encoding", "br")
        .send()
        .await
        .unwrap();
    assert_eq!(head.status(), 200);
    assert_eq!(head.headers()["content-encoding"], "br");
    assert_eq!(head.headers()["vary"], "Accept-Encoding");
}

#[tokio::test]
async fn missing_spa_index_stays_not_found_when_encodings_are_unacceptable() {
    let dir = TempDir::new();
    let ui = dir.path().join("ui");
    std::fs::create_dir_all(&ui).unwrap();
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--ui-dir".into(), ui.to_string_lossy().into_owned()],
            ..Options::default()
        },
    );
    let client = reqwest::Client::new();
    for method in [reqwest::Method::GET, reqwest::Method::HEAD] {
        let response = client
            .request(method.clone(), format!("{}/threads/missing", service.url))
            .header("accept-encoding", "gzip;q=0, identity;q=0")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404, "{method}");
        if method == reqwest::Method::GET {
            let body: Value = response.json().await.unwrap();
            assert_eq!(body["code"], "no_ui");
        }
    }
}

#[tokio::test]
async fn static_compression_negotiates_and_keeps_representation_validators_separate() {
    use std::io::Read;

    let dir = TempDir::new();
    let ui = dir.path().join("ui");
    let original = "const data = 'repeated content';\n".repeat(4096);
    write(&ui.join("index.html"), "<title>app</title>");
    write(&ui.join("assets/app.js"), &original);
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--ui-dir".into(), ui.to_string_lossy().into_owned()],
            ..Options::default()
        },
    );
    let client = reqwest::Client::new();
    let url = format!("{}/assets/app.js", service.url);
    let identity_started = std::time::Instant::now();
    let identity = client.get(&url).send().await.unwrap();
    assert_eq!(identity.status(), 200);
    assert_eq!(identity.headers()["vary"], "Accept-Encoding");
    assert!(!identity.headers().contains_key("content-encoding"));
    let identity_tag = identity.headers()["etag"].to_str().unwrap().to_owned();
    assert_eq!(identity.bytes().await.unwrap().len(), original.len());
    let identity_elapsed = identity_started.elapsed();
    let started = std::time::Instant::now();
    let encoded = client
        .get(&url)
        .header("accept-encoding", "gzip")
        .send()
        .await
        .unwrap();
    assert_eq!(encoded.status(), 200);
    assert_eq!(encoded.headers()["vary"], "Accept-Encoding");
    assert_eq!(encoded.headers()["content-encoding"], "gzip");
    let gzip_tag = encoded.headers()["etag"].to_str().unwrap().to_owned();
    assert_ne!(gzip_tag, identity_tag);
    let wire = encoded.bytes().await.unwrap();
    println!(
        "static gzip fixture: identity={} bytes gzip={} bytes identity request={} us gzip request={} us",
        original.len(),
        wire.len(),
        identity_elapsed.as_micros(),
        started.elapsed().as_micros()
    );
    assert!(wire.len() < original.len());
    let mut decoded = String::new();
    flate2::read::GzDecoder::new(&wire[..])
        .read_to_string(&mut decoded)
        .unwrap();
    assert_eq!(decoded, original);
    let head = client
        .head(&url)
        .header("accept-encoding", "gzip")
        .send()
        .await
        .unwrap();
    assert_eq!(head.headers()["content-encoding"], "gzip");
    assert_eq!(head.headers()["etag"], gzip_tag);
    assert_eq!(head.headers()["content-length"], wire.len().to_string());
    assert!(head.bytes().await.unwrap().is_empty());
    for method in [reqwest::Method::GET, reqwest::Method::HEAD] {
        let response = client
            .request(method, &url)
            .header("accept-encoding", "gzip")
            .header("if-none-match", &gzip_tag)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 304);
        assert_eq!(response.headers()["vary"], "Accept-Encoding");
        assert_eq!(response.headers()["etag"], gzip_tag);
        assert_eq!(response.headers()["content-encoding"], "gzip");
        assert_eq!(
            response.headers()["cache-control"],
            "public, max-age=31536000, immutable"
        );
        assert!(response.headers().contains_key("content-security-policy"));
        assert!(response.bytes().await.unwrap().is_empty());
    }
    let other_representation = client
        .get(&url)
        .header("accept-encoding", "gzip")
        .header("if-none-match", &identity_tag)
        .send()
        .await
        .unwrap();
    assert_eq!(other_representation.status(), 200);
    for value in [
        "gzip;q=0",
        "gzip;q=0, *;q=1",
        "gzip;q=0.0, identity;q=1",
        "gzip;q=0.5, identity;q=1",
    ] {
        let response = client
            .get(&url)
            .header("accept-encoding", value)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{value}");
        assert!(
            !response.headers().contains_key("content-encoding"),
            "{value}"
        );
    }
    let refused = client
        .get(&url)
        .header("accept-encoding", "gzip;q=0, identity;q=0")
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 406);
    let missing_api = service
        .get("/api/nothing")
        .header("accept-encoding", "gzip")
        .send()
        .await
        .unwrap();
    assert_eq!(missing_api.status(), 404);
    assert!(!missing_api.headers().contains_key("content-encoding"));
}

#[tokio::test]
async fn static_build_output_is_pinned_and_the_shell_revalidates() {
    const IMMUTABLE: &str = "public, max-age=31536000, immutable";
    const REVALIDATE: &str = "no-cache";
    let dir = TempDir::new();
    let ui = dir.path().join("ui");
    write(&ui.join("index.html"), "<!doctype html><title>app</title>");
    write(&ui.join("assets/index-3hrPZ_u3.js"), "console.log(1)");
    // Real build names: a 7-character hash, and hashes that contain `-`.
    write(&ui.join("assets/index--td0G00Q.css"), "body{color:red}");
    write(&ui.join("assets/amphora-DCKmTK--.js"), "console.log(2)");
    write(&ui.join("favicon.ico"), "icon");
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--ui-dir".into(), ui.to_string_lossy().into_owned()],
            ..Options::default()
        },
    );
    let client = reqwest::Client::new();
    let cache_control = |response: &reqwest::Response| {
        response
            .headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    for (path, pinned) in [
        ("/assets/index-3hrPZ_u3.js", true),
        ("/assets/index--td0G00Q.css", true),
        ("/assets/amphora-DCKmTK--.js", true),
        ("/", false),
        ("/threads/abc", false),
        ("/favicon.ico", false),
    ] {
        let expected = if pinned { IMMUTABLE } else { REVALIDATE };
        let response = client
            .get(format!("{}{path}", service.url))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{path}");
        assert_eq!(
            cache_control(&response).as_deref(),
            Some(expected),
            "{path}"
        );
        // The shell must never be pinned, or a deploy could not reach a stale tab.
        if !pinned {
            assert_ne!(
                cache_control(&response).as_deref(),
                Some(IMMUTABLE),
                "{path}"
            );
        }
        // HEAD carries the same policy, since a browser may probe before a GET.
        let head = client
            .head(format!("{}{path}", service.url))
            .send()
            .await
            .unwrap();
        assert_eq!(
            cache_control(&head).as_deref(),
            Some(expected),
            "HEAD {path}"
        );
    }
    // A miss may be the shell today or a 404 tomorrow, but a name we never served
    // must never be pinned: a stale tab would keep the wrong bytes for a year.
    let missing = client
        .get(format!("{}/assets/missing-B4xQ1k9t.js", service.url))
        .send()
        .await
        .unwrap();
    assert_ne!(cache_control(&missing).as_deref(), Some(IMMUTABLE));
}
