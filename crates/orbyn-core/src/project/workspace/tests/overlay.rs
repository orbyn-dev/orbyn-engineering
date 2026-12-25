use super::super::WorkspaceState;
use super::super::boundary::head;
use super::*;
use crate::error::CoreError;

fn append_skill_marker(upstream: &Path, marker: &str) {
    let skill = upstream.join("skills/how/SKILL.md");
    let mut text = std::fs::read_to_string(&skill).unwrap();
    text.push_str(&format!("\n{marker}\n"));
    std::fs::write(&skill, text).unwrap();
}

async fn commit_upstream(upstream: &Path, message: &str) -> String {
    run_git(upstream, &["add", "."]);
    run_git(upstream, &["commit", "-q", "-m", message]);
    head(upstream).await.unwrap()
}

async fn snapshot_workspace(dir: &TempDir, upstream: &Path) -> Arc<Workspace> {
    let workspace = service(dir).await;
    let root = workspace.data_dir.join("workspace");
    library(&root);
    workspace
        .save(WorkspaceState {
            root,
            adopted: false,
            url: Some(upstream.to_string_lossy().into_owned()),
            rollback: None,
            snapshot: Some("snapshot".into()),
        })
        .unwrap();
    workspace
}

#[tokio::test]
async fn update_publishes_a_validated_revision_and_a_bad_upstream_keeps_it() {
    let dir = TempDir::new();
    let (workspace, upstream) = cloned(&dir).await;
    let root = workspace.root().unwrap();
    assert_eq!(workspace.skill_library().current_revision(), None);
    assert!(root.join("skills/how/SKILL.md").is_file());

    append_skill_marker(&upstream, "REV-2");
    let good = commit_upstream(&upstream, "rev-2").await;
    let result = workspace.update(true).await.unwrap();
    assert!(result.applied);
    assert_eq!(result.revision, good);
    assert_eq!(head(&root).await.unwrap(), good);
    let overlay = workspace.skill_library().current_root().unwrap();
    assert_ne!(
        overlay, root,
        "the overlay keeps an immutable revision copy"
    );
    assert_eq!(
        workspace.skill_library().current_revision().as_deref(),
        Some(good.as_str())
    );
    let published = std::fs::read_to_string(overlay.join("skills/how/SKILL.md")).unwrap();
    assert!(published.contains("REV-2"), "{published}");

    // An upstream commit whose skill fails validation is refused before the root or
    // the current pointer moves.
    std::fs::remove_file(upstream.join("skills/how/SKILL.md")).unwrap();
    let bad = commit_upstream(&upstream, "bad-revision").await;
    assert_ne!(bad, good);
    let error = workspace.update(true).await.unwrap_err();
    assert!(
        error.code() != "not_fast_forward",
        "the revision must fail validation, not fast-forward: {error:?}"
    );
    assert_eq!(head(&root).await.unwrap(), good);
    assert_eq!(
        workspace.skill_library().current_revision().as_deref(),
        Some(good.as_str())
    );
    assert_eq!(
        workspace.skill_library().current_root().as_deref(),
        Some(overlay.as_path())
    );
    assert!(overlay.join("skills/how/SKILL.md").is_file());
}

#[tokio::test]
async fn upgrade_snapshot_refuses_a_bad_clone_and_publishes_a_good_one() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let workspace = snapshot_workspace(&dir, &upstream).await;
    let root = workspace.root().unwrap();
    let data = workspace.data_dir.clone();
    let old_head = head(&root).await.unwrap();
    let original = std::fs::read_to_string(upstream.join("skills/how/SKILL.md")).unwrap();

    // The clone's skill tree is invalid: the upgrade is refused and the snapshot stays.
    std::fs::remove_file(upstream.join("skills/how/SKILL.md")).unwrap();
    let _bad = commit_upstream(&upstream, "break-the-skill").await;
    assert!(workspace.upgrade_snapshot(true).await.is_err());
    assert_eq!(head(&root).await.unwrap(), old_head);
    assert_eq!(workspace.skill_library().current_revision(), None);
    assert!(
        workspace
            .compute_status(&[])
            .await
            .unwrap()
            .library
            .unwrap()
            .snapshot
    );
    assert!(Workspace::leftovers(&data).is_empty());
    let cache = data.join("skill-library");
    let stale = std::fs::read_dir(&cache)
        .map(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with(".staging-"))
        })
        .unwrap_or(false);
    assert!(!stale, "a partial overlay stage must be cleaned");

    // A good clone publishes its commit as the current revision before the swap.
    let skill = upstream.join("skills/how/SKILL.md");
    let mut fixed = original;
    fixed.push_str("\nREV-UPGRADE\n");
    std::fs::write(&skill, fixed).unwrap();
    let good = commit_upstream(&upstream, "good-upgrade").await;
    assert!(workspace.upgrade_snapshot(true).await.unwrap());
    assert_eq!(head(&root).await.unwrap(), good);
    assert_eq!(
        workspace.skill_library().current_revision().as_deref(),
        Some(good.as_str())
    );
    let overlay = workspace.skill_library().current_root().unwrap();
    let published = std::fs::read_to_string(overlay.join("skills/how/SKILL.md")).unwrap();
    assert!(published.contains("REV-UPGRADE"), "{published}");
    assert!(
        std::fs::read_to_string(root.join("skills/how/SKILL.md"))
            .unwrap()
            .contains("REV-UPGRADE")
    );
    assert!(
        !workspace
            .compute_status(&[])
            .await
            .unwrap()
            .library
            .unwrap()
            .snapshot
    );
}

#[tokio::test]
async fn without_a_published_revision_the_workspace_root_is_still_the_fallback() {
    let dir = TempDir::new();
    let (workspace, upstream) = cloned(&dir).await;
    let root = workspace.root().unwrap();
    let old_head = head(&root).await.unwrap();
    upstream_commit(&upstream, "new-file");
    let incoming = workspace.update(false).await.unwrap();
    assert_eq!(incoming.incoming.len(), 1);
    assert_eq!(workspace.skill_library().current_revision(), None);
    assert_eq!(head(&root).await.unwrap(), old_head);
}

#[tokio::test]
async fn rollback_publication_failure_keeps_root_and_overlay_unchanged_and_retries() {
    let dir = TempDir::new();
    let (workspace, upstream) = cloned(&dir).await;
    let root = workspace.root().unwrap();
    let old = head(&root).await.unwrap();
    upstream_commit(&upstream, "after-update");
    let updated = head(&upstream).await.unwrap();
    let result = workspace.update(true).await.unwrap();
    assert!(result.applied);
    assert_eq!(head(&root).await.unwrap(), updated);
    assert_eq!(
        workspace.skill_library().current_revision().as_deref(),
        Some(updated.as_str())
    );
    let overlay = workspace.skill_library().current_root().unwrap();

    // A publication failure before the reset leaves root, pointer and rollback state
    // untouched: nothing silently disagrees, and the rollback can be retried.
    workspace
        .skill_library()
        .fail_next_refresh_for_test("injected rollback publication failure");
    let error = workspace.rollback().await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("injected rollback publication failure"),
        "{error:?}"
    );
    assert_eq!(head(&root).await.unwrap(), updated);
    assert_eq!(
        workspace.skill_library().current_revision().as_deref(),
        Some(updated.as_str())
    );
    assert_eq!(
        workspace.skill_library().current_root().as_deref(),
        Some(overlay.as_path())
    );
    assert_eq!(
        workspace
            .compute_status(&[])
            .await
            .unwrap()
            .library
            .unwrap()
            .revision,
        updated
    );

    // The failure was consumed; the next rollback succeeds and both root and pointer
    // move to the rollback target.
    let back = workspace.rollback().await.unwrap();
    assert_eq!(back.revision, old);
    assert_eq!(head(&root).await.unwrap(), old);
    assert_eq!(
        workspace.skill_library().current_revision().as_deref(),
        Some(old.as_str())
    );
    assert!(matches!(
        workspace.rollback().await,
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn rollback_reset_failure_restores_the_previous_overlay_and_retries() {
    let dir = TempDir::new();
    let (workspace, upstream) = cloned(&dir).await;
    let root = workspace.root().unwrap();
    let old = head(&root).await.unwrap();
    upstream_commit(&upstream, "after-update");
    let updated = head(&upstream).await.unwrap();
    workspace.update(true).await.unwrap();
    let overlay = workspace.skill_library().current_root().unwrap();

    // The reset fails after the overlay already published the target. The prior
    // overlay pointer is restored so root and pointer stay on the same revision.
    workspace
        .fail_next_rollback_reset
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let error = workspace.rollback().await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("injected rollback reset failure"),
        "{error:?}"
    );
    assert_eq!(head(&root).await.unwrap(), updated);
    assert_eq!(
        workspace.skill_library().current_revision().as_deref(),
        Some(updated.as_str())
    );
    assert_eq!(
        workspace.skill_library().current_root().as_deref(),
        Some(overlay.as_path())
    );
    assert!(overlay.join("skills/how/SKILL.md").is_file());
    assert_eq!(
        workspace
            .compute_status(&[])
            .await
            .unwrap()
            .library
            .unwrap()
            .revision,
        updated
    );

    let back = workspace.rollback().await.unwrap();
    assert_eq!(back.revision, old);
    assert_eq!(head(&root).await.unwrap(), old);
    assert_eq!(
        workspace.skill_library().current_revision().as_deref(),
        Some(old.as_str())
    );
}

#[tokio::test]
async fn update_merge_failure_restores_previous_overlay_and_retries() {
    let dir = TempDir::new();
    let (workspace, upstream) = cloned(&dir).await;
    let root = workspace.root().unwrap();
    append_skill_marker(&upstream, "REV-2");
    let rev2 = commit_upstream(&upstream, "rev-2").await;
    workspace.update(true).await.unwrap();
    let rebuilt_source = library(&dir.path().join("rebuilt"));
    append_skill_marker(&rebuilt_source, "REBUILT");
    let digest = crate::tools::skills_refresh::skill_library_digest(&rebuilt_source).unwrap();
    let rebuilt = workspace
        .skill_library()
        .refresh(
            crate::tools::skills_refresh::SkillLibraryRefresh::directory(
                &rebuilt_source,
                rev2.clone(),
            )
            .with_expected_digest(&digest),
        )
        .await
        .unwrap();
    assert!(rebuilt.published);
    let overlay = workspace.skill_library().current_root().unwrap();
    assert_ne!(overlay, root);
    assert!(
        std::fs::read_to_string(overlay.join("skills/how/SKILL.md"))
            .unwrap()
            .contains("REBUILT")
    );
    let rev = || workspace.skill_library().current_revision();

    append_skill_marker(&upstream, "REV-3");
    let rev3 = commit_upstream(&upstream, "rev-3").await;
    *workspace.moving_lock() = true;
    let busy = workspace.update(true).await.unwrap_err();
    *workspace.moving_lock() = false;
    assert!(matches!(busy, CoreError::RunsActive) && rev().as_deref() == Some(rev2.as_str()));

    workspace
        .fail_next_update_merge
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let err = workspace.update(true).await.unwrap_err();
    assert!(
        err.to_string().contains("injected update merge failure"),
        "{err:?}"
    );
    assert_eq!(head(&root).await.unwrap(), rev2);
    assert!(
        rev().as_deref() == Some(rev2.as_str())
            && workspace.skill_library().current_root().as_deref() == Some(overlay.as_path())
    );
    assert!(
        std::fs::read_to_string(overlay.join("skills/how/SKILL.md"))
            .unwrap()
            .contains("REBUILT")
    );

    let updated = workspace.update(true).await.unwrap();
    assert!(updated.applied && updated.revision == rev3 && head(&root).await.unwrap() == rev3);
    assert_eq!(rev().as_deref(), Some(rev3.as_str()));
}

#[tokio::test]
async fn an_admission_during_update_publish_is_refused() {
    let dir = TempDir::new();
    let (workspace, upstream) = cloned(&dir).await;
    let root = workspace.root().unwrap();
    append_skill_marker(&upstream, "REV-2");
    let rev2 = commit_upstream(&upstream, "rev-2").await;
    workspace
        .hold_update_publish
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let updating = workspace.clone();
    let task = tokio::spawn(async move { updating.update(true).await });
    workspace.update_publish_started.notified().await;
    assert!(matches!(
        workspace.admit_with(|| Ok(())),
        Err(CoreError::RunsActive)
    ));
    assert_eq!(workspace.skill_library().current_revision(), None);
    workspace.update_publish_release.notify_one();
    let result = task.await.unwrap().unwrap();
    assert!(result.applied && result.revision == rev2);
    assert_eq!(head(&root).await.unwrap(), rev2);
}
