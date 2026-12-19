use super::*;
use crate::source_control::git::{git, text};

#[tokio::test]
async fn startup_migrates_a_legacy_library_url_and_remote() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let url = upstream.to_string_lossy().into_owned();
    let legacy = "https://github.com/kinqsradio/orbyn-fullstack-skills";
    let migrated = "https://github.com/orbyn-dev/orbyn-fullstack-skills";
    let first = workspace(&dir, &url, None);
    first
        .setup(WorkspaceSetup {
            url: Some(url.clone()),
            adopt_path: None,
        })
        .await
        .unwrap();
    let root = first.root().unwrap();
    run_git(&root, &["remote", "set-url", "origin", legacy]);
    let mut state = first.current().unwrap();
    state.url = Some(legacy.to_owned());
    first.save(state).unwrap();
    drop(first);

    let second = workspace(&dir, &url, None);
    second.provision().await.unwrap();
    assert_eq!(second.current().unwrap().url.as_deref(), Some(migrated));
    assert_eq!(
        text(&git(&root, &["remote", "get-url", "origin"]).await.unwrap()),
        migrated
    );
}

#[tokio::test]
async fn startup_migrates_a_legacy_snapshot_url() {
    let dir = TempDir::new();
    let url = offline_url(&dir);
    let legacy = "https://github.com/kinqsradio/orbyn-fullstack-skills";
    let migrated = "https://github.com/orbyn-dev/orbyn-fullstack-skills";
    let first = workspace(&dir, &url, Some(bundle(&dir)));
    first.provision().await.unwrap();
    let mut state = first.current().unwrap();
    state.url = Some(legacy.to_owned());
    first.save(state).unwrap();
    drop(first);

    let second = workspace(&dir, &url, Some(bundle(&dir)));
    second.provision().await.unwrap();
    let state = second.current().unwrap();
    assert_eq!(state.url.as_deref(), Some(migrated));
    assert!(state.snapshot.is_some());
}

#[tokio::test]
async fn snapshot_upgrade_failure_is_reported_and_cleared_by_a_successful_retry() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let url = upstream.to_string_lossy().into_owned();
    let offline = offline_url(&dir);
    let workspace = workspace(&dir, &offline, Some(bundle(&dir)));
    workspace.provision().await.unwrap();
    let initial = workspace
        .compute_status(&[])
        .await
        .unwrap()
        .library
        .unwrap();
    assert!(initial.snapshot && initial.snapshot_error.is_none());

    let failure = workspace.upgrade_snapshot(false).await.unwrap_err();
    let message = failure.public_message();
    let failed = workspace
        .compute_status(&[])
        .await
        .unwrap()
        .library
        .unwrap();
    assert!(failed.snapshot);
    assert_eq!(failed.snapshot_error.as_deref(), Some(message.as_str()));

    let mut state = workspace.current().unwrap();
    state.url = Some(url);
    workspace.save(state).unwrap();
    assert!(workspace.upgrade_snapshot(true).await.unwrap());
    let retried = workspace
        .compute_status(&[])
        .await
        .unwrap()
        .library
        .unwrap();
    assert!(!retried.snapshot && retried.snapshot_error.is_none());
}
