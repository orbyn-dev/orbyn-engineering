//! Core integration test for custom Forgejo instance routing and host disablement.
use super::super::{Forge, forge_of, process::GT_AVAILABLE, with_crew_fixture};
use crate::error::CoreError;
use crate::testing::{TempDir, run_git};
use std::sync::Arc;

#[tokio::test]
async fn a_custom_instance_requires_the_matching_active_login_and_obeys_the_disable_switch() {
    let dir = TempDir::new();
    let repo = dir.path().join("app");
    std::fs::create_dir(&repo).unwrap();
    run_git(&repo, &["init", "-q"]);
    run_git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://git.example.org:8443/team/a/b.git",
        ],
    );
    let fixture = Arc::new(|forge: Forge, _: &std::path::Path, args: &[&str]| {
        assert_eq!(forge, Forge::Forgejo);
        match args {
            ["--version"]=>Ok("gt version 2.1.0 (2026-11-30)".into()),
            ["auth","status","--json","host,user,active,credential_available"]=>Ok(r#"[{"user":"ada","host":"https://git.example.org:8443/team","active":true,"credential_available":true}]"#.into()),
            _=>panic!("unexpected command {args:?}"),
        }
    });
    GT_AVAILABLE
        .scope(
            true,
            with_crew_fixture(fixture, async {
                let selected = forge_of(&repo).await.unwrap();
                assert_eq!(selected, Forge::Forgejo);
                let mut config = crate::app::CoreConfig::new(
                    dir.path().join("data"),
                    "http://127.0.0.1:1".into(),
                );
                config.engines.lookup_latest = false;
                let core = crate::app::Core::open(config).unwrap();
                core.set_preferences(
                    None,
                    &std::collections::BTreeMap::from([(
                        "disabled_source_control_hosts".into(),
                        serde_json::json!(["forgejo"]),
                    )]),
                )
                .unwrap();
                assert!(matches!(
                    core.ensure_host_enabled(selected),
                    Err(CoreError::Invalid(_))
                ));
                for remote in [
                    "https://git.example.org:8443/other/a/b.git",
                    "https://git.example.org/team/a/b.git",
                    "https://git.company.test/a/b.git",
                ] {
                    run_git(&repo, &["remote", "set-url", "origin", remote]);
                    assert_eq!(forge_of(&repo).await.unwrap(), Forge::GitHub);
                }
            }),
        )
        .await;
}
