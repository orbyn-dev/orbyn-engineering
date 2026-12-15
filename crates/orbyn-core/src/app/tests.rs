use std::path::Path;

use serde_json::json;

use crate::source_control::git;
use crate::{CoreConfig, store::NewProject, testing::TempDir};

use super::Core;

#[tokio::test]
async fn retired_location_preferences_cannot_redirect_new_worktrees() {
    let dir = TempDir::new();
    let root = dir.path().join("project");
    std::fs::create_dir(&root).unwrap();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "--allow-empty",
            "-qm",
            "Initial",
        ],
    ] {
        git::git(&root, &args).await.unwrap();
    }
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path: root.to_str().unwrap(),
            name: "Project",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let old_value = json!(dir.path().join("elsewhere").to_str().unwrap()).to_string();
    core.store
        .change_settings(|_| {
            Ok((
                (),
                vec![
                    crate::store::scoped_settings::SettingWrite::Global {
                        key: "pref:worktree_location".into(),
                        value: Some(old_value.clone()),
                    },
                    crate::store::scoped_settings::SettingWrite::Project {
                        project_id: project.id.clone(),
                        key: "worktree_location".into(),
                        value: Some(old_value.clone()),
                    },
                ],
            ))
        })
        .unwrap();
    assert!(
        core.preferences(Some(&project.id))
            .unwrap()
            .iter()
            .all(|row| row.key != "worktree_location")
    );
    assert!(
        core.set_preferences(
            None,
            &[("worktree_location".into(), json!("elsewhere"))].into()
        )
        .is_err()
    );
    let request =
        serde_json::from_value(json!({"project_id":project.id,"engine":"codex"})).unwrap();
    let options = core.worktree_options(&project.id, &request).unwrap();
    let worktree = git::create_worktree(&root, "fixed-location", &options)
        .await
        .unwrap();
    assert_eq!(
        Path::new(&worktree.path),
        dir.path().join("project-wt/fixed-location")
    );
    assert!(!dir.path().join("elsewhere").exists());
    assert_eq!(
        core.store.setting("pref:worktree_location").unwrap(),
        Some(old_value.clone())
    );
    assert!(
        core.store
            .project_preferences(&project.id)
            .unwrap()
            .contains(&("worktree_location".into(), old_value))
    );
    core.shutdown().await;
}

#[tokio::test]
async fn worktree_creation_uses_the_same_submodule_precedence_as_preference_views() {
    let dir = TempDir::new();
    let root = dir.path().join("project");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("orbyn.json"), r#"{"worktreeSubmodules":"skip"}"#).unwrap();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path: root.to_str().unwrap(),
            name: "Project",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let request: orbyn_contracts::CreateThread =
        serde_json::from_value(json!({ "project_id":project.id,"engine":"codex" })).unwrap();
    let current = || {
        core.worktree_options(&project.id, &request)
            .unwrap()
            .submodules
    };
    assert_eq!(current(), "none");
    core.set_preferences(
        None,
        &[("worktree_submodules".into(), json!("recursive"))].into(),
    )
    .unwrap();
    assert_eq!(current(), "recursive");
    core.set_preferences(
        Some(&project.id),
        &[("worktree_submodules".into(), json!("top_level"))].into(),
    )
    .unwrap();
    assert_eq!(current(), "top-level");
    core.set_preferences(
        Some(&project.id),
        &[("worktree_submodules".into(), serde_json::Value::Null)].into(),
    )
    .unwrap();
    assert_eq!(current(), "recursive");
    core.set_preferences(
        None,
        &[("worktree_submodules".into(), serde_json::Value::Null)].into(),
    )
    .unwrap();
    assert_eq!(current(), "none");
    core.shutdown().await;
}

/// A real `Core` with one trusted Git project, for worktree naming through `create_thread`.
async fn naming_core(dir: &TempDir) -> (Core, String) {
    let library = crate::testing::library(&dir.path().join("library"));
    let root = dir.path().join("project");
    std::fs::create_dir(&root).unwrap();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "--allow-empty",
            "-qm",
            "Initial",
        ],
    ] {
        git::git(&root, &args).await.unwrap();
    }
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(library.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path: root.to_str().unwrap(),
            name: "Project",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    (core, project.id)
}

fn set_naming(core: &Core, mode: &str) {
    core.set_preferences(None, &[("branch_naming_mode".into(), json!(mode))].into())
        .unwrap();
}

async fn make_worktree_thread(
    core: &Core,
    project_id: &str,
    purpose: &str,
    title: Option<&str>,
) -> orbyn_contracts::Thread {
    let request: orbyn_contracts::CreateThread = serde_json::from_value(json!({
        "project_id": project_id,
        "engine": "codex",
        "title": title,
        "worktree": purpose,
    }))
    .unwrap();
    core.create_thread(request).await.unwrap()
}

#[tokio::test]
async fn static_naming_keeps_the_prefix_and_the_purpose() {
    let dir = TempDir::new();
    let (core, project) = naming_core(&dir).await;
    core.set_preferences(
        None,
        &[("branch_name_prefix".into(), json!("team/feat"))].into(),
    )
    .unwrap();
    let thread = make_worktree_thread(&core, &project, "fix-login", Some("Add login")).await;
    assert_eq!(thread.worktree.unwrap().branch, "team/feat/fix-login");
    core.shutdown().await;
}

#[tokio::test]
async fn semantic_naming_slugs_the_title_and_numbers_collisions() {
    let dir = TempDir::new();
    let (core, project) = naming_core(&dir).await;
    set_naming(&core, "semantic");

    let thread =
        make_worktree_thread(&core, &project, "signup-one", Some("Add sign-up screen")).await;
    assert_eq!(thread.worktree.unwrap().branch, "feat/add-sign-up-screen");
    // The same title twice makes two branches rather than reusing one.
    let thread =
        make_worktree_thread(&core, &project, "signup-two", Some("Add sign-up screen")).await;
    assert_eq!(thread.worktree.unwrap().branch, "feat/add-sign-up-screen-2");

    // A default title names nothing, so the purpose is the seed.
    let thread = make_worktree_thread(&core, &project, "wire-login", Some("New thread")).await;
    assert_eq!(thread.worktree.unwrap().branch, "feat/wire-login");
    // A real title no slug can keep falls back to the purpose too.
    let thread = make_worktree_thread(&core, &project, "fix-parser", Some("!!! ???")).await;
    assert_eq!(thread.worktree.unwrap().branch, "feat/fix-parser");
    core.shutdown().await;
}

#[tokio::test]
async fn semantic_naming_uses_the_branch_name_seed_and_the_title_stays_default() {
    let dir = TempDir::new();
    let (core, project) = naming_core(&dir).await;
    set_naming(&core, "semantic");
    let request: orbyn_contracts::CreateThread = serde_json::from_value(json!({
        "project_id": project,
        "engine": "codex",
        "branch_name_seed": "Add sign-up screen",
        "worktree": "wire-login",
    }))
    .unwrap();
    let thread = core.create_thread(request).await.unwrap();
    assert_eq!(thread.title, "New thread");
    assert_eq!(thread.worktree.unwrap().branch, "feat/add-sign-up-screen");
    core.shutdown().await;
}

#[tokio::test]
async fn custom_naming_uses_the_purpose_as_the_complete_branch_name() {
    let dir = TempDir::new();
    let (core, project) = naming_core(&dir).await;
    set_naming(&core, "custom");

    // The title is not involved, and the name carries no prefix.
    let thread =
        make_worktree_thread(&core, &project, "fix-signup", Some("Add sign-up screen")).await;
    assert_eq!(thread.worktree.unwrap().branch, "fix-signup");

    // A purpose at the worktree-name limit is still the whole branch name.
    let longest = "b".repeat(64);
    let thread = make_worktree_thread(&core, &project, longest.as_str(), None).await;
    assert_eq!(thread.worktree.unwrap().branch, longest);
    core.shutdown().await;
}

#[tokio::test]
async fn an_unusable_branch_prefix_is_refused_rather_than_replaced() {
    let dir = TempDir::new();
    let (core, project) = naming_core(&dir).await;
    core.set_preferences(
        None,
        &[("branch_name_prefix".into(), json!("feat..x"))].into(),
    )
    .unwrap();
    let request: orbyn_contracts::CreateThread = serde_json::from_value(json!({
        "project_id": project,
        "engine": "codex",
        "worktree": "fix-login",
    }))
    .unwrap();
    let error = core.create_thread(request).await.unwrap_err();
    assert_eq!(error.code(), "invalid_input");
    assert!(error.to_string().contains("branch name"), "{error}");
    core.shutdown().await;
}

#[tokio::test]
async fn a_worktree_thread_waits_for_a_cleanup_pass_and_the_next_pass_keeps_it() {
    let dir = TempDir::new();
    let (core, project) = naming_core(&dir).await;
    let request: orbyn_contracts::CreateThread = serde_json::from_value(json!({
        "project_id": project,
        "engine": "codex",
        "worktree": "admitted",
    }))
    .unwrap();

    let held = core.cleanup_policy_gate.write().await;
    let waited = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        core.create_thread(request.clone()),
    )
    .await;
    assert!(
        waited.is_err(),
        "thread creation must wait while a cleanup pass holds the gate"
    );
    drop(held);

    let thread = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        core.create_thread(request),
    )
    .await
    .expect("creation finishes once the pass releases the gate")
    .unwrap();
    let worktree = thread.worktree.expect("the thread made a worktree");
    assert!(Path::new(&worktree.path).exists());

    core.set_preferences(
        None,
        &[(
            "storage_cleanup".into(),
            json!({"worktree_settled_after_days": 0}),
        )]
        .into(),
    )
    .unwrap();
    let report = core.storage_cleanup(false, None).await.unwrap();
    assert!(
        Path::new(&worktree.path).exists(),
        "a pass keeps an unsettled thread's worktree"
    );
    assert!(
        !report
            .entries
            .iter()
            .any(|entry| entry.path == worktree.path),
        "the pass sees the new thread, not an orphan"
    );
    core.shutdown().await;
}
