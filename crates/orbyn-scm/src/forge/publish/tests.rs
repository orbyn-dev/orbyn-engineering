use super::*;
use orbyn_util::testing::{TempDir, run_git};
use std::sync::Arc;

const ORG: &str = "https://dev.azure.com/example";
const PROJECT: &str = "a1b2c3d4-1111-2222-3333-aabbccddeeff";
const REPO: &str = "ffeeddcc-bbaa-3333-2222-a1b2c3d41111";
const BASE: &str = "https://forge.example.org:8443/team";

fn request(forge: Forge) -> PublishProject {
    PublishProject {
        forge: Some(forge.id().to_owned()),
        private: true,
        name: Some("App".into()),
        project: (forge == Forge::Azure).then(|| "Project A".into()),
        host_url: Some(if forge == Forge::Azure { ORG } else { BASE }.into()),
        owner: (forge == Forge::Forgejo).then(|| "ada".into()),
    }
}

fn repo() -> TempDir {
    let dir = TempDir::new();
    run_git(dir.path(), &["init", "-q", "-b", "main"]);
    run_git(
        dir.path(),
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "initial",
        ],
    );
    dir
}

#[test]
fn old_request_defaults_are_preserved_and_ambiguous_hosts_are_rejected() {
    let old: PublishProject = serde_json::from_value(json!({"private":true})).unwrap();
    assert!(
        old.forge.is_none()
            && old.host_url.is_none()
            && old.owner.is_none()
            && old.project.is_none()
    );
    for host in [
        "http://host",
        "https://user@host",
        "https://host/path/../other",
        "https://host/a%2fb",
        "https://host/path#fragment",
        "https://host/?query",
        "file:///tmp/repo",
    ] {
        let mut publish = request(Forge::Forgejo);
        publish.host_url = Some(host.into());
        assert!(base_url(&publish).is_err(), "{host}");
    }
}

#[tokio::test]
async fn azure_refuses_a_public_or_unknown_project_before_repo_creation() {
    let dir = repo();
    for visibility in ["public", "unknown", ""] {
        process::with_crew_fixture(
            Arc::new(move |forge, _, args| {
                assert_eq!(forge, Forge::Azure);
                assert!(args.starts_with(&["devops", "project", "show"]));
                assert!(args.contains(&ORG));
                Ok(json!({"name":"Project A","id":PROJECT,"visibility":visibility}).to_string())
            }),
            async {
                assert!(matches!(
                    create_azure(dir.path(), "App", &request(Forge::Azure)).await,
                    Err(CoreError::Invalid(_))
                ));
            },
        )
        .await;
    }
}

#[tokio::test]
async fn azure_creates_by_project_id_and_returns_only_a_clean_matching_url() {
    let dir = repo();
    let mut publish = request(Forge::Azure);
    publish.private = false;
    process::with_crew_fixture(Arc::new(|forge,_,args|{
        assert_eq!(forge,Forge::Azure);
        assert!(args.contains(&ORG));
        let project=json!({"name":"Project A","id":PROJECT,"visibility":"public"});
        if args.starts_with(&["devops","project","show"]){return Ok(project.to_string());}
        if args.starts_with(&["repos","create"]){
            assert!(args.contains(&PROJECT));assert!(args.contains(&"App"));
        }else{
            assert!(args.starts_with(&["devops","invoke"]));
            assert!(args.contains(&"project=Project A")&&args.contains(&"repositoryId=App"));
        }
        Ok(json!({"name":"App","id":REPO,"project":project,"remoteUrl":"https://example@dev.azure.com/example/Project%20A/_git/App"}).to_string())
    }),async{
        let url=create_azure(dir.path(),"App",&publish).await.unwrap();
        assert_eq!(url,"https://dev.azure.com/example/Project%20A/_git/App");
    }).await;
}

#[tokio::test]
async fn forgejo_creation_requires_active_owner_verified_destination_and_visibility() {
    let dir = repo();
    for (owner, private) in [("ada", true), ("ada", false), ("other", true)] {
        let mut publish = request(Forge::Forgejo);
        publish.owner = Some(owner.into());
        let fixture = Arc::new(
            move |forge: Forge, _: &Path, args: &[&str], input: Option<&str>| {
                assert_eq!(forge, Forge::Forgejo);
                if args == ["--version"] {
                    return Ok("gt version 2.0.0".to_string());
                }
                if args.starts_with(&["auth", "status"]) {
                    return Ok(json!([{"host":BASE,"user":"ada","active":true,"credential_available":true}]).to_string());
                }
                assert_eq!(owner, "ada");
                assert!(args.contains(&"ada") && args.contains(&BASE));
                let route = args
                    .last()
                    .unwrap()
                    .strip_prefix(&format!("{BASE}/api/v1/"))
                    .unwrap();
                match route {
                    "user" => return Ok(json!({"login":"ada","id":7}).to_string()),
                    "user/repos" => {
                        assert!(args.contains(&"POST"));
                        let body: Value = serde_json::from_str(input.unwrap()).unwrap();
                        assert_eq!(body, json!({"name":"App","private":true,"auto_init":false}));
                    }
                    "repos/ada/App" => assert!(args.contains(&"GET")),
                    _ => panic!("unrelated endpoint"),
                }
                Ok(json!({"owner":{"id":7,"login":"ada"},"name":"App","id":9,"private":private,"empty":true,
                "html_url":format!("{BASE}/ada/App"),"clone_url":format!("{BASE}/ada/App.git")}).to_string())
            },
        );
        let result = process::GT_AVAILABLE
            .scope(
                true,
                process::with_crew_input_fixture(
                    fixture,
                    create_forgejo(dir.path(), "App", &publish),
                ),
            )
            .await;
        if owner == "ada" && private {
            assert_eq!(result.unwrap(), format!("{BASE}/ada/App.git"));
        } else {
            assert!(result.is_err());
        }
    }
}

#[tokio::test]
async fn detached_head_existing_origin_and_push_rewrites_cannot_publish() {
    let dir = repo();
    let root = dir.path();
    run_git(
        root,
        &[
            "config",
            "url.https://other.invalid/.pushInsteadOf",
            "https://dev.azure.com/",
        ],
    );
    assert!(
        check_destination(root, "https://dev.azure.com/example/project/_git/App")
            .await
            .is_err()
    );
    run_git(root, &["checkout", "-q", "--detach"]);
    assert!(branch(root).await.is_err());
    run_git(root, &["checkout", "-q", "main"]);
    run_git(
        root,
        &["remote", "add", "origin", "https://example.invalid/before"],
    );
    assert!(branch(root).await.is_err());
}

#[tokio::test]
async fn only_the_pinned_branch_is_pushed_and_tracked() {
    let dir = repo();
    let root = dir.path();
    let remote = TempDir::new();
    run_git(remote.path(), &["init", "--bare", "-q"]);
    run_git(root, &["branch", "other"]);
    run_git(root, &["tag", "v0"]);
    let pinned = branch(root).await.unwrap();
    attach_and_push(root, remote.path().to_str().unwrap(), &pinned)
        .await
        .unwrap();
    assert_eq!(
        text(&git(root, &["rev-parse", "@{upstream}"]).await.unwrap()),
        pinned.1
    );
    assert_eq!(
        text(
            &git(remote.path(), &["for-each-ref", "--format=%(refname)"])
                .await
                .unwrap()
        ),
        "refs/heads/main"
    );
}

#[tokio::test]
async fn changing_branches_during_creation_does_not_install_a_remote() {
    let dir = repo();
    let root = dir.path();
    let pinned = branch(root).await.unwrap();
    run_git(root, &["checkout", "-qb", "different"]);
    assert!(
        attach_and_push(root, "https://example.invalid/unused", &pinned)
            .await
            .is_err()
    );
    assert!(git(root, &["remote"]).await.unwrap().is_empty());
}

/// Opt-in smoke only. Requires an isolated HOME with gt and Git already
/// authenticated to the disposable local Forgejo instance.
#[tokio::test]
#[ignore = "creates a private repository on a disposable loopback Forgejo instance"]
async fn live_private_forgejo_publication() {
    let base =
        std::env::var("ORBYN_FORGEJO_PUBLISH_HOST").expect("set the disposable Forgejo host");
    assert!(matches!(
        base.as_str(),
        "https://127.0.0.1:39421" | "https://127.0.0.1:39422"
    ));
    let dir = repo();
    let cwd = dir.path();
    let (_, head) = branch(cwd).await.unwrap();
    let name = format!(
        "publish-{}",
        orbyn_util::util::new_id().to_ascii_lowercase()
    );
    let request = PublishProject {
        forge: Some("forgejo".into()),
        private: true,
        name: Some(name.clone()),
        host_url: Some(base.clone()),
        owner: Some("devfixture".into()),
        project: None,
    };
    create_and_push(Forge::Forgejo, cwd, &name, &request, None)
        .await
        .unwrap();
    assert_eq!(
        text(&git(cwd, &["remote", "get-url", "origin"]).await.unwrap()),
        format!("{base}/devfixture/{name}.git")
    );
    assert_eq!(
        text(
            &git(cwd, &["rev-parse", "--abbrev-ref", "@{upstream}"])
                .await
                .unwrap()
        ),
        "origin/main"
    );
    assert_eq!(
        text(&git(cwd, &["rev-parse", "@{upstream}"]).await.unwrap()),
        head
    );
    let remote = git_user(
        cwd,
        &[
            "-c",
            "http.followRedirects=false",
            "ls-remote",
            "--exit-code",
            "--heads",
            "origin",
            "refs/heads/main",
        ],
        Duration::from_secs(30),
    )
    .await
    .unwrap();
    assert_eq!(remote, format!("{head}\trefs/heads/main"));
}

#[tokio::test]
async fn destination_allows_plain_urls_and_refuses_both_kinds_of_rewrite() {
    let dir = repo();
    let root = dir.path();
    let remote = "https://forge.invalid/o/r.git";
    check_destination(root, remote).await.unwrap();
    for key in ["insteadOf", "pushInsteadOf"] {
        let rule = format!("url.https://other.invalid/.{key}");
        run_git(root, &["config", &rule, "https://forge.invalid/"]);
        assert!(check_destination(root, remote).await.is_err());
        check_destination(root, "https://elsewhere.invalid/o/r.git")
            .await
            .unwrap();
        run_git(root, &["config", "--unset", &rule]);
    }
}
