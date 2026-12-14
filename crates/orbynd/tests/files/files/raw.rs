use super::*;

#[tokio::test]
async fn raw_bytes_serve_ranges_and_never_run_a_page_in_this_origin() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let root = checkout(&service, &thread).await;
    let bytes: Vec<u8> = (0..=255).collect();
    std::fs::write(root.join("clip.mp4"), &bytes).unwrap();
    std::fs::write(root.join("page.html"), "<script>1</script>").unwrap();
    std::fs::write(root.join("mark.svg"), "<svg/>").unwrap();
    std::fs::write(root.join("doc.pdf"), "%PDF").unwrap();

    let whole = raw(&service, &thread, "clip.mp4")
        .await
        .send()
        .await
        .unwrap();
    assert_eq!(whole.status(), 200);
    assert_eq!(header(&whole, "content-type"), "video/mp4");
    assert_eq!(header(&whole, "accept-ranges"), "bytes");
    assert_eq!(header(&whole, "x-content-type-options"), "nosniff");
    assert!(header(&whole, "content-disposition").starts_with("inline"));
    let tag = header(&whole, "etag").to_owned();
    assert_eq!(whole.bytes().await.unwrap().as_ref(), &bytes[..]);

    let part = raw(&service, &thread, "clip.mp4")
        .await
        .header("Range", "bytes=10-19")
        .send()
        .await
        .unwrap();
    assert_eq!(part.status(), 206);
    assert_eq!(header(&part, "content-range"), "bytes 10-19/256");
    assert_eq!(header(&part, "content-length"), "10");
    assert_eq!(part.bytes().await.unwrap().as_ref(), &bytes[10..20]);

    let tail = raw(&service, &thread, "clip.mp4")
        .await
        .header("Range", "bytes=-6")
        .send()
        .await
        .unwrap();
    assert_eq!(tail.bytes().await.unwrap().as_ref(), &bytes[250..]);

    let past = raw(&service, &thread, "clip.mp4")
        .await
        .header("Range", "bytes=256-")
        .send()
        .await
        .unwrap();
    assert_eq!(past.status(), 416);
    assert_eq!(header(&past, "content-range"), "bytes */256");

    // A file that changed answers in full, so two versions are never stitched.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(root.join("clip.mp4"), b"newer").unwrap();
    let stale = raw(&service, &thread, "clip.mp4")
        .await
        .header("Range", "bytes=0-1")
        .header("If-Range", &tag)
        .send()
        .await
        .unwrap();
    assert_eq!(stale.status(), 200);
    assert_eq!(stale.bytes().await.unwrap().as_ref(), b"newer");

    let fresh = raw(&service, &thread, "clip.mp4")
        .await
        .send()
        .await
        .unwrap();
    let tag = header(&fresh, "etag").to_owned();
    let same = raw(&service, &thread, "clip.mp4")
        .await
        .header("If-None-Match", &tag)
        .send()
        .await
        .unwrap();
    assert_eq!(same.status(), 304);

    let page = raw(&service, &thread, "page.html")
        .await
        .send()
        .await
        .unwrap();
    assert_eq!(header(&page, "content-type"), "application/octet-stream");
    assert!(header(&page, "content-disposition").starts_with("attachment"));

    let svg = raw(&service, &thread, "mark.svg")
        .await
        .send()
        .await
        .unwrap();
    assert_eq!(header(&svg, "content-type"), "image/svg+xml");
    assert!(header(&svg, "content-security-policy").contains("sandbox"));

    let pdf = raw(&service, &thread, "doc.pdf")
        .await
        .send()
        .await
        .unwrap();
    assert_eq!(header(&pdf, "content-type"), "application/pdf");
    assert_eq!(header(&pdf, "content-security-policy"), "");

    let forced = service
        .get(&format!("/api/threads/{thread}/files/raw"))
        .query(&[("path", "mark.svg"), ("download", "true")])
        .send()
        .await
        .unwrap();
    assert!(header(&forced, "content-disposition").starts_with("attachment"));
}

#[tokio::test]
async fn raw_bytes_stay_inside_the_checkout_and_behind_the_token() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let root = checkout(&service, &thread).await;
    std::fs::write(dir.path().join("outside.png"), "secret").unwrap();
    std::fs::write(root.join("in.png"), "ok").unwrap();
    std::fs::create_dir_all(root.join("sub")).unwrap();

    for path in [
        "../outside.png",
        "sub/../../outside.png",
        "/etc/hosts",
        ".git/config",
        ".GIT/config",
    ] {
        let response = raw(&service, &thread, path).await.send().await.unwrap();
        assert_eq!(response.status(), 400, "{path}");
    }
    let folder = raw(&service, &thread, "sub").await.send().await.unwrap();
    assert_eq!(folder.status(), 400);
    let missing = raw(&service, &thread, "none.png")
        .await
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join("outside.png"), root.join("link.png")).unwrap();
        std::os::unix::fs::symlink(".git/config", root.join("cfg.png")).unwrap();
        for path in ["link.png", "cfg.png"] {
            let linked = raw(&service, &thread, path).await.send().await.unwrap();
            assert_eq!(linked.status(), 400, "{path}");
        }
    }

    // An image element cannot set a header, so this route takes the token in the URL,
    // and no other route gains that.
    let url = format!("{}/api/threads/{thread}/files/raw", service.url);
    let anonymous = service
        .client
        .get(&url)
        .query(&[("path", "in.png")])
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
    let wrong = service
        .client
        .get(&url)
        .query(&[("path", "in.png"), ("token", "wrong")])
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), 401);
    let good = service
        .client
        .get(&url)
        .query(&[("path", "in.png"), ("token", service.token.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(good.status(), 200);
    let other = service
        .client
        .get(format!(
            "{}/api/threads/{thread}/files/content",
            service.url
        ))
        .query(&[("path", "in.png"), ("token", service.token.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), 401);
}

#[tokio::test]
async fn raw_bytes_need_a_trusted_folder() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let folder = dir.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let project = service.project(&folder, false).await;
    let thread = service.thread(&project, "codex").await;
    let response = raw(&service, &thread, "a.png").await.send().await.unwrap();
    assert_eq!(response.status(), 403);
}

#[tokio::test]
async fn raw_bytes_refuse_a_file_past_the_limit() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let root = checkout(&service, &thread).await;
    // A sparse file, so this takes no disk.
    let huge = std::fs::File::create(root.join("huge.mp4")).unwrap();
    huge.set_len(orbyn_core::project::file_bytes::MAX_RAW_BYTES + 1)
        .unwrap();
    let response = raw(&service, &thread, "huge.mp4")
        .await
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "file_too_large");
}

#[tokio::test]
async fn an_outside_file_is_shown_read_only_and_never_written() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let root = checkout(&service, &thread).await;
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let page = elsewhere.join("report.html");
    std::fs::write(&page, "<script>parent.x=1</script><p>hi</p>").unwrap();

    let (code, body) = outside(&service, &thread, &full(&page)).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["outside"], true);
    assert_eq!(body["read_only"], true);
    assert_eq!(body["content"], "<script>parent.x=1</script><p>hi</p>");
    assert!(body.get("revision").is_none(), "nothing to save against");

    // No route writes it: the checkout save refuses a full path, and the outside
    // route has no write method.
    let (code, _) = write(
        &service,
        &thread,
        json!({ "path": full(&page), "content": "pwned", "base_revision": null }),
    )
    .await;
    assert_eq!(code, 400);
    let put = service
        .client
        .put(format!(
            "{}/api/threads/{thread}/files/outside",
            service.url
        ))
        .query(&[("path", full(&page))])
        .bearer_auth(&service.token)
        .json(&json!({ "content": "pwned" }))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), 405);
    assert_eq!(
        std::fs::read_to_string(&page).unwrap(),
        "<script>parent.x=1</script><p>hi</p>"
    );

    // A folder outside is neither read nor listed, by either route.
    let (code, _) = outside(&service, &thread, &full(&elsewhere)).await;
    assert_eq!(code, 400);
    let listing = service
        .get(&format!("/api/threads/{thread}/files"))
        .query(&[("path", full(&elsewhere))])
        .send()
        .await
        .unwrap();
    assert_eq!(listing.status(), 400);

    // A relative path names nothing here; `..` lands where it lands.
    let (code, _) = outside(&service, &thread, "../elsewhere/report.html").await;
    assert_eq!(code, 400);
    std::fs::write(root.join("inside.txt"), "in").unwrap();
    let dotted = root
        .join("..")
        .join(root.file_name().unwrap())
        .join("inside.txt");
    let (code, body) = outside(&service, &thread, &full(&dotted)).await;
    assert_eq!(code, 400, "{body}");

    // Orbyn's own data, which holds the token, is never shown.
    let data = dir.path().join("data");
    let any = std::fs::read_dir(&data)
        .unwrap()
        .flatten()
        .find(|entry| entry.path().is_file())
        .unwrap()
        .path();
    let (code, _) = outside(&service, &thread, &full(&any)).await;
    assert_eq!(code, 400);

    // Missing is a 404 and the cap is the checkout read's 4 MiB.
    let (code, _) = outside(&service, &thread, &full(&elsewhere.join("gone.txt"))).await;
    assert_eq!(code, 404);
    let big = elsewhere.join("big.log");
    std::fs::File::create(&big)
        .unwrap()
        .set_len(4 * 1024 * 1024 + 1)
        .unwrap();
    let (code, body) = outside(&service, &thread, &full(&big)).await;
    assert_eq!(code, 200);
    assert_eq!(body["truncated"], true);
    assert_eq!(body["content"], "");
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_outside_is_judged_where_it_lands() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let root = checkout(&service, &thread).await;
    std::fs::write(root.join("secret.txt"), "in").unwrap();
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("real.txt"), "out").unwrap();
    std::os::unix::fs::symlink(root.join("secret.txt"), elsewhere.join("into")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("data"), elsewhere.join("data")).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("real.txt"), elsewhere.join("ok")).unwrap();
    let (code, _) = outside(&service, &thread, &full(&elsewhere.join("into"))).await;
    assert_eq!(code, 400);
    let token = std::fs::read_dir(dir.path().join("data"))
        .unwrap()
        .flatten()
        .find(|entry| entry.path().is_file())
        .unwrap()
        .file_name();
    let through = elsewhere.join("data").join(token);
    let (code, _) = outside(&service, &thread, &full(&through)).await;
    assert_eq!(code, 400);
    let (code, body) = outside(&service, &thread, &full(&elsewhere.join("ok"))).await;
    assert_eq!(code, 200);
    assert_eq!(body["content"], "out");
    assert_eq!(body["path"], full(&elsewhere.join("real.txt")));
}

#[cfg(windows)]
#[tokio::test]
async fn windows_path_forms_reach_an_outside_file() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let root = checkout(&service, &thread).await;
    std::fs::write(root.join("inside.txt"), "in").unwrap();
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("Notes.txt"), "out").unwrap();
    let native = full(&elsewhere.join("Notes.txt"));
    for spelling in [
        native.clone(),
        native.replace('\\', "/"),
        native.to_lowercase(),
        format!(r"\\?\{native}"),
    ] {
        let (code, body) = outside(&service, &thread, &spelling).await;
        assert_eq!(code, 200, "{spelling}: {body}");
        assert_eq!(body["content"], "out");
    }
    // The checkout in another case is still the checkout.
    let shouted = full(&root.join("inside.txt")).to_uppercase();
    let (code, _) = outside(&service, &thread, &shouted).await;
    assert_eq!(code, 400);
    // Another machine is refused before it is contacted.
    for remote in [
        r"\\server.invalid\share\a.txt",
        r"\\?\UNC\server.invalid\share\a.txt",
    ] {
        let (code, body) = outside(&service, &thread, remote).await;
        assert_eq!(code, 400, "{remote}: {body}");
    }
}

#[tokio::test]
async fn an_untrusted_folder_shows_nothing_outside_either() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let folder = dir.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let project = service.project(&folder, false).await;
    let thread = service.thread(&project, "codex").await;
    let file = dir.path().join("note.txt");
    std::fs::write(&file, "x").unwrap();
    let (code, _) = outside(&service, &thread, &full(&file)).await;
    assert_eq!(code, 403);
}
