//! A daemon-owned microphone belongs to one live session, even across redials.
use super::{LiveTalkerController, LiveTalkerEvent};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

const LOST: &str = "Microphone disconnected. Check the input device and start a new call.";

pub(in crate::plugins::voice) struct CaptureOwner {
    controller: Weak<LiveTalkerController>,
    session: String,
    empty_since: Option<Instant>,
}

impl CaptureOwner {
    pub(super) fn new(controller: &Arc<LiveTalkerController>, session: String) -> Self {
        Self {
            controller: Arc::downgrade(controller),
            session,
            empty_since: None,
        }
    }

    // Match desktop capture. Quiet audio still contains samples, even while muted.
    pub(in crate::plugins::voice) fn stalled(&mut self, samples: &[f32], now: Instant) -> bool {
        if !samples.is_empty() {
            self.empty_since = None;
            return false;
        }
        now.duration_since(*self.empty_since.get_or_insert(now)) >= Duration::from_secs(5)
    }

    // A separate task owns teardown because shutdown joins the microphone reader.
    pub(in crate::plugins::voice) async fn lost(self) {
        let Some(owner) = self.controller.upgrade() else {
            return;
        };
        let _lifecycle = owner.lifecycle.lock().await;
        let driver = {
            let mut state = owner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !state.active || state.session_id.as_ref() != Some(&self.session) {
                return;
            }
            state.active = false;
            state.driver_task.take()
        };
        // Abort only requests cancellation. Join before publishing the error so
        // the driver's last Listening event cannot clear it. The driver never
        // needs the lifecycle lock, but can take the state lock during shutdown.
        if let Some(driver) = driver {
            driver.abort();
            let _ = driver.await;
        }
        let tts = {
            // The speech drain outlives the driver. Invalidate its generation
            // before publishing the error, with the same ordering as playback.
            let _playback = owner.hybrid_cancel.playback_guard();
            owner.hybrid_cancel.cancel_active_turn();
            let mut state = owner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            // Synchronous disable and backend closure can retire a call during the join.
            if state.session_id.as_ref() != Some(&self.session) {
                return;
            }
            let Some(tts) = state.tts.clone() else { return };
            state.last_error = Some(LOST.into());
            let _ = owner.events_tx.send(LiveTalkerEvent::Error {
                message: LOST.into(),
            });
            tts
        };
        owner.stop_unlocked(&tts, Some(&self.session), true).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_voice::live::{
        FakeLiveTalkerBackend, FakeLiveTalkerHandle, LiveTalkerConfig, LiveTalkerProvider,
    };
    use orbyn_voice::tts::FakeTtsEngine;
    use orbyn_voice::{AudioFrame, AudioSource, MemoryAudioOutputSink, VoiceError, VoiceResult};
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::time::timeout;

    struct LostInput {
        fail: bool,
        released: Arc<AtomicBool>,
    }

    impl AudioSource for LostInput {
        fn sample_rate_hz(&self) -> u32 {
            16_000
        }
        fn read_chunk(&mut self, _: usize) -> VoiceResult<Option<AudioFrame>> {
            if self.fail {
                Err(VoiceError::Audio("private driver detail".into()))
            } else {
                Ok(None)
            }
        }
        fn stop(&mut self) {
            self.released.store(true, Ordering::Release);
        }
    }

    async fn start(
        owner: &Arc<LiveTalkerController>,
        mic: Option<Box<dyn AudioSource>>,
    ) -> (String, FakeLiveTalkerHandle, Arc<MemoryAudioOutputSink>) {
        let (backend, handle) = FakeLiveTalkerBackend::new(LiveTalkerProvider::OpenAiRealtime);
        let sink = Arc::new(MemoryAudioOutputSink::new());
        let status = owner
            .start_with_io(
                Box::new(backend),
                LiveTalkerConfig::default(),
                false,
                None,
                None,
                None,
                tokio::sync::broadcast::channel(8).0,
                Arc::new(FakeTtsEngine::new()),
                false,
                mic,
                sink.clone(),
            )
            .await
            .unwrap();
        (status.session_id.unwrap(), handle, sink)
    }

    #[test]
    fn sustained_empty_input_expires_but_silent_samples_restore_the_deadline() {
        let owner = Arc::new(LiveTalkerController::new());
        let mut capture = CaptureOwner::new(&owner, "old".into());
        let now = Instant::now();
        let at = |s| now + Duration::from_secs(s);
        assert!(!capture.stalled(&[], now));
        assert!(!capture.stalled(&[0.0], at(4)));
        assert!(!capture.stalled(&[], at(5)));
        assert!(!capture.stalled(&[], at(9)));
        assert!(capture.stalled(&[], at(10)));
    }

    #[tokio::test]
    async fn mic_loss_joins_the_driver_before_publishing_error_and_closed() {
        struct LastListening(tokio::sync::broadcast::Sender<LiveTalkerEvent>);
        impl Drop for LastListening {
            fn drop(&mut self) {
                let _ = self.0.send(LiveTalkerEvent::Listening);
            }
        }

        let owner = Arc::new(LiveTalkerController::new());
        let (id, _, _) = start(&owner, None).await;
        let last = LastListening(owner.events_tx.clone());
        let driver = tokio::spawn(async move {
            let _last = last;
            std::future::pending::<()>().await;
        });
        let original = owner
            .state
            .lock()
            .unwrap()
            .driver_task
            .replace(driver)
            .unwrap();
        original.abort();
        let _ = original.await;
        let mut events = owner.subscribe();
        CaptureOwner::new(&owner, id).lost().await;
        assert_eq!(events.try_recv().unwrap(), LiveTalkerEvent::Listening);
        assert_eq!(
            events.try_recv().unwrap(),
            LiveTalkerEvent::Error {
                message: LOST.into()
            }
        );
        assert_eq!(events.try_recv().unwrap(), LiveTalkerEvent::Closed);
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn daemon_mic_error_and_eof_retire_only_the_original_session() {
        for fail in [true, false] {
            let owner = Arc::new(LiveTalkerController::new());
            let mut events = owner.subscribe();
            let released = Arc::new(AtomicBool::default());
            let mic = LostInput {
                fail,
                released: released.clone(),
            };
            let (id, handle, sink) = start(&owner, Some(Box::new(mic))).await;
            timeout(Duration::from_secs(5), async {
                let mut errors = 0;
                loop {
                    match events.recv().await.unwrap() {
                        LiveTalkerEvent::Listening => assert_eq!(errors, 0),
                        LiveTalkerEvent::Error { message } => {
                            assert_eq!(message, LOST);
                            errors += 1;
                        }
                        LiveTalkerEvent::Closed => break,
                        _ => panic!("unexpected event after input loss"),
                    }
                }
                assert_eq!(errors, 1);
                // Wait for the teardown that announced Closed to release the lifecycle lock.
                drop(owner.lifecycle.lock().await);
            })
            .await
            .expect("lost microphone must close without waiting for idle expiry");
            assert!(released.load(Ordering::Acquire));
            assert!(handle.is_closed() && sink.is_stopped());
            assert!(!owner.is_active());
            assert!(events.try_recv().is_err());

            let delayed = CaptureOwner::new(&owner, id);
            let (new_id, new_handle, new_sink) = start(&owner, None).await;
            delayed.lost().await;
            let status = owner.status(&Default::default(), false, false);
            assert!(status.active && status.error.is_none());
            assert_eq!(status.session_id.as_deref(), Some(new_id.as_str()));
            assert!(!new_handle.is_closed() && !new_sink.is_stopped());
            assert!(
                std::iter::from_fn(|| events.try_recv().ok())
                    .all(|event| event == LiveTalkerEvent::Listening)
            );
        }
    }
}
