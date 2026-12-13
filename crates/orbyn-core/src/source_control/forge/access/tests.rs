use super::*;
use crate::source_control::forge::{
    crew::CrewRepository, fetch_pull, forge_of, process::GT_AVAILABLE, with_crew_fixture,
};
use crate::testing::{TempDir, run_git};
use serde_json::json;
use std::sync::Arc;

const CUSTOM: &str = "https://git.example.org/ada/invoice.git";

fn checkout(remote: &str) -> TempDir {
    let dir = TempDir::new();
    run_git(dir.path(), &["init", "-q"]);
    run_git(dir.path(), &["remote", "add", "origin", remote]);
    dir
}

fn mapping(remote: &str, choice: &str) -> SetRepositoryForge {
    SetRepositoryForge {
        mapping: choice.into(),
        origin_id: sha256_hex(remote.as_bytes()),
    }
}

#[tokio::test]
async fn local_mapping_persists_without_login_and_never_routes_to_tea_or_github() {
    let dir = checkout(CUSTOM);
    let cwd = dir.path();
    let other = checkout(CUSTOM);
    GT_AVAILABLE
        .scope(
            false,
            with_crew_fixture(
                Arc::new(|_, _, args| panic!("unexpected CLI {args:?}")),
                async {
                    let initial = inspect(cwd, &[], None).await.unwrap();
                    assert!(initial.can_map && !initial.readable);
                    assert_eq!(initial.mapping, "auto");
                    assert_eq!(initial.forge, "github");
                    let pinned = mapping(CUSTOM, "forgejo");
                    save(cwd, &pinned).await.unwrap();
                    let access = inspect(cwd, &[], None).await.unwrap();
                    assert_eq!(access.mapping, "forgejo");
                    assert_eq!(access.forge, "forgejo");
                    assert!(!access.readable);
                    assert_eq!(access.problem.as_deref(), Some(LOGIN));
                    assert_eq!(forge_of(cwd).await.unwrap(), Forge::Forgejo);
                    assert!(matches!(
                        fetch_pull(Forge::Forgejo, cwd, 1).await,
                        Err(CoreError::Unsupported(_))
                    ));
                    assert!(CrewRepository::for_checkout(cwd, CUSTOM).await.is_err());
                    assert_eq!(forge_of(other.path()).await.unwrap(), Forge::GitHub);
                    run_git(
                        cwd,
                        &[
                            "remote",
                            "set-url",
                            "origin",
                            "https://git.example.org/ada/other.git",
                        ],
                    );
                    assert_eq!(forge_of(cwd).await.unwrap(), Forge::GitHub);
                    assert!(matches!(
                        save(cwd, &pinned).await,
                        Err(CoreError::SettingsConflict)
                    ));
                    run_git(cwd, &["remote", "set-url", "origin", CUSTOM]);
                    assert_eq!(forge_of(cwd).await.unwrap(), Forge::Forgejo);
                    for _ in 0..2 {
                        save(cwd, &mapping(CUSTOM, "auto")).await.unwrap();
                        assert_eq!(forge_of(cwd).await.unwrap(), Forge::GitHub);
                    }
                },
            ),
        )
        .await;
}

#[tokio::test]
async fn only_eligible_custom_origins_can_be_pinned_and_no_credentials_are_echoed() {
    for remote in [
        "https://github.com/o/r",
        "git@github.com:o/r.git",
        "https://host.ghe.com/o/r",
        "https://dev.azure.com/o/p/_git/r",
        "https://gitlab.example/o/r",
        "https://codeberg.org/o/r",
    ] {
        let dir = checkout(remote);
        assert!(
            save(dir.path(), &mapping(remote, "forgejo")).await.is_err(),
            "{remote}"
        );
    }
    for remote in [
        "https://secret@git.example.org/o/r",
        "https://user:secret@dev.azure.com/o/p/_git/r",
        "https://custom.org/o/r?token=secret",
    ] {
        let dir = checkout(remote);
        let err = inspect(dir.path(), &[], None).await.unwrap_err();
        assert!(!err.to_string().contains("secret"));
    }
    let dir = checkout(CUSTOM);
    assert!(
        save(dir.path(), &mapping(CUSTOM, "https://example.org"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn disabled_forges_never_probe_accounts_or_repositories() {
    GT_AVAILABLE
        .scope(
            true,
            with_crew_fixture(
                Arc::new(|_, _, args| panic!("disabled host reached {args:?}")),
                async {
                    for (remote, provider) in [
                        (CUSTOM, "forgejo"),
                        ("https://dev.azure.com/o/p/_git/r", "azure"),
                    ] {
                        let dir = checkout(remote);
                        let access = inspect(dir.path(), &[provider.into()], None).await.unwrap();
                        assert!(!access.readable && access.account.is_none());
                        assert!(access.problem.unwrap().contains("turned off"));
                    }
                },
            ),
        )
        .await;
}

#[tokio::test]
async fn access_checks_the_exact_gt_mount_account_and_repository_without_requiring_push() {
    let dir = checkout("https://git.example.org:8443/team/ada/invoice.git");
    for case in ["read", "wrong-user", "wrong-repo", "denied", "sibling"] {
        let fixture = Arc::new(move |forge: Forge, _: &Path, args: &[&str]| {
            assert_eq!(forge, Forge::Forgejo);
            let base = "https://git.example.org:8443/team";
            if args == ["--version"] {
                return Ok("gt version 2.1.0".into());
            }
            if args.starts_with(&["auth", "status"]) {
                let host = if case == "sibling" {
                    "https://git.example.org:8443/other"
                } else {
                    base
                };
                return Ok(
                    json!([{"host":host,"user":"ada","active":true,"credential_available":true}])
                        .to_string(),
                );
            }
            assert_ne!(case, "sibling");
            assert!(args.windows(2).any(|p| p == ["--host", base]));
            assert!(args.windows(2).any(|p| p == ["--user", "ada"]));
            assert!(args.contains(&"GET"));
            if args.last() == Some(&"https://git.example.org:8443/team/api/v1/user") {
                return Ok(
                    json!({"login":if case=="wrong-user" {"alice"} else {"ada"}}).to_string(),
                );
            }
            assert_ne!(case, "wrong-user");
            assert_eq!(
                args.last(),
                Some(&"https://git.example.org:8443/team/api/v1/repos/ada/invoice")
            );
            Ok(json!({"id":18,"html_url":"https://git.example.org:8443/team/ada/invoice","full_name":if case=="wrong-repo" {"ada/other"} else {"ada/invoice"},"permissions":{"pull":case!="denied","push":false}}).to_string())
        });
        let access = GT_AVAILABLE
            .scope(
                true,
                with_crew_fixture(fixture, inspect(dir.path(), &[], None)),
            )
            .await
            .unwrap();
        assert_eq!(access.host, "https://git.example.org:8443/team");
        assert_eq!(access.repository, "ada/invoice");
        assert_eq!(access.readable, case == "read");
        assert_eq!(access.account.as_deref(), (case == "read").then_some("ada"));
    }
}

#[tokio::test]
async fn azure_access_is_bound_to_the_project_even_without_a_viewer() {
    let dir = checkout("https://org@dev.azure.com/org/Team%20A/_git/App");
    for case in ["read", "wrong-project", "denied"] {
        let fixture = Arc::new(move |forge: Forge, _: &Path, args: &[&str]| {
            assert_eq!(forge, Forge::Azure);
            assert!(
                args.windows(2)
                    .any(|p| p == ["--organization", "https://dev.azure.com/org"])
            );
            if args.starts_with(&["repos", "pr", "list"]) {
                assert_eq!(case, "read");
                assert!(args.contains(&"me"));
                return Ok("[]".into());
            }
            assert!(args.contains(&"repositories") && args.contains(&"GET"));
            if case == "denied" {
                return Err(CoreError::Git("private diagnostics".into()));
            }
            Ok(json!({"id":"11111111-2222-3333-4444-555555555555","name":"App","project":{"id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","name":if case=="read" {"Team A"}else{"Team B"}}}).to_string())
        });
        let access = with_crew_fixture(fixture, inspect(dir.path(), &[], None))
            .await
            .unwrap();
        assert_eq!(access.host, "https://dev.azure.com/org");
        assert_eq!(access.repository, "Team A/App");
        assert!(access.account.is_none() && !access.can_map);
        assert_eq!(access.readable, case == "read");
        assert!(!format!("{access:?}").contains("private diagnostics"));
    }
}

#[tokio::test]
async fn a_changed_origin_after_save_never_probes_the_replacement() {
    let dir = checkout(CUSTOM);
    let cwd = dir.path();
    let request = mapping(CUSTOM, "forgejo");
    save(cwd, &request).await.unwrap();
    for remote in [
        "https://dev.azure.com/o/p/_git/r",
        "https://git.example.org/ada/other.git",
    ] {
        run_git(cwd, &["remote", "set-url", "origin", remote]);
        let result = GT_AVAILABLE
            .scope(
                true,
                with_crew_fixture(
                    Arc::new(|_, _, args| panic!("probed replacement origin: {args:?}")),
                    inspect(cwd, &[], Some(&request.origin_id)),
                ),
            )
            .await;
        assert!(matches!(result, Err(CoreError::SettingsConflict)));
    }
}
