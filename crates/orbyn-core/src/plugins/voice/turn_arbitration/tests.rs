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
    pub(in crate::plugins::voice) head: &'static str,
    pub(in crate::plugins::voice) tail: &'static str,
    pub(in crate::plugins::voice) reply_on_steer: bool,
    pub(in crate::plugins::voice) emit_before_cancel: bool,
}

impl RunStep {
    pub(in crate::plugins::voice) fn tail(tail: &'static str) -> Self {
        Self {
            tail,
            ..Default::default()
        }
    }

    pub(in crate::plugins::voice) fn gated(tail: &'static str) -> (Self, Arc<Notify>) {
        let g = Arc::new(Notify::new());
        let step = Self {
            run_gate: Some(Arc::clone(&g)),
            tail,
            ..Default::default()
        };
        (step, g)
    }

    pub(in crate::plugins::voice) fn starting(
        head: &'static str,
        emit_before_cancel: bool,
    ) -> (Self, Arc<Notify>, Arc<Notify>) {
        let (e, r) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let step = Self {
            start_entered: Some(Arc::clone(&e)),
            start_release: Some(Arc::clone(&r)),
            head,
            tail: "Done",
            emit_before_cancel,
            ..Default::default()
        };
        (step, e, r)
    }
}

pub(in crate::plugins::voice) struct ArbitrationDriver {
    pub(in crate::plugins::voice) prompts: Arc<Mutex<Vec<String>>>,
    pub(in crate::plugins::voice) steps: Arc<Mutex<VecDeque<RunStep>>>,
}

async fn emit_asst(ev: &mpsc::Sender<EngineEvent>, id: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    let seq = [
        AgUiEvent::TextMessageStart {
            message_id: id.into(),
            role: "assistant".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: id.into(),
            delta: text.into(),
        },
        AgUiEvent::TextMessageEnd {
            message_id: id.into(),
        },
    ];
    for item in seq {
        let _ = ev.send(EngineEvent::Agui(item)).await;
    }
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
        let (input, mut input_rx) = if s.steerable {
            let (tx, rx) = mpsc::unbounded_channel::<SteerMessage>();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let task = tokio::spawn(async move {
            let mut stopped = cc.is_cancelled();
            if !stopped || s.emit_before_cancel {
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
                                if let Some(ref out) = s.steers_out { out.lock().unwrap().push(m.prompt.clone()); }
                                if s.reply_on_steer { steer_reply = Some(format!("Steered reply for {}.", m.prompt)); }
                            }
                            if s.run_gate.is_none() { break; }
                        }
                        () = async {
                            match s.run_gate {
                                Some(ref g) => g.notified().await,
                                None => std::future::pending::<()>().await,
                            }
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
            let reply = steer_reply.as_deref().unwrap_or(s.tail);
            emit_asst(&ev, "m2", reply).await;
            let _ = ev
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        });
        Ok(RunHandle {
            cancel,
            task,
            input,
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

fn prior(run_id: &str, tid: &str, prompt: &str, age: Duration) -> PriorVoiceTurn {
    PriorVoiceTurn {
        run_id: run_id.into(),
        thread_id: tid.into(),
        prompt: prompt.into(),
        admitted_at: Instant::now() - age,
    }
}

async fn wait_idle(core: &crate::app::Core) {
    wait_for("idle", || core.runs.active_count() == 0).await;
}

async fn wait_state(core: &crate::app::Core, run_id: &str, state: RunState) {
    wait_for("run state", || {
        core.store.run(run_id).is_ok_and(|r| r.state == state)
    })
    .await;
}

async fn admit_voice(core: &crate::app::Core, tid: &str, text: &str) -> orbyn_contracts::Run {
    match core
        .route_voice_turn(tid, &transcript(text), None, None)
        .await
        .unwrap()
    {
        VoiceTurnOutcome::Admitted(run) => run,
        other => panic!("expected Admitted for {text:?}, got {other:?}"),
    }
}

fn tool(handle: &FakeLiveTalkerHandle, id: &str, name: &str, prompt: &str) {
    let arguments = json!({ "prompt": prompt });
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: id.into(),
        name: name.into(),
        arguments,
    });
}

fn assert_tool(handle: &FakeLiveTalkerHandle, idx: usize, outcome: &str) {
    let r = handle.tool_results();
    assert_eq!(r[idx].result["ok"], true);
    assert_eq!(r[idx].result["outcome"], outcome);
}

fn has_prompt(prompts: &Mutex<Vec<String>>, needle: &str) -> bool {
    prompts.lock().unwrap().iter().any(|p| p.contains(needle))
}

async fn wait_stop_req(core: &crate::app::Core, run_id: &str) {
    wait_for("stop req", || {
        core.store
            .publication_stop_requested(run_id)
            .unwrap_or(false)
    })
    .await;
}

fn spawn_route(
    core: &Arc<crate::app::Core>,
    tid: &str,
    text: &'static str,
    p: PriorVoiceTurn,
) -> tokio::task::JoinHandle<crate::error::Result<VoiceTurnOutcome>> {
    let (c, t) = (Arc::clone(core), tid.to_owned());
    tokio::spawn(async move {
        c.route_voice_turn(&t, &transcript(text), None, Some(&p))
            .await
    })
}

async fn route_queued(
    core: &crate::app::Core,
    tid: &str,
    text: &str,
    p: Option<&PriorVoiceTurn>,
) -> (String, Option<String>) {
    match core
        .route_voice_turn(tid, &transcript(text), None, p)
        .await
        .unwrap()
    {
        VoiceTurnOutcome::Queued {
            queued_message_id,
            active_run_id,
        } => (queued_message_id, active_run_id),
        other => panic!("expected Queued for {text:?}, got {other:?}"),
    }
}

#[tokio::test]
async fn route_voice_turn_coalesces_starting_turn_and_guards_races() {
    let (s1, entered, release) = RunStep::starting("", false);
    let (s2, gate_merged) = RunStep::gated("Merged answer.");
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let steps = Arc::new(Mutex::new(VecDeque::from([s1, s2])));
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
    let run1 = admit_voice(&core, &tid, "Check build").await;
    within("run1 starting", entered.notified()).await;
    assert_eq!(core.store.run(&run1.id).unwrap().state, RunState::Starting);

    // Outside 6s window or without prior -> Queued without cancelling Run 1.
    let expired = prior(&run1.id, &tid, "Check build", Duration::from_secs(7));
    for (text, p) in [("later note", Some(&expired)), ("separate turn", None)] {
        let (qid, aid) = route_queued(&core, &tid, text, p).await;
        assert_eq!(aid.as_deref(), Some(run1.id.as_str()));
        assert!(!core.store.publication_stop_requested(&run1.id).unwrap());
        core.remove_queued(&qid, None).unwrap();
    }

    // Within 6s + matching prior + 0 output -> cancels Run 1 & merges prompt into Run 2.
    let task = spawn_route(
        &core,
        &tid,
        "and also run clippy",
        prior(&run1.id, &tid, "Check build", Duration::ZERO),
    );
    wait_stop_req(&core, &run1.id).await;
    release.notify_one();
    let VoiceTurnOutcome::Coalesced {
        cancelled_run_id,
        merged_prompt,
        run: run2,
    } = within("coalesce", task).await.unwrap().unwrap()
    else {
        panic!("expected Coalesced");
    };
    assert_eq!(cancelled_run_id, run1.id);
    assert_eq!(merged_prompt, "Check build and also run clippy");
    assert_ne!(run2.id, run1.id);
    assert_eq!(core.store.run(&run1.id).unwrap().state, RunState::Cancelled);
    wait_for("merged sent", || {
        has_prompt(&prompts, "Check build and also run clippy")
    })
    .await;
    gate_merged.notify_one();
    wait_idle(&core).await;

    // Prior that already `Completed` MUST NOT duplicate `prior_prompt`.
    let VoiceTurnOutcome::Admitted(run_done) = core
        .route_after_prior_terminal(&tid, "Only fresh", &run2.id, "Completed prior", true)
        .unwrap()
    else {
        panic!("expected Admitted when prior completed");
    };
    assert_ne!(run_done.id, run2.id);
    wait_idle(&core).await;
    let p_done = prompts.lock().unwrap().last().cloned().unwrap();
    assert!(p_done.contains("Only fresh") && !p_done.contains("Completed prior"));

    // Starting run with tool-call OR assistant text MUST NOT coalesce -> Queued.
    for (label, emit_text) in [("tool_call", false), ("assistant_text", true)] {
        let (st, e, r) = RunStep::starting("", false);
        steps.lock().unwrap().push_back(st);
        let run = admit_voice(&core, &tid, "Inspect repo").await;
        within(label, e.notified()).await;
        if emit_text {
            let s = AgUiEvent::TextMessageStart {
                message_id: "a1".into(),
                role: "assistant".into(),
            };
            let c = AgUiEvent::TextMessageContent {
                message_id: "a1".into(),
                delta: "Looking.".into(),
            };
            core.store.append_run_event(&run.id, &s).unwrap();
            core.store.append_run_event(&run.id, &c).unwrap();
        } else {
            let tc = AgUiEvent::ToolCallStart {
                tool_call_id: "tc1".into(),
                tool_call_name: "read".into(),
            };
            core.store.append_run_event(&run.id, &tc).unwrap();
        }
        let p = prior(&run.id, &tid, "Inspect repo", Duration::ZERO);
        let (qid, aid) = route_queued(&core, &tid, "and check git", Some(&p)).await;
        assert_eq!(aid.as_deref(), Some(run.id.as_str()));
        assert!(!core.store.publication_stop_requested(&run.id).unwrap());
        core.remove_queued(&qid, None).unwrap();
        r.notify_one();
        wait_idle(&core).await;
    }

    // Coalesce raced with assistant output right before cancel forces `Cancelled` -> no duplicate.
    let (s_race, e_race, r_race) = RunStep::starting("Already answered.", true);
    steps
        .lock()
        .unwrap()
        .extend([s_race, RunStep::tail("Second only.")]);
    let run_race = admit_voice(&core, &tid, "First thought").await;
    within("race start", e_race.notified()).await;
    let p_race = prior(&run_race.id, &tid, "First thought", Duration::ZERO);
    let race_task = spawn_route(&core, &tid, "Second only", p_race);
    wait_stop_req(&core, &run_race.id).await;
    r_race.notify_one();
    let VoiceTurnOutcome::Admitted(run_second) = within("race", race_task).await.unwrap().unwrap()
    else {
        panic!("expected Admitted when prior emitted output before cancel");
    };
    assert_ne!(run_second.id, run_race.id);
    assert_eq!(
        core.store.run(&run_race.id).unwrap().state,
        RunState::Cancelled
    );
    wait_idle(&core).await;
    let last_prompt = prompts.lock().unwrap().last().cloned().unwrap();
    assert!(last_prompt.contains("Second only") && !last_prompt.contains("First thought"));

    // Coalesce hitting busy slot (another run already active after `run1` cancelled):
    // `wait_for_run_terminal` returns immediately despite active slot and `merged_prompt` is queued.
    let (s_blk, g_blk) = RunStep::gated("Blocker done.");
    steps
        .lock()
        .unwrap()
        .extend([s_blk, RunStep::tail("Merged queued done.")]);
    let run_blk = admit_voice(&core, &tid, "Blocker run").await;
    wait_state(&core, &run_blk.id, RunState::Running).await;
    let mut wake = core.subscribe_thread_events(&tid);
    let t0 = Instant::now();
    assert!(
        core.wait_for_run_terminal(&run1.id, &mut wake)
            .await
            .unwrap()
    );
    assert!(t0.elapsed() < Duration::from_millis(500));
    let VoiceTurnOutcome::Queued {
        queued_message_id,
        active_run_id,
    } = core
        .route_after_prior_terminal(&tid, "second part", &run1.id, "First part", true)
        .unwrap()
    else {
        panic!("expected Queued when slot is busy");
    };
    assert_eq!(active_run_id.as_deref(), Some(run_blk.id.as_str()));
    assert_eq!(
        core.store.queued(&queued_message_id).unwrap().prompt,
        "First part second part"
    );
    g_blk.notify_one();
    wait_for("merged queued", || {
        has_prompt(&prompts, "First part second part")
    })
    .await;
    wait_idle(&core).await;
}

#[tokio::test]
async fn route_voice_turn_steers_queues_admits_paired_turns_and_wires_live_tools() {
    let (mut s_steer, g_steer) = RunStep::gated("Steered done.");
    let (s_non_steer, g_non_steer) = RunStep::gated("First non-steer.");
    let (prompts, steers) = (
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(Mutex::new(Vec::new())),
    );
    s_steer.steerable = true;
    s_steer.steers_out = Some(Arc::clone(&steers));
    let steps = Arc::new(Mutex::new(VecDeque::from([
        s_steer,
        s_non_steer,
        RunStep::tail("Queued reply."),
        RunStep::tail("Identical 1."),
        RunStep::tail("Identical 2."),
    ])));
    let (_dir, core, _tts, tid) = live_test_core(Arc::new(ArbitrationDriver {
        prompts: Arc::clone(&prompts),
        steps: Arc::clone(&steps),
    }))
    .await;

    let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
    let req = LiveTalkerStartRequest {
        thread_id: Some(tid.clone()),
        ..Default::default()
    };
    core.start_live_talker_with_backend(req, Box::new(backend))
        .await
        .unwrap();
    tool(&handle, "d1", "delegate_task", "Check PR");
    wait_tool_results(&handle, 1).await;
    assert_tool(&handle, 0, "admitted");
    let run1_id = handle.tool_results()[0].result["run_id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_state(&core, &run1_id, RunState::Running).await;

    let out = core
        .route_voice_turn(&tid, &transcript("Focus on voice"), None, None)
        .await
        .unwrap();
    assert!(matches!(out, VoiceTurnOutcome::Steered { ref run_id, .. } if run_id == &run1_id));
    wait_for("steer 1", || !steers.lock().unwrap().is_empty()).await;
    tool(&handle, "d2", "delegate_task", "Also clippy");
    tool(&handle, "s1", "steer_task", "Check tests too");
    tool(&handle, "s_empty", "steer_task", "   ");
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "s_cross".into(),
        name: "steer_task".into(),
        arguments: json!({ "prompt": "hijack", "thread_id": "other-thread" }),
    });
    wait_tool_results(&handle, 5).await;
    assert_tool(&handle, 1, "steered");
    assert_tool(&handle, 2, "steered");
    let r = handle.tool_results();
    assert!(!r[3].result["ok"].as_bool().unwrap() && !r[4].result["ok"].as_bool().unwrap());
    wait_for("3 steers", || steers.lock().unwrap().len() == 3).await;
    assert_eq!(
        *steers.lock().unwrap(),
        ["Focus on voice", "Also clippy", "Check tests too"]
    );
    g_steer.notify_one();
    wait_idle(&core).await;

    // 2. Non-steerable Running turn: route_voice_turn, delegate_task, steer_task queue cleanly.
    let run2 = admit_voice(&core, &tid, "Long task").await;
    wait_state(&core, &run2.id, RunState::Running).await;
    let (_, aid) = route_queued(&core, &tid, "Follow up after", None).await;
    assert_eq!(aid.as_deref(), Some(run2.id.as_str()));
    tool(&handle, "dq", "delegate_task", "Queued delegate");
    tool(&handle, "sq", "steer_task", "Queued steer");
    wait_tool_results(&handle, 7).await;
    assert_tool(&handle, 5, "queued");
    assert_tool(&handle, 6, "queued");
    g_non_steer.notify_one();
    wait_for("queued drained", || has_prompt(&prompts, "Queued steer")).await;
    wait_idle(&core).await;

    // 3. steer_task on idle thread falls back cleanly to enqueue.
    tool(&handle, "s_idle", "steer_task", "Idle steer fallback");
    wait_tool_results(&handle, 8).await;
    assert_tool(&handle, 7, "queued");
    wait_idle(&core).await;
    let _ = core.stop_live_talker().await;

    // 4. Paired sequential identical valid utterances: BOTH admitted, zero silent drop.
    let before = prompts.lock().unwrap().len();
    for _ in 0..2 {
        admit_voice(&core, &tid, "Check status").await;
        wait_idle(&core).await;
    }
    let after = prompts.lock().unwrap();
    assert_eq!(after.len(), before + 2);
    assert!(after[before].contains("Check status") && after[before + 1].contains("Check status"));
}
