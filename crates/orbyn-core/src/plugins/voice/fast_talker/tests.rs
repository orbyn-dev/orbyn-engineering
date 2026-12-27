//! Deterministic, zero-sleep tests for Dual-Brain Fast Voice Companion routing,
//! async delegation, proactive completion announcements, steering, fallback, and barge-in.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_contracts::{
    ComputerMode, ComputerUseConfig, LiveTalkerProvider, RunState, VoiceConfig,
    VoiceRoutingMode::{self, DirectThread as Direct, FastCompanion as Fast},
};
use orbyn_harness::{
    AuthMode, EndpointUrlMode,
    ModelChunk::{self, Complete, Error as ErrChunk, TextDelta as Delta, ToolCall},
    ProviderProtocol::{AnthropicMessages as Anth, OpenAiChatCompletions as Oai},
    ToolProposal,
};
use orbyn_voice::live::{LiveTalkerEvent, LocalHybridBackend, VoiceTurnNoticeKind};
use orbyn_voice::tts::FakeTtsEngine;
use serde_json::json;
use tokio::sync::{Notify, broadcast::Receiver, mpsc};
use tokio_util::sync::CancellationToken;

use super::prompt::{build_fast_talker_context, build_fast_talker_system_prompt};
use super::resolve::{resolve_fast_talker_client, select_fast_model};
use super::{
    FastTalkerModelClient, FastTalkerRequest, VOICE_MEMORY_MAX_TOTAL_CHARS, VOICE_MEMORY_MAX_TURNS,
    VoiceMemory, VoiceTurnRole,
};
use crate::agents::driver::harness::connections::{HarnessConnectionsManager, UpsertProfileSpec};
use crate::agents::driver::harness::credentials::{
    MemoryHarnessCredentialResolver, RedactedSecret,
};
use crate::app::{Core, CoreConfig};
use crate::credentials::{Credentials, MemoryBackend};
use crate::plugins::voice::live_tests::live_test_core;
use crate::plugins::voice::live_tools::build_talker_tools;
use crate::plugins::voice::turn_arbitration::tests::{
    ArbitrationDriver, RunStep, wait_for, wait_idle, within,
};
use crate::plugins::voice::{LiveTalkerStartRequest, LiveTalkerTranscriptRequest};
use crate::testing::TempDir;

type Gate = (Arc<Notify>, Arc<Notify>);
struct Step(Vec<ModelChunk>, Option<Gate>, Vec<ModelChunk>);
struct FakeClient(Mutex<VecDeque<Step>>, Arc<Mutex<Vec<FastTalkerRequest>>>);

impl FakeClient {
    fn new(steps: Vec<Step>) -> (Arc<Self>, Arc<Mutex<Vec<FastTalkerRequest>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        (Arc::new(Self(Mutex::new(steps.into()), seen.clone())), seen)
    }
}

fn reply(parts: &[&str]) -> Step {
    let mut v: Vec<_> = parts.iter().map(|s| Delta((*s).into())).collect();
    v.push(Complete);
    Step(v, None, vec![])
}

fn call_step(id: &str, name: &str, prompt: &str) -> Step {
    let args = json!({ "prompt": prompt });
    let p = ToolProposal {
        call_id: id.into(),
        name: name.into(),
        arguments: args,
    };
    Step(vec![ToolCall(p), Complete], None, vec![])
}

async fn send_chunks(
    items: Vec<ModelChunk>,
    tx: &mpsc::Sender<ModelChunk>,
    cancel: &CancellationToken,
) -> bool {
    for item in items {
        if cancel.is_cancelled() || tx.send(item).await.is_err() {
            return false;
        }
    }
    true
}

#[async_trait]
impl FastTalkerModelClient for FakeClient {
    fn model_id(&self) -> &str {
        "fake-fast-companion"
    }
    async fn stream_turn(
        &self,
        req: &FastTalkerRequest,
        tx: mpsc::Sender<ModelChunk>,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        self.1.lock().unwrap().push(req.clone());
        let Step(head, gate, tail) = self
            .0
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| reply(&[]));
        if !send_chunks(head, &tx, &cancel).await {
            return Ok(());
        }
        if let Some((entered, release)) = gate {
            entered.notify_waiters();
            tokio::select! {
                biased;
                () = cancel.cancelled() => return Ok(()),
                () = release.notified() => {}
            }
        }
        send_chunks(tail, &tx, &cancel).await;
        Ok(())
    }
}

struct LiveHarness {
    _dir: TempDir,
    core: Arc<Core>,
    tts: Arc<FakeTtsEngine>,
    tid: String,
    rx: Receiver<LiveTalkerEvent>,
    prompts: Arc<Mutex<Vec<String>>>,
    seen: Arc<Mutex<Vec<FastTalkerRequest>>>,
}

impl LiveHarness {
    fn set_mode(&self, routing_mode: Option<VoiceRoutingMode>) {
        let cfg = VoiceConfig {
            enabled: true,
            tts_replies: true,
            live_provider: LiveTalkerProvider::LocalHybrid,
            routing_mode,
            ..Default::default()
        };
        self.core.set_voice_config(cfg).unwrap();
    }
    async fn start(&self, mode: Option<VoiceRoutingMode>) {
        self.set_mode(mode);
        let req = LiveTalkerStartRequest {
            provider: Some(LiveTalkerProvider::LocalHybrid),
            thread_id: Some(self.tid.clone()),
            external_audio: true,
            ..Default::default()
        };
        let b = Box::new(LocalHybridBackend::new(self.tts.clone()));
        self.core
            .start_live_talker_with_backend(req, b)
            .await
            .unwrap();
    }
    async fn say(&self, text: &str) {
        let req = LiveTalkerTranscriptRequest {
            text: text.into(),
            is_final: true,
            ..Default::default()
        };
        self.core.ingest_live_transcript(req).await.unwrap();
    }
    async fn recv_final(&mut self) -> (Vec<VoiceTurnNoticeKind>, String) {
        within("final assistant text", async {
            let mut notices = Vec::new();
            loop {
                match self.rx.recv().await {
                    Ok(LiveTalkerEvent::TurnNotice { kind, .. }) => notices.push(kind),
                    Ok(LiveTalkerEvent::AssistantText {
                        text,
                        is_final: true,
                    }) => {
                        return (notices, text);
                    }
                    Ok(LiveTalkerEvent::Error { message }) => panic!("unexpected Error: {message}"),
                    _ => {}
                }
            }
        })
        .await
    }
    async fn say_expect(&mut self, text: &str, expected: &str) -> Vec<VoiceTurnNoticeKind> {
        self.say(text).await;
        let (notices, got) = self.recv_final().await;
        assert_eq!(got, expected);
        self.tts.finish_speaking();
        notices
    }
    async fn wait_spoken(&self, needle: &str) {
        wait_for("tts spoken", || {
            self.tts.spoken_texts().iter().any(|s| s.contains(needle))
        })
        .await;
    }
}

async fn setup_live(
    runs: Vec<RunStep>,
    fast: Vec<Step>,
    mode: Option<VoiceRoutingMode>,
) -> LiveHarness {
    let (drv, prompts, _) = ArbitrationDriver::new(runs);
    let (_dir, core, tts, tid) = live_test_core(drv).await;
    let (client, seen) = FakeClient::new(fast);
    core.set_fast_talker_for_test(Some(client));
    let rx = core.subscribe_live_talker();
    let h = LiveHarness {
        _dir,
        core,
        tts,
        tid,
        rx,
        prompts,
        seen,
    };
    h.start(mode).await;
    h
}

#[tokio::test]
async fn fast_companion_greeting_memory_delegation_and_proactive_announcement() {
    let (bg_step, bg_gate) = RunStep::gated("Fixed the flaky auth test and all checks pass.");
    let steps = vec![
        reply(&["Hey there! ", "Doing great, what are we tackling today?"]),
        reply(&["Sure thing, we can brainstorm ideas first."]),
    ];
    let mut h = setup_live(vec![bg_step], steps, Some(Fast)).await;

    // 1. Greeting streams spoken reply with ZERO thread runs admitted.
    let exp1 = "Hey there! Doing great, what are we tackling today?";
    let notices = h.say_expect("Hello how are you doing", exp1).await;
    assert!(notices.contains(&VoiceTurnNoticeKind::Thinking));
    h.wait_spoken("Hey there!").await;
    assert!(h.prompts.lock().unwrap().is_empty());
    assert!(h.core.store.thread(&h.tid).unwrap().active_run.is_none());

    let req1 = h.seen.lock().unwrap()[0].clone();
    assert!(req1.system_prompt.contains("live-proj"));
    assert!(!req1.system_prompt.contains("computer_act"));
    let names: Vec<_> = req1.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        ["delegate_task", "steer_task", "task_status", "stop_task"]
    );

    // 2. Turn 2 sees Turn 1 in bounded in-session history; restarting resets memory.
    let exp2 = "Sure thing, we can brainstorm ideas first.";
    h.say_expect("Let's just brainstorm first", exp2).await;
    let req2 = h.seen.lock().unwrap()[1].clone();
    assert_eq!(
        (req2.history.len(), req2.history[0].role),
        (2, VoiceTurnRole::User)
    );
    assert_eq!(req2.history[0].text, "Hello how are you doing");

    h.core.stop_live_talker().await;
    let fast2 = vec![
        call_step("call_del_1", "delegate_task", "Fix the flaky auth test"),
        reply(&["On it, I kicked off the auth test fix in the background."]),
    ];
    let (c2, seen2) = FakeClient::new(fast2);
    h.core.set_fast_talker_for_test(Some(c2));
    h.start(Some(Fast)).await;

    // 3. Delegated task: fresh session history, shared turn_id, proactive completion spoken.
    let exp3 = "On it, I kicked off the auth test fix in the background.";
    let notices = h.say_expect("Fix the flaky auth test please", exp3).await;
    assert!(notices.contains(&VoiceTurnNoticeKind::WorkingInBackground));
    h.wait_spoken("kicked off the auth test fix").await;

    wait_for("delegated run active", || {
        let a = h.core.store.thread(&h.tid).ok().and_then(|t| t.active_run);
        a.is_some_and(|r| r.state == RunState::Running)
    })
    .await;
    let bg_id = h.core.store.thread(&h.tid).unwrap().active_run.unwrap().id;
    let recorded = h.prompts.lock().unwrap().clone();
    assert!(recorded.len() == 1 && recorded[0].ends_with("Fix the flaky auth test"));
    assert!(!h.core.voice.is_live_routed_run(&h.tid, &bg_id));
    let reqs = seen2.lock().unwrap().clone();
    assert!(reqs[0].history.is_empty() && reqs[1].tool_results[0].name == "delegate_task");
    assert!(!reqs[0].turn_id.is_empty() && reqs[0].turn_id == reqs[1].turn_id);

    bg_gate.notify_one();
    wait_idle(&h.core).await;
    h.wait_spoken("Fixed the flaky auth test").await;
    let ann = h.core.live_talker_status().unwrap().last_announcement;
    assert!(
        ann.as_deref()
            .is_some_and(|m| m.contains("Fixed the flaky auth test"))
    );
}

#[tokio::test]
async fn fast_companion_steers_active_run_and_falls_back_to_tool_summary_when_round2_is_empty() {
    let steers = Arc::new(Mutex::new(Vec::new()));
    let step = RunStep {
        steerable: true,
        steers_out: Some(Arc::clone(&steers)),
        head: "Working on build. ",
        ..Default::default()
    };
    let fast = vec![call_step("s1", "steer_task", "also run clippy"), reply(&[])];
    let mut h = setup_live(vec![step], fast, Some(Fast)).await;
    let run = h
        .core
        .runs
        .admit(&h.tid, "Run build checks", "user")
        .unwrap();
    wait_for("steerable run running", || {
        h.core
            .store
            .run(&run.id)
            .is_ok_and(|r| r.state == RunState::Running)
    })
    .await;

    let exp = "Added that update to the active task.";
    let notices = h.say_expect("Also include clippy in that run", exp).await;
    assert!(notices.contains(&VoiceTurnNoticeKind::WorkingInBackground));
    h.wait_spoken(exp).await;
    wait_for("steer delivered", || !steers.lock().unwrap().is_empty()).await;
    assert_eq!(steers.lock().unwrap().as_slice(), ["also run clippy"]);
    wait_idle(&h.core).await;
}

#[tokio::test]
async fn direct_thread_fallback_errors_and_barge_in_mid_stream() {
    let runs = vec![
        RunStep::tail("Direct thread reply one."),
        RunStep::tail("Round1 error fallback reply."),
        RunStep::tail("Fallback arbitration reply two."),
    ];
    let (entered, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let gate = Some((Arc::clone(&entered), Arc::clone(&release)));
    let fast = vec![
        Step(
            vec![Delta("First sentence spoken. ".into())],
            gate,
            vec![Delta("Stale tail.".into()), Complete],
        ),
        Step(vec![ErrChunk("HTTP 429 rate limited".into())], None, vec![]),
        Step(
            vec![
                Delta("Partial broken ".into()),
                ErrChunk("stream dropped".into()),
            ],
            None,
            vec![],
        ),
        reply(&["Clean reply after error."]),
    ];
    let mut h = setup_live(runs, fast, Some(Direct)).await;

    // 1. DirectThread bypasses FastTalkerBrain even when a fast client is present.
    h.say_expect("Route directly to thread", "Direct thread reply one.")
        .await;
    assert!(h.seen.lock().unwrap().is_empty());
    assert!(h.prompts.lock().unwrap()[0].ends_with("Route directly to thread"));
    wait_idle(&h.core).await;

    // 2. Barge-in mid-stream cancels FastTalkerBrain and stops TTS cleanly.
    h.set_mode(Some(Fast));
    assert!(!h.core.live_talker_status().unwrap().active);
    h.start(Some(Fast)).await;
    h.say("Tell me a quick story").await;
    within("entered stream", entered.notified()).await;
    h.wait_spoken("First sentence spoken.").await;
    h.core.interrupt_live_talker().await.unwrap();
    release.notify_waiters();
    within("barged in event", async {
        while !matches!(h.rx.recv().await, Ok(LiveTalkerEvent::BargedIn)) {}
    })
    .await;
    assert!(h.tts.stop_count() > 0);
    assert!(
        h.tts
            .spoken_texts()
            .iter()
            .all(|s| !s.contains("Stale tail"))
    );

    // 3. Round 1 fast-model error (0 output) falls back cleanly to DirectThread (0 Error!).
    h.say_expect("Transient fast failure", "Round1 error fallback reply.")
        .await;
    assert!(h.core.live_talker_status().unwrap().error.is_none());
    assert!(h.prompts.lock().unwrap()[1].ends_with("Transient fast failure"));
    wait_idle(&h.core).await;

    // 4. Mid-stream partial error does NOT persist truncated fragment into VoiceMemory.
    h.say_expect("Partial stream error", "Partial broken").await;
    h.say_expect("Follow-up after partial", "Clean reply after error.")
        .await;
    assert!(h.seen.lock().unwrap().last().unwrap().history.is_empty());

    // 5. Missing credentials in FastCompanion falls back cleanly to DirectThread arbitration.
    h.core.set_fast_talker_for_test(None);
    h.say_expect("No API keys configured", "Fallback arbitration reply two.")
        .await;
    let recorded = h.prompts.lock().unwrap().clone();
    assert!(recorded.len() == 3 && recorded[2].ends_with("No API keys configured"));
    assert!(h.core.live_talker_status().unwrap().error.is_none());
    wait_idle(&h.core).await;
}

#[tokio::test]
async fn memory_bounds_resolver_vendor_override_and_computer_use_prompt() {
    let mut mem = VoiceMemory::default();
    for i in 0..20 {
        mem.push(VoiceTurnRole::User, &format!("turn {i}"));
    }
    assert_eq!(mem.snapshot().len(), VOICE_MEMORY_MAX_TURNS);
    assert_eq!(mem.snapshot()[0].text, "turn 8");
    for _ in 0..15 {
        mem.push(VoiceTurnRole::Assistant, &"x".repeat(450));
    }
    let chars: usize = mem.snapshot().iter().map(|t| t.text.chars().count()).sum();
    assert!(chars <= VOICE_MEMORY_MAX_TOTAL_CHARS);
    mem.clear();
    assert!(mem.snapshot().is_empty());

    let dir = TempDir::new();
    let cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    let mut core = Core::open(cfg).unwrap();
    core.credentials = Credentials::new(Arc::new(MemoryBackend::default()), "test-fast");
    let hcreds = Arc::new(MemoryHarnessCredentialResolver::new());
    core.harness_connections = Arc::new(HarnessConnectionsManager::new(core.store.clone(), hcreds));
    let tid = "t-fast-test";
    let tools = build_talker_tools(false);
    assert!(resolve_fast_talker_client(&core, tid, None, &tools).is_none());

    core.credentials
        .voice_live_key_save("openai_realtime", "sk-test-openai-key")
        .unwrap();
    let ovr = |m: &str| VoiceConfig {
        fast_talker_model: Some(m.into()),
        ..Default::default()
    };
    let pick = |c: Option<&VoiceConfig>| {
        resolve_fast_talker_client(&core, tid, c, &tools)
            .unwrap()
            .model_id()
            .to_owned()
    };
    assert_eq!(pick(None), "gpt-4o-mini");
    assert_eq!(pick(Some(&ovr("gpt-5-mini"))), "gpt-5-mini");
    // Managed Anthropic profile + Keychain OpenAI key + OpenAI override -> picks OpenAI!
    core.harness_connections
        .upsert_profile(UpsertProfileSpec {
            profile_id: "anth-main".into(),
            name: "Anthropic".into(),
            protocol: Anth,
            url_mode: EndpointUrlMode::BaseUrl,
            endpoint_url: "https://api.anthropic.com".into(),
            auth_mode: AuthMode::AnthropicApiKey,
            credential_ref: None,
            api_key: Some(RedactedSecret::new("sk-ant-test-key")),
            model_id: "claude-sonnet-4-5".into(),
            model_settings: None,
            clear_context_limit: false,
            allowed_models: Some(vec!["claude-sonnet-4-5".into(), "claude-haiku-4-5".into()]),
            explicit_local_trust: false,
            extra_headers: Default::default(),
            max_context_tokens: None,
        })
        .unwrap();
    assert_eq!(pick(Some(&ovr("gpt-4o-mini"))), "gpt-4o-mini");
    assert_eq!(pick(None), "claude-haiku-4-5");

    let sel = |p, u, d, allow: &[&str], over| {
        let a: Vec<_> = allow.iter().map(|s| (*s).to_owned()).collect();
        select_fast_model(p, u, d, &a, over)
    };
    let ua = "https://api.anthropic.com/v1/messages";
    let ug = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
    let ud = "https://api.deepseek.com/chat/completions";
    let ul = "http://127.0.0.1:11434/v1/chat/completions";
    let (ca, ha) = ("claude-sonnet-4-5", "claude-3-5-haiku-latest");
    assert_eq!(sel(Anth, ua, ca, &[ha], None), ha);
    assert_eq!(
        sel(Anth, ua, ca, &[], Some("gpt-4o-mini")),
        "claude-haiku-4-5"
    );
    let go = Some("models/gemini-2.5-flash-lite");
    assert_eq!(
        sel(Oai, ug, "gemini-2.5-pro", &["gemini-2.5-flash"], go),
        "gemini-2.5-flash-lite"
    );
    assert_eq!(
        sel(Oai, ud, "deepseek-reasoner", &["deepseek-chat"], None),
        "deepseek-chat"
    );
    assert_eq!(
        sel(Oai, ul, "llama3.2:latest", &["llama3.2:latest"], None),
        "llama3.2:latest"
    );

    let cu = ComputerUseConfig {
        enabled: true,
        mode: ComputerMode::Controlled,
        ..Default::default()
    };
    core.set_computer_use_config(cu).unwrap();
    let p = build_fast_talker_system_prompt(&build_fast_talker_context(&core, tid, Some("en-US")));
    assert!(p.contains("computer_act") && p.contains("computer_draw"));
}

#[tokio::test]
async fn chief_conversation_never_corrects_an_earlier_build() {
    check_chief_conversation(false).await;
}

#[tokio::test]
async fn interrupted_chief_conversation_never_corrects_an_earlier_build() {
    check_chief_conversation(true).await;
}

async fn check_chief_conversation(interrupt: bool) {
    use super::{FastTalkerBrain, LocalHybridRouter, controls, handoff};
    use crate::plugins::voice::live_hybrid_router::LocalHybridCancel;

    let (mut build, finish) = RunStep::gated("Built.");
    let steers = Arc::new(Mutex::new(Vec::new()));
    build.steerable = true;
    build.steers_out = Some(steers.clone());
    let h = setup_live(vec![build], vec![], Some(Fast)).await;
    let session = h.core.live_talker_status().unwrap().session_id.unwrap();
    let receipt = handoff::enqueue_build_for_test(&h.core, &h.tid, &session);
    let run_id = receipt.run_id.clone().unwrap();
    wait_for("running build", || {
        h.core.store.run(&run_id).unwrap().state == RunState::Running
    })
    .await;
    let cancel = Arc::new(LocalHybridCancel::new());
    let router = LocalHybridRouter::new(
        std::sync::Weak::new(),
        cancel.clone(),
        tokio::sync::broadcast::channel(16).0,
        h.tts.clone(),
        Default::default(),
        true,
    );
    let entered = Arc::new(Notify::new());
    let gate = interrupt.then(|| (entered.clone(), Arc::new(Notify::new())));
    let head = vec![Delta("It's noon".into())];
    let response = Step(head, gate, vec![Delta(" in Paris.".into()), Complete]);
    let (client, seen) = FakeClient::new(vec![response]);
    // Seed the receipt at generation zero. Exercise the real conversational
    // turn and control paths without replacing the managed account resolver.
    let memory = Arc::new(Mutex::new(VoiceMemory {
        handoff: Some(receipt),
        ..Default::default()
    }));
    for (generation, text) in [
        (1, "What time is it in Paris?"),
        (2, "Actually, I meant London."),
    ] {
        cancel.cancel_active_turn();
        let token = CancellationToken::new();
        let turn = FastTalkerBrain::run_turn(
            &router,
            &h.core,
            &h.tid,
            text.into(),
            client.clone(),
            vec![handoff::tool()],
            Default::default(),
            &memory,
            generation,
            &token,
        );
        if interrupt && generation == 1 {
            let started = entered.notified();
            within("interrupt conversational stream", async {
                tokio::join!(turn, async {
                    started.await;
                    token.cancel();
                });
            })
            .await;
            assert!(memory.lock().unwrap().snapshot().is_empty());
        } else {
            turn.await;
        }
    }
    let mut receipt = {
        let mem = memory.lock().unwrap();
        assert_eq!(
            mem.snapshot().last().unwrap().text,
            "Did you mean to correct the task or our conversation?"
        );
        mem.handoff.clone().unwrap()
    };
    controls::refresh(&h.core, &mut receipt);
    assert_eq!(receipt.state, "running");
    assert_eq!(receipt.run_id, Some(run_id));
    assert_eq!(seen.lock().unwrap().len(), 1);
    finish.notify_one();
    wait_idle(&h.core).await;
    assert!(steers.lock().unwrap().is_empty());
    assert_eq!(h.prompts.lock().unwrap().len(), 1);
}
