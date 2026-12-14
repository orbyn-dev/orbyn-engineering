//! Real Git worktree cleanup honors project policy without granting force removal.
use crate::support;
use serde_json::{Value, json};
use std::path::PathBuf;
use support::{Options, Service, TempDir, setup};

async fn put(service: &Service, project: Option<&str>, value: Value) -> u16 {
    let path = project.map_or_else(
        || "/api/preferences".into(),
        |id| format!("/api/projects/{id}/preferences"),
    );
    service
        .client
        .put(format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .json(&json!({"values":value}))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}
async fn tree(service: &Service, project: &str, name: &str) -> (String, PathBuf) {
    let projects = service.json("/api/projects").await;
    let root = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == project)
        .unwrap()["path"]
        .as_str()
        .unwrap();
    let root = std::path::Path::new(root);
    support::run_git(root, &["add", "."]);
    support::run_git(
        root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "--allow-empty",
            "-qm",
            "Fixture",
        ],
    );
    let (code, made) = service
        .send(
            "/api/threads",
            json!({"project_id":project,"engine":"codex","worktree":name}),
        )
        .await;
    assert_eq!(code, 201, "{made}");
    let id = made["id"].as_str().unwrap().to_owned();
    assert_eq!(service.patch(&id, json!({"settled":true})).await.0, 200);
    (id, PathBuf::from(made["cwd"].as_str().unwrap()))
}
async fn clean(service: &Service) -> Value {
    let (code, report) = service.send("/api/storage/cleanup", json!({})).await;
    assert_eq!(code, 200, "{report}");
    report
}

#[tokio::test]
async fn project_off_custom_and_inherit_control_actual_worktree_removal() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let thread = service.json(&format!("/api/threads/{base}")).await;
    let project = thread["project_id"].as_str().unwrap();
    assert_eq!(
        put(
            &service,
            None,
            json!({"storage_cleanup":{"worktree_settled_after_days":0}})
        )
        .await,
        200
    );
    let (_, path) = tree(&service, project, "project-policy").await;
    assert_eq!(
        put(
            &service,
            Some(project),
            json!({"worktree_cleanup":{"mode":"off"}})
        )
        .await,
        200
    );
    clean(&service).await;
    assert!(path.exists());
    assert_eq!(
        put(
            &service,
            Some(project),
            json!({"worktree_cleanup":{"mode":"custom","rules":{}}})
        )
        .await,
        200
    );
    clean(&service).await;
    assert!(
        path.exists(),
        "custom empty rules are Off, not global fallback"
    );
    assert_eq!(
        put(
            &service,
            Some(project),
            json!({"worktree_cleanup":{"mode":"custom","rules":{"settled_after_days":0}}})
        )
        .await,
        200
    );
    clean(&service).await;
    assert!(!path.exists());
    let (_, path) = tree(&service, project, "inherited-policy").await;
    assert_eq!(
        put(&service, Some(project), json!({"worktree_cleanup":null})).await,
        200
    );
    clean(&service).await;
    assert!(!path.exists());
    service.stop().await;
}

#[tokio::test]
async fn empty_project_policy_inherits_environment_off_and_legacy_project_rules_are_ignored() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let thread = service.json(&format!("/api/threads/{base}")).await;
    let project = thread["project_id"].as_str().unwrap();
    let (_, path) = tree(&service, project, "legacy-policy").await;
    assert_eq!(put(&service,None,json!({"storage_cleanup":{"worktree_settled_after_days":0},"worktree_cleanup":{"mode":"off"}})).await,200);
    assert_eq!(
        put(
            &service,
            Some(project),
            json!({"worktree_cleanup":{},"storage_cleanup":{"worktree_settled_after_days":0}})
        )
        .await,
        200
    );
    clean(&service).await;
    assert!(path.exists());
    assert_eq!(
        put(
            &service,
            None,
            json!({"storage_cleanup":{},"worktree_cleanup":{}})
        )
        .await,
        200
    );
    clean(&service).await;
    assert!(
        path.exists(),
        "legacy project storage_cleanup never enables worktree cleanup"
    );
    service.stop().await;
}

#[tokio::test]
async fn another_projects_live_subfolder_and_dirty_files_prevent_removal() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let thread = service.json(&format!("/api/threads/{base}")).await;
    let project = thread["project_id"].as_str().unwrap();
    let (_, path) = tree(&service, project, "shared-policy").await;
    assert_eq!(
        put(
            &service,
            Some(project),
            json!({"worktree_cleanup":{"mode":"custom","rules":{"settled_after_days":0}}})
        )
        .await,
        200
    );
    let child = path.join("selected");
    std::fs::create_dir_all(&child).unwrap();
    let (code, added) = service
        .send("/api/projects/add", json!({"path":child}))
        .await;
    assert_eq!(code, 201, "{added}");
    let other = added["id"].as_str().unwrap();
    assert_eq!(
        service
            .send(&format!("/api/projects/{other}/trust"), json!({}))
            .await
            .0,
        200
    );
    let live = service.thread(other, "codex").await;
    let report = clean(&service).await;
    assert!(path.exists());
    assert_eq!(
        report["entries"][0]["reason"],
        "Another active thread uses it"
    );
    assert_eq!(service.patch(&live, json!({"settled":true})).await.0, 200);
    std::fs::write(path.join("unsaved.txt"), "keep").unwrap();
    clean(&service).await;
    assert!(path.exists());
    std::fs::remove_file(path.join("unsaved.txt")).unwrap();
    clean(&service).await;
    assert!(!path.exists());
    service.stop().await;
}

#[tokio::test]
async fn known_policy_shapes_reject_invalid_values_without_replacing_a_valid_policy() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let thread = service.json(&format!("/api/threads/{base}")).await;
    let project = thread["project_id"].as_str().unwrap();
    assert_eq!(
        put(
            &service,
            Some(project),
            json!({"worktree_cleanup":{"mode":"off","future":17}})
        )
        .await,
        200
    );
    for bad in [
        json!({"mode":"inherit"}),
        json!({"mode":"custom"}),
        json!({"rules":{}}),
        json!({"mode":"off","rules":[]}),
        json!({"mode":"custom","rules":{"settled_after_days":-1}}),
        json!({"mode":"custom","rules":{"settled_after_days":0.5}}),
        json!({"mode":"custom","rules":{"settled_after_days":3651}}),
    ] {
        assert_eq!(
            put(&service, Some(project), json!({"worktree_cleanup":bad})).await,
            400
        );
    }
    let prefs = service
        .json(&format!("/api/preferences?project_id={project}"))
        .await;
    assert_eq!(
        prefs
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["key"] == "worktree_cleanup")
            .unwrap()["value"],
        json!({"mode":"off","future":17})
    );
    service.stop().await;
}

#[tokio::test]
async fn mixed_group_nested_rule_patches_preserve_each_members_forward_fields_and_fence_stale_edits()
 {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let first = service.json(&format!("/api/threads/{base}")).await;
    let first = service
        .json("/api/projects")
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == first["project_id"])
        .unwrap()
        .clone();
    let (code, second) = service
        .send("/api/projects/create", json!({"name":"second"}))
        .await;
    assert_eq!(code, 201);
    for (index, project) in [&first, &second].iter().enumerate() {
        support::run_git(
            std::path::Path::new(project["path"].as_str().unwrap()),
            &[
                "config",
                "remote.origin.url",
                "https://example.test/group/repo.git",
            ],
        );
        assert_eq!(put(&service,project["id"].as_str(),json!({"worktree_cleanup":{"mode":"custom","future":index,"rules":{"settled_after_days":8,"future_rule":index}}})).await,200);
    }
    let catalog = service
        .send("/api/settings/project-scopes", json!({}))
        .await
        .1;
    let group = catalog["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| {
            g["members"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["project_id"] == first["id"])
        })
        .unwrap();
    let scope = json!({"selection":{"kind":"project_group","group_key":group["key"]}});
    let (code, query) = service
        .send(
            "/api/settings/preferences/query",
            json!({"scope":scope,"keys":["worktree_cleanup"]}),
        )
        .await;
    assert_eq!(code, 200, "{query}");
    let revision = query["rows"][0]["revision"].clone();
    let body = json!({"scope":scope,"membership_version":query["catalog"]["version"],"if_match":{"worktree_cleanup":revision},"edits":{"worktree_cleanup":{"op":"set","value":{"rules":{"settled_after_days":0}}}}});
    let request = || {
        service
            .client
            .put(format!("{}/api/settings/preferences", service.url))
            .bearer_auth(&service.token)
            .json(&body)
    };
    let response = request().send().await.unwrap();
    assert_eq!(
        response.status().as_u16(),
        200,
        "{}",
        response.text().await.unwrap()
    );
    assert_eq!(request().send().await.unwrap().status().as_u16(), 409);
    for (index, project) in [&first, &second].iter().enumerate() {
        let prefs = service
            .json(&format!(
                "/api/preferences?project_id={}",
                project["id"].as_str().unwrap()
            ))
            .await;
        let value = &prefs
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["key"] == "worktree_cleanup")
            .unwrap()["value"];
        assert_eq!(
            *value,
            json!({"mode":"custom","future":index,"rules":{"settled_after_days":0,"future_rule":index}})
        );
    }
    service.stop().await;
}

async fn custom_transition(service: &Service, project: &str, group_scope: bool) {
    let catalog = service
        .send("/api/settings/project-scopes", json!({}))
        .await
        .1;
    let group = catalog["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| {
            g["members"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["project_id"] == project)
        })
        .unwrap();
    let selection = if group_scope {
        json!({"kind":"project_group","group_key":group["key"]})
    } else {
        json!({"kind":"checkout","group_key":group["key"],"project_id":project})
    };
    let scope = json!({"selection":selection});
    let (status, query) = service
        .send(
            "/api/settings/preferences/query",
            json!({"scope":scope,"keys":["worktree_cleanup"]}),
        )
        .await;
    assert_eq!(status, 200, "{query}");
    let body = json!({"scope":scope,"membership_version":query["catalog"]["version"],"if_match":{"worktree_cleanup":query["rows"][0]["revision"]},"edits":{"worktree_cleanup":{"op":"set","value":{"mode":"custom","rules":{}}}}});
    let response = service
        .client
        .put(format!("{}/api/settings/preferences", service.url))
        .bearer_auth(&service.token)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.status().as_u16(),
        200,
        "{}",
        response.text().await.unwrap()
    );
}
async fn saved_policy(service: &Service, project: &str) -> Value {
    service
        .json(&format!("/api/preferences?project_id={project}"))
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["key"] == "worktree_cleanup")
        .unwrap()["value"]
        .clone()
}

#[tokio::test]
async fn custom_transition_captures_legacy_environment_and_empty_project_inheritance() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let thread = service.json(&format!("/api/threads/{base}")).await;
    let project = thread["project_id"].as_str().unwrap();
    assert_eq!(
        put(
            &service,
            None,
            json!({"storage_cleanup":{"worktree_settled_after_days":12}})
        )
        .await,
        200
    );
    custom_transition(&service, project, false).await;
    assert_eq!(
        saved_policy(&service, project)
            .await
            .pointer("/rules/settled_after_days"),
        Some(&json!(12))
    );
    assert_eq!(
        put(
            &service,
            None,
            json!({"worktree_cleanup":{"mode":"custom","rules":{"settled_after_days":14}}})
        )
        .await,
        200
    );
    assert_eq!(
        put(&service, Some(project), json!({"worktree_cleanup":{}})).await,
        200
    );
    custom_transition(&service, project, false).await;
    assert_eq!(
        saved_policy(&service, project)
            .await
            .pointer("/rules/settled_after_days"),
        Some(&json!(14))
    );
    service.stop().await;
}

#[tokio::test]
async fn custom_transition_off_does_not_resurrect_an_inactive_age() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let thread = service.json(&format!("/api/threads/{base}")).await;
    let project = thread["project_id"].as_str().unwrap();
    assert_eq!(put(&service,Some(project),json!({"worktree_cleanup":{"mode":"off","future":1,"rules":{"settled_after_days":3,"future_rule":2}}})).await,200);
    custom_transition(&service, project, false).await;
    assert_eq!(
        saved_policy(&service, project).await,
        json!({"mode":"custom","future":1,"rules":{"settled_after_days":null,"future_rule":2}})
    );
    service.stop().await;
}

#[tokio::test]
async fn mixed_custom_transition_uses_each_members_effective_rule() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let thread = service.json(&format!("/api/threads/{base}")).await;
    let first = thread["project_id"].as_str().unwrap();
    let (code, second) = service
        .send("/api/projects/create", json!({"name":"mixed-second"}))
        .await;
    assert_eq!(code, 201);
    let second = second["id"].as_str().unwrap();
    let projects = service.json("/api/projects").await;
    for id in [first, second] {
        let p = projects
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap();
        support::run_git(
            std::path::Path::new(p["path"].as_str().unwrap()),
            &[
                "config",
                "remote.origin.url",
                "https://example.test/group/transition.git",
            ],
        );
    }
    assert_eq!(put(&service,Some(first),json!({"worktree_cleanup":{"mode":"custom","future":1,"rules":{"settled_after_days":3,"future_rule":11}}})).await,200);
    assert_eq!(put(&service,Some(second),json!({"worktree_cleanup":{"mode":"off","future":2,"rules":{"settled_after_days":9,"future_rule":22}}})).await,200);
    custom_transition(&service, first, true).await;
    assert_eq!(
        saved_policy(&service, first).await,
        json!({"mode":"custom","future":1,"rules":{"settled_after_days":3,"future_rule":11}})
    );
    assert_eq!(
        saved_policy(&service, second).await,
        json!({"mode":"custom","future":2,"rules":{"settled_after_days":null,"future_rule":22}})
    );
    service.stop().await;
}

// Merged and unchanged worktrees: local Git state only, off unless a rule sets an age.

const IDENT: [&str; 4] = [
    "-c",
    "user.name=Fixture",
    "-c",
    "user.email=fixture@example.test",
];

fn git_ident(path: &std::path::Path, args: &[&str]) {
    let mut all = IDENT.to_vec();
    all.extend_from_slice(args);
    support::run_git(path, &all);
}

/// A settled worktree thread: its folder, its branch and the project's own folder.
async fn own_tree(
    service: &Service,
    project: &str,
    name: &str,
) -> (String, PathBuf, String, PathBuf) {
    let (id, path) = tree(service, project, name).await;
    let thread = service.json(&format!("/api/threads/{id}")).await;
    let branch = thread["worktree"]["branch"].as_str().unwrap().to_owned();
    let projects = service.json("/api/projects").await;
    let root = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == project)
        .unwrap()["path"]
        .as_str()
        .unwrap()
        .into();
    (id, path, branch, root)
}

fn branch_exists(root: &std::path::Path, branch: &str) -> bool {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["branch", "--list", branch])
        .output()
        .unwrap();
    !String::from_utf8_lossy(&out.stdout).trim().is_empty()
}

async fn custom(service: &Service, project: &str, rules: Value) {
    assert_eq!(
        put(
            service,
            Some(project),
            json!({"worktree_cleanup":{"mode":"custom","rules":rules}})
        )
        .await,
        200
    );
}

async fn project_of(service: &Service, base: &str) -> String {
    service.json(&format!("/api/threads/{base}")).await["project_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn a_merged_worktree_is_removed_by_its_rule_and_its_branch_stays() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let project = project_of(&service, &base).await;
    let (_, path, branch, root) = own_tree(&service, &project, "merged-one").await;
    std::fs::write(path.join("work.txt"), "work").unwrap();
    git_ident(&path, &["add", "."]);
    git_ident(&path, &["commit", "-qm", "Work"]);
    custom(&service, &project, json!({"merged_after_days":0})).await;
    clean(&service).await;
    assert!(
        path.exists(),
        "not merged yet: its commit is not in the base"
    );
    git_ident(&root, &["merge", "-q", "--ff-only", &branch]);
    let preview = service.json("/api/storage/cleanup/preview").await;
    assert_eq!(preview["count"], 1, "{preview}");
    assert!(
        preview["entries"][0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("Merged into "),
        "{preview}"
    );
    let report = clean(&service).await;
    assert!(!path.exists(), "{report}");
    assert!(
        branch_exists(&root, &branch),
        "only the folder goes, never the branch"
    );
    service.stop().await;
}

#[tokio::test]
async fn a_squash_merged_worktree_does_not_count_as_merged() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let project = project_of(&service, &base).await;
    let (_, path, branch, root) = own_tree(&service, &project, "squashed").await;
    std::fs::write(path.join("work.txt"), "work").unwrap();
    git_ident(&path, &["add", "."]);
    git_ident(&path, &["commit", "-qm", "Work"]);
    git_ident(&root, &["merge", "-q", "--squash", &branch]);
    git_ident(&root, &["commit", "-qm", "Squashed"]);
    custom(
        &service,
        &project,
        json!({"merged_after_days":0,"unchanged_after_days":0}),
    )
    .await;
    clean(&service).await;
    assert!(
        path.exists(),
        "the squash commit is not the branch's tip: local ancestry says unmerged"
    );
    service.stop().await;
}

#[tokio::test]
async fn a_merged_worktree_with_unsaved_files_or_a_live_thread_in_it_is_kept() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let project = project_of(&service, &base).await;
    let (_, path, branch, root) = own_tree(&service, &project, "merged-busy").await;
    std::fs::write(path.join("work.txt"), "work").unwrap();
    git_ident(&path, &["add", "."]);
    git_ident(&path, &["commit", "-qm", "Work"]);
    git_ident(&root, &["merge", "-q", "--ff-only", &branch]);
    custom(&service, &project, json!({"merged_after_days":0})).await;
    std::fs::write(path.join("unsaved.txt"), "keep").unwrap();
    let preview = service.json("/api/storage/cleanup/preview").await;
    assert_eq!(preview["entries"][0]["eligible"], false, "{preview}");
    clean(&service).await;
    assert!(path.exists(), "a dirty tree is never removed");
    std::fs::remove_file(path.join("unsaved.txt")).unwrap();
    let child = path.join("selected");
    std::fs::create_dir_all(&child).unwrap();
    let (code, added) = service
        .send("/api/projects/add", json!({"path":child}))
        .await;
    assert_eq!(code, 201, "{added}");
    let other = added["id"].as_str().unwrap();
    assert_eq!(
        service
            .send(&format!("/api/projects/{other}/trust"), json!({}))
            .await
            .0,
        200
    );
    let live = service.thread(other, "codex").await;
    let report = clean(&service).await;
    assert!(path.exists(), "{report}");
    assert_eq!(
        report["entries"][0]["reason"],
        "Another active thread uses it"
    );
    assert_eq!(service.patch(&live, json!({"settled":true})).await.0, 200);
    clean(&service).await;
    assert!(!path.exists());
    service.stop().await;
}

#[tokio::test]
async fn an_unchanged_worktree_is_removed_by_its_own_rule_and_a_changed_one_is_not() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let project = project_of(&service, &base).await;
    let (_, fresh, _, _) = own_tree(&service, &project, "unchanged-one").await;
    let (_, worked, _, _) = own_tree(&service, &project, "unchanged-two").await;
    std::fs::write(worked.join("work.txt"), "work").unwrap();
    git_ident(&worked, &["add", "."]);
    git_ident(&worked, &["commit", "-qm", "Work"]);
    custom(&service, &project, json!({"merged_after_days":0})).await;
    clean(&service).await;
    assert!(
        fresh.exists(),
        "the merged rule needs work that was merged, not no work"
    );
    custom(&service, &project, json!({"unchanged_after_days":0})).await;
    let preview = service.json("/api/storage/cleanup/preview").await;
    let reasons: Vec<&str> = preview["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["eligible"] == true)
        .map(|entry| entry["reason"].as_str().unwrap())
        .collect();
    assert_eq!(reasons, ["Unchanged since it was made"], "{preview}");
    clean(&service).await;
    assert!(!fresh.exists());
    assert!(
        worked.exists(),
        "a worktree with its own commit is not unchanged"
    );
    service.stop().await;
}

#[tokio::test]
async fn the_new_rules_are_off_by_default_validated_and_wait_for_their_age() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let project = project_of(&service, &base).await;
    let (_, path, _, _) = own_tree(&service, &project, "defaults").await;
    clean(&service).await;
    assert!(path.exists(), "no rule set: nothing is removed");
    assert_eq!(
        put(
            &service,
            None,
            json!({"worktree_cleanup":{"mode":"custom","rules":{"unchanged_after_days":0}}})
        )
        .await,
        200
    );
    clean(&service).await;
    assert!(
        !path.exists(),
        "the environment's rule applies to a project that inherits"
    );
    for bad in [
        json!({"mode":"custom","rules":{"merged_after_days":-1}}),
        json!({"mode":"custom","rules":{"unchanged_after_days":"7"}}),
        json!({"mode":"custom","rules":{"merged_after_days":3651}}),
    ] {
        assert_eq!(
            put(&service, Some(&project), json!({"worktree_cleanup":bad})).await,
            400
        );
    }
    let (_, waits, _, _) = own_tree(&service, &project, "waits").await;
    custom(&service, &project, json!({"unchanged_after_days":30})).await;
    clean(&service).await;
    assert!(waits.exists(), "settled today, the rule says 30 days");
    service.stop().await;
}

#[tokio::test]
async fn a_tag_named_like_the_branch_does_not_hide_the_merge() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let project = project_of(&service, &base).await;
    let (_, path, branch, root) = own_tree(&service, &project, "tagged").await;
    std::fs::write(path.join("work.txt"), "work").unwrap();
    git_ident(&path, &["add", "."]);
    git_ident(&path, &["commit", "-qm", "Work"]);
    git_ident(&root, &["merge", "-q", "--ff-only", &branch]);
    // `symbolic-ref --short HEAD` answers `heads/<name>` when a tag shares the branch's name.
    let checked_out = String::from_utf8(
        std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["symbolic-ref", "--short", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    git_ident(&root, &["tag", checked_out.trim()]);
    custom(&service, &project, json!({"merged_after_days":0})).await;
    let report = clean(&service).await;
    assert!(!path.exists(), "{report}");
    service.stop().await;
}

// The `kinds` filter and the owning project on worktree entries.

/// Every kind is due: a settled worktree, an old log and an old browser artifact.
async fn all_kinds_due(
    dir: &TempDir,
    service: &Service,
    base: &str,
    name: &str,
) -> (String, PathBuf, PathBuf, PathBuf) {
    let project = project_of(service, base).await;
    assert_eq!(
        put(
            service,
            None,
            json!({"storage_cleanup":{
                "worktree_settled_after_days":0,
                "logs_after_days":0,
                "browser_artifacts_after_days":0
            }})
        )
        .await,
        200
    );
    let (_, path) = tree(service, &project, name).await;
    let logs = dir.path().join("data/logs");
    let artifacts = dir.path().join("data/browser-artifacts");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::create_dir_all(&artifacts).unwrap();
    let (log, artifact) = (logs.join("old.log"), artifacts.join("old.png"));
    std::fs::write(&log, "x").unwrap();
    std::fs::write(&artifact, "x").unwrap();
    (project, path, log, artifact)
}

/// The distinct kinds in a report, sorted: the service's own log files count as `log` too.
fn kinds_of(report: &Value) -> Vec<&str> {
    let mut kinds: Vec<&str> = report["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["kind"].as_str().unwrap())
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    kinds
}

#[tokio::test]
async fn a_filtered_run_returns_its_report_but_keeps_the_stored_full_report() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let (project, _, log, artifact) = all_kinds_due(&dir, &service, &base, "stored-full").await;
    let full = clean(&service).await;
    assert_eq!(kinds_of(&full), ["artifact", "log", "worktree"]);
    let stored = service.json("/api/storage/cleanup").await;
    assert_eq!(stored, full);
    // A second worktree is due and the old files are back, so the filtered run has work to do.
    let (_, path) = tree(&service, &project, "only-trees").await;
    std::fs::write(&log, "x").unwrap();
    std::fs::write(&artifact, "x").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let (code, report) = service
        .send("/api/storage/cleanup", json!({"kinds":["worktree"]}))
        .await;
    assert_eq!(code, 200, "{report}");
    assert_eq!(kinds_of(&report), ["worktree"]);
    assert!(!path.exists());
    assert!(log.exists() && artifact.exists());
    assert_ne!(report["ran_at"], stored["ran_at"]);
    let after = service.json("/api/storage/cleanup").await;
    assert_eq!(after, stored, "a filtered run is returned, never stored");
    assert_eq!(after.to_string(), stored.to_string());
    // A full run still replaces the report.
    let again = clean(&service).await;
    assert_eq!(service.json("/api/storage/cleanup").await, again);
    assert_ne!(again["ran_at"], stored["ran_at"]);
    service.stop().await;
}

#[tokio::test]
async fn the_preview_and_the_query_form_take_the_same_filter() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let (_, path, log, _) = all_kinds_due(&dir, &service, &base, "preview-kinds").await;
    let preview = service.json("/api/storage/cleanup/preview?kinds=log").await;
    assert_eq!(kinds_of(&preview), ["log"]);
    assert_eq!(preview["groups"].as_array().unwrap().len(), 1);
    let (code, report) = service
        .send("/api/storage/cleanup?kinds=log,artifact", json!({}))
        .await;
    assert_eq!(code, 200, "{report}");
    assert!(!log.exists() && path.exists());
    service.stop().await;
}

#[tokio::test]
async fn no_kinds_still_removes_every_kind() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let (_, path, log, artifact) = all_kinds_due(&dir, &service, &base, "all-kinds").await;
    let report = clean(&service).await;
    assert_eq!(kinds_of(&report), ["artifact", "log", "worktree"]);
    assert!(!path.exists() && !log.exists() && !artifact.exists());
    service.stop().await;
}

#[tokio::test]
async fn an_unknown_or_empty_kind_is_a_400_that_names_the_allowed_ones() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let (_, path, log, _) = all_kinds_due(&dir, &service, &base, "bad-kinds").await;
    for body in [json!({"kinds":["worktree","thread"]}), json!({"kinds":[]})] {
        let (code, error) = service.send("/api/storage/cleanup", body).await;
        assert_eq!(code, 400, "{error}");
        assert_eq!(error["code"], "invalid_input");
        let message = error["message"].as_str().unwrap();
        assert!(
            message.contains("worktree, artifact, log"),
            "names the allowed kinds: {message}"
        );
    }
    let bad = service
        .get("/api/storage/cleanup/preview?kinds=thread")
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status().as_u16(), 400);
    assert!(
        path.exists() && log.exists(),
        "a refused request removes nothing"
    );
    service.stop().await;
}

#[tokio::test]
async fn worktree_entries_name_their_project_and_log_entries_do_not() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let (project, _, _, _) = all_kinds_due(&dir, &service, &base, "named-owner").await;
    let name = service.json("/api/projects").await[0]["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let expected = json!({"id":project,"name":name});
    let preview = service.json("/api/storage/cleanup/preview").await;
    for entries in [&preview["entries"], &clean(&service).await["entries"]] {
        let entries = entries.as_array().unwrap();
        let tree = entries.iter().find(|e| e["kind"] == "worktree").unwrap();
        assert_eq!(tree["project"], expected);
        for other in entries.iter().filter(|e| e["kind"] != "worktree") {
            assert!(other.get("project").is_none(), "{other}");
        }
        assert!(entries.iter().any(|e| e["kind"] == "log"));
    }
    service.stop().await;
}

#[tokio::test]
async fn the_preview_tells_a_dirty_worktree_from_one_a_live_thread_uses() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let project = project_of(&service, &base).await;
    custom(&service, &project, json!({"merged_after_days":0})).await;
    let worktrees = |preview: &Value| {
        preview["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["kind"] == "worktree")
            .cloned()
    };
    assert!(worktrees(&service.json("/api/storage/cleanup/preview").await).is_none());

    let (_, dirty, branch, root) = own_tree(&service, &project, "held-dirty").await;
    std::fs::write(dirty.join("work.txt"), "work").unwrap();
    git_ident(&dirty, &["add", "."]);
    git_ident(&dirty, &["commit", "-qm", "Work"]);
    git_ident(&root, &["merge", "-q", "--ff-only", &branch]);
    let (_, busy, branch, _) = own_tree(&service, &project, "held-busy").await;
    std::fs::write(busy.join("busy.txt"), "work").unwrap();
    git_ident(&busy, &["add", "."]);
    git_ident(&busy, &["commit", "-qm", "Work"]);
    git_ident(&root, &["merge", "-q", "--ff-only", &branch]);

    // Both eligible: nothing held.
    let preview = service.json("/api/storage/cleanup/preview").await;
    let group = worktrees(&preview).unwrap();
    assert_eq!(
        (&group["held"], &group["held_in_use"]),
        (&json!(0), &json!(0))
    );
    assert!(
        preview["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e.get("held_by").is_none())
    );

    std::fs::write(dirty.join("unsaved.txt"), "keep").unwrap();
    let child = busy.join("selected");
    std::fs::create_dir_all(&child).unwrap();
    let (code, added) = service
        .send("/api/projects/add", json!({"path":child}))
        .await;
    assert_eq!(code, 201, "{added}");
    let other = added["id"].as_str().unwrap();
    assert_eq!(
        service
            .send(&format!("/api/projects/{other}/trust"), json!({}))
            .await
            .0,
        200
    );
    service.thread(other, "codex").await;

    let preview = service.json("/api/storage/cleanup/preview").await;
    let group = worktrees(&preview).unwrap();
    assert_eq!(group["held"], 2, "{preview}");
    assert_eq!(group["held_in_use"], 1, "{preview}");
    for entry in preview["entries"].as_array().unwrap() {
        let path = entry["path"].as_str().unwrap();
        let want = if path.ends_with("held-busy") {
            "thread"
        } else {
            "changes"
        };
        assert_eq!(entry["held_by"], want, "{entry}");
    }
    service.stop().await;
}

/// The hourly check, shortened to 100 ms by the debug-only `ORBYN_AUTO_CLEANUP_CHECK_MS`.
#[cfg(debug_assertions)]
fn short_check() -> Options {
    Options {
        env: vec![("ORBYN_AUTO_CLEANUP_CHECK_MS".into(), "100".into())],
        ..Options::default()
    }
}

// A release build ignores the variable, so there is no short check to run.
#[cfg(debug_assertions)]
#[tokio::test]
async fn the_scheduled_run_removes_a_settled_worktree_past_its_age_and_records_its_report() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, short_check(), "codex").await;
    let thread = service.json(&format!("/api/threads/{base}")).await;
    let project = thread["project_id"].as_str().unwrap();
    // The worktree exists before the schedule is switched on: a check that fired earlier would run an empty pass, store a report
    // for today and leave the next one a day away.
    let (_, path) = tree(&service, project, "scheduled").await;
    assert_eq!(
        put(
            &service,
            None,
            json!({"storage_cleanup":{"worktree_settled_after_days":0,"auto_every_days":1}})
        )
        .await,
        200
    );
    // No manual run: only the schedule may remove it.
    let mut waited = 0;
    while path.exists() {
        assert!(waited < 100, "the scheduled run never removed {path:?}");
        waited += 1;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    // Git can remove the directory before the pass stores its report, so wait for the report too.
    let mut report = service.json("/api/storage/cleanup").await;
    let mut waited = 0;
    while !report["entries"].as_array().is_some_and(|entries| {
        entries
            .iter()
            .any(|entry| entry["kind"] == "worktree" && entry["removed"] == true)
    }) {
        assert!(
            waited < 100,
            "the scheduled run keeps a report like a manual one: {report}"
        );
        waited += 1;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        report = service.json("/api/storage/cleanup").await;
    }
    service.stop().await;
}

#[tokio::test]
async fn threads_created_while_a_cleanup_pass_runs_are_admitted_and_keep_their_worktrees() {
    let dir = TempDir::new();
    let (service, base) = setup(&dir, Options::default(), "codex").await;
    let thread = service.json(&format!("/api/threads/{base}")).await;
    let project = thread["project_id"].as_str().unwrap();
    assert_eq!(
        put(
            &service,
            None,
            json!({"storage_cleanup":{"worktree_settled_after_days":0}})
        )
        .await,
        200
    );
    let (_, old) = tree(&service, project, "settled-old").await;
    let names = ["gate-a", "gate-b", "gate-c", "gate-d"];
    let creations = futures_util::future::join_all(names.iter().map(|name| {
        service.send(
            "/api/threads",
            json!({"project_id":project,"engine":"codex","worktree":name}),
        )
    }));
    let (made, report) = tokio::join!(creations, async { clean(&service).await });
    assert!(
        !old.exists(),
        "the pass removed the settled worktree: {report}"
    );
    for (code, thread) in &made {
        assert_eq!(*code, 201, "creation is admitted, never refused: {thread}");
        let path = PathBuf::from(thread["cwd"].as_str().unwrap());
        assert!(
            path.exists(),
            "a pass never removes a new thread's worktree"
        );
    }
    service.stop().await;
}
