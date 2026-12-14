//! R1 `projects.mutate` (update and delete) route tests for `PATCH` and `DELETE /api/projects/{id}`.
use crate::support;

use std::path::Path;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git};

async fn patch_project(service: &Service, id: &str, body: Value) -> (u16, Value) {
    let response = service
        .client
        .patch(format!("{}/api/projects/{id}", service.url))
        .bearer_auth(&service.token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn delete_project(service: &Service, path: &str) -> (u16, Value) {
    let response = service
        .client
        .delete(format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn listed_projects(service: &Service) -> Vec<Value> {
    service
        .json("/api/projects")
        .await
        .as_array()
        .unwrap()
        .clone()
}

#[tokio::test]
async fn patch_project_renames_trims_enforces_length_and_persists_across_restart() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    service.ensure_workspace(dir.path()).await;

    let (status, created) = service
        .send("/api/projects/create", json!({ "name": "alpha" }))
        .await;
    assert_eq!(status, 201, "{created}");
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["metadata_revision"], "0");
    assert_eq!(created["trusted"], false);
    assert_eq!(created["managed"], true);

    // Trims surrounding whitespace, bumps metadata_revision, and leaves path/trust untouched.
    let (status, renamed) = patch_project(&service, &id, json!({ "name": "  Alpha Two  " })).await;
    assert_eq!(status, 200, "{renamed}");
    let mut expected = created.clone();
    expected["name"] = json!("Alpha Two");
    expected["metadata_revision"] = json!("1");
    assert_eq!(renamed, expected);

    // Exact 120-character Unicode boundary is accepted.
    let exact_max = "界".repeat(120);
    let (status, max_project) = patch_project(&service, &id, json!({ "name": exact_max })).await;
    assert_eq!(status, 200, "{max_project}");
    assert_eq!(max_project["name"], exact_max);
    assert_eq!(max_project["metadata_revision"], "2");

    // Empty, whitespace-only, over-limit, malformed JSON types, and missing Content-Type return 400.
    for invalid in [
        json!({ "name": "" }),
        json!({ "name": " \t\n " }),
        json!({ "name": "界".repeat(121) }),
        json!({ "name": 123 }),
        json!({ "name": Value::Null }),
        json!({}),
    ] {
        let (status, body) = patch_project(&service, &id, invalid.clone()).await;
        assert_eq!(status, 400, "{invalid}: {body}");
        assert_eq!(body["code"], "invalid_input", "{invalid}: {body}");
    }

    let plain_response = service
        .client
        .patch(format!("{}/api/projects/{id}", service.url))
        .bearer_auth(&service.token)
        .body(r#"{"name":"plain"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(plain_response.status(), 400);

    // Restarting reads back the persisted rename and revision.
    let restarted = service.restart();
    let row = listed_projects(&restarted)
        .await
        .into_iter()
        .find(|row| row["id"] == id)
        .unwrap();
    assert_eq!(row["name"], exact_max);
    assert_eq!(row["metadata_revision"], "2");
    restarted.stop().await;
}

#[tokio::test]
async fn patch_project_rejects_title_alone_and_ignores_other_t3_update_fields() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    service.ensure_workspace(dir.path()).await;

    let (status, created) = service
        .send("/api/projects/create", json!({ "name": "t3-payload" }))
        .await;
    assert_eq!(status, 201, "{created}");
    let id = created["id"].as_str().unwrap().to_owned();
    let prefs_before = service
        .json(&format!("/api/preferences?project_id={id}"))
        .await;

    // T3's `title` without `name` is rejected and changes nothing.
    let (status, err) = patch_project(&service, &id, json!({ "title": "Renamed by title" })).await;
    assert_eq!(status, 400, "{err}");
    assert_eq!(err["code"], "invalid_input");

    // T3's other payload fields (plus local-bypass attempts like `trusted: true`) are ignored when
    // sent alongside `name`: preferences live on `/api/projects/{id}/preferences`, icons on
    // `/api/settings/projects/{icon,image}`, trust on `POST /api/projects/{id}/trust`, and
    // `path` is immutable.
    let elsewhere = dir.path().join("elsewhere");
    let payload = json!({
        "name": "Updated Name",
        "workspaceRoot": elsewhere,
        "defaultModelSelection": { "provider": "codex", "model": "gpt-x" },
        "autoPull": true,
        "projectIcon": { "kind": "emoji", "emoji": "🚀" },
        "faviconPath": "/tmp/favicon.png",
        "defaultThreadEnvMode": "worktree",
        "scripts": [{ "id": "t", "name": "t", "command": "true" }],
        "trackedFolders": [elsewhere],
        "pinned": true,
        "archived": true,
        "trusted": true,
        "branch_name_instructions": "Use feat/",
    });
    let (status, updated) = patch_project(&service, &id, payload).await;
    assert_eq!(status, 200, "{updated}");
    let mut expected = created.clone();
    expected["name"] = json!("Updated Name");
    expected["metadata_revision"] = json!("1");
    assert_eq!(updated, expected);
    assert!(!elsewhere.exists());
    assert_eq!(
        service
            .json(&format!("/api/preferences?project_id={id}"))
            .await,
        prefs_before
    );

    // Unknown project id answers 404 not_found.
    let (status, missing) =
        patch_project(&service, "no-such-project", json!({ "name": "x" })).await;
    assert_eq!(status, 404, "{missing}");
    assert_eq!(missing["code"], "not_found");
    service.stop().await;
}

#[tokio::test]
async fn patch_and_delete_project_require_bearer_token_and_stay_local_class() {
    let dir = TempDir::new();
    let options = Options {
        args: vec!["--parent-stdin".into()],
        env: vec![("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into())],
    };
    let service = Service::start(&dir.path().join("data"), options);
    service.ensure_workspace(dir.path()).await;

    let (status, created) = service
        .send("/api/projects/create", json!({ "name": "auth-check" }))
        .await;
    assert_eq!(status, 201, "{created}");
    let id = created["id"].as_str().unwrap().to_owned();

    // Missing or wrong bearer token is rejected 401.
    let anon = reqwest::Client::new();
    for token in [None, Some("wrong-token")] {
        let mut req = anon
            .patch(format!("{}/api/projects/{id}", service.url))
            .json(&json!({ "name": "No auth" }));
        if let Some(t) = token {
            req = req.bearer_auth(t);
        }
        assert_eq!(req.send().await.unwrap().status(), 401);

        let mut del = anon.delete(format!("{}/api/projects/{id}", service.url));
        if let Some(t) = token {
            del = del.bearer_auth(t);
        }
        assert_eq!(del.send().await.unwrap().status(), 401);
    }

    // Confirm person-key enforcement is active on Person routes (`trust` and project `preferences`).
    let trust_without_key = service
        .post(&format!("/api/projects/{id}/trust"))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(trust_without_key.status(), 403);
    let prefs_without_key = service
        .client
        .put(format!("{}/api/projects/{id}/preferences", service.url))
        .bearer_auth(&service.token)
        .json(&json!({ "values": { "auto_pull": true } }))
        .send()
        .await
        .unwrap();
    assert_eq!(prefs_without_key.status(), 403);

    // `PATCH` and `DELETE /api/projects/{id}` are Local-class routes and succeed with the bearer
    // token alone (without `x-orbyn-person`).
    let (status, renamed) = patch_project(&service, &id, json!({ "name": "Local Rename" })).await;
    assert_eq!(status, 200, "{renamed}");
    assert_eq!(renamed["name"], "Local Rename");

    let (status, removed) = delete_project(&service, &format!("/api/projects/{id}")).await;
    assert_eq!(status, 200, "{removed}");
    assert_eq!(removed["files_removed"], false);

    // A removed project cannot be renamed (409 project_removed) or deleted again (404 not_found).
    let (status, patch_removed) = patch_project(&service, &id, json!({ "name": "Too Late" })).await;
    assert_eq!(status, 409, "{patch_removed}");
    assert_eq!(patch_removed["code"], "project_removed");

    let (status, delete_again) = delete_project(&service, &format!("/api/projects/{id}")).await;
    assert_eq!(status, 404, "{delete_again}");
    assert_eq!(delete_again["code"], "not_found");
    service.stop().await;
}

#[tokio::test]
async fn delete_project_covers_list_only_clean_disk_dirty_confirm_unmanaged_and_library() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    service.ensure_workspace(dir.path()).await;

    // 1. Default list-only delete keeps the folder and its Git history on disk.
    let (status, keep) = service
        .send(
            "/api/projects/create",
            json!({ "name": "keep-folder", "readme": true }),
        )
        .await;
    assert_eq!(status, 201, "{keep}");
    let keep_id = keep["id"].as_str().unwrap();
    let keep_path = Path::new(keep["path"].as_str().unwrap());
    let (status, removal) = delete_project(&service, &format!("/api/projects/{keep_id}")).await;
    assert_eq!(status, 200, "{removal}");
    assert_eq!(removal["files_removed"], false);
    assert_eq!(removal["kept_path"], keep["path"]);
    assert!(keep_path.join("README.md").exists());
    assert!(keep_path.join(".git").exists());
    assert!(
        !listed_projects(&service)
            .await
            .iter()
            .any(|p| p["id"] == keep_id)
    );

    // 2. `delete_files=true` removes a clean empty managed project from disk.
    let (status, empty) = service
        .send("/api/projects/create", json!({ "name": "clean-empty" }))
        .await;
    assert_eq!(status, 201, "{empty}");
    let empty_id = empty["id"].as_str().unwrap();
    let empty_path = Path::new(empty["path"].as_str().unwrap());
    let (status, removal) = delete_project(
        &service,
        &format!("/api/projects/{empty_id}?delete_files=true"),
    )
    .await;
    assert_eq!(status, 200, "{removal}");
    assert_eq!(
        removal,
        json!({ "files_removed": true, "kept_path": Value::Null })
    );
    assert!(!empty_path.exists());

    // 3. `delete_files=true` removes a clean managed clone from disk without touching upstream.
    let upstream = dir.path().join("upstream");
    std::fs::create_dir_all(&upstream).unwrap();
    run_git(&upstream, &["init", "-q", "-b", "main"]);
    run_git(&upstream, &["config", "user.email", "t@example.com"]);
    run_git(&upstream, &["config", "user.name", "T"]);
    std::fs::write(upstream.join("a.txt"), "hello\n").unwrap();
    run_git(&upstream, &["add", "."]);
    run_git(&upstream, &["commit", "-q", "-m", "init"]);

    let (status, cloned) = service
        .send(
            "/api/projects/clone",
            json!({ "url": upstream, "name": "clean-clone" }),
        )
        .await;
    assert_eq!(status, 201, "{cloned}");
    let cloned_id = cloned["id"].as_str().unwrap();
    let cloned_path = Path::new(cloned["path"].as_str().unwrap());
    assert!(cloned_path.join("a.txt").exists());
    let (status, removal) = delete_project(
        &service,
        &format!("/api/projects/{cloned_id}?delete_files=true"),
    )
    .await;
    assert_eq!(status, 200, "{removal}");
    assert_eq!(
        removal,
        json!({ "files_removed": true, "kept_path": Value::Null })
    );
    assert!(!cloned_path.exists());
    assert!(upstream.join("a.txt").exists());

    // 4. `delete_files=true` refuses dirty/unpushed work with 409; `confirm=true` unlists and keeps folder.
    let (status, dirty) = service
        .send(
            "/api/projects/clone",
            json!({ "url": upstream, "name": "dirty-clone" }),
        )
        .await;
    assert_eq!(status, 201, "{dirty}");
    let dirty_id = dirty["id"].as_str().unwrap();
    let dirty_path = Path::new(dirty["path"].as_str().unwrap());
    std::fs::write(dirty_path.join("notes.txt"), "unsaved\n").unwrap();

    let (status, refused) = delete_project(
        &service,
        &format!("/api/projects/{dirty_id}?delete_files=true"),
    )
    .await;
    assert_eq!(status, 409, "{refused}");
    assert_eq!(refused["code"], "project_has_work");
    assert_eq!(
        refused["detail"]["dirty_files"].as_array().unwrap().len(),
        1
    );
    assert!(dirty_path.join("notes.txt").exists());
    assert!(
        listed_projects(&service)
            .await
            .iter()
            .any(|p| p["id"] == dirty_id)
    );

    let (status, confirmed) = delete_project(
        &service,
        &format!("/api/projects/{dirty_id}?delete_files=true&confirm=true"),
    )
    .await;
    assert_eq!(status, 200, "{confirmed}");
    assert_eq!(
        confirmed,
        json!({ "files_removed": false, "kept_path": dirty["path"] })
    );
    assert!(dirty_path.join("notes.txt").exists());
    assert!(
        !listed_projects(&service)
            .await
            .iter()
            .any(|p| p["id"] == dirty_id)
    );

    // 5. `delete_files=true` on an unmanaged (`add`) folder is refused 400.
    let (status, added) = service
        .send("/api/projects/add", json!({ "path": upstream }))
        .await;
    assert_eq!(status, 201, "{added}");
    let added_id = added["id"].as_str().unwrap();
    let (status, refused_added) = delete_project(
        &service,
        &format!("/api/projects/{added_id}?delete_files=true"),
    )
    .await;
    assert_eq!(status, 400, "{refused_added}");
    assert_eq!(refused_added["code"], "invalid_input");
    assert!(upstream.join("a.txt").exists());

    // 6. The skills library cannot be removed (400), and unknown ids return 404.
    let library = listed_projects(&service)
        .await
        .into_iter()
        .find(|p| p["library"] == true)
        .unwrap();
    let library_id = library["id"].as_str().unwrap();
    let (status, lib_err) = delete_project(&service, &format!("/api/projects/{library_id}")).await;
    assert_eq!(status, 400, "{lib_err}");
    assert_eq!(lib_err["code"], "invalid_input");

    let (status, missing) = delete_project(&service, "/api/projects/does-not-exist").await;
    assert_eq!(status, 404, "{missing}");
    assert_eq!(missing["code"], "not_found");

    service.stop().await;
}
