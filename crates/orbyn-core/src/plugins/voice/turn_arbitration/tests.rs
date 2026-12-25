use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use orbyn_contracts::{AgUiEvent, EngineCapabilities, EngineTier, RunState};
use orbyn_voice::live::{
    FakeLiveTalkerBackend, FakeLiveTalkerHandle, LiveTalkerEvent,
    LiveTalkerProvider as VoiceLiveProvider,
};
use orbyn_voice::{FinalTranscript, VoiceEngineKind as PipelineEngineKind};
use serde_json::json;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use super::{PriorVoiceTurn, VoiceTurnOutcome};
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, RunHandle, RunSpec,
    SteerMessage,
};
use crate::plugins::voice::LiveTalkerStartRequest;
use crate::plugins::voice::live_tests::live_test_core;

#[derive(Default)]
pub(in crate::plugins::voice) struct RunStep {
    pub(in crate::plugins::voice) start_entered: Option<Arc<Notify>>,
    pub(in crate::plugins::voice) start_release: Option<Arc<Notify>>,
    pub(in crate::plugins::voice) run_gate: Option<Arc<Notify>>,
    pub(in crate::plugins::voice) steerable: bool,
    pub(in crate::plugins::voice) steers_out: Option<Arc<Mutex<Vec<String>>>>,
    pub(in crate::plugins::voice) steer_received: Option<Arc<Notify>>,
    pub(in crate::plugins::voice) head: &'static str,
    pub(in crate::plugins::voice) tail: &'static str,
    pub(in crate::plugins::voice) reply_on_steer: bool,
}

pub(in crate::plugins::voice) struct ArbitrationDriver {
    pub(in crate::plugins::voice) prompts: Arc<Mutex<Vec<String>>>,
    pub(in crate::plugins::voice) steps: Arc<Mutex<VecDeque<RunStep>>>,
}

async fn emit_asst(ev: &mpsc::Sender<EngineEvent>, id: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    let _ = ev
        .send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
            message_id: id.into(),
            role: "assistant".into(),
        }))
        .await;
    let _ = ev
        .send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
            message_id: id.into(),
            delta: text.into(),
        }))
        .await;
    let _ = ev
        .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
            message_id: id.into(),
        }))
        .await;
}

#[async_trait]
impl EngineDriver for ArbitrationDriver {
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
        self.prompts.lock().unwrap().push(spec.prompt);
        let s = self.steps.lock().unwrap().pop_front().unwrap_or_default();
        if let Some(entered) = s.start_entered {
            entered.notify_waiters();
        }
        if let Some(release) = s.start_release {
            release.notified().await;
        }
        let cancel = CancellationToken::new();
        let cc = cancel.clone();
        let (input_tx, mut input_rx) = if s.steerable {
            let (tx, rx) = mpsc::unbounded_channel::<SteerMessage>();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let task = tokio::spawn(async move {
            let mut stopped = cc.is_cancelled();
            if !stopped {
                emit_asst(&ev, "m1", s.head).await;
            }
            let mut steer_reply = None;
            if !stopped && let Some(ref mut rx) = input_rx {
                loop {
                    tokio::select! {
                        biased;
                        () = cc.cancelled() => { stopped = true; break; }
                        msg = rx.recv() => {
                            if let Some(m) = msg {
                                if let Some(ref out) = s.steers_out {
                                    out.lock().unwrap().push(m.prompt.clone());
                                }
                                if let Some(ref n) = s.steer_received {
                                    n.notify_waiters();
                                }
                                if s.reply_on_steer {
                                    steer_reply = Some(format!("Steered reply for {}.", m.prompt));
                                }
                            }
                            if s.run_gate.is_none() { break; }
                        }
                        () = async {
                            if let Some(ref g) = s.run_gate { g.notified().await; }
                            else { std::future::pending::<()>().await; }
                        } => break,
                    }
                }
            } else if !stopped && let Some(g) = s.run_gate {
                stopped = tokio::select! {
                    biased;
                    () = cc.cancelled() => true,
                    () = g.notified() => false,
                };
            }
            if stopped {
                let _ = ev
                    .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                    .await;
                return;
            }
            if let Some(reply) = steer_reply {
                emit_asst(&ev, "m2", &reply).await;
            } else {
                emit_asst(&ev, "m2", s.tail).await;
            }
            let _ = ev
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        });
        Ok(RunHandle {
            cancel,
            task,
            input: input_tx,
            control: None,
        })
    }
}

pub(in crate::plugins::voice) async fn within<T>(msg: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), f)
        .await
        .expect(msg)
}

pub(in crate::plugins::voice) async fn wait_for(msg: &str, pred: impl Fn() -> bool) {
    within(msg, async {
        while !pred() {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

fn transcript(text: &str) -> FinalTranscript {
    FinalTranscript {
        session_id: "vs-arb".into(),
        text: text.into(),
        duration_ms: 200,
        engine: PipelineEngineKind::OsNative,
        locale: "en-US".into(),
    }
}

async fn wait_tool_results(handle: &FakeLiveTalkerHandle, expected: usize) {
    let mut rx = handle.subscribe_activity();
    within("tool results", async {
        while handle.tool_results().len() < expected {
            rx.changed().await.expect("activity open");
        }
    })
    .await;
}

#[tokio::test]
async fn route_voice_turn_coalesces_starting_turn_and_falls_back_to_queued_outside_merge_rules() {
    let (entered, release, gate_merged) = (
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
    );
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let steps = Arc::new(Mutex::new(VecDeque::from([
        RunStep {
            start_entered: Some(Arc::clone(&entered)),
            start_release: Some(Arc::clone(&release)),
            ..Default::default()
        },
        RunStep {
            run_gate: Some(Arc::clone(&gate_merged)),
            tail: "Merged answer.",
            ..Default::default()
        },
    ])));
    let (_dir, core, _tts, tid) = live_test_core(Arc::new(ArbitrationDriver {
        prompts: Arc::clone(&prompts),
        steps: Arc::clone(&steps),
    }))
    .await;

    assert!(matches!(
        core.route_voice_turn(&tid, &transcript("   "), None, None)
            .await
            .unwrap(),
        VoiceTurnOutcome::Empty
    ));

    let VoiceTurnOutcome::Admitted(run1) = core
        .route_voice_turn(&tid, &transcript("Check build"), None, None)
        .await
        .unwrap()
    else {
        panic!("expected Admitted");
    };
    within("run1 starting", entered.notified()).await;
    assert_eq!(core.store.run(&run1.id).unwrap().state, RunState::Starting);

    // Outside 6s window or without prior -> Queued without cancelling Run 1.
    let expired = PriorVoiceTurn {
        run_id: run1.id.clone(),
        thread_id: tid.clone(),
        prompt: "Check build".into(),
        admitted_at: Instant::now() - Duration::from_secs(7),
    };
    for (text, prior) in [("later note", Some(&expired)), ("separate turn", None)] {
        let VoiceTurnOutcome::Queued {
            queued_message_id,
            active_run_id,
        } = core
            .route_voice_turn(&tid, &transcript(text), None, prior)
            .await
            .unwrap()
        else {
            panic!("expected Queued for {text}");
        };
        assert_eq!(active_run_id.as_deref(), Some(run1.id.as_str()));
        assert!(!core.store.publication_stop_requested(&run1.id).unwrap());
        core.remove_queued(&queued_message_id, None).unwrap();
    }

    // Within 6s + matching prior + 0 output -> cancels Run 1 & merges prompt into Run 2.
    let fresh = PriorVoiceTurn {
        run_id: run1.id.clone(),
        thread_id: tid.clone(),
        prompt: "Check build".into(),
        admitted_at: Instant::now(),
    };
    let (core_c, tid_c) = (Arc::clone(&core), tid.clone());
    let task = tokio::spawn(async move {
        core_c
            .route_voice_turn(
                &tid_c,
                &transcript("and also run clippy"),
                None,
                Some(&fresh),
            )
            .await
    });
    wait_for("stop requested", || {
        core.store
            .publication_stop_requested(&run1.id)
            .unwrap_or(false)
    })
    .await;
    release.notify_one();

    let VoiceTurnOutcome::Coalesced {
        cancelled_run_id,
        merged_prompt,
        run: run2,
    } = within("coalesce", task).await.unwrap().unwrap()
    else {
        panic!("expected Coalesced");
    };
    assert_eq!(
        (cancelled_run_id.as_str(), merged_prompt.as_str()),
        (run1.id.as_str(), "Check build and also run clippy")
    );
    assert_ne!(run2.id, run1.id);
    assert_eq!(core.store.run(&run1.id).unwrap().state, RunState::Cancelled);
    wait_for("merged prompt sent", || {
        prompts
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.contains("Check build and also run clippy"))
    })
    .await;
    gate_merged.notify_one();
    wait_for("idle after merged", || core.runs.active_count() == 0).await;

    // Starting run that already emitted a tool-call MUST NOT coalesce -> Queued.
    let (e3, r3) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    steps.lock().unwrap().push_back(RunStep {
        start_entered: Some(Arc::clone(&e3)),
        start_release: Some(Arc::clone(&r3)),
        tail: "Done",
        ..Default::default()
    });
    let VoiceTurnOutcome::Admitted(run3) = core
        .route_voice_turn(&tid, &transcript("Inspect repo"), None, None)
        .await
        .unwrap()
    else {
        panic!("expected Admitted");
    };
    within("run3 starting", e3.notified()).await;
    core.store
        .append_run_event(
            &run3.id,
            &AgUiEvent::ToolCallStart {
                tool_call_id: "tc1".into(),
                tool_call_name: "read_file".into(),
            },
        )
        .unwrap();
    let prior3 = PriorVoiceTurn {
        run_id: run3.id.clone(),
        thread_id: tid.clone(),
        prompt: "Inspect repo".into(),
        admitted_at: Instant::now(),
    };
    assert!(matches!(
        core.route_voice_turn(&tid, &transcript("and check git"), None, Some(&prior3))
            .await
            .unwrap(),
        VoiceTurnOutcome::Queued { .. }
    ));
    assert!(!core.store.publication_stop_requested(&run3.id).unwrap());
    r3.notify_one();
    wait_for("run3 idle", || core.runs.active_count() == 0).await;
}

#[tokio::test]
async fn route_voice_turn_steers_queues_admits_paired_turns_and_wires_live_tools() {
    let (g_steer, steer_rx, g_non_steer) = (
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
    );
    let (prompts, steers) = (
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(Mutex::new(Vec::new())),
    );
    let steps = Arc::new(Mutex::new(VecDeque::from([
        RunStep {
            run_gate: Some(Arc::clone(&g_steer)),
            steerable: true,
            steers_out: Some(Arc::clone(&steers)),
            steer_received: Some(Arc::clone(&steer_rx)),
            tail: "Steered done.",
            ..Default::default()
        },
        RunStep {
            run_gate: Some(Arc::clone(&g_non_steer)),
            tail: "First non-steer.",
            ..Default::default()
        },
        RunStep {
            tail: "Queued reply.",
            ..Default::default()
        },
        RunStep {
            tail: "Identical 1.",
            ..Default::default()
        },
        RunStep {
            tail: "Identical 2.",
            ..Default::default()
        },
    ])));
    let (_dir, core, _tts, tid) = live_test_core(Arc::new(ArbitrationDriver {
        prompts: Arc::clone(&prompts),
        steps: Arc::clone(&steps),
    }))
    .await;

    // 1. Steerable Running turn: route_voice_turn + delegate_task + steer_task all steer cleanly.
    let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
    core.start_live_talker_with_backend(
        LiveTalkerStartRequest {
            thread_id: Some(tid.clone()),
            ..Default::default()
        },
        Box::new(backend),
    )
    .await
    .unwrap();
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "d1".into(),
        name: "delegate_task".into(),
        arguments: json!({ "prompt": "Check PR" }),
    });
    wait_tool_results(&handle, 1).await;
    assert_eq!(handle.tool_results()[0].result["outcome"], "admitted");
    let run1_id = handle.tool_results()[0].result["run_id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_for("run1 Running", || {
        core.store
            .run(&run1_id)
            .is_ok_and(|r| r.state == RunState::Running)
    })
    .await;

    assert!(matches!(
        core.route_voice_turn(&tid, &transcript("Focus on voice"), None, None)
            .await
            .unwrap(),
        VoiceTurnOutcome::Steered { ref run_id, .. } if run_id == &run1_id
    ));
    within("steer 1 delivered", steer_rx.notified()).await;
    for (id, name, args) in [
        ("d2", "delegate_task", json!({ "prompt": "Also clippy" })),
        ("s1", "steer_task", json!({ "prompt": "Check tests too" })),
        ("s_empty", "steer_task", json!({ "prompt": "   " })),
        (
            "s_cross",
            "steer_task",
            json!({ "prompt": "hijack", "thread_id": "other-thread" }),
        ),
    ] {
        handle.emit(LiveTalkerEvent::ToolCall {
            call_id: id.into(),
            name: name.into(),
            arguments: args,
        });
    }
    wait_tool_results(&handle, 5).await;
    let r = handle.tool_results();
    assert_eq!(
        (&r[1].result["ok"], &r[1].result["outcome"]),
        (&json!(true), &json!("steered"))
    );
    assert_eq!(
        (&r[2].result["ok"], &r[2].result["outcome"]),
        (&json!(true), &json!("steered"))
    );
    assert_eq!(
        (&r[3].result["ok"], &r[4].result["ok"]),
        (&json!(false), &json!(false))
    );
    wait_for("all 3 steers delivered", || {
        steers.lock().unwrap().len() == 3
    })
    .await;
    assert_eq!(
        steers.lock().unwrap().as_slice(),
        ["Focus on voice", "Also clippy", "Check tests too"]
    );
    g_steer.notify_one();
    wait_for("run1 idle", || core.runs.active_count() == 0).await;

    // 2. Non-steerable Running turn: route_voice_turn, delegate_task, and steer_task queue cleanly.
    let VoiceTurnOutcome::Admitted(run2) = core
        .route_voice_turn(&tid, &transcript("Long task"), None, None)
        .await
        .unwrap()
    else {
        panic!("expected Admitted");
    };
    wait_for("run2 Running", || {
        core.store
            .run(&run2.id)
            .is_ok_and(|r| r.state == RunState::Running)
    })
    .await;
    assert!(matches!(
        core.route_voice_turn(&tid, &transcript("Follow up after"), None, None)
            .await
            .unwrap(),
        VoiceTurnOutcome::Queued { ref active_run_id, .. } if active_run_id.as_deref() == Some(run2.id.as_str())
    ));
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "dq".into(),
        name: "delegate_task".into(),
        arguments: json!({ "prompt": "Queued delegate" }),
    });
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "sq".into(),
        name: "steer_task".into(),
        arguments: json!({ "prompt": "Queued steer" }),
    });
    wait_tool_results(&handle, 7).await;
    let r = handle.tool_results();
    assert_eq!(
        (&r[5].result["ok"], &r[5].result["outcome"]),
        (&json!(true), &json!("queued"))
    );
    assert_eq!(
        (&r[6].result["ok"], &r[6].result["outcome"]),
        (&json!(true), &json!("queued"))
    );
    g_non_steer.notify_one();
    wait_for("queued turns drained", || {
        prompts
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.contains("Queued steer"))
    })
    .await;
    wait_for("idle after queued", || core.runs.active_count() == 0).await;

    // 3. steer_task on idle thread falls back cleanly to enqueue (draining into a run).
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "s_idle".into(),
        name: "steer_task".into(),
        arguments: json!({ "prompt": "Idle steer fallback" }),
    });
    wait_tool_results(&handle, 8).await;
    assert_eq!(handle.tool_results()[7].result["ok"], true);
    assert_eq!(handle.tool_results()[7].result["outcome"], "queued");
    wait_for("idle steer ran", || core.runs.active_count() == 0).await;
    let _ = core.stop_live_talker().await;

    // 4. Paired sequential identical valid utterances: BOTH admitted, zero silent drop.
    let before = prompts.lock().unwrap().len();
    for _ in 0..2 {
        assert!(matches!(
            core.route_voice_turn(&tid, &transcript("Check status"), None, None)
                .await
                .unwrap(),
            VoiceTurnOutcome::Admitted(_)
        ));
        wait_for("identical idle", || core.runs.active_count() == 0).await;
    }
    let after = prompts.lock().unwrap();
    assert_eq!(after.len(), before + 2);
    assert!(after[before].contains("Check status") && after[before + 1].contains("Check status"));
}
