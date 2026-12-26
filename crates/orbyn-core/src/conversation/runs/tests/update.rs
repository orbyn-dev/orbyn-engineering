//! The engine updater while runs are live: an update is refused during a run and an
//! admission during an update, a hung updater is stopped with its children, and an
//! update ends the process warming for the next turn. They need a shell, so unix only.

use super::*;

#[cfg(unix)]
#[tokio::test]
async fn update_is_refused_during_a_run_and_admission_during_an_update() {
    let script: Script = Arc::new(|_, events, cancel| {
        tokio::spawn(async move {
            cancel.cancelled().await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                .await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    let refused = f.core.engines.update("script", "t").await;
    assert!(matches!(refused, Err(CoreError::EngineBusy(_))));
    let audit = f.core.store.list_audit(None, 50).unwrap();
    assert!(audit.iter().all(|row| row.action != "engine.update"));
    f.core.runs.cancel(&run.id).unwrap();
    until_terminal(&f.core, &run.id).await;

    assert!(f.core.engines.update("script", "t").await.is_ok());
    let audit = f.core.store.list_audit(None, 50).unwrap();
    let positions: Vec<_> = audit
        .iter()
        .map(|row| row.action.as_str())
        .filter(|action| action.starts_with("engine.update"))
        .collect();
    assert_eq!(positions, ["engine.update.result", "engine.update"]);
}

#[cfg(unix)]
#[tokio::test]
async fn an_updater_that_changed_nothing_is_a_failed_update() {
    let f = fixture_opts(
        finished(),
        FixtureOpts {
            update: "echo no change".into(),
            ..Default::default()
        },
    )
    .await;
    match f.core.engines.update("script", "t").await {
        Err(CoreError::UpdateFailed(message)) => assert!(message.contains("1.0.0"), "{message}"),
        other => panic!("{:?}", other.map(|status| status.version)),
    }
}

#[cfg(unix)]
async fn until_warm(core: &Core, thread: &str, wanted: bool) {
    crate::testing::poll_until(Duration::from_secs(4), || {
        (core.engines.has_warm(thread) == wanted).then_some(())
    })
    .await
    .unwrap_or_else(|| panic!("warm stayed {}", !wanted));
}

/// Warming is off by default; once on, an update start ends the waiting process so
/// it cannot hold the binary being replaced.
#[cfg(unix)]
#[tokio::test]
async fn an_update_ends_the_process_kept_for_the_next_turn() {
    let f = fixture_opts(
        finished(),
        FixtureOpts {
            warms: true,
            ..Default::default()
        },
    )
    .await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    for _ in 0..4 {
        tokio::task::yield_now().await;
    }
    assert!(!f.core.engines.has_warm(&f.thread), "off by default");

    f.core
        .set_preferences(
            None,
            &std::collections::BTreeMap::from([("warm_next_turn".into(), json!(true))]),
        )
        .unwrap();
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    until_warm(&f.core, &f.thread, true).await;
    assert!(f.core.engines.update("script", "t").await.is_ok());
    assert!(!f.core.engines.has_warm(&f.thread));
    // Nothing can be started while an update runs.
    assert!(f.core.engines.begin_warm().is_some());
    let weak_engines = Arc::downgrade(&f.core.engines);
    f.core.runs.shutdown().await;
    drop(f);
    assert_eq!(std::sync::Weak::strong_count(&weak_engines), 0);
}

/// The provider card's recommended-version action needs a signed recommendation.
#[cfg(unix)]
#[tokio::test]
async fn install_recommended_needs_a_signed_recommendation() {
    let f = fixture(finished()).await;
    let refused = f.core.engines.install_recommended("script", "t").await;
    assert!(
        matches!(refused, Err(CoreError::UpdateUnavailable(_))),
        "{refused:?}"
    );
    let audit = f.core.store.list_audit(None, 50).unwrap();
    assert!(
        audit
            .iter()
            .all(|row| !row.action.starts_with("engine.update"))
    );
}

#[cfg(unix)]
#[tokio::test]
async fn failed_update_keeps_its_output_and_clears_the_lock() {
    let f = fixture_opts(
        finished(),
        FixtureOpts {
            update: "echo broken registry >&2; exit 3".into(),
            ..Default::default()
        },
    )
    .await;
    let failed = f.core.engines.update("script", "t").await;
    match failed {
        Err(CoreError::UpdateFailed(output)) => assert!(output.contains("broken registry")),
        other => panic!("{other:?}"),
    }
    assert!(f.core.engines.admit_with("script", || Ok(())).is_ok());
    let audit = f.core.store.list_audit(None, 10).unwrap();
    assert_eq!(audit[0].action, "engine.update.result");
    assert_eq!(audit[0].detail["ok"], json!(false));
}

#[cfg(unix)]
#[tokio::test]
async fn hung_update_is_stopped_at_its_timeout_with_its_children() {
    let dir = TempDir::new();
    let pid_file = dir.path().join("pid");
    let script = format!("{} wait", crate::testing::setsid_sleeper(&pid_file, false));
    let f = fixture_opts(
        finished(),
        FixtureOpts {
            update: script,
            update_timeout: Duration::from_millis(250),
            ..Default::default()
        },
    )
    .await;
    let timed_out = f.core.engines.update("script", "t").await;
    match timed_out {
        Err(CoreError::UpdateFailed(output)) => assert!(output.contains("in time")),
        other => panic!("{other:?}"),
    }
    let pid = crate::testing::sleeper_pid(&pid_file).await;
    crate::testing::assert_process_reaped(pid, "the update's timeout").await;
}

#[cfg(unix)]
#[tokio::test]
async fn admission_is_refused_while_an_update_runs() {
    let f = fixture(finished()).await;
    // begin_update sets the admission marker and notifies subscribers before
    // waiting for this lock. Keep the marker live until both assertions finish.
    let installer = f.core.engines.installer_lock("script");
    let guard = installer.lock().await;
    let mut changes = f.core.engines.subscribe_changes();
    let engines = f.core.engines.clone();
    let updating = tokio::spawn(async move { engines.update("script", "t").await });
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            changes.changed().await.unwrap();
            if matches!(
                f.core.engines.admit_with("script", || Ok(())),
                Err(CoreError::EngineBusy(_))
            ) {
                break;
            }
        }
    })
    .await
    .expect("the updater did not acquire the admission marker");
    assert!(matches!(
        f.core.runs.admit(&f.thread, "go", "t"),
        Err(CoreError::EngineBusy(_))
    ));
    assert_eq!(f.core.store.latest_seq(&f.thread).unwrap(), 0);
    drop(guard);
    assert!(updating.await.unwrap().is_ok());
    assert!(f.core.runs.admit(&f.thread, "go", "t").is_ok());
    f.core.runs.shutdown().await;
}
