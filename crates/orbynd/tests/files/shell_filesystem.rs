//! The shell and filesystem routes of parity row R2 that no other file pins: the editor
//! list, the folder browser's refusals, flags and default, and the attachment list and
//! delete answers. Real orbynd, real folders and a real git repository; nothing is mocked.

use crate::support;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use serde_json::Value;
use support::{Options, Service, TempDir, setup};

async fn browse(service: &Service, query: &[(&str, &str)]) -> (u16, Value) {
    let response = service
        .get("/api/fs/browse")
        .query(query)
        .send()
        .await
        .expect("browse answers");
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

fn names(listing: &Value) -> Vec<String> {
    listing["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|entry| entry["name"].as_str().expect("entry name").to_owned())
        .collect()
}

#[tokio::test]
async fn browse_sorts_without_case_and_marks_only_git_folders() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let root = dir.path().join("root");
    for name in ["beta", "Alpha", "gamma", "Delta"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    let repo = root.join("gamma");
    let init = Command::new("git")
        .args(["init", "--quiet"])
        .arg(&repo)
        .status()
        .expect("git runs");
    assert!(init.success());

    let (status, listing) = browse(&service, &[("path", root.to_str().unwrap())]).await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(names(&listing), ["Alpha", "beta", "Delta", "gamma"]);
    let flags: Vec<(String, bool)> = listing["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["name"].as_str().unwrap().to_owned(),
                entry["is_git"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        flags,
        [
            ("Alpha".to_owned(), false),
            ("beta".to_owned(), false),
            ("Delta".to_owned(), false),
            ("gamma".to_owned(), true),
        ]
    );
}

#[tokio::test]
async fn browse_reports_whether_the_listed_folder_is_git() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let plain = dir.path().join("plain");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    let init = Command::new("git")
        .args(["init", "--quiet"])
        .arg(&repo)
        .status()
        .expect("git runs");
    assert!(init.success());

    let (status, plain_listing) = browse(&service, &[("path", plain.to_str().unwrap())]).await;
    assert_eq!(status, 200, "{plain_listing}");
    assert_eq!(plain_listing["is_git"], false);

    let (status, repo_listing) = browse(&service, &[("path", repo.to_str().unwrap())]).await;
    assert_eq!(status, 200, "{repo_listing}");
    assert_eq!(repo_listing["is_git"], true);
}

#[tokio::test]
async fn browse_refuses_a_relative_a_missing_and_a_file_path_with_a_plain_400() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let file = dir.path().join("file.txt");
    std::fs::write(&file, "x").unwrap();

    let (status, body) = browse(&service, &[("path", "relative/folder")]).await;
    assert_eq!(status, 400, "{body}");
    assert!(body.to_string().contains("absolute folder path"), "{body}");

    let missing = dir.path().join("nowhere");
    let (status, body) = browse(&service, &[("path", missing.to_str().unwrap())]).await;
    assert_eq!(status, 400, "{body}");
    assert!(body.to_string().contains("cannot be opened"), "{body}");

    let (status, body) = browse(&service, &[("path", file.to_str().unwrap())]).await;
    assert_eq!(status, 400, "{body}");
    assert!(body.to_string().contains("cannot be read"), "{body}");
}

// HOME is the unix variable; Windows reads USERPROFILE.
#[cfg(unix)]
#[tokio::test]
async fn browse_without_a_path_starts_in_the_home_folder() {
    let dir = TempDir::new();
    let home = dir.path().join("home");
    std::fs::create_dir_all(home.join("Projects")).unwrap();
    std::fs::write(home.join("notes.txt"), "x").unwrap();
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![("HOME".into(), home.to_string_lossy().into_owned())],
            ..Options::default()
        },
    );
    // An empty `path` is the same as none.
    for query in [&[][..], &[("path", "")][..]] {
        let (status, listing) = browse(&service, query).await;
        assert_eq!(status, 200, "{listing}");
        assert_eq!(
            support::canonical(listing["path"].as_str().unwrap()),
            support::canonical(&home)
        );
        assert_eq!(names(&listing), ["Projects"]);
    }
}

// Stand-in editors are shell scripts, so this runs on unix only (as scm.rs does).
#[cfg(unix)]
#[tokio::test]
async fn editors_lists_what_is_on_the_path_with_its_launch_style_and_the_file_manager_last() {
    let dir = TempDir::new();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for program in ["code", "subl"] {
        let path = bin.join(program);
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![("PATH".into(), path)],
            ..Options::default()
        },
    );
    let editors = service.json("/api/editors").await;
    let editors = editors.as_array().expect("an array");
    let find = |id: &str| editors.iter().find(|editor| editor["id"] == id);

    let code = find("vscode").expect("VS Code is offered when `code` is on the path");
    assert_eq!(code["name"], "VS Code");
    assert_eq!(code["launch_style"], "goto");
    assert_eq!(code["file_manager"], false);
    let sublime = find("sublime").expect("Sublime Text is offered when `subl` is on the path");
    assert_eq!(sublime["launch_style"], "path");

    // Each editor is offered once, and the file manager is always the last row.
    let mut ids: Vec<&str> = editors
        .iter()
        .map(|editor| editor["id"].as_str().unwrap())
        .collect();
    let last = editors.last().expect("at least the file manager");
    assert_eq!(last["id"], "file_manager");
    assert_eq!(last["file_manager"], true);
    assert_eq!(last["launch_style"], "");
    assert_eq!(
        editors
            .iter()
            .filter(|editor| editor["file_manager"] == true)
            .count(),
        1
    );
    ids.sort_unstable();
    let total = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), total, "an editor is listed twice: {ids:?}");
}

#[tokio::test]
async fn the_attachment_list_follows_upload_order_and_a_delete_leaves_the_rest() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let list = format!("/api/threads/{thread}/attachments");
    assert_eq!(service.json(&list).await.as_array().unwrap().len(), 0);

    let mut ids = Vec::new();
    for (name, bytes) in [("one.txt", "1"), ("two.txt", "22"), ("three.txt", "333")] {
        let response = service
            .post(&list)
            .query(&[("name", name)])
            .header("Content-Type", "text/plain")
            .body(bytes.to_owned())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 201);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["thread_id"], thread.as_str());
        assert_eq!(body["size"], bytes.len());
        ids.push(body["id"].as_str().unwrap().to_owned());
    }
    let listed = service.json(&list).await;
    let order: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(order, ["one.txt", "two.txt", "three.txt"]);

    let delete = |id: &str| {
        service
            .client
            .delete(format!("{}/api/attachments/{id}", service.url))
            .bearer_auth(&service.token)
            .send()
    };
    assert_eq!(delete(&ids[1]).await.unwrap().status(), 204);
    let listed = service.json(&list).await;
    let order: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(order, ["one.txt", "three.txt"]);
    // The stored file went with the record; the others stay.
    assert_eq!(
        std::fs::read_dir(dir.path().join("data/attachments"))
            .unwrap()
            .count(),
        2
    );
    // A second delete and an unknown id are both not found.
    assert_eq!(delete(&ids[1]).await.unwrap().status(), 404);
    assert_eq!(delete("missing").await.unwrap().status(), 404);
}

#[tokio::test]
async fn attachments_of_an_unknown_thread_are_not_found_and_an_upload_without_a_type_is_binary() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let (list, upload) = (
        service.get("/api/threads/missing/attachments").send().await,
        service
            .post("/api/threads/missing/attachments")
            .query(&[("name", "a.txt")])
            .body("x")
            .send()
            .await,
    );
    assert_eq!(list.unwrap().status(), 404);
    assert_eq!(upload.unwrap().status(), 404);

    let response = service
        .post(&format!("/api/threads/{thread}/attachments"))
        .query(&[("name", "")])
        .body("x")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let body: Value = response.json().await.unwrap();
    // No name is `attachment`, and no Content-Type is a binary file.
    assert_eq!(body["name"], "attachment");
    assert_eq!(body["mime"], "application/octet-stream");
}

#[tokio::test]
async fn browse_offloaded_lists_git_directory_and_rejects_relative_path() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let workspace = dir.path().join("workspace");
    let repo = workspace.join("my-repo");
    let plain = workspace.join("plain-dir");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&plain).unwrap();
    let init = Command::new("git")
        .args(["init", "--quiet"])
        .arg(&repo)
        .status()
        .expect("git runs");
    assert!(init.success());

    let (status, listing) = browse(&service, &[("path", workspace.to_str().unwrap())]).await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(listing["is_git"], false);
    assert_eq!(names(&listing), ["my-repo", "plain-dir"]);
    let entries = listing["entries"].as_array().unwrap();
    assert_eq!(entries[0]["is_git"], true);
    assert_eq!(entries[1]["is_git"], false);

    let (bad_status, bad_body) = browse(&service, &[("path", "not/an/absolute/path")]).await;
    assert_eq!(bad_status, 400, "{bad_body}");
    assert!(
        bad_body.to_string().contains("absolute folder path"),
        "{bad_body}"
    );
    service.stop().await;
}
