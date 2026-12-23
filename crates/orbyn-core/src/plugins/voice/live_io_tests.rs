//! Full-duplex Live Talker audio I/O, 24 kHz PCM playback, barge-in flush, mic capture teardown,
//! config clamping/propagation, and voice catalog preview integration tests.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{VoiceConfig, VoicePreviewRequest};
use orbyn_voice::live::{
    FakeLiveTalkerBackend, LiveTalkerEvent, LiveTalkerProvider as VoiceLiveProvider,
};
use orbyn_voice::tts::FakeTtsEngine;
use orbyn_voice::{
    AudioFrame, AudioOutputSink, AudioSource, FakeAudioSource, MemoryAudioOutputSink,
    PLAYBACK_SAMPLE_RATE_HZ, TARGET_SAMPLE_RATE_HZ, VoiceResult, f32_to_pcm16_le,
};

use super::*;
use crate::app::{Core, CoreConfig};
use crate::credentials::{Credentials, MemoryBackend};
use crate::testing::TempDir;

fn io_test_core() -> (TempDir, Arc<Core>, Arc<FakeTtsEngine>) {
    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let mut core = Core::open(config).unwrap();
    let fake_tts = Arc::new(FakeTtsEngine::new());
    core.voice = Arc::new(VoiceService::new_with_tts(
        &dir.path().join("data"),
        fake_tts.clone(),
    ));
    core.credentials = Credentials::new(Arc::new(MemoryBackend::default()), "test-live-io");
    let core = Arc::new(core);
    core.set_voice_config(VoiceConfig {
        enabled: true,
        tts_replies: true,
        ..VoiceConfig::default()
    })
    .unwrap();
    (dir, core, fake_tts)
}

/// Streaming mic source with an observable `stopped` flag to verify clean thread teardown.
struct ObservableMicSource {
    samples: Vec<f32>,
    hardware_aec: bool,
    stopped: Arc<AtomicBool>,
    emitted: Arc<AtomicUsize>,
    _guard: Arc<Mutex<()>>,
}

impl AudioSource for ObservableMicSource {
    fn sample_rate_hz(&self) -> u32 {
        TARGET_SAMPLE_RATE_HZ
    }

    fn has_hardware_aec(&self) -> bool {
        self.hardware_aec
    }

    fn read_chunk(&mut self, max_samples: usize) -> VoiceResult<Option<AudioFrame>> {
        if self.stopped.load(Ordering::Acquire) {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(4));
        let count = max_samples.min(self.samples.len());
        let seq = self.emitted.fetch_add(1, Ordering::AcqRel);
        Ok(Some(AudioFrame {
            samples: self.samples[..count].to_vec(),
            sample_rate_hz: TARGET_SAMPLE_RATE_HZ,
            timestamp_ms: (seq as u64) * 32,
        }))
    }

    fn stop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

#[tokio::test]
async fn live_talker_routes_24k_pcm_audio_to_sink_and_flushes_instantly_on_barge_in() {
    let (_dir, core, _tts) = io_test_core();
    let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::GeminiLive);
    let sink = Arc::new(MemoryAudioOutputSink::new());

    core.start_live_talker_with_io(
        LiveTalkerStartRequest::default(),
        Box::new(backend),
        None,
        sink.clone(),
    )
    .await
    .expect("start live talker with output sink");

    let chunk = f32_to_pcm16_le(&vec![0.2_f32; 480]);
    handle.emit(LiveTalkerEvent::AssistantAudioPcm24k(chunk.clone()));
    handle.emit(LiveTalkerEvent::AssistantAudioPcm24k(chunk.clone()));

    tokio::time::timeout(Duration::from_secs(3), async {
        while sink.buffered_samples() < 960 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("24kHz assistant audio must be enqueued into AudioOutputSink");
    assert!(sink.is_playing());
    assert_eq!(sink.total_bytes_enqueued(), chunk.len() * 2);

    // Emit BargedIn -> sink must flush buffered samples to 0 immediately.
    handle.emit(LiveTalkerEvent::BargedIn);
    tokio::time::timeout(Duration::from_secs(3), async {
        while sink.clear_count() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("BargedIn must flush output sink");
    assert!(!sink.is_playing());
    assert_eq!(sink.buffered_samples(), 0);

    let _ = core.stop_live_talker().await;
    assert!(sink.is_stopped());
}

#[tokio::test]
async fn live_talker_streams_32ms_mic_frames_triggers_local_barge_in_and_stops_cleanly() {
    let (_dir, core, _tts) = io_test_core();
    let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::OpenAiRealtime);
    let sink = Arc::new(MemoryAudioOutputSink::new());

    // Enqueue active playback BEFORE mic speech arrives so mic capture triggers instant barge-in.
    let playback_pcm = f32_to_pcm16_le(&vec![0.3_f32; 960]);
    sink.enqueue_pcm16(&playback_pcm, PLAYBACK_SAMPLE_RATE_HZ)
        .unwrap();
    assert!(sink.is_playing());

    let mic_stopped = Arc::new(AtomicBool::new(false));
    let mic_emitted = Arc::new(AtomicUsize::new(0));
    let mic = ObservableMicSource {
        samples: FakeAudioSource::sine_wave_ms(440.0, 0.15, 40),
        hardware_aec: true,
        stopped: Arc::clone(&mic_stopped),
        emitted: Arc::clone(&mic_emitted),
        _guard: Arc::new(Mutex::new(())),
    };

    core.start_live_talker_with_io(
        LiveTalkerStartRequest::default(),
        Box::new(backend),
        Some(Box::new(mic)),
        sink.clone(),
    )
    .await
    .expect("start live talker with mic");

    assert!(handle.connected_configs()[0].hardware_aec);

    tokio::time::timeout(Duration::from_secs(3), async {
        while handle.audio_chunks().is_empty() || sink.clear_count() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("mic frames must stream into live backend and flush active playback");

    let chunks = handle.audio_chunks();
    assert_eq!(
        chunks[0].0.len(),
        512 * 2,
        "expected 32ms (512-sample) PCM16 frame"
    );
    assert_eq!(chunks[0].1, 16_000);
    assert!(!sink.is_playing());
    assert!(handle.interrupt_count() >= 1);

    // Stopping live talker must cleanly stop and release the mic thread (zero leaks).
    let stop_resp = core.stop_live_talker().await;
    assert!(stop_resp.stopped);
    assert!(mic_stopped.load(Ordering::Acquire));
    assert!(sink.is_stopped());
}

#[tokio::test]
async fn voice_config_clamps_rate_and_silence_propagates_to_tts_and_supports_catalog_preview() {
    let (_dir, core, fake_tts) = io_test_core();

    let saved = core
        .set_voice_config(VoiceConfig {
            enabled: true,
            tts_replies: true,
            tts_rate: Some(2.8), // clamps to 1.5
            locale: Some("en-GB".into()),
            voice_name: Some("helix".into()),
            turn_end_silence_ms: Some(150), // clamps to 400
            ..VoiceConfig::default()
        })
        .expect("save clamped voice config");
    assert_eq!(saved.tts_rate, Some(1.5));
    assert_eq!(saved.turn_end_silence_ms, Some(400));
    assert_eq!(saved.locale.as_deref(), Some("en-GB"));
    assert_eq!(saved.voice_name.as_deref(), Some("helix"));

    assert!(
        core.set_voice_config(VoiceConfig {
            enabled: true,
            locale: Some("en; rm -rf /".into()),
            ..VoiceConfig::default()
        })
        .is_err()
    );

    let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::OpenAiRealtime);
    core.start_live_talker_with_backend(
        LiveTalkerStartRequest {
            provider: Some(orbyn_contracts::LiveTalkerProvider::OpenAiRealtime),
            ..LiveTalkerStartRequest::default()
        },
        Box::new(backend),
    )
    .await
    .expect("start live talker");
    let live_cfg = &handle.connected_configs()[0];
    assert_eq!(live_cfg.tts_rate, Some(1.5));
    assert_eq!(live_cfg.locale, "en-GB");
    // Curated preset "helix" maps to OpenAI Realtime voice "alloy".
    assert_eq!(live_cfg.voice_name.as_deref(), Some("alloy"));
    assert_eq!(live_cfg.turn_end_silence_ms, Some(400));
    let _ = core.stop_live_talker().await;

    let catalog = core.voice_catalog();
    assert_eq!(catalog.voices.len(), 6);
    assert_eq!(catalog.default_voice, "sage");
    assert!((catalog.default_speed - 1.0).abs() < f32::EPSILON);
    assert!(catalog.languages.iter().any(|l| l == "auto"));
    assert!(catalog.languages.iter().any(|l| l == "en"));
    assert_eq!(catalog.vad_backend, "adaptive_spectral");
    assert!((catalog.min_tts_rate - 0.75).abs() < f32::EPSILON);
    assert!((catalog.max_tts_rate - 1.5).abs() < f32::EPSILON);
    assert_eq!(catalog.min_turn_end_silence_ms, 400);
    assert_eq!(catalog.max_turn_end_silence_ms, 900);

    // Curated UI preset IDs map onto native macOS, Gemini Live, and OpenAI Realtime voices.
    assert_eq!(
        resolve_provider_voice("sage", orbyn_contracts::LiveTalkerProvider::LocalHybrid).as_deref(),
        Some("Samantha")
    );
    assert_eq!(
        resolve_provider_voice("sage", orbyn_contracts::LiveTalkerProvider::GeminiLive).as_deref(),
        Some("Aoede")
    );
    assert_eq!(
        resolve_provider_voice("sage", orbyn_contracts::LiveTalkerProvider::OpenAiRealtime)
            .as_deref(),
        Some("sage")
    );
    assert_eq!(
        resolve_provider_voice("helix", orbyn_contracts::LiveTalkerProvider::LocalHybrid)
            .as_deref(),
        Some("Daniel")
    );
    assert_eq!(
        resolve_provider_voice("helix", orbyn_contracts::LiveTalkerProvider::GeminiLive).as_deref(),
        Some("Kore")
    );
    assert_eq!(
        resolve_provider_voice("helix", orbyn_contracts::LiveTalkerProvider::OpenAiRealtime)
            .as_deref(),
        Some("alloy")
    );

    let preview = core
        .preview_voice(VoicePreviewRequest {
            voice_id: Some("sage".into()),
            language: Some("en".into()),
            speed: Some(0.2), // clamps to 0.75
            text: None,
        })
        .expect("preview voice");
    assert!(preview.ok);
    assert!(preview.spoken);
    assert!(preview.played);
    assert_eq!(preview.voice_id, "sage");
    assert_eq!(preview.voice_name, "Samantha");
    assert_eq!(preview.locale, "en-US");
    assert!((preview.tts_rate - 0.75).abs() < f32::EPSILON);
    assert!(!preview.sample_text.is_empty());

    let utterances = fake_tts.detailed_utterances();
    let last = utterances.last().expect("preview utterance recorded");
    assert_eq!(last.text, preview.sample_text);
    assert_eq!(last.voice_name.as_deref(), Some("Samantha"));
    assert_eq!(last.locale.as_deref(), Some("en-US"));
    assert_eq!(last.rate, Some(0.75));
}
