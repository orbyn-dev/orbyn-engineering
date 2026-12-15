use super::*;

/// Creates, renames and deletes that overlap each save the whole profile list; none may save a stale one over another's change.
#[test]
fn overlapping_profile_changes_lose_no_update() {
    use crate::testing::TempDir;
    let dir = TempDir::new();
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Arc::new(crate::app::Core::open(config).unwrap());
    let first = core.create_browser_profile("Seed").unwrap();
    let workers: Vec<_> = (0..8)
        .map(|n| {
            let core = core.clone();
            let seed = first.id.clone();
            std::thread::spawn(move || {
                for round in 0..10 {
                    core.create_browser_profile(&format!("p{n}-{round}"))
                        .unwrap();
                    core.rename_browser_profile(&seed, &format!("Seed {n}-{round}"))
                        .unwrap();
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    let all = core.browser_profiles().unwrap();
    assert_eq!(all.len(), 1 + 8 * 10, "a create was lost: {all:?}");
}

/// A closed tab whose browser has already let go of its folder ends without one.
#[tokio::test]
async fn a_closed_tab_profile_is_removed() {
    let dir = TempDir::new();
    let profile = dir.path().join("preview-profile");
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(profile.join("Default"), b"cookies").unwrap();
    super::pump::remove_profile(&profile).await.unwrap();
    assert!(!profile.exists(), "the profile outlived its tab");
}

/// A profile that is already gone is not an error: two owners of the same close both
/// get to report success.
#[tokio::test]
async fn a_profile_that_is_already_gone_is_not_an_error() {
    let dir = TempDir::new();
    let profile = dir.path().join("missing-profile");
    super::pump::remove_profile(&profile).await.unwrap();
}

/// A browser stopped a moment ago can still hold its profile's files. The removal is
/// retried, so the profile still goes instead of leaking the folder.
#[cfg(windows)]
#[tokio::test]
async fn a_held_profile_is_removed_once_its_files_are_released() {
    let dir = TempDir::new();
    let profile = dir.path().join("held-profile");
    std::fs::create_dir_all(&profile).unwrap();
    let held = hold_against_deletion(&profile.join("DevToolsActivePort"));
    let removal = super::pump::remove_profile(&profile);
    tokio::pin!(removal);
    tokio::select! {
        biased;
        result = &mut removal => panic!("held profile must wait to be released: {result:?}"),
        () = std::future::ready(()) => {}
    }
    drop(held);
    removal.await.expect("retry waited for release");
    assert!(!profile.exists(), "the profile outlived its tab");
}

/// A profile that never stops being held is reported, so the caller logs its path and
/// OS error instead of a folder leaking unmentioned.
#[cfg(windows)]
#[tokio::test]
async fn a_profile_that_stays_held_is_reported() {
    let dir = TempDir::new();
    let profile = dir.path().join("stuck-profile");
    std::fs::create_dir_all(&profile).unwrap();
    let held = hold_against_deletion(&profile.join("DevToolsActivePort"));
    let error = super::pump::remove_profile(&profile)
        .await
        .expect_err("a folder that cannot be removed must not report success");
    assert!(
        profile.exists(),
        "the reported failure still must not claim the folder went: {error}"
    );
    drop(held);
}

async fn spawn_waiter(manager: &Arc<PreviewManager>) -> tokio::task::JoinHandle<Result<()>> {
    let m = manager.clone();
    let waiter = tokio::spawn(async move { m.wait_agent_turn("thread", "tab").await });
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    waiter
}

#[tokio::test]
async fn agent_takeover_pauses_agent_actions_and_handback_resumes_without_reloading() {
    let (session, server) = fixture_session(true).await;
    let tab = fixture_tab(session, "none");
    let manager = Arc::new(PreviewManager::default());
    lock(&manager.tabs).insert("tab".into(), tab.clone());

    // An agent action marks the tab as actively driven by the agent.
    manager.wait_agent_turn("thread", "tab").await.unwrap();
    assert_eq!(
        manager.list("thread")[0].agent_control.as_deref(),
        Some("active")
    );

    // Taking over pauses the agent and gives control to the person without reloading.
    let taken = manager.set_control("thread", "tab", true).unwrap();
    assert_eq!(taken.control, "human");
    assert_eq!(taken.agent_control.as_deref(), Some("paused"));

    // The next agent turn waits until the person hands control back.
    let waiter = spawn_waiter(&manager).await;
    assert!(
        !waiter.is_finished(),
        "agent turn must stay paused while the person has control"
    );

    // Handing control back emits the handed_back confirmation and wakes the paused turn.
    let handed = manager.set_control("thread", "tab", false).unwrap();
    assert_eq!(handed.control, "none");
    assert_eq!(handed.agent_control.as_deref(), Some("handed_back"));

    tokio::time::timeout(Duration::from_secs(5), waiter)
        .await
        .expect("paused agent turn must wake on hand-back")
        .unwrap()
        .unwrap();
    assert_eq!(
        manager.list("thread")[0].agent_control.as_deref(),
        Some("handed_back"),
        "hand-back confirmation stays visible immediately after the paused turn resumes"
    );

    // Once the confirmation window expires, the tab reports agent-active again.
    *lock(&tab.agent_control) = AgentControl::HandedBack(Instant::now() - HANDED_BACK_WINDOW);
    assert_eq!(
        manager.list("thread")[0].agent_control.as_deref(),
        Some("active")
    );

    // Ending the agent run clears agent_control back to None.
    manager.finish_agent_thread("thread");
    assert_eq!(manager.list("thread")[0].agent_control, None);

    drop(tab);
    drop(manager);
    let requests = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("fixture CDP server must close once the tab drops")
        .unwrap();
    assert!(
        !requests.iter().any(|req| matches!(
            req["method"].as_str(),
            Some("Page.reload" | "Page.navigate")
        )),
        "takeover and handback must not reload or navigate the page: {requests:?}"
    );
}

#[tokio::test]
async fn human_hold_without_agent_keeps_agent_control_absent() {
    let (session, _server) = fixture_session(true).await;
    let tab = fixture_tab(session, "none");
    let manager = PreviewManager::default();
    lock(&manager.tabs).insert("tab".into(), tab);

    let held = manager.set_control("thread", "tab", true).unwrap();
    assert_eq!(held.control, "human");
    assert_eq!(held.agent_control, None);

    let released = manager.set_control("thread", "tab", false).unwrap();
    assert_eq!(released.control, "none");
    assert_eq!(released.agent_control, None);
}

#[tokio::test]
async fn closing_a_paused_tab_unblocks_the_waiting_agent_call() {
    let (session, _server) = fixture_session(true).await;
    let tab = fixture_tab(session, "none");
    let manager = Arc::new(PreviewManager::default());
    lock(&manager.tabs).insert("tab".into(), tab);

    manager.wait_agent_turn("thread", "tab").await.unwrap();
    manager.set_control("thread", "tab", true).unwrap();

    let waiter = spawn_waiter(&manager).await;
    manager.close("thread", "tab").unwrap();

    let result = tokio::time::timeout(Duration::from_secs(5), waiter)
        .await
        .expect("closing a paused tab must unblock the waiting agent call")
        .unwrap();
    assert!(matches!(result, Err(CoreError::NotFound(_))));
}

#[tokio::test]
async fn finishing_an_agent_thread_unblocks_paused_wait_and_leaves_agent_control_idle() {
    let (session, _server) = fixture_session(true).await;
    let tab = fixture_tab(session, "none");
    let manager = Arc::new(PreviewManager::default());
    lock(&manager.tabs).insert("tab".into(), tab);

    manager.wait_agent_turn("thread", "tab").await.unwrap();
    let taken = manager.set_control("thread", "tab", true).unwrap();
    assert_eq!(taken.control, "human");
    assert_eq!(taken.agent_control.as_deref(), Some("paused"));

    let waiter = spawn_waiter(&manager).await;
    manager.finish_agent_thread("thread");

    let result = tokio::time::timeout(Duration::from_secs(5), waiter)
        .await
        .expect("finishing an agent thread must unblock the waiting agent call")
        .unwrap();
    assert!(matches!(result, Err(CoreError::RunClosed)));
    assert_eq!(manager.list("thread")[0].agent_control, None);
    assert_eq!(manager.list("thread")[0].control, "human");
}

/// Opens a file the way a running browser holds its profile: shared for reading and
/// writing, but not for deletion, so the system refuses to remove its folder.
#[cfg(windows)]
fn hold_against_deletion(path: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ_AND_WRITE: u32 = 0x1 | 0x2;
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(FILE_SHARE_READ_AND_WRITE)
        .open(path)
        .unwrap()
}
