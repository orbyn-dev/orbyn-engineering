//! Revoke a connection while the backend is awaiting its handshake.
use super::*;
use crate::plugins::voice::live_tests::live_test_core;
use crate::plugins::voice::turn_arbitration::tests::{ArbitrationDriver, wait_for};
use async_trait::async_trait;
use orbyn_contracts::{PluginToggleRequest, VoiceRoutingMode};
use orbyn_voice::{
    AudioFrame, FakeLiveTalkerBackend, LiveTalkerProvider, MemoryAudioOutputSink, VoiceResult,
};
use tokio::sync::Notify;

struct Connecting {
    backend: FakeLiveTalkerBackend,
    entered: Arc<Notify>,
    ready: Arc<Notify>,
}

#[async_trait]
impl LiveTalkerBackend for Connecting {
    fn provider(&self) -> LiveTalkerProvider {
        self.backend.provider()
    }
    async fn connect(
        &mut self,
        config: LiveTalkerConfig,
    ) -> VoiceResult<broadcast::Receiver<LiveTalkerEvent>> {
        let events = self.backend.connect(config).await?;
        self.entered.notify_one();
        self.ready.notified().await;
        Ok(events)
    }
    async fn send_audio_pcm16(&self, _: &[u8], _: u32) -> VoiceResult<()> {
        unreachable!()
    }
    async fn send_screen_frame_jpeg(&self, _: &[u8]) -> VoiceResult<()> {
        unreachable!()
    }
    async fn send_text(&self, _: &str) -> VoiceResult<()> {
        unreachable!()
    }
    async fn send_tool_result(&self, _: &str, _: &str, _: serde_json::Value) -> VoiceResult<()> {
        unreachable!()
    }
    async fn interrupt_playback(&self) -> VoiceResult<()> {
        unreachable!()
    }
    async fn close(&mut self) -> VoiceResult<()> {
        self.backend.close().await
    }
}

struct Mic(Arc<AtomicBool>);
impl AudioSource for Mic {
    fn sample_rate_hz(&self) -> u32 {
        16_000
    }
    fn read_chunk(&mut self, _: usize) -> VoiceResult<Option<AudioFrame>> {
        panic!("revoked mic must never start reading")
    }
    fn stop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[tokio::test]
async fn revoked_connect_cannot_publish_after_settings_are_restored() {
    let (driver, _, _) = ArbitrationDriver::new(vec![]);
    let (_dir, core, _, _) = live_test_core(driver).await;
    let original = core.voice_config().unwrap();
    for disable in [true, false] {
        let entered = Arc::new(Notify::new());
        let ready = Arc::new(Notify::new());
        let (backend, handle) = FakeLiveTalkerBackend::new(LiveTalkerProvider::LocalHybrid);
        let stopped = Arc::new(AtomicBool::default());
        let sink = Arc::new(MemoryAudioOutputSink::new());
        let start = core.start_live_talker_with_io(
            Default::default(),
            Box::new(Connecting {
                backend,
                entered: entered.clone(),
                ready: ready.clone(),
            }),
            Some(Box::new(Mic(stopped.clone()))),
            sink.clone(),
        );
        tokio::pin!(start);
        tokio::select! {
            result = &mut start => panic!("unexpected start result: {result:?}"),
            () = entered.notified() => {}
        }
        if disable {
            core.toggle_plugin(
                "streaming_voice",
                PluginToggleRequest {
                    enabled: false,
                    config: None,
                },
            )
            .unwrap();
        } else {
            core.set_voice_config(VoiceConfig {
                routing_mode: Some(VoiceRoutingMode::DirectThread),
                ..original.clone()
            })
            .unwrap();
        }
        core.set_voice_config(original.clone()).unwrap();
        if !disable {
            ready.notify_one();
        }
        // Disable must release a stalled connection even without a handshake response.
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(3), &mut start)
                .await
                .unwrap()
                .is_err()
        );
        assert!(stopped.load(Ordering::Acquire));
        assert!(sink.is_stopped());
        assert!(!core.live_talker_status().unwrap().active);
        let (replacement, _) = FakeLiveTalkerBackend::new(LiveTalkerProvider::LocalHybrid);
        let call = core
            .start_live_talker_with_backend(Default::default(), Box::new(replacement))
            .await
            .unwrap();
        wait_for("old backend closed", || handle.is_closed()).await;
        core.set_voice_config(VoiceConfig {
            floating_pill: !original.floating_pill,
            ..original.clone()
        })
        .unwrap();
        assert_eq!(
            core.live_talker_status().unwrap().session_id,
            call.session_id
        );
        core.toggle_plugin(
            "streaming_voice",
            PluginToggleRequest {
                enabled: true,
                config: Some(serde_json::json!({"routing_mode":"direct_thread"})),
            },
        )
        .unwrap();
        assert!(!core.live_talker_status().unwrap().active);
        core.set_voice_config(original.clone()).unwrap();
    }
}
