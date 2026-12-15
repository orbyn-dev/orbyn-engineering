use super::*;

#[tokio::test]
async fn a_repo_id_reads_the_named_repositories_tree_and_metadata() {
    let dir = TempDir::new();
    // A multi-repository thread needs the beta flag on.
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![("ORBYN_MULTI_REPO".to_owned(), "1".to_owned())],
            ..Options::default()
        },
    );
    service.ensure_workspace(dir.path()).await;
    let primary = repository(
        &dir.path().join("work/primary"),
        &[("base.txt", "base\n"), ("same.txt", "one\n")],
    );
    let other = repository(
        &dir.path().join("work/other"),
        &[("other.txt", "other\n"), ("same.txt", "other repo\n")],
    );
    let (code, project) = service
        .send("/api/projects/add", json!({ "path": primary }))
        .await;
    assert_eq!(code, 201, "{project}");
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (code, _) = service
        .send(&format!("/api/projects/{project_id}/trust"), json!({}))
        .await;
    assert_eq!(code, 200);
    let (code, added) = service
        .send(
            &format!("/api/projects/{project_id}/repos/add-folder"),
            json!({ "path": other }),
        )
        .await;
    assert_eq!(code, 200, "{added}");
    let other_id = added["id"].as_str().unwrap().to_owned();
    assert_eq!(added["trusted"], false);

    // No route can put an untrusted repository in a thread: the start refuses it here,
    // and adding one to a running thread is refused the same way. So the file routes'
    // own untrusted gate (`scoped_thread` -> `409 repo_untrusted`) runs on state no
    // route can build; the core test
    // `an_unknown_untrusted_or_flagged_off_repository_is_refused_at_every_entry` asserts it.
    let start = json!({
        "repos": [
            { "repo_id": project_id, "base_branch": "main" },
            { "repo_id": other_id, "base_branch": "main" },
        ],
        "engine": "codex",
        "model": null,
        "permission_mode": "supervised",
    });
    let (code, refused) = service
        .send(
            &format!("/api/projects/{project_id}/repo-threads"),
            start.clone(),
        )
        .await;
    assert_eq!(code, 409, "{refused}");
    assert_eq!(refused["code"], "repo_untrusted", "{refused}");

    let (code, trusted) = service
        .send(
            &format!("/api/projects/{project_id}/repos/{other_id}/trust"),
            json!({}),
        )
        .await;
    assert_eq!(code, 200, "{trusted}");
    assert_eq!(trusted["trusted"], true);

    // Two repositories make a task folder: one worktree per repository, one branch.
    let (code, thread) = service
        .send(&format!("/api/projects/{project_id}/repo-threads"), start)
        .await;
    assert_eq!(code, 200, "{thread}");
    let thread = thread["id"].as_str().unwrap().to_owned();

    // No repo_id is the primary repository, and naming it explicitly reads the same
    // worktree. Each repository has a file of its own, so a tree is one repository's.
    assert_eq!(
        names(tree(&service, &thread, None).await),
        ["base.txt", "same.txt"]
    );
    assert_eq!(
        names(tree(&service, &thread, Some(&project_id)).await),
        ["base.txt", "same.txt"]
    );
    assert_eq!(
        names(tree(&service, &thread, Some(&other_id)).await),
        ["other.txt", "same.txt"]
    );

    // Metadata resolves the path inside the named repository's worktree only, so the
    // same file name is two files and each size is the one on that repository's disk.
    let folder = service
        .json(&format!("/api/threads/{thread}/task-folder"))
        .await;
    let root = std::path::PathBuf::from(folder["root"].as_str().unwrap());
    let worktree = |repo: &str| {
        let name = folder["repos"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["repo_id"] == repo)
            .unwrap()["name"]
            .as_str()
            .unwrap();
        root.join(name)
    };
    let on_disk = |repo: &str| {
        std::fs::metadata(worktree(repo).join("same.txt"))
            .unwrap()
            .len()
    };
    let (code, primary_same) = metadata_in(&service, &thread, "same.txt", None).await;
    assert_eq!(code, 200, "{primary_same}");
    assert_eq!(primary_same["size"], on_disk(&project_id));
    let (code, other_same) = metadata_in(&service, &thread, "same.txt", Some(&other_id)).await;
    assert_eq!(code, 200, "{other_same}");
    assert_eq!(other_same["size"], on_disk(&other_id));
    assert_ne!(primary_same["size"], other_same["size"]);
    assert_eq!(other_same["kind"], "file");
    // A file only the other repository has is absent from the primary read.
    let (code, absent) = metadata_in(&service, &thread, "other.txt", None).await;
    assert_eq!(code, 200, "{absent}");
    assert_eq!(absent["exists"], false);
    let (code, found) = metadata_in(&service, &thread, "other.txt", Some(&other_id)).await;
    assert_eq!(code, 200, "{found}");
    assert_eq!(found["exists"], true);

    // A repository that is not the thread's is not found, as on the Git routes.
    assert_eq!(tree(&service, &thread, Some("no-such")).await.0, 404);
    assert_eq!(
        metadata_in(&service, &thread, "same.txt", Some("no-such"))
            .await
            .0,
        404
    );

    // An ordinary thread has one checkout and no repositories, so any repo_id is 404.
    let plain = service.thread(&project_id, "codex").await;
    assert_eq!(
        names(tree(&service, &plain, None).await),
        ["base.txt", "same.txt"]
    );
    assert_eq!(tree(&service, &plain, Some(&other_id)).await.0, 404);
    assert_eq!(
        metadata_in(&service, &plain, "same.txt", Some(&other_id))
            .await
            .0,
        404
    );
}

/// Hunk revert, its undo and the inline line edit are one read and one write of a file
/// (`docs/multi-repo.md`, "File reads and writes name their repository"): both take `repo_id`,
/// so the same relative path is never read from, or written to, another repository's worktree.
#[tokio::test]
async fn a_repo_id_names_the_repository_a_file_read_and_write() {
    let fixture = repo_thread().await;
    // The same file name with its own text in each worktree. Untracked files need no commit,
    // and the write a hunk edit makes is the whole file, as this one is.
    std::fs::write(fixture.primary_root.join("same.txt"), "primary\n").unwrap();
    std::fs::write(fixture.other_root.join("same.txt"), "other\n").unwrap();

    // No repo_id is the primary repository, and naming it explicitly reads the same file.
    for repo in [None, Some(fixture.project.as_str())] {
        let (code, body) = content_in(&fixture.service, &fixture.thread, "same.txt", repo).await;
        assert_eq!(code, 200, "{repo:?}: {body}");
        assert_eq!(body["content"], "primary\n", "{repo:?}");
    }
    // The other repository's file is that repository's, at the same relative path.
    let (code, other) = content_in(
        &fixture.service,
        &fixture.thread,
        "same.txt",
        Some(&fixture.other),
    )
    .await;
    assert_eq!(code, 200, "{other}");
    assert_eq!(other["content"], "other\n");

    // A hunk revert or line edit writes the file back through this route: the write lands in
    // the named repository only, with the revision read from that repository.
    let (code, saved) = write(
        &fixture.service,
        &fixture.thread,
        json!({
            "path": "same.txt",
            "content": "edited in the other\n",
            "base_revision": other["revision"],
            "repo_id": fixture.other.clone(),
        }),
    )
    .await;
    assert_eq!(code, 200, "{saved}");
    assert_eq!(
        std::fs::read_to_string(fixture.other_root.join("same.txt")).unwrap(),
        "edited in the other\n"
    );
    assert_eq!(
        std::fs::read_to_string(fixture.primary_root.join("same.txt")).unwrap(),
        "primary\n",
        "the primary repository's file is untouched"
    );

    // A revision belongs to the repository's file: the other repository's revision on the same
    // path is a changed file, not a silent overwrite of the primary.
    let (code, refused) = write(
        &fixture.service,
        &fixture.thread,
        json!({
            "path": "same.txt",
            "content": "mine\n",
            "base_revision": saved["revision"],
            "repo_id": fixture.project.clone(),
        }),
    )
    .await;
    assert_eq!(code, 409, "{refused}");
    assert_eq!(refused["code"], "file_conflict", "{refused}");
    assert_eq!(
        std::fs::read_to_string(fixture.other_root.join("same.txt")).unwrap(),
        "edited in the other\n"
    );

    // A path that leaves the named repository is refused even when the same spelling lands in
    // a sibling worktree: no request falls back to another repository's checkout.
    let primary_name = fixture
        .primary_root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let escaped = format!("../{primary_name}/same.txt");
    let (code, refused) = content_in(
        &fixture.service,
        &fixture.thread,
        &escaped,
        Some(&fixture.other),
    )
    .await;
    assert_eq!(code, 400, "{refused}");
    let (code, refused) = write(
        &fixture.service,
        &fixture.thread,
        json!({
            "path": escaped,
            "content": "x\n",
            "base_revision": null,
            "repo_id": fixture.other.clone(),
        }),
    )
    .await;
    assert_eq!(code, 400, "{refused}");

    // A repository that is not the thread's, and any repo_id on an ordinary thread, is not found.
    let (code, unknown) = content_in(
        &fixture.service,
        &fixture.thread,
        "same.txt",
        Some("no-such-repository"),
    )
    .await;
    assert_eq!(code, 404, "{unknown}");
    assert_eq!(unknown["code"], "not_found", "{unknown}");
    let plain = fixture.service.thread(&fixture.project, "codex").await;
    let (code, refused) =
        content_in(&fixture.service, &plain, "same.png", Some(&fixture.project)).await;
    assert_eq!(code, 404, "{refused}");
    // Only the repo_id is refused: the ordinary thread's own read is unchanged.
    let (code, _) = content_in(&fixture.service, &plain, "same.png", None).await;
    assert_eq!(code, 200);

    // The write is refused the same way, and writes nothing: a hunk revert or line edit never
    // lands in a repository that is not the thread's.
    let (code, unknown) = write(
        &fixture.service,
        &fixture.thread,
        json!({
            "path": "same.txt",
            "content": "x\n",
            "base_revision": null,
            "repo_id": "no-such-repository",
        }),
    )
    .await;
    assert_eq!(code, 404, "{unknown}");
    assert_eq!(unknown["code"], "not_found", "{unknown}");
    let (code, refused) = write(
        &fixture.service,
        &plain,
        json!({
            "path": "plain.txt",
            "content": "x\n",
            "base_revision": null,
            "repo_id": fixture.project.clone(),
        }),
    )
    .await;
    assert_eq!(code, 404, "{refused}");
    assert_eq!(refused["code"], "not_found", "{refused}");
    assert_eq!(
        std::fs::read_to_string(fixture.primary_root.join("same.txt")).unwrap(),
        "primary\n"
    );
    assert_eq!(
        std::fs::read_to_string(fixture.other_root.join("same.txt")).unwrap(),
        "edited in the other\n"
    );
    // Only the repo_id is refused: the ordinary thread's own write is unchanged.
    let (code, created) = write(
        &fixture.service,
        &plain,
        json!({ "path": "plain.txt", "content": "x\n", "base_revision": null }),
    )
    .await;
    assert_eq!(code, 200, "{created}");
}

/// The command palette's "Go to file" and "Search in project" are one file search of a thread's
/// checkout (`docs/multi-repo.md`): it takes `repo_id` too, so a multi-repository thread searches
/// the repository its chip names and never another repository's same-named files.
#[tokio::test]
async fn a_repo_id_names_the_repository_a_file_search() {
    let fixture = repo_thread().await;
    // A name each worktree alone holds, so an answer says which repository was searched.
    std::fs::write(
        fixture.primary_root.join("primary-only.txt"),
        "in the primary\n",
    )
    .unwrap();
    std::fs::write(fixture.other_root.join("other-only.txt"), "in the other\n").unwrap();

    // No repo_id is the primary repository, and naming it explicitly searches the same worktree.
    for repo in [None, Some(fixture.project.as_str())] {
        let (code, found) = search_in(&fixture.service, &fixture.thread, "only", false, repo).await;
        assert_eq!(code, 200, "{repo:?}: {found}");
        assert_eq!(paths(found), vec!["primary-only.txt"], "{repo:?}");
    }
    // The other repository's file is found only when its repo_id names it.
    let (code, found) = search_in(
        &fixture.service,
        &fixture.thread,
        "only",
        false,
        Some(&fixture.other),
    )
    .await;
    assert_eq!(code, 200, "{found}");
    assert_eq!(paths(found), vec!["other-only.txt"]);

    // A search of lines follows the same repository: the other worktree holds the text.
    let (code, found) = search_in(
        &fixture.service,
        &fixture.thread,
        "in the other",
        true,
        Some(&fixture.other),
    )
    .await;
    assert_eq!(code, 200, "{found}");
    assert_eq!(paths(found), vec!["other-only.txt"]);
    let (code, found) = search_in(
        &fixture.service,
        &fixture.thread,
        "in the other",
        true,
        None,
    )
    .await;
    assert_eq!(code, 200, "{found}");
    let listed = paths(found);
    assert!(
        listed.is_empty(),
        "the primary has no such line: {listed:?}"
    );

    // A repository that is not the thread's, and any repo_id on an ordinary thread, is not found.
    let (code, refused) = search_in(
        &fixture.service,
        &fixture.thread,
        "only",
        false,
        Some("no-such-repository"),
    )
    .await;
    assert_eq!(code, 404, "{refused}");
    assert_eq!(refused["code"], "not_found", "{refused}");
    let plain = fixture.service.thread(&fixture.project, "codex").await;
    let (code, refused) = search_in(
        &fixture.service,
        &plain,
        "same.png",
        false,
        Some(&fixture.project),
    )
    .await;
    assert_eq!(code, 404, "{refused}");
    // Only the repo_id is refused: the ordinary thread's own search is unchanged.
    let (code, own) = search_in(&fixture.service, &plain, "same.png", false, None).await;
    assert_eq!(code, 200, "{own}");
    assert_eq!(paths(own), vec!["same.png"]);
}

#[tokio::test]
async fn raw_bytes_read_the_repository_a_multi_repo_thread_names() {
    let fixture = repo_thread().await;
    // The same name is a different file in each repository, and the answer follows repo_id.
    let second = raw_of(
        &fixture.service,
        &fixture.thread,
        "same.png",
        Some(&fixture.other),
        false,
    )
    .await;
    assert_eq!(second.status(), 200);
    assert_eq!(header(&second, "content-type"), "image/png");
    assert!(header(&second, "content-disposition").starts_with("inline"));
    assert_eq!(second.bytes().await.unwrap().as_ref(), b"other");

    // Absent, and the primary's own id, both read the primary repository.
    for repo in [None, Some(fixture.project.as_str())] {
        let primary = raw_of(&fixture.service, &fixture.thread, "same.png", repo, false).await;
        assert_eq!(primary.status(), 200, "{repo:?}");
        assert_eq!(
            primary.bytes().await.unwrap().as_ref(),
            b"primary",
            "{repo:?}"
        );
    }

    // A path that steps through the worktree's parent and back in lands inside the named
    // repository, so it reads; the guard judges where a path lands.
    let other_name = fixture
        .other_root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let stepped = raw_of(
        &fixture.service,
        &fixture.thread,
        &format!("../{other_name}/same.png"),
        Some(&fixture.other),
        false,
    )
    .await;
    assert_eq!(stepped.status(), 200);
    assert_eq!(stepped.bytes().await.unwrap().as_ref(), b"other");

    // Download is the same bytes of the named repository as an attachment.
    let download = raw_of(
        &fixture.service,
        &fixture.thread,
        "same.png",
        Some(&fixture.other),
        true,
    )
    .await;
    assert_eq!(download.status(), 200);
    assert!(
        header(&download, "content-disposition").starts_with("attachment"),
        "{}",
        header(&download, "content-disposition")
    );
    assert_eq!(download.bytes().await.unwrap().as_ref(), b"other");

    // A repository that is not the thread's, and any repo_id on an ordinary thread, is not found.
    let unknown = raw_of(
        &fixture.service,
        &fixture.thread,
        "same.png",
        Some("no-such-repository"),
        false,
    )
    .await;
    assert_eq!(unknown.status(), 404);
    assert_eq!(unknown.json::<Value>().await.unwrap()["code"], "not_found");
    let plain = fixture.service.thread(&fixture.project, "codex").await;
    let ordinary = raw_of(
        &fixture.service,
        &plain,
        "same.png",
        Some(&fixture.project),
        false,
    )
    .await;
    assert_eq!(ordinary.status(), 404);
    assert_eq!(ordinary.json::<Value>().await.unwrap()["code"], "not_found");
    let ordinary_default = raw_of(&fixture.service, &plain, "same.png", None, false).await;
    assert_eq!(
        ordinary_default.status(),
        200,
        "only the repo_id is refused"
    );
}

#[tokio::test]
async fn raw_bytes_stay_inside_the_repository_a_multi_repo_thread_names() {
    let fixture = repo_thread().await;
    // Both of these exist, so each refusal below is the path guard and not a missing file:
    // the primary's worktree is a sibling of the named repository's, and a file sits in
    // the thread's folder beside both worktrees.
    std::fs::write(fixture.primary_root.join("same.png"), "primary").unwrap();
    std::fs::write(fixture.cwd.join("outside.png"), "beside the worktrees").unwrap();
    let primary_name = fixture
        .primary_root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    for path in [
        "../outside.png".to_owned(),
        format!("../{primary_name}/same.png"),
        full(&fixture.cwd.join("outside.png")),
        ".git/config".to_owned(),
    ] {
        let response = raw_of(
            &fixture.service,
            &fixture.thread,
            &path,
            Some(&fixture.other),
            false,
        )
        .await;
        assert_eq!(response.status(), 400, "{path}");
    }
    // The named repository's own file still reads after the refusals.
    let own = raw_of(
        &fixture.service,
        &fixture.thread,
        "same.png",
        Some(&fixture.other),
        false,
    )
    .await;
    assert_eq!(own.status(), 200);
    assert_eq!(own.bytes().await.unwrap().as_ref(), b"other");
}

#[tokio::test]
async fn a_repo_id_opens_the_preview_in_the_named_repositorys_worktree() {
    // A browser path that does not exist: a preview reaches the browser only after its file
    // resolved, so a resolved file answers the launch's 500 instead of opening a real browser.
    let fixture = repo_thread_with(vec![(
        "ORBYN_BROWSER".to_owned(),
        std::env::temp_dir()
            .join("orbyn-no-such-browser")
            .to_string_lossy()
            .into_owned(),
    )])
    .await;
    let service = &fixture.service;
    let other = fixture.other.clone();
    let preview = format!("/api/threads/{}/previews/file", fixture.thread);
    std::fs::write(fixture.other_root.join("only.html"), "<title>only</title>").unwrap();
    std::fs::write(fixture.other_root.join("page.html"), "<title>two</title>").unwrap();
    std::fs::write(fixture.primary_root.join("base.txt"), "base\n").unwrap();

    // The primary's preview does not see the second repository's file, and a named repository
    // does: the file resolved in that worktree, so the failure after it is the browser's.
    let (code, body) = service.send(&preview, json!({ "path": "only.html" })).await;
    assert_eq!(code, 404, "{body}");
    let (code, body) = service
        .send(
            &preview,
            json!({ "path": "only.html", "repo_id": other.clone() }),
        )
        .await;
    // The path resolved, so the configured browser is what failed: it does not exist, and the
    // launch's I/O error is the service's 500 (`internal`), never the file resolver's 404.
    assert_eq!(
        code, 500,
        "the named repository's file resolved and the browser failed after it: {body}"
    );

    // The same name is each repository's own file: a file only the primary has is not found in
    // the second repository, and the second's own page resolves.
    let (code, body) = service
        .send(
            &preview,
            json!({ "path": "base.txt", "repo_id": other.clone() }),
        )
        .await;
    assert_eq!(code, 404, "{body}");
    let (code, body) = service
        .send(
            &preview,
            json!({ "path": "page.html", "repo_id": other.clone() }),
        )
        .await;
    assert_eq!(code, 500, "{body}");

    // A path that leaves the named repository is not found, even when it names the primary's file.
    let primary_name = fixture
        .primary_root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let (code, body) = service
        .send(
            &preview,
            json!({
                "path": format!("../{primary_name}/same.png"),
                "repo_id": other,
            }),
        )
        .await;
    assert_eq!(code, 404, "{body}");

    // A repository that is not the thread's, and an ordinary thread, are 404 as everywhere else.
    let (code, body) = service
        .send(
            &preview,
            json!({ "path": "same.png", "repo_id": "no-such" }),
        )
        .await;
    assert_eq!(code, 404, "{body}");
    let plain = service.thread(&fixture.project, "codex").await;
    let (code, body) = service
        .send(
            &format!("/api/threads/{plain}/previews/file"),
            json!({ "path": "same.png", "repo_id": fixture.other }),
        )
        .await;
    assert_eq!(code, 404, "{body}");
}

#[tokio::test]
async fn a_repo_id_on_the_outside_editor_is_not_found_for_an_unknown_repository_or_an_ordinary_thread()
 {
    let fixture = repo_thread().await;
    let service = &fixture.service;
    let other = fixture.other.clone();
    let open = format!("/api/threads/{}/files/open", fixture.thread);

    // An unknown repository is not found before the editor is chosen.
    let (code, body) = service
        .send(
            &open,
            json!({ "path": "same.png", "editor": "no-such-editor", "repo_id": "no-such" }),
        )
        .await;
    assert_eq!(code, 404, "{body}");
    // An ordinary thread has one checkout and no repositories, so any repo_id is 404.
    let plain = service.thread(&fixture.project, "codex").await;
    let (code, body) = service
        .send(
            &format!("/api/threads/{plain}/files/open"),
            json!({ "path": "same.png", "editor": "no-such-editor", "repo_id": other.clone() }),
        )
        .await;
    assert_eq!(code, 404, "{body}");
    // A path that leaves the named repository is refused before the editor is chosen.
    let primary_name = fixture
        .primary_root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let (code, body) = service
        .send(
            &open,
            json!({
                "path": format!("../{primary_name}/same.png"),
                "editor": "no-such-editor",
                "repo_id": other,
            }),
        )
        .await;
    assert_eq!(code, 400, "{body}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_repo_id_opens_the_named_repositorys_file_in_the_configured_editor() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let record = dir.path().join("opened");
    let code = bin.join("code");
    std::fs::write(
        &code,
        format!("#!/bin/sh\necho \"$1\" > '{}'\n", record.display()),
    )
    .unwrap();
    std::fs::set_permissions(&code, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let fixture = repo_thread_with(vec![("PATH".to_owned(), path)]).await;
    let service = &fixture.service;
    assert!(
        service
            .json("/api/editors")
            .await
            .as_array()
            .unwrap()
            .iter()
            .any(|editor| editor["id"] == "vscode")
    );
    let open = format!("/api/threads/{}/files/open", fixture.thread);
    let other = fixture.other.clone();
    let opened_for = |path: &std::path::Path| path.to_str().unwrap().to_owned();
    let wait_for_record = || async {
        support::poll_until(std::time::Duration::from_secs(30), || {
            let s = std::fs::read_to_string(&record)
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            std::future::ready(s)
        })
        .await
        .expect("the editor never ran")
    };

    // The named repository's worktree file, not the primary's file of the same relative name.
    let (code, body) = service
        .send(
            &open,
            json!({ "path": "same.png", "editor": "vscode", "repo_id": other }),
        )
        .await;
    assert_eq!(code, 202, "{body}");
    assert_eq!(
        wait_for_record().await,
        opened_for(&fixture.other_root.join("same.png"))
    );

    // No repo_id is the primary repository, as before: the same relative path is its worktree's. The first
    // answer is cleared so the wait cannot read it instead of this one.
    std::fs::remove_file(&record).unwrap();
    let (code, body) = service
        .send(&open, json!({ "path": "same.png", "editor": "vscode" }))
        .await;
    assert_eq!(code, 202, "{body}");
    assert_eq!(
        wait_for_record().await,
        opened_for(&fixture.primary_root.join("same.png"))
    );

    // An unknown repository opens nothing.
    std::fs::remove_file(&record).unwrap();
    let (code, _) = service
        .send(
            &open,
            json!({ "path": "same.png", "editor": "vscode", "repo_id": "no-such" }),
        )
        .await;
    assert_eq!(code, 404);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!record.exists(), "no editor ran for an unknown repository");
}
