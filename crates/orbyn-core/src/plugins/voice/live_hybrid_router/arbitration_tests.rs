use std::sync::{Arc, Mutex};

use orbyn_contracts::{LiveTalkerProvider, RunState, VoiceConfig};
use orbyn_voice::live::{LiveTalkerEvent, LocalHybridBackend, VoiceTurnNoticeKind};
use orbyn_voice::tts::FakeTtsEngine;
use tokio::sync::broadcast::Receiver;

use crate::app::Core;
use crate::plugins::voice::live_tests::live_test_core;
use crate::plugins::voice::turn_arbitration::tests::{
    ArbitrationDriver, RunStep, wait_for, wait_idle, wait_stop_req, within,
};
use crate::plugins::voice::{LiveTalkerStartRequest, LiveTalkerTranscriptRequest};

async fn start_live(core: &Arc<Core>, tts: &Arc<FakeTtsEngine>, tid: &str) {
    let cfg = VoiceConfig {
        enabled: true,
        tts_replies: true,
        live_provider: LiveTalkerProvider::LocalHybrid,
        ..Default::default()
    };
    core.set_voice_config(cfg).unwrap();
    let req = LiveTalkerStartRequest {
        provider: Some(LiveTalkerProvider::LocalHybrid),
        thread_id: Some(tid.to_owned()),
        external_audio: true,
        ..Default::default()
    };
    let b = Box::new(LocalHybridBackend::new(tts.clone()));
    core.start_live_talker_with_backend(req, b).await.unwrap();
}

async fn say(core: &Core, text: &str) {
    let req = LiveTalkerTranscriptRequest {
        text: text.into(),
        is_final: true,
        ..Default::default()
    };
    core.ingest_live_transcript(req).await.unwrap();
}

async fn recv_final(
    rx: &mut Receiver<LiveTalkerEvent>,
    turns: u64,
) -> (Vec<VoiceTurnNoticeKind>, String) {
    // Windows can spend most of a five-second turn budget in workspace preparation.
    // A merged or queued reply also waits for the turns ahead of it to finish.
    let seconds = if cfg!(windows) { 5 * turns } else { 5 };
    tokio::time::timeout(std::time::Duration::from_secs(seconds), async {
        let mut notices = Vec::new();
        loop {
            match rx.recv().await {
                Ok(LiveTalkerEvent::TurnNotice { kind, .. }) => notices.push(kind),
                Ok(LiveTalkerEvent::AssistantText {
                    text,
                    is_final: true,
                }) => return (notices, text),
                Ok(LiveTalkerEvent::Error { message }) => panic!("unexpected Error: {message}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no final assistant text across {turns} turn(s) in {seconds}s"))
}

async fn wait_notice(rx: &mut Receiver<LiveTalkerEvent>, wanted: VoiceTurnNoticeKind) -> String {
    within("turn notice", async {
        loop {
            match rx.recv().await {
                Ok(LiveTalkerEvent::TurnNotice { kind, message }) if kind == wanted => {
                    return message;
                }
                Ok(LiveTalkerEvent::Error { message }) => panic!("error: {message}"),
                _ => {}
            }
        }
    })
    .await
}

async fn wait_running(core: &Core, tid: &str) {
    wait_for("running", || {
        let active = core.store.thread(tid).ok().and_then(|t| t.active_run);
        active.is_some_and(|r| r.state == RunState::Running)
    })
    .await;
}

async fn wait_spoken(tts: &FakeTtsEngine, needle: &str) {
    wait_for("tts", || {
        tts.spoken_texts().iter().any(|s| s.contains(needle))
    })
    .await;
}

async fn queue_on(
    core: &Core,
    tid: &str,
    rx: &mut Receiver<LiveTalkerEvent>,
    a: &str,
    b: &str,
) -> String {
    say(core, a).await;
    wait_running(core, tid).await;
    let id = core.store.thread(tid).unwrap().active_run.unwrap().id;
    say(core, b).await;
    wait_notice(rx, VoiceTurnNoticeKind::Queued).await;
    id
}

fn assert_ok(rx: &mut Receiver<LiveTalkerEvent>, core: &Core) {
    assert!(core.live_talker_status().unwrap().error.is_none());
    while let Ok(ev) = rx.try_recv() {
        assert!(!matches!(ev, LiveTalkerEvent::Error { .. }), "err: {ev:?}");
    }
}

#[tokio::test]
async fn local_hybrid_arbitrates_coalesce_steer_queue_and_edge_cases_without_errors() {
    let (s_start, start_entered, start_release) = RunStep::starting("", false);
    let (s_q, q_gate) = RunStep::gated("First run done.");
    let (s_cancel, cancel_gate) = RunStep::gated("Long run.");
    let (s_held, g_held) = RunStep::gated("Held base.");
    let (s_del, g_del) = RunStep::gated("Del base.");
    let (s_multi, g_multi) = RunStep::gated("Multi base.");
    let steers = Arc::new(Mutex::new(Vec::new()));
    let (drv, _, _) = ArbitrationDriver::new(vec![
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
        RunStep::tail("After interrupt."),
        s_held,
        s_del,
        s_multi,
        RunStep::tail("Earlier queue reply."),
        RunStep::tail("Exact voice reply."),
        RunStep {
            steerable: true,
            steers_out: Some(steers.clone()),
            head: "Pre-steer update. ",
            ..Default::default()
        },
    ]);
    let (_dir, core, tts, tid) = live_test_core(drv).await;
    let mut rx = core.subscribe_live_talker();
    start_live(&core, &tts, &tid).await;

    // 1. Coalesce while Run 1 is Starting (within 6s, 0 output).
    say(&core, "Check build").await;
    within("run1 starting", start_entered.notified()).await;
    let run1_id = core.store.thread(&tid).unwrap().active_run.unwrap().id;
    say(&core, "and run tests").await;
    wait_stop_req(&core, &run1_id).await;
    start_release.notify_one();
    let (notices, text) = recv_final(&mut rx, 2).await;
    assert!(
        notices.contains(&VoiceTurnNoticeKind::Thinking)
            && notices.contains(&VoiceTurnNoticeKind::Merged)
    );
    assert_eq!(text, "Merged checks are green.");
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
    let (notices, text) = recv_final(&mut rx, 1).await;
    assert!(notices.contains(&VoiceTurnNoticeKind::Steered));
    assert_eq!(text, "Steered reply for include clippy.");
    assert!(core.live_talker_status().unwrap().error.is_none());
    tts.finish_speaking();
    wait_idle(&core).await;

    // 3. Queue on non-steerable Running turn -> Queued notice and streams Run 2 once Run 1 ends.
    queue_on(&core, &tid, &mut rx, "Run slow check", "Then summarize").await;
    assert!(core.live_talker_status().unwrap().error.is_none());
    q_gate.notify_one();
    assert_eq!(recv_final(&mut rx, 2).await.1, "Queued follow-up reply.");
    assert!(core.live_talker_status().unwrap().error.is_none());
    tts.finish_speaking();
    wait_idle(&core).await;

    // 4. Paired sequential identical valid utterances: both admitted and spoken.
    for expected in ["Status pass one.", "Status pass two."] {
        say(&core, "Check status").await;
        assert_eq!(recv_final(&mut rx, 1).await.1, expected);
        tts.finish_speaking();
        wait_idle(&core).await;
    }

    // 5. Waiting on a queued turn cancels cleanly on interrupt without emitting any error.
    queue_on(
        &core,
        &tid,
        &mut rx,
        "Background job",
        "Queued then cancelled",
    )
    .await;
    core.interrupt_live_talker().await.unwrap();
    cancel_gate.notify_one();
    wait_idle(&core).await;
    assert_ok(&mut rx, &core);

    // 6. Active run cancelled -> queued voice turn becomes `held = true` -> emits held notice and
    //    drops `routing_guard` without hanging or emitting Error.
    let run_held = queue_on(&core, &tid, &mut rx, "Base task one", "Follow up held").await;
    assert!(core.voice.is_live_routed_run(&tid, "probe-held"));
    core.runs.cancel(&run_held).unwrap();
    g_held.notify_one();
    let held_msg = wait_notice(&mut rx, VoiceTurnNoticeKind::Queued).await;
    assert!(held_msg.contains("held in queue"), "notice: {held_msg}");
    wait_for("held drops guard", || {
        !core.voice.is_live_routed_run(&tid, "probe-held")
    })
    .await;
    wait_idle(&core).await;
    for row in core.store.list_queue(&tid).unwrap() {
        core.remove_queued(&row.id, None).unwrap();
    }
    assert_ok(&mut rx, &core);

    // 7. Deleted queued row (`remove_queued` emits no thread event) -> exits via recheck.
    queue_on(&core, &tid, &mut rx, "Base task two", "Follow up deleted").await;
    assert!(core.voice.is_live_routed_run(&tid, "probe-del"));
    let del_id = core.store.list_queue(&tid).unwrap()[0].id.clone();
    core.remove_queued(&del_id, None).unwrap();
    wait_for("del drops guard", || {
        !core.voice.is_live_routed_run(&tid, "probe-del")
    })
    .await;
    g_del.notify_one();
    wait_idle(&core).await;
    assert_ok(&mut rx, &core);

    // 8. Earlier non-voice Q1 ahead of voice turn Q2 -> streams Q2's exact run reply.
    say(&core, "Base task three").await;
    wait_running(&core, &tid).await;
    core.runs.enqueue(&tid, "Earlier text queue", &[]).unwrap();
    say(&core, "My voice follow-up").await;
    wait_notice(&mut rx, VoiceTurnNoticeKind::Queued).await;
    g_multi.notify_one();
    assert_eq!(recv_final(&mut rx, 3).await.1, "Exact voice reply.");
    tts.finish_speaking();
    wait_idle(&core).await;

    // 9. Steered run finishing with zero post-steer deltas MUST NOT replay pre-steer reply.
    say(&core, "Check metrics").await;
    wait_running(&core, &tid).await;
    wait_spoken(&tts, "Pre-steer update.").await;
    tts.finish_speaking();
    let spoken_before = tts.spoken_texts().len();
    while rx.try_recv().is_ok() {}
    say(&core, "no need to repeat").await;
    wait_notice(&mut rx, VoiceTurnNoticeKind::Steered).await;
    wait_for("steer rx", || !steers.lock().unwrap().is_empty()).await;
    wait_idle(&core).await;
    wait_for("steered router task finished", || {
        !core.voice.inner.live.hybrid_cancel.is_turn_task_running()
    })
    .await;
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
