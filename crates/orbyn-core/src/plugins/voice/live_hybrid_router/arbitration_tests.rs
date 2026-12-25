use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use orbyn_contracts::{LiveTalkerProvider, RunState, VoiceConfig};
use orbyn_voice::live::{LiveTalkerEvent, LocalHybridBackend, VoiceTurnNoticeKind};
use orbyn_voice::tts::FakeTtsEngine;

use crate::app::Core;
use crate::plugins::voice::live_tests::live_test_core;
use crate::plugins::voice::turn_arbitration::tests::{
    ArbitrationDriver, RunStep, wait_for, within,
};
use crate::plugins::voice::{LiveTalkerStartRequest, LiveTalkerTranscriptRequest};

async fn setup_live(
    steps: Vec<RunStep>,
) -> (
    crate::testing::TempDir,
    Arc<Core>,
    Arc<FakeTtsEngine>,
    String,
    tokio::sync::broadcast::Receiver<LiveTalkerEvent>,
) {
    let drv = ArbitrationDriver {
        prompts: Arc::new(Mutex::new(Vec::new())),
        steps: Arc::new(Mutex::new(VecDeque::from(steps))),
    };
    let (dir, core, tts, tid) = live_test_core(Arc::new(drv)).await;
    let rx = core.subscribe_live_talker();
    let cfg = VoiceConfig {
        enabled: true,
        tts_replies: true,
        live_provider: LiveTalkerProvider::LocalHybrid,
        ..Default::default()
    };
    core.set_voice_config(cfg).unwrap();
    let req = LiveTalkerStartRequest {
        provider: Some(LiveTalkerProvider::LocalHybrid),
        thread_id: Some(tid.clone()),
        external_audio: true,
        ..Default::default()
    };
    let backend = Box::new(LocalHybridBackend::new(tts.clone()));
    core.start_live_talker_with_backend(req, backend)
        .await
        .unwrap();
    (dir, core, tts, tid, rx)
}

async fn say(core: &Core, text: &str) {
    let req = LiveTalkerTranscriptRequest {
        text: text.into(),
        is_final: true,
    };
    core.ingest_live_transcript(req).await.unwrap();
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

async fn wait_notice_msg(
    rx: &mut tokio::sync::broadcast::Receiver<LiveTalkerEvent>,
    wanted: VoiceTurnNoticeKind,
) -> String {
    within("turn notice", async {
        loop {
            match rx.recv().await {
                Ok(LiveTalkerEvent::TurnNotice { kind, message }) if kind == wanted => {
                    return message;
                }
                Ok(LiveTalkerEvent::Error { message }) => {
                    panic!("unexpected error while awaiting {wanted:?}: {message}");
                }
                _ => {}
            }
        }
    })
    .await
}

async fn wait_running(core: &Core, tid: &str) {
    wait_for("run running", || {
        core.store
            .thread(tid)
            .ok()
            .and_then(|t| t.active_run)
            .is_some_and(|r| r.state == RunState::Running)
    })
    .await;
}

async fn wait_idle(core: &Core) {
    wait_for("idle", || core.runs.active_count() == 0).await;
}

async fn wait_spoken(tts: &FakeTtsEngine, needle: &str) {
    wait_for("tts spoken", || {
        tts.spoken_texts().iter().any(|s| s.contains(needle))
    })
    .await;
}

fn assert_no_errors(rx: &mut tokio::sync::broadcast::Receiver<LiveTalkerEvent>, core: &Core) {
    assert!(core.live_talker_status().unwrap().error.is_none());
    while let Ok(ev) = rx.try_recv() {
        assert!(!matches!(ev, LiveTalkerEvent::Error { .. }), "err: {ev:?}");
    }
}

#[tokio::test]
async fn local_hybrid_arbitrates_coalesced_steered_queued_and_paired_turns_without_errors() {
    let (s_start, start_entered, start_release) = RunStep::starting("", false);
    let (s_q, q_gate) = RunStep::gated("First run done.");
    let (s_cancel, cancel_gate) = RunStep::gated("Long run.");
    let (_dir, core, tts, tid, mut rx) = setup_live(vec![
        s_start,
        RunStep::tail("Merged checks are green."),
        RunStep {
            steerable: true,
            head: "Initial look. ",
            reply_on_steer: true,
            ..Default::default()
        },
        s_q,
        RunStep::tail("Queued follow-up reply."),
        RunStep::tail("Status pass one."),
        RunStep::tail("Status pass two."),
        s_cancel,
    ])
    .await;

    // 1. Coalesce while Run 1 is Starting (within 6s, 0 output).
    say(&core, "Check build").await;
    within("run1 starting", start_entered.notified()).await;
    let run1_id = core.store.thread(&tid).unwrap().active_run.unwrap().id;
    say(&core, "and run tests").await;
    wait_for("stop req", || {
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
    wait_spoken(&tts, "Merged checks are green.").await;
    tts.finish_speaking();
    wait_idle(&core).await;

    // 2. Steer a Running steerable turn and stream its post-steer deltas.
    say(&core, "Inspect PR").await;
    wait_running(&core, &tid).await;
    wait_spoken(&tts, "Initial look.").await;
    tts.finish_speaking();
    say(&core, "include clippy").await;
    let (notices, final_text) = recv_final_no_errors(&mut rx).await;
    assert!(notices.contains(&VoiceTurnNoticeKind::Steered));
    assert_eq!(final_text, "Steered reply for include clippy.");
    assert!(core.live_talker_status().unwrap().error.is_none());
    tts.finish_speaking();
    wait_idle(&core).await;

    // 3. Queue on non-steerable Running turn -> Queued notice and streams Run 2 once Run 1 ends.
    say(&core, "Run slow check").await;
    wait_running(&core, &tid).await;
    say(&core, "Then summarize").await;
    wait_notice_msg(&mut rx, VoiceTurnNoticeKind::Queued).await;
    assert!(core.live_talker_status().unwrap().error.is_none());
    q_gate.notify_one();
    assert_eq!(
        recv_final_no_errors(&mut rx).await.1,
        "Queued follow-up reply."
    );
    assert!(core.live_talker_status().unwrap().error.is_none());
    tts.finish_speaking();
    wait_idle(&core).await;

    // 4. Paired sequential identical valid utterances: both admitted and spoken.
    for expected in ["Status pass one.", "Status pass two."] {
        say(&core, "Check status").await;
        assert_eq!(recv_final_no_errors(&mut rx).await.1, expected);
        tts.finish_speaking();
        wait_idle(&core).await;
    }

    // 5. Waiting on a queued turn cancels cleanly on interrupt without emitting any error.
    say(&core, "Background job").await;
    wait_running(&core, &tid).await;
    say(&core, "Queued then cancelled").await;
    wait_notice_msg(&mut rx, VoiceTurnNoticeKind::Queued).await;
    core.interrupt_live_talker().await.unwrap();
    cancel_gate.notify_one();
    wait_idle(&core).await;
    assert_no_errors(&mut rx, &core);
    let _ = core.stop_live_talker().await;
}

#[tokio::test]
async fn local_hybrid_queued_exit_on_held_or_deleted_exact_match_and_steer_no_replay() {
    let (s_held, g_held) = RunStep::gated("Held base.");
    let (s_del, g_del) = RunStep::gated("Del base.");
    let (s_multi, g_multi) = RunStep::gated("Multi base.");
    let steers = Arc::new(Mutex::new(Vec::new()));
    let (_dir, core, tts, tid, mut rx) = setup_live(vec![
        s_held,
        s_del,
        s_multi,
        RunStep::tail("Earlier queue reply."),
        RunStep::tail("Exact voice reply."),
        RunStep {
            steerable: true,
            steers_out: Some(Arc::clone(&steers)),
            head: "Pre-steer update. ",
            ..Default::default()
        },
    ])
    .await;

    // 1. Active run cancelled -> queued voice turn becomes `held = true` -> emits held notice and
    //    drops `routing_guard` without hanging or emitting Error.
    say(&core, "Base task one").await;
    wait_running(&core, &tid).await;
    let run_held = core.store.thread(&tid).unwrap().active_run.unwrap().id;
    say(&core, "Follow up held").await;
    wait_notice_msg(&mut rx, VoiceTurnNoticeKind::Queued).await;
    assert!(core.voice.is_live_routed_run(&tid, "probe-held"));
    core.runs.cancel(&run_held).unwrap();
    g_held.notify_one();
    let held_msg = wait_notice_msg(&mut rx, VoiceTurnNoticeKind::Queued).await;
    assert!(held_msg.contains("held in queue"), "notice: {held_msg}");
    wait_for("held drops guard", || {
        !core.voice.is_live_routed_run(&tid, "probe-held")
    })
    .await;
    wait_idle(&core).await;
    for row in core.store.list_queue(&tid).unwrap() {
        core.remove_queued(&row.id, None).unwrap();
    }
    assert_no_errors(&mut rx, &core);

    // 2. Deleted queued row (`remove_queued` emits no thread event) -> exits via recheck.
    say(&core, "Base task two").await;
    wait_running(&core, &tid).await;
    say(&core, "Follow up deleted").await;
    wait_notice_msg(&mut rx, VoiceTurnNoticeKind::Queued).await;
    assert!(core.voice.is_live_routed_run(&tid, "probe-del"));
    let del_id = core.store.list_queue(&tid).unwrap()[0].id.clone();
    core.remove_queued(&del_id, None).unwrap();
    wait_for("del drops guard", || {
        !core.voice.is_live_routed_run(&tid, "probe-del")
    })
    .await;
    g_del.notify_one();
    wait_idle(&core).await;
    assert_no_errors(&mut rx, &core);

    // 3. Earlier non-voice Q1 ahead of voice turn Q2 -> streams Q2's exact run reply.
    say(&core, "Base task three").await;
    wait_running(&core, &tid).await;
    core.runs.enqueue(&tid, "Earlier text queue", &[]).unwrap();
    say(&core, "My voice follow-up").await;
    wait_notice_msg(&mut rx, VoiceTurnNoticeKind::Queued).await;
    g_multi.notify_one();
    assert_eq!(recv_final_no_errors(&mut rx).await.1, "Exact voice reply.");
    tts.finish_speaking();
    wait_idle(&core).await;

    // 4. Steered run finishing with zero post-steer deltas MUST NOT replay pre-steer reply.
    say(&core, "Check metrics").await;
    wait_running(&core, &tid).await;
    wait_spoken(&tts, "Pre-steer update.").await;
    tts.finish_speaking();
    let spoken_before = tts.spoken_texts().len();
    while rx.try_recv().is_ok() {}
    say(&core, "no need to repeat").await;
    wait_notice_msg(&mut rx, VoiceTurnNoticeKind::Steered).await;
    wait_for("steer rx", || !steers.lock().unwrap().is_empty()).await;
    wait_idle(&core).await;
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    assert_eq!(tts.spoken_texts().len(), spoken_before);
    assert!(core.live_talker_status().unwrap().error.is_none());
    while let Ok(ev) = rx.try_recv() {
        assert!(!matches!(ev, LiveTalkerEvent::Error { .. }), "err: {ev:?}");
        if let LiveTalkerEvent::AssistantText { text, .. } = ev {
            assert!(!text.contains("Pre-steer update."), "replayed: {text}");
        }
    }
    let _ = core.stop_live_talker().await;
}
