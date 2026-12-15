//! Timeline data and file operations through the real service.

#[path = "files/raw.rs"]
mod raw;
#[path = "files/repos.rs"]
mod repos;
use crate::support;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git, setup};

async fn write(service: &Service, thread: &str, body: Value) -> (u16, Value) {
    let response = service
        .client
        .put(format!(
            "{}/api/threads/{thread}/files/content",
            service.url
        ))
        .bearer_auth(&service.token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn read(service: &Service, thread: &str, path: &str) -> (u16, Value) {
    let response = service
        .get(&format!("/api/threads/{thread}/files/content"))
        .query(&[("path", path)])
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn metadata(service: &Service, thread: &str, path: &str) -> (u16, Value) {
    let response = service
        .get(&format!("/api/threads/{thread}/files/metadata"))
        .query(&[("path", path)])
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn items_keep_raw_engine_data_and_usage_is_reported() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[approve]").await;
    let approval = service.pending().await;
    service.decide(approval["id"].as_str().unwrap(), true).await;
    service.finished(&thread).await;
    let item = service
        .json(&format!("/api/threads/{thread}/items/cmd1"))
        .await;
    assert_eq!(item["kind"], "commandExecution");
    assert_eq!(item["exit_code"], 0);
    assert_eq!(item["raw"]["aggregatedOutput"], "listing");
    let usage = service.json(&format!("/api/threads/{thread}/usage")).await;
    assert_eq!(usage["total_tokens"], 20);
    assert_eq!(usage["raw"]["total"]["totalTokens"], 120);
    assert_eq!(usage["context_window"], 1000);
    let events = service.all_events(&thread).await;
    assert!(
        events
            .iter()
            .any(|event| event["event"]["name"] == "tool.output")
    );
    assert!(
        events
            .iter()
            .any(|event| event["event"]["name"] == "tool.finished")
    );
    assert!(events.iter().any(|event| event["event"]["name"] == "usage"));
    let missing = service
        .get(&format!("/api/threads/{thread}/items/none"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
}

#[tokio::test]
async fn edits_detect_conflicts_and_create_only_when_absent() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let (code, created) = write(
        &service,
        &thread,
        json!({ "path": "src/a.txt", "content": "one", "base_revision": null }),
    )
    .await;
    assert_eq!(code, 200, "{created}");
    let revision = created["revision"].as_str().unwrap().to_owned();

    // Creating over an existing file is a conflict, not an overwrite.
    let (code, body) = write(
        &service,
        &thread,
        json!({ "path": "src/a.txt", "content": "two", "base_revision": null }),
    )
    .await;
    assert_eq!(code, 409);
    assert_eq!(body["code"], "file_conflict");
    assert_eq!(body["detail"]["revision"], revision.as_str());

    // Someone else moves the file on, as an engine would.
    let file = dir.path().join("library/repo/project/src/a.txt");
    std::fs::write(&file, "engine edit").unwrap();
    let (code, _) = write(
        &service,
        &thread,
        json!({ "path": "src/a.txt", "content": "mine", "base_revision": revision }),
    )
    .await;
    assert_eq!(code, 409);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "engine edit");

    let (_, current) = read(&service, &thread, "src/a.txt").await;
    assert_eq!(current["content"], "engine edit");
    let (code, _) = write(
        &service,
        &thread,
        json!({ "path": "src/a.txt", "content": "mine", "base_revision": current["revision"] }),
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");
    let leftovers = std::fs::read_dir(file.parent().unwrap()).unwrap().count();
    assert_eq!(leftovers, 1, "no partial save remains");
    assert!(
        service
            .audit(&thread)
            .await
            .iter()
            .any(|row| row["action"] == "file.write")
    );
}

#[tokio::test]
async fn paths_cannot_leave_the_checkout_or_touch_git_metadata() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        dir.path().join("library"),
        dir.path().join("library/repo/project/escape"),
    )
    .unwrap();
    for path in [
        "../../AGENTS.md",
        ".git/config",
        "/etc/hosts",
        "escape/AGENTS.md",
    ] {
        if path.starts_with("escape") && cfg!(not(unix)) {
            continue;
        }
        let (code, _) = read(&service, &thread, path).await;
        assert_eq!(code, 400, "read {path}");
        let (code, _) = write(
            &service,
            &thread,
            json!({ "path": path, "content": "x", "base_revision": null }),
        )
        .await;
        assert_eq!(code, 400, "write {path}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("library/AGENTS.md")).unwrap(),
        "shared policy\n"
    );
}

#[tokio::test]
async fn untrusted_folders_are_not_browsed() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let folder = dir.path().join("project");
    let project = service.project(&folder, false).await;
    let thread = service.thread(&project, "codex").await;
    let response = service
        .get(&format!("/api/threads/{thread}/files"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
}

#[tokio::test]
async fn tree_marks_ignored_and_search_finds_names_and_lines() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let checkout = dir.path().join("library/repo/project");
    std::fs::write(checkout.join(".gitignore"), "build/\n").unwrap();
    std::fs::create_dir_all(checkout.join("build")).unwrap();
    std::fs::write(checkout.join("build/out.bin"), "needle").unwrap();
    std::fs::write(checkout.join("main.rs"), "fn main() {}\n// Needle: here\n").unwrap();
    run_git(&checkout, &["add", "main.rs"]);

    let tree = service.json(&format!("/api/threads/{thread}/files")).await;
    let entry = |name: &str| {
        tree.as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(entry("build")["ignored"], true);
    assert_eq!(entry("build")["is_dir"], true);
    assert_eq!(entry("main.rs")["ignored"], false);
    assert!(
        tree.as_array()
            .unwrap()
            .iter()
            .all(|row| row["name"] != ".git")
    );

    let ignored = service
        .json(&format!("/api/threads/{thread}/files/ignored"))
        .await;
    assert_eq!(ignored, json!(["build/"]));

    let names = service
        .json(&format!("/api/threads/{thread}/files/search?q=MAIN"))
        .await;
    assert_eq!(names[0]["path"], "main.rs");
    let lines = service
        .json(&format!(
            "/api/threads/{thread}/files/search?q=needle&content=true"
        ))
        .await;
    assert_eq!(
        lines.as_array().unwrap().len(),
        1,
        "ignored files stay out: {lines}"
    );
    assert_eq!(lines[0]["line"], 2);
    let none = service
        .json(&format!(
            "/api/threads/{thread}/files/search?q=absent&content=true"
        ))
        .await;
    assert!(none.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn metadata_describes_a_file_a_folder_and_the_root_without_their_bytes() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let root = checkout(&service, &thread).await;
    std::fs::write(root.join("notes.txt"), "hello").unwrap();
    std::fs::create_dir_all(root.join("nested")).unwrap();

    let (code, file) = metadata(&service, &thread, "notes.txt").await;
    assert_eq!(code, 200, "{file}");
    assert_eq!(file["path"], "notes.txt");
    assert_eq!(file["exists"], true);
    assert_eq!(file["kind"], "file");
    assert_eq!(file["size"], 5);
    assert_eq!(file["inside"], true);
    let modified = file["modified"].as_str().unwrap();
    assert!(modified.ends_with('Z'), "{modified}");

    let (code, folder) = metadata(&service, &thread, "nested").await;
    assert_eq!(code, 200, "{folder}");
    assert_eq!(folder["exists"], true);
    assert_eq!(folder["kind"], "directory");
    assert_eq!(folder["inside"], true);

    // The empty path is the checkout's root, as it is for the folder listing.
    let (code, at_root) = metadata(&service, &thread, "").await;
    assert_eq!(code, 200, "{at_root}");
    assert_eq!(at_root["kind"], "directory");
    assert_eq!(at_root["inside"], true);
}

#[tokio::test]
async fn metadata_answers_a_missing_path_and_refuses_one_outside_the_checkout() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let outside = dir.path().join("outside.txt");
    std::fs::write(&outside, "secret").unwrap();

    // Nothing there is an answer the file browser can draw, not an error.
    for path in ["missing.txt", "missing/folder.txt"] {
        let (code, body) = metadata(&service, &thread, path).await;
        assert_eq!(code, 200, "{path}: {body}");
        assert_eq!(body["exists"], false, "{path}");
        assert_eq!(body["inside"], true, "{path}");
        assert!(body["kind"].is_null(), "{path}");
        assert_eq!(body["size"], 0, "{path}");
    }

    // The same boundary as any other file read: no dot-dot, no full path, no Git's folder.
    let absolute = outside.to_string_lossy().into_owned();
    for path in [
        "../outside.txt",
        "../../outside.txt",
        ".git/config",
        ".GIT/config",
        "nested/.git/config",
        "missing/../two.txt",
        absolute.as_str(),
    ] {
        let (code, body) = metadata(&service, &thread, path).await;
        assert_eq!(code, 400, "{path}: {body}");
    }
}

#[tokio::test]
async fn metadata_needs_a_trusted_folder() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let folder = dir.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let project = service.project(&folder, false).await;
    let thread = service.thread(&project, "codex").await;
    let (code, _) = metadata(&service, &thread, "a.txt").await;
    assert_eq!(code, 403);
}

/// A Git repository on `main` at `root`, with one commit holding `files`.
fn repository(root: &std::path::Path, files: &[(&str, &str)]) -> std::path::PathBuf {
    std::fs::create_dir_all(root).unwrap();
    run_git(root, &["init", "-q", "-b", "main"]);
    run_git(root, &["config", "user.email", "t@example.com"]);
    run_git(root, &["config", "user.name", "T"]);
    for (name, content) in files {
        std::fs::write(root.join(name), content).unwrap();
    }
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "first"]);
    root.to_path_buf()
}

/// The entries of a thread's file tree, for `repo`: absent is the primary repository.
async fn tree(service: &Service, thread: &str, repo: Option<&str>) -> (u16, Value) {
    let mut request = service.get(&format!("/api/threads/{thread}/files"));
    if let Some(repo) = repo {
        request = request.query(&[("repo_id", repo)]);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// One path's metadata, for `repo`: absent is the primary repository.
async fn metadata_in(
    service: &Service,
    thread: &str,
    path: &str,
    repo: Option<&str>,
) -> (u16, Value) {
    let mut request = service
        .get(&format!("/api/threads/{thread}/files/metadata"))
        .query(&[("path", path)]);
    if let Some(repo) = repo {
        request = request.query(&[("repo_id", repo)]);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// One file's content, for `repo`: absent is the primary repository.
async fn content_in(
    service: &Service,
    thread: &str,
    path: &str,
    repo: Option<&str>,
) -> (u16, Value) {
    let mut request = service
        .get(&format!("/api/threads/{thread}/files/content"))
        .query(&[("path", path)]);
    if let Some(repo) = repo {
        request = request.query(&[("repo_id", repo)]);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// One file search of a thread's checkout, for `repo`: absent is the primary repository.
async fn search_in(
    service: &Service,
    thread: &str,
    query: &str,
    content: bool,
    repo: Option<&str>,
) -> (u16, Value) {
    let mut request = service
        .get(&format!("/api/threads/{thread}/files/search"))
        .query(&[
            ("q", query),
            ("content", if content { "true" } else { "false" }),
        ]);
    if let Some(repo) = repo {
        request = request.query(&[("repo_id", repo)]);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// The paths of a search answer, in order.
fn paths(body: Value) -> Vec<String> {
    body.as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["path"].as_str().unwrap().to_owned())
        .collect()
}

/// The file names of a tree answer, in order; anything but `200` fails here.
fn names((status, body): (u16, Value)) -> Vec<String> {
    assert_eq!(status, 200, "{body}");
    body.as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_owned())
        .collect()
}

#[cfg(unix)]
#[tokio::test]
async fn metadata_reports_permission_bits_and_a_link_as_itself() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let root = checkout(&service, &thread).await;
    let elsewhere = dir.path().join("elsewhere.txt");
    assert!(
        !elsewhere.starts_with(&root),
        "the fixture needs a file outside the checkout"
    );

    let script = root.join("run.sh");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o640)).unwrap();
    let (code, body) = metadata(&service, &thread, "run.sh").await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["mode"].as_u64(), Some(0o640));
    assert_eq!(body["read_only"], false);
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o444)).unwrap();
    let (_, body) = metadata(&service, &thread, "run.sh").await;
    assert_eq!(body["read_only"], true);

    // A link to a file inside is reported as a link, never as what it points at.
    symlink("run.sh", root.join("inside-link")).unwrap();
    let (code, body) = metadata(&service, &thread, "inside-link").await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["kind"], "symlink");
    assert_eq!(body["size"].as_u64(), Some("run.sh".len() as u64));
    assert_eq!(body["inside"], true);

    // A link out of the checkout answers as the link with inside false, and its size is
    // the link's own text: nothing about the target, its size or its contents.
    std::fs::write(&elsewhere, "very secret bytes").unwrap();
    let target = elsewhere.to_string_lossy().into_owned();
    symlink(&elsewhere, root.join("outside-link")).unwrap();
    let (code, body) = metadata(&service, &thread, "outside-link").await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["kind"], "symlink");
    assert_eq!(body["exists"], true);
    assert_eq!(body["inside"], false);
    assert_eq!(body["size"].as_u64(), Some(target.len() as u64));
    assert!(
        body.get("target").is_none(),
        "never where a link points: {body}"
    );
    assert!(body.get("content").is_none(), "never any bytes: {body}");

    // A link into Git's folder is described the same way, and its target is not reached.
    symlink(".git/config", root.join("git-link")).unwrap();
    let (code, body) = metadata(&service, &thread, "git-link").await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["kind"], "symlink");
    assert_eq!(body["inside"], false);

    // A link walked through as a folder cannot lead a read out of the checkout.
    let escape = dir.path().join("escape");
    std::fs::create_dir_all(&escape).unwrap();
    std::fs::write(escape.join("hidden.txt"), "hidden").unwrap();
    symlink(&escape, root.join("escape-link")).unwrap();
    let (code, body) = metadata(&service, &thread, "escape-link/hidden.txt").await;
    assert_eq!(code, 400, "{body}");
}

#[cfg(unix)]
#[tokio::test]
async fn metadata_answers_a_pipe_without_opening_it() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let root = checkout(&service, &thread).await;
    let pipe = root.join("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .unwrap();
    assert!(made.success());

    // Opening a pipe for reading blocks until someone writes; metadata reads no bytes,
    // so the answer must come back on its own.
    let answer = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        metadata(&service, &thread, "pipe"),
    )
    .await
    .expect("a metadata read never opens the file, so a pipe cannot block it");
    assert_eq!(answer.0, 200, "{}", answer.1);
    assert_eq!(answer.1["exists"], true);
    assert_eq!(answer.1["inside"], true);
    assert!(
        answer.1["kind"].is_null(),
        "a pipe is not a file, folder or link: {}",
        answer.1
    );
}

#[cfg(unix)]
#[tokio::test]
async fn open_in_editor_runs_only_a_known_editor_on_a_checkout_file() {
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
    let (service, thread) = setup(
        &dir,
        Options {
            env: vec![("PATH".into(), path)],
            ..Options::default()
        },
        "codex",
    )
    .await;
    assert!(
        service
            .json("/api/editors")
            .await
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == "vscode")
    );
    let checkout = dir.path().join("library/repo/project");
    std::fs::write(checkout.join("a.txt"), "x").unwrap();
    let opened = format!("/api/threads/{thread}/files/open");
    let (status, _) = service
        .send(
            &opened,
            json!({ "path": "a.txt", "editor": "not-an-editor" }),
        )
        .await;
    assert_eq!(status, 400);
    let (status, _) = service
        .send(
            &opened,
            json!({ "path": "../../AGENTS.md", "editor": "vscode" }),
        )
        .await;
    assert_eq!(status, 400);
    assert!(!record.exists());
    let (status, _) = service
        .send(&opened, json!({ "path": "a.txt", "editor": "vscode" }))
        .await;
    assert_eq!(status, 202);
    // The editor runs detached, and on a busy machine it can take a while.
    let mut seen = String::new();
    for _ in 0..6000 {
        seen = std::fs::read_to_string(&record).unwrap_or_default();
        if !seen.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(seen.trim(), checkout.join("a.txt").to_str().unwrap());
}

async fn raw(service: &Service, thread: &str, path: &str) -> reqwest::RequestBuilder {
    service
        .get(&format!("/api/threads/{thread}/files/raw"))
        .query(&[("path", path)])
}

fn header<'a>(response: &'a reqwest::Response, name: &str) -> &'a str {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
}

const READ_CAP: u64 = 4 * 1024 * 1024;
const FULL_CAP: u64 = 32 * 1024 * 1024;

/// A file read with `full=true` when `full` is set.
async fn read_sized(service: &Service, thread: &str, path: &str, full: bool) -> (u16, Value) {
    let mut request = service
        .get(&format!("/api/threads/{thread}/files/content"))
        .query(&[("path", path)]);
    if full {
        request = request.query(&[("full", "true")]);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

fn text_file(root: &std::path::Path, name: &str, size: u64) {
    std::fs::write(root.join(name), vec![b'a'; usize::try_from(size).unwrap()]).unwrap();
}

#[tokio::test]
async fn a_read_states_its_cap_and_whether_the_file_can_be_written() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let root = checkout(&service, &thread).await;
    std::fs::write(root.join("open.txt"), "hi").unwrap();
    std::fs::write(root.join("locked.txt"), "hi").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            root.join("locked.txt"),
            std::fs::Permissions::from_mode(0o444),
        )
        .unwrap();
    }
    let (_, open) = read_sized(&service, &thread, "open.txt", false).await;
    assert_eq!(open["max_bytes"], READ_CAP, "{open}");
    assert_eq!(open["read_only"], false, "{open}");
    #[cfg(unix)]
    {
        let (_, locked) = read_sized(&service, &thread, "locked.txt", false).await;
        assert_eq!(locked["read_only"], true, "{locked}");
    }
}

#[tokio::test]
async fn a_read_stops_at_the_cap_exactly_and_full_opens_what_it_stopped() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let root = checkout(&service, &thread).await;
    text_file(&root, "at.txt", READ_CAP);
    text_file(&root, "over.txt", READ_CAP + 1);

    let (code, at) = read_sized(&service, &thread, "at.txt", false).await;
    assert_eq!(code, 200, "{at}");
    assert_eq!(at["truncated"], false);
    assert_eq!(at["content"].as_str().unwrap().len() as u64, READ_CAP);

    let (code, over) = read_sized(&service, &thread, "over.txt", false).await;
    assert_eq!(code, 200, "{over}");
    assert_eq!(over["truncated"], true);
    assert_eq!(over["size"], READ_CAP + 1);
    assert_eq!(over["max_bytes"], READ_CAP);
    assert_eq!(over["content"], "");

    let (code, full) = read_sized(&service, &thread, "over.txt", true).await;
    assert_eq!(code, 200, "{full}");
    assert_eq!(full["truncated"], false);
    assert_eq!(full["content"].as_str().unwrap().len() as u64, READ_CAP + 1);
    assert!(!full["revision"].as_str().unwrap().is_empty());
}

#[tokio::test]
async fn a_full_read_has_a_hard_cap_and_refuses_above_it() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let root = checkout(&service, &thread).await;
    for (name, size) in [("cap.txt", FULL_CAP), ("past.txt", FULL_CAP + 1)] {
        let file = std::fs::File::create(root.join(name)).unwrap();
        file.set_len(size).unwrap();
    }
    let (code, at) = read_sized(&service, &thread, "cap.txt", true).await;
    assert_eq!(code, 200, "{at}");
    assert_eq!(at["truncated"], false);
    assert_eq!(at["size"], FULL_CAP);

    let (code, past) = read_sized(&service, &thread, "past.txt", true).await;
    assert_eq!(code, 413, "{past}");
    assert_eq!(past["code"], "file_too_large", "{past}");
    // The refusal names the limit and the file's size, so a client need not hard-code the cap.
    assert_eq!(past["detail"]["limit_bytes"], FULL_CAP, "{past}");
    assert_eq!(past["detail"]["size"], FULL_CAP + 1, "{past}");
}

#[tokio::test]
async fn a_full_read_keeps_every_scope_check() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let (code, body) = read_sized(&service, &thread, "../outside.txt", true).await;
    assert_ne!(code, 200, "{body}");
    let (code, body) = read_sized(&service, &thread, ".git/config", true).await;
    assert_ne!(code, 200, "{body}");
}

async fn checkout(service: &Service, thread: &str) -> std::path::PathBuf {
    let body = service.json(&format!("/api/threads/{thread}")).await;
    body["cwd"].as_str().unwrap().into()
}

async fn outside(service: &Service, thread: &str, path: &str) -> (u16, Value) {
    let response = service
        .get(&format!("/api/threads/{thread}/files/outside"))
        .query(&[("path", path)])
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

fn full(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

fn repository_with_file(path: &std::path::Path, file: &str, content: &str) {
    std::fs::create_dir_all(path).unwrap();
    run_git(path, &["init", "-q", "-b", "main"]);
    run_git(path, &["config", "user.email", "t@example.com"]);
    run_git(path, &["config", "user.name", "T"]);
    run_git(path, &["config", "maintenance.auto", "false"]);
    std::fs::write(path.join(file), content).unwrap();
    run_git(path, &["add", "."]);
    run_git(path, &["commit", "-q", "-m", "first"]);
}

/// A service with the multi-repository beta on and a thread in two repositories, each on
/// its own worktree of the thread's folder. Both worktrees hold `same.png` with different
/// bytes: the primary's is `primary` and the other repository's is `other`.
struct RepoThread {
    // The service stops before the folder it holds is removed: fields drop in this order.
    service: Service,
    project: String,
    other: String,
    thread: String,
    cwd: std::path::PathBuf,
    primary_root: std::path::PathBuf,
    other_root: std::path::PathBuf,
    _dir: TempDir,
}

async fn repo_thread() -> RepoThread {
    repo_thread_with(Vec::new()).await
}

/// The same fixture with extra service environment, for a route that needs something the raw
/// tests do not (a browser path, or a PATH holding a fake editor).
async fn repo_thread_with(extra_env: Vec<(String, String)>) -> RepoThread {
    let dir = TempDir::new();
    let mut env = vec![("ORBYN_MULTI_REPO".into(), "1".into())];
    env.extend(extra_env);
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            env,
            ..Options::default()
        },
    );
    let main = dir.path().join("main");
    repository_with_file(&main, "same.png", "primary");
    let project = service.project(&main, true).await;
    let other = dir.path().join("other");
    repository_with_file(&other, "same.png", "other");
    let (status, row) = service
        .send(
            &format!("/api/projects/{project}/repos/add-folder"),
            json!({ "path": full(&other) }),
        )
        .await;
    assert_eq!(status, 200, "{row}");
    let other_repo = row["id"].as_str().unwrap().to_owned();
    let (status, body) = service
        .send(
            &format!("/api/projects/{project}/repos/{other_repo}/trust"),
            json!({}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let (status, thread) = service
        .send(
            &format!("/api/projects/{project}/repo-threads"),
            json!({
                "repos": [
                    { "repo_id": project, "base_branch": "main" },
                    { "repo_id": other_repo, "base_branch": "main" },
                ],
                "engine": "codex",
                "model": null,
                "permission_mode": "full_access",
            }),
        )
        .await;
    assert_eq!(status, 200, "{thread}");
    let thread = thread["id"].as_str().unwrap().to_owned();
    let held = service.json(&format!("/api/threads/{thread}")).await;
    let cwd = std::path::PathBuf::from(held["cwd"].as_str().unwrap());
    let listed = service.json(&format!("/api/threads/{thread}/repos")).await;
    let worktree = |repo_id: &str| {
        let name = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["repo_id"] == repo_id)
            .unwrap_or_else(|| panic!("no row for {repo_id}: {listed}"))["name"]
            .as_str()
            .unwrap()
            .to_owned();
        cwd.join(name)
    };
    RepoThread {
        primary_root: worktree(&project),
        other_root: worktree(&other_repo),
        service,
        project,
        other: other_repo,
        thread,
        cwd,
        _dir: dir,
    }
}

/// `GET .../files/raw` for one path, with the repository the caller names (absent is the
/// primary) and, when asked, the download flag.
async fn raw_of(
    service: &Service,
    thread: &str,
    path: &str,
    repo: Option<&str>,
    download: bool,
) -> reqwest::Response {
    let mut query = vec![("path".to_owned(), path.to_owned())];
    if let Some(repo) = repo {
        query.push(("repo_id".to_owned(), repo.to_owned()));
    }
    if download {
        query.push(("download".to_owned(), "true".to_owned()));
    }
    service
        .get(&format!("/api/threads/{thread}/files/raw"))
        .query(&query)
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn multi_repo_ignored_and_mutate_scope_by_repo_id() {
    let t = repo_thread().await;
    std::fs::write(t.primary_root.join(".gitignore"), "p-ignored/\n").unwrap();
    std::fs::create_dir_all(t.primary_root.join("p-ignored")).unwrap();
    std::fs::write(t.primary_root.join("p-ignored/x.txt"), "p").unwrap();
    std::fs::write(t.other_root.join(".gitignore"), "o-ignored/\n").unwrap();
    std::fs::create_dir_all(t.other_root.join("o-ignored")).unwrap();
    std::fs::write(t.other_root.join("o-ignored/y.txt"), "o").unwrap();

    assert_eq!(
        t.service
            .json(&format!("/api/threads/{}/files/ignored", t.thread))
            .await,
        json!(["p-ignored/"])
    );
    assert_eq!(
        t.service
            .json(&format!(
                "/api/threads/{}/files/ignored?repo_id={}",
                t.thread, t.project
            ))
            .await,
        json!(["p-ignored/"])
    );
    assert_eq!(
        t.service
            .json(&format!(
                "/api/threads/{}/files/ignored?repo_id={}",
                t.thread, t.other
            ))
            .await,
        json!(["o-ignored/"])
    );
    let missing = t
        .service
        .get(&format!(
            "/api/threads/{}/files/ignored?repo_id=no-such",
            t.thread
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status().as_u16(), 404);

    let (status, body) = t
        .service
        .send(
            &format!("/api/threads/{}/files/mutate?repo_id={}", t.thread, t.other),
            json!({"action": "create_file", "path": "other-only.txt"}),
        )
        .await;
    assert_eq!(status, 204, "{body}");
    assert!(t.other_root.join("other-only.txt").is_file());
    assert!(!t.primary_root.join("other-only.txt").exists());

    let (status, _) = t
        .service
        .send(
            &format!("/api/threads/{}/files/mutate?repo_id=no-such", t.thread),
            json!({"action": "create_file", "path": "nope.txt"}),
        )
        .await;
    assert_eq!(status, 404);
    assert!(!t.primary_root.join("nope.txt").exists());
    assert!(!t.other_root.join("nope.txt").exists());
}
