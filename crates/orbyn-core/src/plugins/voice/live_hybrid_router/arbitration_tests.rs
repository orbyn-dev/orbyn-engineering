use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use orbyn_contracts::{LiveTalkerProvider, RunState, VoiceConfig};
use orbyn_voice::live::{LiveTalkerEvent, LocalHybridBackend, VoiceTurnNoticeKind};
use orbyn_voice::tts::FakeTtsEngine;
use tokio::sync::Notify;

use crate::app::Core;
use crate::plugins::voice::live_tests::live_test_core;
use crate::plugins::voice::turn_arbitration::tests::{
    ArbitrationDriver, RunStep, wait_for, within,
};
use crate::plugins::voice::{LiveTalkerStartRequest, LiveTalkerTranscriptRequest};

async fn start_live(core: &Arc<Core>, tts: &Arc<FakeTtsEngine>, thread_id: &str) {
    core.set_voice_config(VoiceConfig {
        enabled: true,
        tts_replies: true,
        live_provider: LiveTalkerProvider::LocalHybrid,
        ..Default::default()
    })
    .unwrap();
    core.start_live_talker_with_backend(
        LiveTalkerStartRequest {
            provider: Some(LiveTalkerProvider::LocalHybrid),
            thread_id: Some(thread_id.to_owned()),
            external_audio: true,
            ..Default::default()
        },
        Box::new(LocalHybridBackend::new(tts.clone())),
    )
    .await
    .unwrap();
}

async fn say(core: &Core, text: &str) {
    core.ingest_live_transcript(LiveTalkerTranscriptRequest {
        text: text.into(),
        is_final: true,
    })
    .await
    .unwrap();
}

async fn recv_final_no_errors(
    rx: &mut tokio::sync::broadcast::Receiver<LiveTalkerEvent>,
) -> (Vec<VoiceTurnNoticeKind>, String) {
    within("final assistant text", async {
        let mut notices = Vec::new();
        loop {
            match rx.recv().await {
                Ok(LiveTalkerEvent::TurnNotice { kind, .. }) => notices.push(kind),
                Ok(LiveTalkerEvent::AssistantText {
                    text,
                    is_final: true,
                }) => return (notices, text),
                Ok(LiveTalkerEvent::Error { message }) => {
                    panic!("unexpected fatal LiveTalkerEvent::Error: {message}");
                }
                _ => {}
            }
        }
    })
    .await
}

async fn wait_notice(
    rx: &mut tokio::sync::broadcast::Receiver<LiveTalkerEvent>,
    wanted: VoiceTurnNoticeKind,
) {
    within("turn notice", async {
        loop {
            match rx.recv().await {
                Ok(LiveTalkerEvent::TurnNotice { kind, .. }) if kind == wanted => return,
                Ok(LiveTalkerEvent::Error { message }) => {
                    panic!("unexpected error while awaiting {wanted:?}: {message}");
                }
                _ => {}
            }
        }
    })
    .await;
}

#[tokio::test]
async fn local_hybrid_arbitrates_coalesced_steered_queued_and_paired_turns_without_errors() {
    let (start_entered, start_release, q_gate, cancel_gate) = (
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
    );
    let steps = Arc::new(Mutex::new(VecDeque::from([
        RunStep {
            start_entered: Some(Arc::clone(&start_entered)),
            start_release: Some(Arc::clone(&start_release)),
            ..Default::default()
        },
        RunStep {
            tail: "Merged checks are green.",
            ..Default::default()
        },
        RunStep {
            steerable: true,
            head: "Initial look. ",
            reply_on_steer: true,
            ..Default::default()
        },
        RunStep {
            run_gate: Some(Arc::clone(&q_gate)),
            tail: "First run done.",
            ..Default::default()
        },
        RunStep {
            tail: "Queued follow-up reply.",
            ..Default::default()
        },
        RunStep {
            tail: "Status pass one.",
            ..Default::default()
        },
        RunStep {
            tail: "Status pass two.",
            ..Default::default()
        },
        RunStep {
            run_gate: Some(Arc::clone(&cancel_gate)),
            tail: "Long run.",
            ..Default::default()
        },
    ])));
    let (_dir, core, tts, tid) = live_test_core(Arc::new(ArbitrationDriver {
        prompts: Arc::new(Mutex::new(Vec::new())),
        steps,
    }))
    .await;
    let mut rx = core.subscribe_live_talker();
    start_live(&core, &tts, &tid).await;

    // 1. Coalesce while Run 1 is Starting (within 6s, 0 output).
    say(&core, "Check build").await;
    within("run1 starting", start_entered.notified()).await;
    let run1_id = core.store.thread(&tid).unwrap().active_run.unwrap().id;
    say(&core, "and run tests").await;
    wait_for("run1 stop requested", || {
        core.store
            .publication_stop_requested(&run1_id)
            .unwrap_or(false)
    })
    .await;
    start_release.notify_one();

    let (notices, final_text) = recv_final_no_errors(&mut rx).await;
    assert!(notices.contains(&VoiceTurnNoticeKind::Thinking));
    assert!(notices.contains(&VoiceTurnNoticeKind::Merged));
    assert_eq!(final_text, "Merged checks are green.");
    assert!(core.live_talker_status().unwrap().error.is_none());
    wait_for("tts speaks merged", || {
        tts.spoken_texts()
            .iter()
            .any(|s| s.contains("Merged checks are green."))
    })
    .await;
    tts.finish_speaking();
    wait_for("idle after coalesce", || core.runs.active_count() == 0).await;

    // 2. Steer a Running steerable turn and stream its post-steer deltas.
    say(&core, "Inspect PR").await;
    wait_for("steerable run running", || {
        core.store
            .thread(&tid)
            .ok()
            .and_then(|t| t.active_run)
            .is_some_and(|r| r.state == RunState::Running)
            && tts
                .spoken_texts()
                .iter()
                .any(|s| s.contains("Initial look."))
    })
    .await;
    tts.finish_speaking();
    say(&core, "include clippy").await;
    let (notices, final_text) = recv_final_no_errors(&mut rx).await;
    assert!(notices.contains(&VoiceTurnNoticeKind::Steered));
    assert_eq!(final_text, "Steered reply for include clippy.");
    assert!(core.live_talker_status().unwrap().error.is_none());
    tts.finish_speaking();
    wait_for("idle after steer", || core.runs.active_count() == 0).await;

    // 3. Queue on non-steerable Running turn -> emits Queued notice and streams Run 2 once Run 1 ends.
    say(&core, "Run slow check").await;
    wait_for("non-steerable running", || {
        core.store
            .thread(&tid)
            .ok()
            .and_then(|t| t.active_run)
            .is_some_and(|r| r.state == RunState::Running)
    })
    .await;
    say(&core, "Then summarize").await;
    wait_notice(&mut rx, VoiceTurnNoticeKind::Queued).await;
    assert!(core.live_talker_status().unwrap().error.is_none());
    q_gate.notify_one();
    let (_notices, final_text) = recv_final_no_errors(&mut rx).await;
    assert_eq!(final_text, "Queued follow-up reply.");
    assert!(core.live_talker_status().unwrap().error.is_none());
    tts.finish_speaking();
    wait_for("idle after queued", || core.runs.active_count() == 0).await;

    // 4. Paired sequential identical valid utterances: both admitted and spoken.
    for expected in ["Status pass one.", "Status pass two."] {
        say(&core, "Check status").await;
        let (_n, text) = recv_final_no_errors(&mut rx).await;
        assert_eq!(text, expected);
        tts.finish_speaking();
        wait_for("identical idle", || core.runs.active_count() == 0).await;
    }

    // 5. Waiting on a queued turn cancels cleanly on interrupt without emitting any error.
    say(&core, "Background job").await;
    wait_for("bg job running", || {
        core.store
            .thread(&tid)
            .ok()
            .and_then(|t| t.active_run)
            .is_some_and(|r| r.state == RunState::Running)
    })
    .await;
    say(&core, "Queued then cancelled").await;
    wait_notice(&mut rx, VoiceTurnNoticeKind::Queued).await;
    core.interrupt_live_talker().await.unwrap();
    cancel_gate.notify_one();
    wait_for("idle after cancel", || core.runs.active_count() == 0).await;
    assert!(core.live_talker_status().unwrap().error.is_none());
    while let Ok(ev) = rx.try_recv() {
        assert!(
            !matches!(ev, LiveTalkerEvent::Error { .. }),
            "unexpected error event: {ev:?}"
        );
    }
    let _ = core.stop_live_talker().await;
}
