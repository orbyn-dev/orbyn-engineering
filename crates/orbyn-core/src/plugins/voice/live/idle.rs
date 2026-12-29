//! A call may outlive its UI. Only accepted final person turns renew its deadline.
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::time::{Duration, Instant, sleep_until};
use tokio_util::sync::{CancellationToken, DropGuard};

use super::{LiveRuntimeState, LiveTalkerController};

const IDLE: Duration = Duration::from_secs(300);
const PLAYBACK_GRACE: Duration = Duration::from_secs(15);

pub(super) struct Deadline {
    at: Instant,
    _cancel: DropGuard,
}

impl LiveRuntimeState {
    pub(super) fn person_spoke(&mut self) {
        if let Some(timer) = &mut self.idle {
            timer.at = Instant::now() + IDLE;
        }
    }
}

impl LiveTalkerController {
    pub(in crate::plugins::voice) fn cloud_person_spoke(&self, session: &str) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.active
            && state.session_id.as_deref() == Some(session)
            && !self.muted.load(Ordering::Acquire)
        {
            state.person_spoke();
        }
    }
}

impl Deadline {
    pub(super) fn start(owner: &Arc<LiveTalkerController>, session: String) -> Self {
        let cancel = CancellationToken::new();
        let timer = Self {
            at: Instant::now() + IDLE,
            _cancel: cancel.clone().drop_guard(),
        };
        let mut wake = timer.at;
        let weak = Arc::downgrade(owner);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = sleep_until(wake) => {}
                }
                let Some(owner) = weak.upgrade() else { return };
                let _lifecycle = owner.lifecycle.lock().await;
                let (tts, sink) = {
                    let state = owner
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if !state.active || state.session_id.as_deref() != Some(&session) {
                        return;
                    }
                    let Some(tts) = state.tts.clone() else { return };
                    (tts, state.output_sink.clone())
                };
                // Query playback outside the state lock. Never let stuck audio keep capture open.
                let speaking = sink.is_some_and(|sink| sink.is_playing()) || tts.is_speaking();
                {
                    let mut state = owner
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let Some(timer) = &state.idle else { return };
                    if !state.active || state.session_id.as_deref() != Some(&session) {
                        return;
                    }
                    let now = Instant::now();
                    if now < timer.at {
                        wake = timer.at;
                        continue;
                    }
                    if speaking && now < timer.at + PLAYBACK_GRACE {
                        wake = (now + Duration::from_secs(1)).min(timer.at + PLAYBACK_GRACE);
                        continue;
                    }
                    // Close admission atomically with the deadline check.
                    state.active = false;
                }
                owner.stop_unlocked(&tts, Some(&session), true).await;
                return;
            }
        });
        timer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::voice::LiveTalkerTranscriptRequest;
    use orbyn_voice::live::{
        FakeLiveTalkerBackend, FakeLiveTalkerHandle, LiveTalkerConfig, LiveTalkerEvent,
        LiveTalkerProvider,
    };
    use orbyn_voice::playback::NoopAudioOutputSink;
    use orbyn_voice::tts::{FakeTtsEngine, TtsEngine};

    async fn start(
        owner: &Arc<LiveTalkerController>,
        provider: LiveTalkerProvider,
    ) -> (FakeLiveTalkerHandle, Arc<FakeTtsEngine>) {
        let (backend, handle) = FakeLiveTalkerBackend::new(provider);
        let tts = Arc::new(FakeTtsEngine::new());
        owner
            .start_with_io(
                Box::new(backend),
                LiveTalkerConfig::default(),
                false,
                None,
                None,
                None,
                tokio::sync::broadcast::channel(8).0,
                tts.clone(),
                false,
                None,
                Arc::new(NoopAudioOutputSink),
            )
            .await
            .unwrap();
        tokio::task::yield_now().await;
        (handle, tts)
    }

    async fn step(seconds: u64) {
        tokio::time::advance(Duration::from_secs(seconds)).await;
        tokio::task::yield_now().await;
    }

    #[tokio::test(start_paused = true)]
    async fn muted_cloud_call_expires_once_despite_transcripts_and_status_reads() {
        let owner = Arc::new(LiveTalkerController::new());
        let (handle, _) = start(&owner, LiveTalkerProvider::GeminiLive).await;
        let mut events = owner.subscribe();
        step(299).await;
        assert!(owner.set_muted_if_active(true));
        handle.emit(LiveTalkerEvent::UserTranscript {
            text: "background".into(),
            is_final: true,
        });
        tokio::task::yield_now().await;
        assert!(owner.is_muted());
        step(1).await;
        assert!(!owner.is_active());
        assert!(handle.is_closed());
        assert_eq!(
            std::iter::from_fn(|| events.try_recv().ok())
                .filter(|e| *e == LiveTalkerEvent::Closed)
                .count(),
            1
        );
    }

    #[tokio::test(start_paused = true)]
    async fn fresh_final_renews_but_replay_and_partial_do_not() {
        let owner = Arc::new(LiveTalkerController::new());
        let (handle, _) = start(&owner, LiveTalkerProvider::LocalHybrid).await;
        let call = owner.active_session_snapshot().unwrap();
        let mut req = LiveTalkerTranscriptRequest {
            text: "hello".into(),
            is_final: true,
            session_id: Some(call.session_id.clone()),
            request_id: Some("first".into()),
        };
        step(200).await;
        assert!(owner.claim_transcript(&call, &req).unwrap());
        step(200).await;
        assert!(!owner.claim_transcript(&call, &req).unwrap());
        req.is_final = false;
        req.request_id = None;
        assert!(owner.claim_transcript(&call, &req).unwrap());
        step(100).await;
        assert!(handle.is_closed());
    }

    #[tokio::test(start_paused = true)]
    async fn replacement_survives_old_deadline_and_cloud_final_renews() {
        let owner = Arc::new(LiveTalkerController::new());
        let (old, _) = start(&owner, LiveTalkerProvider::LocalHybrid).await;
        step(290).await;
        let (new, _) = start(&owner, LiveTalkerProvider::OpenAiRealtime).await;
        step(20).await;
        assert!(old.is_closed() && owner.is_active());
        new.emit(LiveTalkerEvent::UserTranscript {
            text: "new question".into(),
            is_final: true,
        });
        tokio::task::yield_now().await;
        step(281).await;
        assert!(owner.is_active());
        step(19).await;
        assert!(new.is_closed());
    }

    #[tokio::test(start_paused = true)]
    async fn scoped_stop_notifies_once_even_when_the_driver_is_gone() {
        let owner = Arc::new(LiveTalkerController::new());
        let _ = start(&owner, LiveTalkerProvider::LocalHybrid).await;
        let stale = owner.active_session_snapshot().unwrap().session_id;
        let mut events = owner.subscribe();
        let (handle, tts) = start(&owner, LiveTalkerProvider::LocalHybrid).await;
        let tts: Arc<dyn TtsEngine> = tts;
        let current = owner.active_session_snapshot().unwrap().session_id;
        assert!(!owner.stop_matching(&tts, Some(&stale)).await.stopped);
        assert!(owner.is_active() && !handle.is_closed());
        owner
            .state
            .lock()
            .unwrap()
            .driver_task
            .take()
            .unwrap()
            .abort();
        assert!(owner.stop_matching(&tts, Some(&current)).await.stopped);
        assert!(handle.is_closed());
        assert!(!owner.stop_matching(&tts, Some(&current)).await.stopped);
        step(301).await;
        let closed = std::iter::from_fn(|| events.try_recv().ok())
            .filter(|e| *e == LiveTalkerEvent::Closed)
            .count();
        assert_eq!(closed, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn stuck_playback_gets_only_bounded_grace() {
        let owner = Arc::new(LiveTalkerController::new());
        let (handle, tts) = start(&owner, LiveTalkerProvider::LocalHybrid).await;
        step(299).await;
        tts.speak("reply", None).unwrap();
        step(1).await;
        assert!(owner.is_active());
        step(15).await;
        assert!(handle.is_closed() && !tts.is_speaking());
    }
}
