use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{AgUiEvent, EngineCapabilities, EngineTier, LiveTalkerProvider, VoiceConfig};
use orbyn_voice::live::{LiveTalkerEvent, LocalHybridBackend};
use orbyn_voice::tts::{FakeTtsEngine, TtsEngine};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use super::{LocalHybridCancel, SentenceChunker};
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, RunHandle, RunSpec,
};
use crate::app::Core;
use crate::plugins::voice::live_tests::live_test_core;
use crate::plugins::voice::{LiveTalkerStartRequest, LiveTalkerTranscriptRequest};

type ScriptRun = (
    &'static str,
    Option<Arc<Notify>>,
    Result<(&'static str, &'static str), &'static str>,
);

struct ScriptedDriver(
    Arc<Mutex<Vec<String>>>,
    Arc<Mutex<Vec<ScriptRun>>>,
    Arc<Notify>,
);

async fn send_delta(ev: &mpsc::Sender<EngineEvent>, msg_id: &str, opened: &mut bool, text: &str) {
    if text.is_empty() {
        return;
    }
    if !*opened {
        *opened = true;
        let _ = ev
            .send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
                message_id: msg_id.into(),
                role: "assistant".into(),
            }))
            .await;
    }
    let _ = ev
        .send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
            message_id: msg_id.into(),
            delta: text.into(),
        }))
        .await;
}

#[async_trait]
impl EngineDriver for ScriptedDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "live-test".into(),
            name: "LiveTest".into(),
            tier: EngineTier::Terminal,
            capabilities: EngineCapabilities {
                streaming: true,
                managed: true,
                ..Default::default()
            },
        }
    }
    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: Some("/bin/echo".into()),
            ..Default::default()
        }
    }
    async fn start_run(
        &self,
        spec: RunSpec,
        ev: mpsc::Sender<EngineEvent>,
    ) -> crate::error::Result<RunHandle> {
        self.0.lock().unwrap().push(spec.prompt);
        self.2.notify_waiters();
        let (head, gate, tail) = {
            let mut q = self.1.lock().unwrap();
            if q.is_empty() {
                ("", None, Ok(("m", "")))
            } else {
                q.remove(0)
            }
        };
        let cancel = CancellationToken::new();
        let cc = cancel.clone();
        let task = tokio::spawn(async move {
            let mut opened = false;
            send_delta(&ev, "m", &mut opened, head).await;
            let stopped = match gate {
                Some(g) => tokio::select! {
                    () = cc.cancelled() => true,
                    () = g.notified() => false,
                },
                None => cc.is_cancelled(),
            };
            let out = match (stopped, tail) {
                (true, _) => EngineOutcome::Cancelled,
                (false, Ok((msg_id, t))) => {
                    if msg_id != "m" && opened {
                        let _ = ev
                            .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                                message_id: "m".into(),
                            }))
                            .await;
                        let mut opened2 = false;
                        send_delta(&ev, msg_id, &mut opened2, t).await;
                        if opened2 {
                            let _ = ev
                                .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                                    message_id: msg_id.into(),
                                }))
                                .await;
                        }
                        opened = false;
                    } else {
                        send_delta(&ev, "m", &mut opened, t).await;
                    }
                    EngineOutcome::Completed
                }
                (false, Err(msg)) => EngineOutcome::Failed(msg.into()),
            };
            if opened {
                let _ = ev
                    .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                        message_id: "m".into(),
                    }))
                    .await;
            }
            let _ = ev.send(EngineEvent::Finished(out)).await;
        });
        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}

async fn within<T>(msg: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), f)
        .await
        .expect(msg)
}

async fn wait_for(msg: &str, pred: impl Fn() -> bool) {
    within(msg, async {
        while !pred() {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

async fn start_live(core: &Arc<Core>, tts: &Arc<FakeTtsEngine>, thread_id: Option<String>) {
    let req = LiveTalkerStartRequest {
        provider: Some(LiveTalkerProvider::LocalHybrid),
        thread_id,
        external_audio: true,
        ..Default::default()
    };
    core.start_live_talker_with_backend(req, Box::new(LocalHybridBackend::new(tts.clone())))
        .await
        .unwrap();
}

async fn say(core: &Core, text: &str) {
    core.ingest_live_transcript(LiveTalkerTranscriptRequest {
        text: text.into(),
        is_final: true,
        ..Default::default()
    })
    .await
    .unwrap();
}

#[test]
fn sentence_chunker_splits_natural_sentences_and_preserves_abbreviations() {
    let mut c = SentenceChunker::default();
    assert!(
        c.push_delta("Dr. Smith checked file.rs, e.g. v1.2, ")
            .is_empty()
    );
    let got =
        c.push_delta("and everything passed! Next step is deploy.\n1. First item. Second? Tail");
    assert_eq!(
        got,
        [
            "Dr. Smith checked file.rs, e.g. v1.2, and everything passed!",
            "Next step is deploy.",
            "1. First item.",
            "Second?"
        ]
    );
    assert_eq!((c.flush().as_deref(), c.flush()), (Some("Tail"), None));
    let mut cjk = SentenceChunker::default();
    assert_eq!(
        cjk.push_delta("ビルド成功。テスト完了！残り"),
        ["ビルド成功。", "テスト完了！"]
    );
    assert_eq!(cjk.flush().as_deref(), Some("残り"));
}

#[tokio::test]
async fn routing_thread_guard_clears_on_abort_and_cancel() {
    let cancel = Arc::new(LocalHybridCancel::new());
    let (gen_id, _) = cancel.swap_active(Some(CancellationToken::new()));
    let entered = Arc::new(Notify::new());
    let entered_tx = Arc::clone(&entered);
    let cancel_task = Arc::clone(&cancel);
    let task = tokio::spawn(async move {
        let _guard = cancel_task.begin_routing(gen_id, "thread-abort");
        entered_tx.notify_one();
        std::future::pending::<()>().await;
    });
    within("entered routing", entered.notified()).await;
    assert!(cancel.is_routed_run("thread-abort", "any-run"));

    // Abort mid-routing: RAII Drop guard must clear routing_thread immediately.
    task.abort();
    let _ = task.await;
    assert!(
        !cancel.is_routed_run("thread-abort", "future-run"),
        "routing_thread stayed stuck after task abort"
    );

    // Also verify swap_active / cancel_active_turn clears routing_thread immediately.
    let (gen2, _) = cancel.swap_active(Some(CancellationToken::new()));
    let _held = cancel.begin_routing(gen2, "thread-cancel");
    assert!(cancel.is_routed_run("thread-cancel", "any-run"));
    assert!(cancel.cancel_active_turn());
    assert!(!cancel.is_routed_run("thread-cancel", "future-run"));
}

#[tokio::test]
async fn local_hybrid_streams_captions_speaks_chunked_tts_and_cancels_on_barge_in_stop_and_errors()
{
    let (g1, g2, g3) = (
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
    );
    let (prompts, started) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Notify::new()));
    let runs: Vec<ScriptRun> = vec![
        // Multi-message assistant run: m1 ends without trailing space, m2 begins without leading space.
        (
            "All checks are green.",
            Some(Arc::clone(&g1)),
            Ok(("m2", "Deploying preview now! Ready for review")),
        ),
        (
            "First spoken sentence. Second queued sentence. ",
            Some(Arc::clone(&g2)),
            Ok(("m", "Stale third sentence.")),
        ),
        ("", Some(Arc::clone(&g3)), Ok(("m", ""))),
        ("", None, Err("Upstream model quota exceeded")),
    ];
    let driver = Arc::new(ScriptedDriver(
        Arc::clone(&prompts),
        Arc::new(Mutex::new(runs)),
        Arc::clone(&started),
    ));
    let (_dir, core, tts, tid) = live_test_core(driver).await;
    core.set_voice_config(VoiceConfig {
        enabled: true,
        tts_replies: true,
        live_provider: LiveTalkerProvider::LocalHybrid,
        voice_name: Some("helix".into()),
        tts_rate: Some(1.25),
        locale: Some("en-GB".into()),
        ..Default::default()
    })
    .unwrap();
    let mut rx = core.subscribe_live_talker();

    // 1. Streaming captions, space separator across assistant messages, and user-configured chunked TTS.
    start_live(&core, &tts, Some(tid.clone())).await;
    say(&core, "Summarize build status").await;
    wait_for("1st delta caption", || {
        core.runs.active_count() > 0 && !prompts.lock().unwrap().is_empty()
    })
    .await;
    g1.notify_one();
    let (partials, final_cap) = within("captions", async {
        let (mut p, mut f) = (0usize, None);
        while f.is_none() {
            if let Ok(LiveTalkerEvent::AssistantText { text, is_final }) = rx.recv().await {
                if is_final {
                    f = Some(text);
                } else {
                    p += 1;
                }
            }
        }
        (p, f)
    })
    .await;
    assert!(
        partials >= 2
            && final_cap.as_deref()
                == Some("All checks are green. Deploying preview now! Ready for review")
    );
    wait_for("1st sentence speaks", || !tts.spoken_texts().is_empty()).await;
    let u = tts.detailed_utterances()[0].clone();
    assert_eq!(u.text, "All checks are green.");
    assert_eq!(
        (u.voice_name.as_deref(), u.rate, u.locale.as_deref()),
        (Some("Daniel"), Some(1.25), Some("en-GB"))
    );
    for need in [2, 3] {
        tts.finish_speaking();
        wait_for("next sentence", || tts.spoken_texts().len() >= need).await;
    }
    tts.finish_speaking();
    assert_eq!(
        tts.spoken_texts(),
        [
            "All checks are green.",
            "Deploying preview now!",
            "Ready for review"
        ]
    );
    wait_for("run 1 idle", || core.runs.active_count() == 0).await;

    // 2. Interrupt / barge-in cancels queued TTS and suppresses stale deltas.
    say(&core, "Explain migration").await;
    wait_for("turn 2 1st", || tts.spoken_texts().len() >= 4).await;
    let stops = tts.stop_count();
    core.interrupt_live_talker().await.unwrap();
    assert!(tts.stop_count() > stops && !tts.is_speaking());
    g2.notify_one();
    wait_for("run 2 idle", || core.runs.active_count() == 0).await;
    assert_eq!(tts.spoken_texts().len(), 4);
    while let Ok(ev) = rx.try_recv() {
        if let LiveTalkerEvent::AssistantText { text, .. } = ev {
            assert!(
                !text.contains("Stale third sentence"),
                "stale delta: {text}"
            );
        }
    }

    // 3. Stop phrase cancels active run without starting a new Chief turn.
    let run = core.runs.admit(&tid, "long task", "user").unwrap();
    within("run 3", started.notified()).await;
    let before = prompts.lock().unwrap().len();
    say(&core, "stop").await;
    wait_for("stop cancels", || {
        !core
            .store
            .active_runs()
            .unwrap()
            .iter()
            .any(|r| r.id == run.id)
    })
    .await;
    assert_eq!(prompts.lock().unwrap().len(), before);

    // 4. Provider failure & unbound thread emit LiveTalkerEvent::Error AND record session error status.
    for (restart, utterance, needle) in [
        (false, "Run failing check", "Upstream model quota exceeded"),
        (true, "Hello Chief", "No active conversation thread"),
    ] {
        if restart {
            let _ = core.stop_live_talker().await;
            start_live(&core, &tts, None).await;
        }
        say(&core, utterance).await;
        let msg = within("err", async {
            loop {
                if let Ok(LiveTalkerEvent::Error { message }) = rx.recv().await {
                    return message;
                }
            }
        })
        .await;
        assert!(msg.contains(needle), "expected {needle} in {msg}");
        let status = core.live_talker_status().unwrap();
        assert!(
            status.error.as_deref().is_some_and(|e| e.contains(needle)),
            "expected status.error to contain {needle}, got {:?}",
            status.error
        );
    }
    let _ = core.stop_live_talker().await;
}
