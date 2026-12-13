use super::*;
use crate::source_control::forge::{process::GT_AVAILABLE, with_crew_fixture};
use crate::testing::{TempDir, run_git};
use serde_json::json;
use std::sync::Arc;

const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BASE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PROJECT: &str = "11111111-2222-3333-4444-555555555555";
const REPO: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";

fn checkout(remote: &str) -> TempDir {
    let d = TempDir::new();
    run_git(d.path(), &["init", "-q"]);
    run_git(d.path(), &["remote", "add", "origin", remote]);
    d
}

#[tokio::test]
async fn azure_draft_requires_one_active_same_repo_receipt() {
    let remote = "https://dev.azure.com/org/p/_git/r";
    assert!(CrewRepository::from_remote(remote).is_err());
    let dir = checkout(remote);
    let cwd = dir.path();
    for case in [
        "ok",
        "duplicate",
        "published",
        "fork",
        "scheduled",
        "retargeted",
        "wrong-id",
        "missing-head",
    ] {
        let fixture = Arc::new(move |forge: Forge, _: &Path, args: &[&str]| {
            assert_eq!(forge, Forge::Azure);
            let repository = json!({"id":REPO,"name":"r","project":{"id":PROJECT,"name":"p"}});
            if args.contains(&"repositories") {
                return Ok(repository.to_string());
            }
            let mut row = json!({"repository":repository,"pullRequestId":7,"status":"active","isDraft":true,"sourceRefName":"refs/heads/crew/test","targetRefName":"refs/heads/main","lastMergeSourceCommit":{"commitId":HEAD},"lastMergeTargetCommit":{"commitId":BASE}});
            match case {
                "fork" => row["forkSource"] = json!({}),
                "published" => row["isDraft"] = json!(false),
                "scheduled" => row["autoCompleteSetBy"] = json!({"id":1}),
                "retargeted" => row["targetRefName"] = json!("refs/heads/other"),
                "wrong-id" => row["repository"]["id"] = json!(PROJECT),
                "missing-head" => row["lastMergeSourceCommit"] = Value::Null,
                _ => (),
            }
            if args.starts_with(&["repos", "pr", "list"]) {
                assert!(args.windows(2).any(|p| p == ["--status", "all"]));
                return Ok(if case == "duplicate" {
                    json!([row, row])
                } else {
                    json!([row])
                }
                .to_string());
            }
            if args.starts_with(&["repos", "pr", "create"]) {
                assert!(args.windows(2).any(|p| p == ["--draft", "true"]));
                assert!(args.contains(&REPO) && args.contains(&PROJECT));
            } else {
                assert!(args.starts_with(&["repos", "pr", "show"]));
            }
            Ok(row.to_string())
        });
        with_crew_fixture(fixture, async {
            let repo = repository(Forge::Azure, cwd, remote).await.unwrap();
            assert_eq!(
                repo.selector(),
                format!("https://dev.azure.com/org/{PROJECT}/_git/{REPO}")
            );
            let found = find(&repo, cwd, "crew/test", "main").await;
            if matches!(case, "duplicate" | "retargeted" | "wrong-id" | "fork") {
                assert!(found.is_err(), "{case}");
                return;
            }
            assert_eq!(found.unwrap(), Some(7));
            let proof = receipt(&repo, cwd, 7).await;
            if case == "ok" {
                let proof = proof.unwrap();
                assert_eq!(proof.head, HEAD);
                assert_eq!(proof.base, BASE);
                assert!(proof.checks.is_empty());
                assert!(
                    draft(&repo, cwd, "crew/test", "title", "body", "main")
                        .await
                        .unwrap()
                        .ends_with("/pullrequest/7")
                );
            } else {
                assert!(proof.is_err(), "{case}");
            }
        })
        .await;
    }
}

#[tokio::test]
async fn forgejo_only_verifies_existing_same_repo_pr() {
    let remote = "https://codeberg.org/org/repo";
    assert!(CrewRepository::from_remote(remote).is_err());
    let dir = checkout(remote);
    let cwd = dir.path();
    for case in ["ok", "fork", "closed", "wrong-base", "replaced"] {
        let fixture = Arc::new(move |forge: Forge, _: &Path, args: &[&str]| {
            assert_eq!(forge, Forge::Forgejo);
            if args == ["--version"] {
                return Ok("gt version 2.1.0".into());
            }
            if args.starts_with(&["auth", "status"]) {
                return Ok(json!([{"host":"https://codeberg.org","user":"ada","active":true,"credential_available":true}]).to_string());
            }
            assert!(args.contains(&"GET"));
            if args.last().unwrap().ends_with("/repos/org/repo") {
                return Ok(json!({"id":8,"html_url":remote,"full_name":"org/repo"}).to_string());
            }
            assert!(args.last().unwrap().ends_with("/repos/org/repo/pulls/7"));
            let mut row = json!({"number":7,"html_url":format!("{remote}/pulls/7"),"merged":false,"state":"open","head":{"repo":{"id":8},"ref":"fix","sha":HEAD},"base":{"repo":{"id":8},"ref":"main","sha":BASE}});
            match case {
                "closed" => row["state"] = json!("closed"),
                "fork" => row["head"]["repo"]["id"] = json!(9),
                "wrong-base" => row["base"]["repo"]["id"] = json!(9),
                _ => (),
            }
            Ok(row.to_string())
        });
        GT_AVAILABLE
            .scope(
                true,
                with_crew_fixture(fixture, async {
                    let mut repo = repository(Forge::Forgejo, cwd, remote).await.unwrap();
                    assert!(find(&repo, cwd, "fix", "main").await.is_err());
                    if case == "replaced" {
                        repo.repository = "org/repo?id=99".into();
                    }
                    let proof = receipt(&repo, cwd, 7).await;
                    assert_eq!(proof.is_ok(), case == "ok", "{case}: {proof:?}");
                }),
            )
            .await;
    }
}
