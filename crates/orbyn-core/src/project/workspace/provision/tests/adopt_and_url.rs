use std::future::{Future, poll_fn};
use std::task::Poll;

use super::*;
use crate::util::canonicalize;

#[tokio::test]
async fn adopt_serializes_with_concurrent_snapshot_upgrade() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let adopted = library(&dir.path().join("adopted"));
    let ws = workspace(&dir, &upstream.to_string_lossy(), None);
    ws.provision().await.unwrap();

    // Hold a library reader so upgrade_snapshot pauses right before acquiring library_access.write().
    let reader = ws.library_access.read().await;
    let mut upgrade = std::pin::pin!(ws.upgrade_snapshot(false));
    tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            () = ws.replacement_ready.notified() => {},
            res = &mut upgrade => panic!("upgrade passed live reader: {res:?}"),
        }
    })
    .await
    .expect("clone never reached replacement");

    let mut adopt = std::pin::pin!(ws.setup(WorkspaceSetup {
        url: None,
        adopt_path: Some(adopted.to_string_lossy().into_owned()),
    }));
    // `adopt` must serialize behind `upgrading` instead of racing ahead and getting overwritten.
    poll_fn(|cx| match adopt.as_mut().poll(cx) {
        Poll::Pending => Poll::Ready(()),
        Poll::Ready(res) => {
            panic!("adopt bypassed upgrading lock while upgrade was active: {res:?}")
        }
    })
    .await;

    drop(reader);
    assert!(upgrade.await.unwrap());
    let status = adopt.await.unwrap();
    assert!(status.configured);
    let current = ws.current().unwrap();
    assert!(current.adopted, "adopted state must not be overwritten");
    assert_eq!(current.root, canonicalize(&adopted).unwrap());
}

#[tokio::test]
async fn upgrade_snapshot_preserves_migrated_url_after_replacement() {
    let dir = TempDir::new();
    // The saved URL retains the repository slash even when library() canonicalizes a Windows path.
    let migrated_upstream = dir.path().join("orbyn-dev/orbyn-fullstack-skills");
    library(&migrated_upstream);
    let legacy_url = dir
        .path()
        .join("kinqsradio/orbyn-fullstack-skills")
        .to_string_lossy()
        .into_owned();
    let ws = workspace(&dir, &legacy_url, Some(bundle(&dir)));
    ws.provision().await.unwrap();
    // Simulate a pre-migration persisted state whose saved URL still points at the legacy repo.
    let mut legacy_state = ws.current().unwrap();
    legacy_state.url = Some(legacy_url);
    ws.save(legacy_state).unwrap();
    assert!(ws.upgrade_snapshot(false).await.unwrap());

    let current = ws.current().unwrap();
    assert!(current.snapshot.is_none());
    assert_eq!(
        current.url.as_deref(),
        Some(migrated_upstream.to_string_lossy().as_ref()),
        "replace_library must persist the migrated URL, not revert to the legacy URL"
    );
}
