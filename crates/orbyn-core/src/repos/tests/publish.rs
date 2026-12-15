use super::*;
use crate::source_control::forge::{Forge, with_crew_fixture};
use crate::source_control::git::git;
use orbyn_contracts::PublishLinkedRepository;
use serde_json::json;
use std::collections::BTreeMap;

fn azure() -> PublishLinkedRepository {
    serde_json::from_value(json!({
        "forge":"azure", "private":true, "host_url":"https://dev.azure.com/example",
        "project":"Engineering", "expected_branch":"main"
    }))
    .unwrap()
}

#[tokio::test]
async fn only_the_selected_linked_repository_reaches_azure() {
    let dir = TempDir::new();
    let (core, project, repo_id, primary, linked) = two_trusted(&dir).await;
    run_git(
        &primary,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/main.git",
        ],
    );
    let expected = linked.clone();
    let request = azure();
    let result = with_crew_fixture(
        Arc::new(move |forge, cwd, args| {
            assert_eq!(forge, Forge::Azure);
            assert_eq!(cwd, expected.as_path());
            assert!(args.starts_with(&["devops", "project", "show"]));
            let public_project = json!({
                "name": "Engineering",
                "visibility": "public",
                "id": "11111111-2222-3333-4444-555555555555"
            });
            Ok(public_project.to_string())
        }),
        core.publish_repo(&project, &repo_id, &request, "user"),
    )
    .await;
    assert!(matches!(
        result,
        Err(CoreError::Invalid(message)) if message.contains("project is public")
    ));
    assert!(git(&linked, &["remote"]).await.unwrap().is_empty());
    assert_eq!(
        crate::source_control::git::text(
            &git(&primary, &["remote", "get-url", "origin"])
                .await
                .unwrap()
        ),
        "https://github.com/example/main.git"
    );
}

#[tokio::test]
async fn linked_publication_has_no_default_provider_and_respects_the_host_switch() {
    let dir = TempDir::new();
    let (core, project, repo_id, primary, linked) = two_trusted(&dir).await;
    with_crew_fixture(
        Arc::new(|_, _, args| panic!("unexpected CLI {args:?}")),
        async {
            for provider in [None, Some("github"), Some("gitlab"), Some("bitbucket")] {
                let mut request = azure();
                request.publication.forge = provider.map(str::to_string);
                let result = core
                    .publish_repo(&project, &repo_id, &request, "user")
                    .await;
                assert!(matches!(result, Err(CoreError::Unsupported(_))));
            }
            for id in ["missing", &project] {
                let result = core.publish_repo(&project, id, &azure(), "user").await;
                assert!(matches!(result, Err(CoreError::NotFound(_))));
            }
            let disabled = BTreeMap::from([(
                "disabled_source_control_hosts".into(),
                json!(["azure", "forgejo"]),
            )]);
            core.set_preferences(None, &disabled).unwrap();
            for provider in ["azure", "forgejo"] {
                let mut request = azure();
                request.publication.forge = Some(provider.into());
                let result = core
                    .publish_repo(&project, &repo_id, &request, "user")
                    .await;
                assert!(matches!(
                    result,
                    Err(CoreError::Invalid(message)) if message.contains("turned off")
                ));
            }
        },
    )
    .await;
    for path in [primary, linked] {
        assert!(git(&path, &["remote"]).await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_linked_subdirectory_cannot_publish_its_parent_checkout() {
    let dir = TempDir::new();
    let (core, project, _, primary, _) = two_trusted(&dir).await;
    let sub = primary.join("sub");
    std::fs::create_dir(&sub).unwrap();
    let row = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: path_text(&sub),
            },
        )
        .await
        .unwrap();
    core.trust_repo(&project, &row.id).await.unwrap();
    let result = with_crew_fixture(
        Arc::new(|_, _, args| panic!("unexpected CLI {args:?}")),
        core.publish_repo(&project, &row.id, &azure(), "user"),
    )
    .await;
    assert!(matches!(result, Err(CoreError::Invalid(_))));
    assert!(git(&primary, &["remote"]).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_branch_switch_after_opening_settings_never_reaches_the_provider() {
    let dir = TempDir::new();
    let (core, project, repo_id, _, linked) = two_trusted(&dir).await;
    let request = azure();
    run_git(&linked, &["checkout", "-qb", "other/branch"]);
    let result = with_crew_fixture(
        Arc::new(|_, _, args| panic!("unexpected CLI {args:?}")),
        core.publish_repo(&project, &repo_id, &request, "user"),
    )
    .await;
    assert!(
        matches!(result, Err(CoreError::Invalid(message)) if message.contains("branch changed"))
    );
    assert!(git(&linked, &["remote"]).await.unwrap().is_empty());
}
