//! A delayed HTTP stop from another tab must not act on a replacement capture.

use orbyn_contracts::VoiceConfig;
use orbyn_core::plugins::voice::{VoiceService, VoiceStartRequest, VoiceStopRequest};
use orbyn_util::testing::TempDir;
use orbyn_voice::{asr::FakeAsrBackend, audio::FakeAudioSource, vad::EnergyVad};
use serde_json::json;
use std::sync::Arc;

fn start(service: &VoiceService, words: &str) -> String {
    service
        .start_with_runtime(
            &VoiceConfig {
                enabled: true,
                ..VoiceConfig::default()
            },
            VoiceStartRequest {
                thread_id: Some("thread".into()),
                ..VoiceStartRequest::default()
            },
            Box::new(FakeAudioSource::speech_with_silence(160, 480, 640)),
            Box::new(FakeAsrBackend::with_transcript(words)),
            Box::new(EnergyVad::new(0.05, 320)),
            Some(Arc::new(|_, _, _| {
                Box::pin(async { Ok(Some("turn".into())) })
            })),
        )
        .unwrap()
        .session_id
}

fn request(id: &str, cancel: bool) -> VoiceStopRequest {
    serde_json::from_value(json!({"session_id": id, "cancel": cancel})).unwrap()
}

#[tokio::test]
async fn stale_stop_and_cancel_leave_the_replacement_running() {
    let dir = TempDir::new();
    let service = VoiceService::new(dir.path());
    let old = start(&service, "old");
    let current = start(&service, "new");
    // The current-thread runtime cannot process the driver's final until we yield.
    for cancel in [true, false] {
        let stale = service.stop_with_options_async(request(&old, cancel)).await;
        assert_eq!(
            serde_json::to_value(stale).unwrap(),
            json!({"stopped":false})
        );
        assert!(service.status(&VoiceConfig::default()).listening);
    }
    let stopped = service
        .stop_with_options_async(request(&current, true))
        .await;
    assert!(stopped.stopped);
    assert_eq!(stopped.session_id.as_ref(), Some(&current));
}

#[tokio::test]
async fn a_waiting_stop_cannot_collect_the_next_recordings_final() {
    let dir = TempDir::new();
    let service = VoiceService::new(dir.path());
    let old = start(&service, "old");
    let mut waiting = std::pin::pin!(service.stop_with_options_async(request(&old, false)));
    assert!(futures_util::poll!(&mut waiting).is_pending());
    let current = start(&service, "new");
    let stopped = service
        .stop_with_options_async(request(&current, false))
        .await;
    assert!(stopped.stopped);
    assert_eq!(stopped.session_id.as_ref(), Some(&current));
    assert_eq!(stopped.last_transcript.as_deref(), Some("new"));
    assert_eq!(stopped.routed_turn_id.as_deref(), Some("turn"));
    assert_eq!(
        serde_json::to_value(waiting.await).unwrap(),
        json!({"stopped":false})
    );
    let duplicate = service
        .stop_with_options_async(request(&current, false))
        .await;
    assert_eq!(
        serde_json::to_value(duplicate).unwrap(),
        json!({"stopped":false})
    );
    // Older clients can still issue an unscoped stop.
    assert_eq!(service.stop().last_transcript.as_deref(), Some("new"));
}
