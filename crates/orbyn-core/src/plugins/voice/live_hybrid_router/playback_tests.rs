use std::sync::{Arc, Weak};
use std::time::Duration;

use orbyn_voice::live::LiveTalkerEvent;
use orbyn_voice::tts::{FakeTtsEngine, TtsEngine};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use super::{LocalHybridCancel, LocalHybridRouter, TtsSpeakOptions, tts_drain::speech_budget};

fn fixture() -> (
    LocalHybridRouter,
    Arc<FakeTtsEngine>,
    u64,
    CancellationToken,
) {
    let cancel = Arc::new(LocalHybridCancel::new());
    let tok = CancellationToken::new();
    let (gen_id, _) = cancel.swap_active(Some(tok.clone()));
    let tts = Arc::new(FakeTtsEngine::new());
    let router = LocalHybridRouter::new(
        Weak::new(),
        cancel,
        broadcast::channel(16).0,
        tts.clone(),
        TtsSpeakOptions::default(),
        false,
    );
    (router, tts, gen_id, tok)
}

#[tokio::test(start_paused = true)]
async fn missing_completion_fails_once_without_replaying_or_advancing() {
    let (router, tts, gen_id, tok) = fixture();
    let mut events = router.events_tx.subscribe();
    let (tx, rx) = mpsc::channel(2);
    tx.try_send("First.".to_owned()).unwrap();
    tx.try_send("Next.".to_owned()).unwrap();
    drop(tx);
    timeout(
        Duration::from_secs(20),
        router.drain_tts(rx, TtsSpeakOptions::default(), gen_id, tok),
    )
    .await
    .expect("drain must not wait forever");
    assert_eq!(tts.spoken_texts(), ["First."]);
    assert_eq!(tts.stop_count(), 1);
    assert!(!tts.is_speaking());
    assert_eq!(events.try_recv().unwrap(), LiveTalkerEvent::Speaking);
    assert!(
        matches!(events.try_recv(), Ok(LiveTalkerEvent::Error { message }) if message.contains("timed out"))
    );
    assert!(events.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn slow_speech_and_pause_keep_their_budget_despite_a_late_notification() {
    let (router, tts, gen_id, tok) = fixture();
    let budget = speech_budget("First.", Some(0.75));
    assert!(budget > speech_budget("First.", Some(1.0)));
    let (late, rx) = watch::channel(0);
    tts.speak("First.", None).unwrap();
    assert!(tts.pause().unwrap());
    let wait = router.wait_for_speech(Some(rx), budget, gen_id, &tok);
    tokio::pin!(wait);
    assert!(timeout(budget * 2, &mut wait).await.is_err());
    assert!(tts.resume().unwrap());
    late.send(1).unwrap();
    assert!(
        timeout(budget - Duration::from_secs(1), &mut wait)
            .await
            .is_err()
    );
    tts.finish_speaking();
    // Even if the real notification was lost, idle playback recovers on the next check.
    timeout(Duration::from_secs(1), wait)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn cancelled_waiter_cannot_stop_replacement_or_drop_a_repeated_sentence() {
    let (router, tts, gen_id, tok) = fixture();
    let tx = router.spawn_tts_drain(TtsSpeakOptions::default(), gen_id, tok);
    tx.send("Old.".into()).await.unwrap();
    tx.send("Stale.".into()).await.unwrap();
    let wait_for = |count| {
        let tts = tts.clone();
        async move {
            timeout(Duration::from_secs(5), async {
                while tts.spoken_texts().len() < count || !tts.is_speaking() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap()
        }
    };
    wait_for(1).await;
    router.cancel_active_turn();
    let tok = CancellationToken::new();
    let (next, _) = router.cancel.swap_active(Some(tok.clone()));
    let replacement = router.spawn_tts_drain(TtsSpeakOptions::default(), next, tok);
    for _ in 0..2 {
        replacement.send("Again.".into()).await.unwrap();
    }
    wait_for(2).await;
    timeout(Duration::from_secs(5), tx.closed()).await.unwrap();
    assert_eq!(tts.stop_count(), 1);
    assert!(tts.is_speaking());
    tts.finish_speaking();
    wait_for(3).await;
    assert_eq!(tts.spoken_texts(), ["Old.", "Again.", "Again."]);
    tts.finish_speaking();
}

#[tokio::test]
async fn controller_drop_stops_playback_but_deferred_close_cannot_stop_redial() {
    use orbyn_voice::live::{LiveTalkerConfig, LocalHybridBackend};

    let controller = Arc::new(super::LiveTalkerController::new());
    let tts: Arc<dyn TtsEngine> = Arc::new(FakeTtsEngine::new());
    let start = || {
        controller.start_with_io(
            Box::new(LocalHybridBackend::new(tts.clone())),
            LiveTalkerConfig::default(),
            false,
            None,
            None,
            None,
            broadcast::channel(16).0,
            tts.clone(),
            false,
            None,
            Arc::new(orbyn_voice::NoopAudioOutputSink),
        )
    };
    let first_id = start().await.unwrap().session_id.unwrap();
    tts.speak("First call.", None).unwrap();
    let old = controller
        .active_session_snapshot()
        .unwrap()
        .backend
        .unwrap();
    let released = Arc::downgrade(&old);
    let late_driver = Arc::clone(&old);
    let held = old.lock_owned().await;
    controller.deactivate_now(&tts);
    assert!(!tts.is_speaking());
    start().await.unwrap();
    tts.speak("Replacement.", None).unwrap();
    // Model the old event task reaching its epilogue after the new call starts.
    let (tx, rx) = broadcast::channel(1);
    drop(tx);
    super::super::live_capture::drive_live_events(
        Arc::downgrade(&controller),
        first_id,
        super::LiveTalkerProvider::LocalHybrid,
        None,
        false,
        late_driver,
        rx,
        None,
        controller.events_tx.clone(),
        broadcast::channel(1).0,
        tts.clone(),
        Arc::new(orbyn_voice::NoopAudioOutputSink),
        TtsSpeakOptions::default(),
        controller.hybrid_cancel.clone(),
    )
    .await;
    assert!(tts.is_speaking());
    drop(held);
    timeout(Duration::from_secs(5), async {
        while released.upgrade().is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(tts.is_speaking());
    drop(controller);
    assert!(!tts.is_speaking());
}

#[tokio::test(start_paused = true)]
async fn only_confirmed_output_announces_speaking_and_idle_restores_listening() {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Pending {
        engine: Arc<FakeTtsEngine>,
        started: AtomicBool,
    }
    impl TtsEngine for Pending {
        fn is_available(&self) -> bool {
            true
        }
        fn speak(&self, text: &str, locale: Option<&str>) -> orbyn_voice::VoiceResult<()> {
            self.engine.speak(text, locale)
        }
        fn is_speaking(&self) -> bool {
            self.engine.is_speaking()
        }
        fn playback_started(&self) -> bool {
            self.started.load(Ordering::Acquire)
        }
        fn stop(&self) -> orbyn_voice::VoiceResult<()> {
            self.engine.stop()
        }
    }

    let (mut router, tts, gen_id, tok) = fixture();
    let pending = Arc::new(Pending {
        engine: tts.clone(),
        started: AtomicBool::new(false),
    });
    router.tts = pending.clone();
    let mut events = router.events_tx.subscribe();
    let budget = Duration::from_secs(10);
    for confirmed in [false, true] {
        pending.speak("Example.", None).unwrap();
        let wait = router.wait_for_speech(tts.subscribe_completion(), budget, gen_id, &tok);
        tokio::pin!(wait);
        assert!(timeout(Duration::from_secs(1), &mut wait).await.is_err());
        assert!(events.try_recv().is_err());
        if confirmed {
            pending.started.store(true, Ordering::Release);
            assert!(timeout(Duration::from_secs(1), &mut wait).await.is_err());
            assert_eq!(events.try_recv().unwrap(), LiveTalkerEvent::Speaking);
        }
        tts.finish_speaking();
        wait.await.unwrap();
        assert_eq!(events.try_recv().unwrap(), LiveTalkerEvent::Listening);
        assert!(events.try_recv().is_err());
    }
}

#[tokio::test(start_paused = true)]
async fn pause_and_resume_update_playback_without_releasing_the_next_sentence() {
    use orbyn_voice::live::{LiveTalkerConfig, LocalHybridBackend};

    let controller = Arc::new(super::LiveTalkerController::new());
    let tts: Arc<dyn TtsEngine> = Arc::new(FakeTtsEngine::new());
    controller
        .start_with_io(
            Box::new(LocalHybridBackend::new(tts.clone())),
            LiveTalkerConfig::default(),
            false,
            None,
            None,
            None,
            broadcast::channel(16).0,
            tts.clone(),
            false,
            None,
            Arc::new(orbyn_voice::NoopAudioOutputSink),
        )
        .await
        .unwrap();
    let (mut router, _, _, tok) = fixture();
    router.cancel = controller.hybrid_cancel.clone();
    router.tts = tts.clone();
    let (gen_id, _) = router.cancel.swap_active(Some(tok.clone()));
    let mut events = router.events_tx.subscribe();
    tts.speak("First.", None).unwrap();
    let wait = router.wait_for_speech(
        tts.subscribe_completion(),
        Duration::from_secs(5),
        gen_id,
        &tok,
    );
    tokio::pin!(wait);
    let tick = Duration::from_millis(5);
    assert!(timeout(tick, &mut wait).await.is_err());
    assert_eq!(events.try_recv().unwrap(), LiveTalkerEvent::Speaking);
    assert!(controller.pause_tts(&tts).unwrap().paused);
    assert!(timeout(tick, &mut wait).await.is_err());
    assert_eq!(events.try_recv().unwrap(), LiveTalkerEvent::Listening);
    assert!(timeout(Duration::from_secs(15), &mut wait).await.is_err());
    assert!(events.try_recv().is_err());
    assert!(controller.resume_tts(&tts).unwrap().resumed);
    assert!(timeout(tick, &mut wait).await.is_err());
    assert_eq!(events.try_recv().unwrap(), LiveTalkerEvent::Speaking);
    router.cancel_active_turn();
    tts.speak("Replacement.", None).unwrap();
    wait.await.unwrap();
    assert!(tts.is_speaking());
    assert!(
        events.try_recv().is_err(),
        "stale waiter must not reset the replacement"
    );
}

#[tokio::test]
async fn muted_live_output_skips_unavailable_device_until_unmuted() {
    use crate::plugins::voice::VoiceService;
    use crate::testing::TempDir;
    use orbyn_voice::tts::OsNativeTts;

    let dir = TempDir::new();
    let voice = VoiceService::new_with_tts(dir.path(), Arc::new(OsNativeTts::disabled()));
    let live = &voice.inner.live;
    let router = LocalHybridRouter::new(
        Arc::downgrade(live),
        Arc::clone(&live.hybrid_cancel),
        live.events_tx.clone(),
        Arc::clone(&voice.inner.tts),
        TtsSpeakOptions::default(),
        false,
    );
    let mut events = router.events_tx.subscribe();
    for muted in [true, false] {
        voice.set_tts_muted(muted);
        assert!(!voice.inner.tts.is_available());
        let tok = CancellationToken::new();
        let (gen_id, _) = router.cancel.swap_active(Some(tok.clone()));
        let (tx, rx) = mpsc::channel(2);
        tx.try_send("First.".into()).unwrap();
        tx.try_send("Second.".into()).unwrap();
        drop(tx);
        timeout(
            Duration::from_secs(5),
            router
                .clone()
                .drain_tts(rx, TtsSpeakOptions::default(), gen_id, tok.clone()),
        )
        .await
        .expect("silent turns must not wait for playback");
        if muted {
            assert_eq!(events.try_recv().unwrap(), LiveTalkerEvent::Listening);
            assert_eq!(events.try_recv().unwrap(), LiveTalkerEvent::Listening);
            // Simulate the drain resuming after input teardown won the playback guard.
            router.cancel_active_turn();
            router.muted_listening(gen_id, &tok);
        } else {
            assert!(
                matches!(events.try_recv(), Ok(LiveTalkerEvent::Error { message }) if message == "Speech output is unavailable.")
            );
        }
        assert!(events.try_recv().is_err());
    }
}
