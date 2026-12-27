//! Regression tests for mid-session Streaming Voice stop/disable settling.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{PluginToggleRequest, VoiceConfig};
use orbyn_voice::asr::{AsrStream, FakeAsrBackend, VoiceEngine};
use orbyn_voice::audio::FakeAudioSource;
use orbyn_voice::vad::EnergyVad;
use orbyn_voice::{
    AsrCapabilities, FinalTranscript, PartialTranscript, VoiceEngineKind as PipelineEngineKind,
    VoiceResult,
};

use super::{TranscriptRouteFn, VoiceStartRequest, VoiceStreamEvent};
use crate::app::{Core, CoreConfig};
use crate::testing::TempDir;

struct GatedFinishAsr {
    entered_tx: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release_rx: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

struct GatedFinishStream {
    session_id: String,
    locale: String,
    entered_tx: Option<tokio::sync::oneshot::Sender<()>>,
    release_rx: Option<std::sync::mpsc::Receiver<()>>,
}

impl AsrStream for GatedFinishStream {
    fn push_audio(
        &mut self,
        _samples: &[f32],
        _ts_ms: u64,
    ) -> VoiceResult<Option<PartialTranscript>> {
        Ok(None)
    }

    fn finish(&mut self) -> VoiceResult<FinalTranscript> {
        if let Some(tx) = self.entered_tx.take() {
            let _ = tx.send(());
        }
        if let Some(rx) = self.release_rx.take() {
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
        Ok(FinalTranscript {
            session_id: self.session_id.clone(),
            text: "stale transcript after disable".into(),
            duration_ms: 320,
            engine: PipelineEngineKind::Fake,
            locale: self.locale.clone(),
        })
    }

    fn cancel(&mut self) {}
}

impl VoiceEngine for GatedFinishAsr {
    fn kind(&self) -> PipelineEngineKind {
        PipelineEngineKind::Fake
    }
    fn capabilities(&self) -> AsrCapabilities {
        FakeAsrBackend::with_transcript("").capabilities()
    }
    fn is_available(&self) -> bool {
        true
    }
    fn start_stream(&self, session_id: &str, locale: &str) -> VoiceResult<Box<dyn AsrStream>> {
        Ok(Box::new(GatedFinishStream {
            session_id: session_id.to_owned(),
            locale: locale.to_owned(),
            entered_tx: self.entered_tx.lock().unwrap().take(),
            release_rx: self.release_rx.lock().unwrap().take(),
        }))
    }
}

async fn assert_no_final_broadcast(
    rx: &mut tokio::sync::broadcast::Receiver<VoiceStreamEvent>,
    session_id: &str,
) {
    while let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(50), rx.recv()).await {
        assert!(
            !(ev.session_id == session_id && ev.is_final),
            "stale final event must not be broadcast after stop/disable: {ev:?}"
        );
    }
}

#[tokio::test]
async fn stopping_or_disabling_mid_session_suppresses_stale_routing_and_broadcasts() {
    let dir = TempDir::new();
    let mut core_cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    core_cfg.engines.lookup_latest = false;
    let core = Core::open(core_cfg).unwrap();
    let enabled_cfg = core
        .set_voice_config(VoiceConfig {
            enabled: true,
            ..VoiceConfig::default()
        })
        .unwrap();

    // 1. Disabling streaming_voice before Final is processed suppresses routing and broadcast.
    let (finish_entered_tx, finish_entered_rx) = tokio::sync::oneshot::channel();
    let (finish_release_tx, finish_release_rx) = std::sync::mpsc::channel();
    let route_calls = Arc::new(AtomicUsize::new(0));
    let route_calls_cb = Arc::clone(&route_calls);
    let route_fn: TranscriptRouteFn = Arc::new(move |_tid, _tx, _win| {
        route_calls_cb.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(Some("turn-stale".into())) })
    });

    let mut events_rx = core.voice.subscribe();
    let started = core
        .voice
        .start_with_runtime(
            &enabled_cfg,
            VoiceStartRequest {
                thread_id: Some("thread-1".into()),
                ..VoiceStartRequest::default()
            },
            Box::new(FakeAudioSource::speech_with_silence(160, 320, 320)),
            Box::new(GatedFinishAsr {
                entered_tx: Mutex::new(Some(finish_entered_tx)),
                release_rx: Mutex::new(Some(finish_release_rx)),
            }),
            Box::new(EnergyVad::new(0.05, 320)),
            Some(route_fn),
        )
        .expect("start gated voice session");

    tokio::time::timeout(Duration::from_secs(3), finish_entered_rx)
        .await
        .expect("timed out waiting for ASR finish")
        .expect("finish_entered dropped");
    core.toggle_plugin(
        "streaming_voice",
        PluginToggleRequest {
            enabled: false,
            config: None,
        },
    )
    .unwrap();
    let _ = finish_release_tx.send(());
    assert_no_final_broadcast(&mut events_rx, &started.session_id).await;
    assert_eq!(route_calls.load(Ordering::SeqCst), 0);

    // 2. Stopping mid-route suppresses the stale is_final broadcast when route() returns.
    let enabled_cfg = core
        .set_voice_config(VoiceConfig {
            enabled: true,
            ..VoiceConfig::default()
        })
        .unwrap();
    let (route_entered_tx, route_entered_rx) = tokio::sync::oneshot::channel();
    let (route_release_tx, route_release_rx) = tokio::sync::oneshot::channel();
    let entered = Arc::new(Mutex::new(Some(route_entered_tx)));
    let release = Arc::new(Mutex::new(Some(route_release_rx)));
    let gated_route: TranscriptRouteFn = Arc::new(move |_tid, _tx, _win| {
        let tx = entered.lock().unwrap().take();
        let rx = release.lock().unwrap().take();
        Box::pin(async move {
            if let Some(tx) = tx {
                let _ = tx.send(());
            }
            if let Some(rx) = rx {
                let _ = rx.await;
            }
            Ok(Some("turn-in-flight".into()))
        })
    });

    let mut events_rx2 = core.voice.subscribe();
    let started2 = core
        .voice
        .start_with_runtime(
            &enabled_cfg,
            VoiceStartRequest {
                thread_id: Some("thread-2".into()),
                ..VoiceStartRequest::default()
            },
            Box::new(FakeAudioSource::speech_with_silence(160, 320, 320)),
            Box::new(FakeAsrBackend::with_transcript("in-flight transcript")),
            Box::new(EnergyVad::new(0.05, 320)),
            Some(gated_route),
        )
        .expect("start gated route session");

    tokio::time::timeout(Duration::from_secs(3), route_entered_rx)
        .await
        .expect("timed out waiting for route_fn entry")
        .expect("route_entered dropped");
    assert!(core.voice.cancel().stopped);
    let _ = route_release_tx.send(());
    assert_no_final_broadcast(&mut events_rx2, &started2.session_id).await;
}

#[test]
fn spoken_replies_follow_the_playback_engine_independently_of_capture() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let available =
        super::VoiceService::new_with_tts(&data, Arc::new(orbyn_voice::tts::FakeTtsEngine::new()));
    let unavailable = super::VoiceService::new_with_tts(
        &data,
        Arc::new(orbyn_voice::tts::OsNativeTts::new(false)),
    );
    for enabled in [false, true] {
        let config = VoiceConfig {
            enabled,
            tts_replies: false,
            ..VoiceConfig::default()
        };
        for (service, expected) in [(&available, true), (&unavailable, false)] {
            let capabilities = service.status(&config).capabilities.unwrap();
            assert_eq!(capabilities.iter().any(|c| c == "tts_replies"), expected);
            assert_eq!(capabilities.iter().any(|c| c == "smart_dictation"), enabled);
        }
    }
}

#[test]
fn voice_service_tts_speaks_only_when_enabled_and_stops_cleanly() {
    let dir = TempDir::new();
    let fake_tts = Arc::new(orbyn_voice::tts::FakeTtsEngine::new());
    let service = super::VoiceService::new_with_tts(&dir.path().join("data"), fake_tts.clone());

    let disabled_cfg = VoiceConfig {
        enabled: false,
        tts_replies: true,
        ..VoiceConfig::default()
    };
    service.speak_reply(&disabled_cfg, "should not speak");
    assert!(fake_tts.spoken_texts().is_empty());

    let tts_off_cfg = VoiceConfig {
        enabled: true,
        tts_replies: false,
        ..VoiceConfig::default()
    };
    service.speak_reply(&tts_off_cfg, "still should not speak");
    assert!(fake_tts.spoken_texts().is_empty());

    let tts_on_cfg = VoiceConfig {
        enabled: true,
        tts_replies: true,
        ..VoiceConfig::default()
    };
    service.speak_reply(&tts_on_cfg, "Build passed.");
    assert_eq!(fake_tts.spoken_texts(), vec!["Build passed."]);

    service.stop_tts();
    assert_eq!(fake_tts.stop_count(), 1);

    // Runtime mute stops active playback and suppresses upcoming spoken replies until unmuted.
    assert!(!service.is_tts_muted());
    service.set_tts_muted(true);
    assert!(service.is_tts_muted());
    assert_eq!(fake_tts.stop_count(), 2);
    service.speak_reply(&tts_on_cfg, "Suppressed while muted.");
    assert_eq!(fake_tts.spoken_texts(), vec!["Build passed."]);

    service.set_tts_muted(false);
    assert!(!service.is_tts_muted());
    service.speak_reply(&tts_on_cfg, "Resumed after unmute.");
    assert_eq!(
        fake_tts.spoken_texts(),
        vec!["Build passed.", "Resumed after unmute."]
    );
}

#[tokio::test]
async fn live_talker_announcements_and_local_hybrid_tts_honor_runtime_mute() {
    use orbyn_voice::live::{FakeLiveTalkerBackend, LiveTalkerProvider as VoiceLiveProvider};

    let dir = TempDir::new();
    let fake_tts = Arc::new(orbyn_voice::tts::FakeTtsEngine::new());
    let service = super::VoiceService::new_with_tts(&dir.path().join("data"), fake_tts.clone());
    let (events_tx, _) = tokio::sync::broadcast::channel(16);
    let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::GeminiLive);
    let live = Arc::new(super::LiveTalkerController::new());
    live.start_with_io(
        Box::new(backend),
        orbyn_voice::live::LiveTalkerConfig::default(),
        false,
        None,
        None,
        None,
        events_tx,
        Arc::clone(&service.inner.tts),
        true,
        None,
        Arc::new(orbyn_voice::NoopAudioOutputSink),
    )
    .await
    .unwrap();

    let cfg = VoiceConfig {
        enabled: true,
        tts_replies: true,
        ..VoiceConfig::default()
    };
    let ev = |msg: &str| super::LiveAnnouncement::RunCompleted {
        thread_id: "t1".into(),
        run_id: "r1".into(),
        summary: msg.into(),
    };

    // Muted: both LiveTalkerController::announce and direct wrapped TTS (used by LocalHybridBackend) stay silent.
    let prior_stops = fake_tts.stop_count();
    service.set_tts_muted(true);
    live.announce(
        ev("Silent while muted"),
        Some(&cfg),
        &service.inner.tts,
        &service.inner.tts_muted,
        &service.inner.tts_generation,
    );
    service.inner.tts.speak("LocalHybrid muted", None).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while fake_tts.stop_count() == prior_stops || handle.sent_texts().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("mute must stop playback and allow the announcement to reach the backend");
    assert!(fake_tts.spoken_texts().is_empty());

    // Unmuted: announcements and wrapped TTS speak normally.
    service.set_tts_muted(false);
    live.announce(
        ev("Spoken after unmute"),
        Some(&cfg),
        &service.inner.tts,
        &service.inner.tts_muted,
        &service.inner.tts_generation,
    );
    tokio::time::timeout(Duration::from_secs(2), async {
        while fake_tts.spoken_texts().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("expected live announcement TTS after unmute");
    assert_eq!(fake_tts.spoken_texts(), ["Spoken after unmute"]);
    service
        .inner
        .tts
        .speak("LocalHybrid unmuted", None)
        .unwrap();
    assert_eq!(
        fake_tts.spoken_texts(),
        ["Spoken after unmute", "LocalHybrid unmuted"]
    );
    let _ = live.stop(&service.inner.tts).await;
}

#[tokio::test(flavor = "current_thread")]
async fn local_hybrid_drops_muted_and_superseded_announcements_before_playback() {
    use orbyn_voice::live::{FakeLiveTalkerBackend, LiveTalkerProvider};
    let dir = TempDir::new();
    let service = super::VoiceService::new_with_tts(
        dir.path(),
        Arc::new(orbyn_voice::tts::FakeTtsEngine::new()),
    );
    let live = &service.inner.live;
    let (backend, handle) = FakeLiveTalkerBackend::new(LiveTalkerProvider::LocalHybrid);
    live.start_with_io(
        Box::new(backend),
        Default::default(),
        false,
        None,
        None,
        None,
        service.inner.events_tx.clone(),
        Arc::clone(&service.inner.tts),
        true,
        None,
        Arc::new(orbyn_voice::NoopAudioOutputSink),
    )
    .await
    .unwrap();
    let announce = |text: &str| {
        service.announce_live_event(
            None,
            super::LiveAnnouncement::RunCompleted {
                thread_id: "thread".into(),
                run_id: "run".into(),
                summary: text.into(),
            },
        )
    };
    let slot = live.active_session_snapshot().unwrap().backend.unwrap();
    let guard = slot.lock().await;
    announce("before mute");
    tokio::task::yield_now().await;
    service.set_tts_muted(true);
    announce("during mute");
    service.set_tts_muted(false);
    announce("after mute");
    let mut activity = handle.subscribe_activity();
    drop(guard);
    tokio::time::timeout(Duration::from_secs(2), activity.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(handle.sent_texts(), ["after mute"]);
    let _ = live.stop(&service.inner.tts).await;
}

#[test]
fn delayed_mute_stop_cannot_cancel_new_speech_after_immediate_unmute() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_time()
        .build()
        .unwrap();
    let dir = TempDir::new();
    let fake = Arc::new(orbyn_voice::tts::FakeTtsEngine::new());
    let service = super::VoiceService::new_with_tts(dir.path(), fake.clone());
    runtime.block_on(async {
        // Occupy the only worker so neither mute stop can run before the new speech.
        let (entered, ready) = tokio::sync::oneshot::channel();
        let (release, gate) = std::sync::mpsc::channel();
        let blocker = tokio::task::spawn_blocking(move || {
            entered.send(()).unwrap();
            let _ = gate.recv_timeout(Duration::from_secs(5));
        });
        ready.await.unwrap();
        let tts = &service.inner.tts;
        tts.speak("before", None).unwrap();
        for _ in 0..2 {
            service.set_tts_muted(true);
            tts.speak("muted", None).unwrap();
            service.set_tts_muted(false);
        }
        assert_eq!(fake.stop_count(), 0);
        let generation = service.inner.tts_generation.load(Ordering::Acquire);
        tts.speak("after", None).unwrap();
        assert_eq!(fake.stop_count(), 1);
        assert_eq!(fake.spoken_texts(), ["before", "after"]);
        release.send(()).unwrap();
        blocker.await.unwrap();
        tokio::task::spawn_blocking(|| {}).await.unwrap();
        assert_eq!(
            service.inner.tts_generation.load(Ordering::Acquire),
            generation
        );
        assert_eq!(fake.stop_count(), 1);
        assert!(tts.is_speaking());
    });
}

#[test]
fn preview_voice_honors_mute_and_manual_stop_propagates() {
    let dir = TempDir::new();
    let fake_tts = Arc::new(orbyn_voice::tts::FakeTtsEngine::new());
    let service = super::VoiceService::new_with_tts(&dir.path().join("data"), fake_tts.clone());
    let cfg = VoiceConfig {
        enabled: true,
        ..VoiceConfig::default()
    };
    service.set_tts_muted(true);
    let m = service.preview_voice(&cfg, orbyn_contracts::VoicePreviewRequest::default());
    assert!(!m.ok && !m.spoken && !m.played && fake_tts.spoken_texts().is_empty());
    service.set_tts_muted(false);
    let ok = service.preview_voice(&cfg, orbyn_contracts::VoicePreviewRequest::default());
    assert!(ok.ok && ok.spoken && ok.played && fake_tts.spoken_texts().len() == 1);
    assert!(super::driver::to_pipeline_config(&cfg, None, None, true, dir.path()).manual_stop);
}

#[test]
fn spoken_chief_tracker_enforces_bounds_and_chief_announcement_formats_cleanly() {
    use orbyn_contracts::ChiefMessageKind;

    use super::types::{
        LiveAnnouncement, MAX_SPOKEN_IDS_PER_RUN, MAX_SPOKEN_TRACKED_RUNS, SpokenChiefTracker,
    };

    let mut tracker = SpokenChiefTracker::default();
    for idx in 0..MAX_SPOKEN_IDS_PER_RUN {
        assert!(tracker.record("run-1", &format!("chief-msg-run-1-{idx}")));
    }
    assert!(!tracker.record("run-1", "chief-msg-run-1-0"));
    assert!(!tracker.record("run-1", "chief-msg-run-1-overflow"));
    assert!(tracker.contains("run-1", "chief-msg-run-1-0"));
    tracker.clear_run("run-1");
    assert!(!tracker.contains("run-1", "chief-msg-run-1-0"));

    for idx in 0..(MAX_SPOKEN_TRACKED_RUNS + 5) {
        assert!(tracker.record(&format!("r-{idx:04}"), "chief-msg-1"));
    }
    assert!(!tracker.contains("r-0000", "chief-msg-1"));
    assert!(!tracker.contains("r-0004", "chief-msg-1"));
    assert!(tracker.contains("r-0005", "chief-msg-1"));
    assert!(tracker.contains(
        &format!("r-{:04}", MAX_SPOKEN_TRACKED_RUNS + 4),
        "chief-msg-1"
    ));

    let formatted = LiveAnnouncement::ChiefMessage {
        thread_id: "t1".into(),
        run_id: "r1".into(),
        message_id: "chief-msg-r1-1".into(),
        kind: ChiefMessageKind::Update,
        summary: "  Build\n\tpassed  cleanly.  ".into(),
    }
    .format_spoken();
    assert_eq!(formatted, "Build passed cleanly.");
    assert_eq!(
        LiveAnnouncement::ChiefMessage {
            thread_id: "t1".into(),
            run_id: "r1".into(),
            message_id: "chief-msg-r1-2".into(),
            kind: ChiefMessageKind::Question,
            summary: "   ".into(),
        }
        .format_spoken(),
        "Chief has a question for you."
    );
}
