//! Shared dispatch tests. Never resolve a real login or change the process PATH.
use super::super::{
    Forge, fetch_pull, forge_of,
    process::{GT_AVAILABLE, command_for, gt_version_supported},
    pull_checks, with_crew_fixture,
};
use orbyn_util::error::CoreError;
use orbyn_util::testing::{TempDir, run_git};
use std::sync::Arc;

#[tokio::test]
async fn a_legacy_command_never_retries_through_another_cli() {
    for installed in [true, false] {
        GT_AVAILABLE
            .scope(installed, async {
                assert_eq!(
                    command_for(Forge::Forgejo, &["pulls", "merge"]),
                    Some("tea")
                );
                assert_eq!(
                    command_for(Forge::Forgejo, &["api", "repos/{owner}/{repo}/pulls/1"]),
                    Some("tea")
                );
                assert_eq!(
                    command_for(
                        Forge::Forgejo,
                        &["api", "--include", "--host", "https://example.test"]
                    ),
                    Some("gt")
                );
                assert_eq!(command_for(Forge::Forgejo, &["auth", "status"]), Some("gt"));
                assert_eq!(command_for(Forge::GitHub, &["api", "user"]), Some("gh"));
                assert_eq!(command_for(Forge::Azure, &["repos", "pr"]), Some("az"));
                assert_eq!(command_for(Forge::Bitbucket, &["api"]), None);
            })
            .await;
    }
    assert!(gt_version_supported("gt version 2.1.0 (2026-11-30)"));
    assert!(!gt_version_supported("gt version 1.9.1"));
    assert!(!gt_version_supported("Graphite 2.0.0"));
}

#[tokio::test]
async fn known_hosts_do_not_probe_gt_auth() {
    let dir = TempDir::new();
    run_git(dir.path(), &["init", "-q"]);
    run_git(
        dir.path(),
        &["remote", "add", "origin", "git@github.com:a/b.git"],
    );
    GT_AVAILABLE
        .scope(
            true,
            with_crew_fixture(
                Arc::new(|_, _, args| panic!("unexpected command {args:?}")),
                async {
                    for (remote, expected) in [
                        ("git@github.com:a/b.git", Forge::GitHub),
                        ("https://company.ghe.com/a/b", Forge::GitHub),
                        ("https://dev.azure.com/o/p/_git/r", Forge::Azure),
                        ("https://gitlab.com/a/b", Forge::GitLab),
                        ("https://codeberg.org/o/r", Forge::Forgejo),
                    ] {
                        run_git(dir.path(), &["remote", "set-url", "origin", remote]);
                        assert_eq!(forge_of(dir.path()).await.unwrap(), expected);
                    }
                },
            ),
        )
        .await;
}

#[tokio::test]
async fn unmatched_gt_uses_tea_for_basic_reads_but_never_invents_checks() {
    let dir = TempDir::new();
    run_git(dir.path(), &["init", "-q"]);
    run_git(
        dir.path(),
        &["remote", "add", "origin", "https://codeberg.org/a/b.git"],
    );
    for installed in [false, true] {
        GT_AVAILABLE.scope(installed,with_crew_fixture(Arc::new(move |forge,_,args| {
            assert_eq!(forge,Forge::Forgejo);
            match args {
                ["--version"] if installed => Ok("gt version 2.0.0".into()),
                ["auth","status",..] if installed => Ok("[]".into()),
                ["pulls","list",..]=>Ok(r#"[{"index":7,"title":"Tea","head":"fix","base":"main","state":"open"}]"#.into()),
                _=>panic!("unexpected command {args:?}"),
            }
        }),async {
            assert_eq!(fetch_pull(Forge::Forgejo,dir.path(),7).await.unwrap().title,"Tea");
            assert!(matches!(pull_checks(Forge::Forgejo,dir.path(),7).await,Err(CoreError::Unsupported(_))));
        })).await;
    }
}
