//! HTTP route tests for machine-local forge identity rules and project repository identity.

use std::path::Path;
use std::process::Command;

use orbyn_contracts::{ForgeHostAccount, ForgeStatus};
use serde_json::json;

use super::fixture;

fn git_init_with_origin(dir: &Path, remote_url: &str) {
    let status = Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success());
    let status = Command::new("git")
        .args(["remote", "add", "origin", remote_url])
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success());
}

#[tokio::test]
async fn settings_and_project_forge_identity_routes_round_trip() {
    let app = fixture::serve("orbynd-forge-identities", false);
    app.core.seed_forges_for_test(vec![ForgeStatus {
        id: "github".into(),
        name: "GitHub".into(),
        program: Some("gh".into()),
        installed: true,
        version: Some("gh version 2.60.0".into()),
        signed_in: true,
        enabled: true,
        accounts: vec!["alice-work".into(), "alice-oss".into()],
        host_accounts: vec![
            ForgeHostAccount {
                host: "github.com".into(),
                account: "alice-work".into(),
                active: true,
                available: true,
            },
            ForgeHostAccount {
                host: "github.com".into(),
                account: "alice-oss".into(),
                active: false,
                available: true,
            },
        ],
        viewer: None,
        problem: None,
    }]);

    // 1. Settings rules CRUD.
    let (status, list) = app
        .call("GET", "/api/settings/forge-identities", None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(list, json!([]));

    let (status, created) = app
        .call(
            "PUT",
            "/api/settings/forge-identities",
            Some(json!({
                "provider": "github",
                "host": "github.com",
                "scope": "owner",
                "target": "orbyn-dev",
                "account": "alice-oss"
            })),
        )
        .await;
    assert_eq!(status, 200);
    let rule_id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["account"], "alice-oss");

    // 2. Project identity resolves via owner rule, then repo override, then stale conflict, then clear.
    let repo_dir = app.dir.join("demo-repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    git_init_with_origin(&repo_dir, "https://github.com/orbyn-dev/demo-repo.git");
    let project = app
        .core
        .store
        .add_project(orbyn_core::store::NewProject {
            path: repo_dir.to_str().unwrap(),
            name: "demo-repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    app.core.store.trust_project(&project.id, "tester").unwrap();

    let project_path = format!("/api/projects/{}/forge-identity", project.id);
    let (status, resolved) = app.call("GET", &project_path, None).await;
    assert_eq!(status, 200);
    assert_eq!(resolved["status"], "ready");
    assert_eq!(resolved["account"], "alice-oss");
    assert_eq!(resolved["rule_scope"], "owner");
    let origin_id = resolved["origin_id"].as_str().unwrap().to_owned();

    // Stale origin_id returns 409 settings_conflict.
    let (status, conflict) = app
        .call(
            "PUT",
            &project_path,
            Some(json!({
                "account": "alice-work",
                "origin_id": "stale-origin"
            })),
        )
        .await;
    assert_eq!(status, 409);
    assert_eq!(conflict["code"], "settings_conflict");

    // Pinning with current origin_id overrides the owner rule.
    let (status, pinned) = app
        .call(
            "PUT",
            &project_path,
            Some(json!({
                "account": "alice-work",
                "origin_id": origin_id
            })),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(pinned["status"], "ready");
    assert_eq!(pinned["account"], "alice-work");
    assert_eq!(pinned["rule_scope"], "repository");

    // Clearing repo override falls back to the owner rule.
    let (status, cleared) = app
        .call(
            "PUT",
            &project_path,
            Some(json!({
                "account": null,
                "origin_id": origin_id
            })),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(cleared["status"], "ready");
    assert_eq!(cleared["account"], "alice-oss");
    assert_eq!(cleared["rule_scope"], "owner");

    // Deleting the owner rule leaves the multi-account repo unmapped.
    let (status, _) = app
        .call(
            "DELETE",
            &format!("/api/settings/forge-identities/{rule_id}"),
            None,
        )
        .await;
    assert_eq!(status, 204);

    let (status, unmapped) = app.call("GET", &project_path, None).await;
    assert_eq!(status, 200);
    assert_eq!(unmapped["status"], "missing_mapping");
    assert!(unmapped["account"].is_null());
}
