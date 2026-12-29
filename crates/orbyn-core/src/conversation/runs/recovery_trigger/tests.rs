use super::super::overflow_rotation::tests::{Rig, make_rig, until_terminal};
use super::*;
use crate::agents::driver::{EngineEvent, EngineOutcome, RunSpec};
use crate::testing::poll_until;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::mpsc::Sender;

async fn run_case(fail_both: bool) -> (Rig, usize) {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let cb = Arc::new(move |s: RunSpec, ev: Sender<EngineEvent>| {
        let n = c.fetch_add(1, Ordering::SeqCst);
        tokio::spawn(async move {
            let _ = ev.send(EngineEvent::Session(format!("s-{n}"))).await;
            let out = if n == 0 || fail_both {
                EngineOutcome::Failed("context length exceeded".into())
            } else {
                assert!(s.resume.is_none());
                let m = AgUiEvent::TextMessageContent {
                    message_id: "m1".into(),
                    delta: "ok".into(),
                };
                let _ = ev.send(m.into()).await;
                EngineOutcome::Completed
            };
            let _ = ev.send(EngineEvent::Finished(out)).await;
        })
    });
    let r = make_rig("fx", cb).await;
    let st = &r.core.store;
    let p = st.thread(&r.thread).unwrap().project_id;
    let prefs = [(HOST_TRIGGER_SETTING.into(), json!(true))].into();
    r.core.set_preferences(Some(&p), &prefs).unwrap();
    let id = r.core.runs.admit(&r.thread, "hello", "t").unwrap().id;
    assert_eq!(until_terminal(&r.core, &id).await, RunState::Failed);
    let done = poll_until(Duration::from_secs(10), || {
        if fail_both {
            let evs = st.events_after(&r.thread, 0, 1_000).unwrap();
            evs.iter()
                .any(|e| format!("{:?}", e.event).contains("retry_exhausted"))
                .then_some(())
        } else {
            let hs = st.list_context_handoffs(&r.thread).unwrap();
            (calls.load(Ordering::SeqCst) == 2 && !hs.is_empty()).then_some(())
        }
    })
    .await;
    assert!(done.is_some());
    (r, calls.load(Ordering::SeqCst))
}

#[tokio::test]
async fn context_rejection_auto_rotates_once_and_stops_on_second_failure() {
    let (r, n1) = run_case(false).await;
    assert_eq!(n1, 2);
    let hs = r.core.store.list_context_handoffs(&r.thread).unwrap();
    assert_eq!(hs[0].strategy, ContextHandoffStrategy::OverflowRotation);
    let th = r.core.store.thread(&r.thread).unwrap();
    let runs = &r.core.runs;
    runs.commit_overflow_rotation(&th, None, 1_000, 2_000)
        .unwrap();
    let second = runs.run_overflow_rotation_recovery(&th, "hello").await;
    assert_eq!(second, Err(RecoveryCode::RetryExhausted));
    assert_eq!(run_case(true).await.1, 2);
}

#[tokio::test]
async fn run_overflow_rotation_recovery_fails_closed_when_handoff_store_errors() {
    let cb = Arc::new(|_, _| tokio::spawn(async {}));
    let r = make_rig("fx", cb).await;
    let th = r.core.store.thread(&r.thread).unwrap();
    // Seed active background work so swallowing the handoff read error would proceed to
    // `has_active_background_work`, emit `engine.warning`, and return `ReplayUnsafe`.
    r.core
        .store
        .note_thread_event(
            &r.thread,
            "background.task.started",
            json!({"taskId": "bg-1"}),
        )
        .unwrap();
    r.core
        .store
        .writer_for_test()
        .execute_batch("DROP TABLE context_handoffs")
        .unwrap();
    let res = r
        .core
        .runs
        .run_overflow_rotation_recovery(&th, "hello")
        .await;
    assert_eq!(res, Err(RecoveryCode::RetryExhausted));
    let events = r.core.store.events_after(&r.thread, 0, 100).unwrap();
    assert!(
        !events.iter().any(|e| matches!(
            &e.event,
            AgUiEvent::Custom { name, .. } if name == "engine.warning"
        )),
        "handoff read failure must fail closed before background-work check emits engine.warning"
    );
}

#[tokio::test]
async fn pause_rejection_does_not_emit_checkpoint_unavailable_on_store_error() {
    let cb = Arc::new(|_, _| tokio::spawn(async {}));
    let r = make_rig("fx", cb).await;
    let th = r.core.store.thread(&r.thread).unwrap();
    r.core
        .store
        .note_thread_event(&r.thread, "seed.event", json!({}))
        .unwrap();
    r.core
        .store
        .writer_for_test()
        .execute_batch("DROP TABLE runs")
        .unwrap();
    let route = CompactionRoute::unsupported();
    r.core.runs.pause_rejection(
        &th,
        &route,
        "gen-1",
        RecoveryCode::RetryExhausted,
        Some("ep-1"),
    );
    let events = r.core.store.events_after(&r.thread, 0, 100).unwrap();
    assert!(
        !events
            .iter()
            .any(|e| format!("{:?}", e.event).contains("checkpoint_unavailable")),
        "a store error must not be misreported as CheckpointUnavailable"
    );
    assert!(
        events
            .iter()
            .any(|e| format!("{:?}", e.event).contains("retry_exhausted"))
    );
}
