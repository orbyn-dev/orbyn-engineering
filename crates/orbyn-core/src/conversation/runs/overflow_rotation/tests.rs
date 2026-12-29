use super::*;
use crate::testing::{TempDir, poll_until};
use crate::{Core, agents::driver::*, app::CoreConfig};
use orbyn_contracts::{EngineCapabilities, EngineTier, RunState, ThreadUsage, WorkspaceSetup};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::{sync::mpsc, task::JoinHandle};
use tokio_util::sync::CancellationToken;

pub(in super::super) type ScriptCb =
    Arc<dyn Fn(RunSpec, mpsc::Sender<EngineEvent>) -> JoinHandle<()> + Send + Sync>;

struct RigDriver(&'static str, ScriptCb);

#[async_trait::async_trait]
impl EngineDriver for RigDriver {
    fn descriptor(&self) -> EngineDescriptor {
        let capabilities = EngineCapabilities {
            streaming: true,
            resume: true,
            ..Default::default()
        };
        EngineDescriptor {
            id: self.0.into(),
            name: "S".into(),
            tier: EngineTier::Acp,
            capabilities,
        }
    }
    fn family(&self) -> String {
        self.0.into()
    }
    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: Some("/bin/echo".into()),
            ..Default::default()
        }
    }
    async fn start_run(&self, spec: RunSpec, ev: mpsc::Sender<EngineEvent>) -> Result<RunHandle> {
        let cancel = CancellationToken::new();
        Ok(RunHandle {
            cancel,
            task: (self.1)(spec, ev),
            input: None,
            control: None,
        })
    }
}

pub(in super::super) struct Rig {
    pub core: Core,
    pub thread: String,
    _d: TempDir,
}

pub(in super::super) async fn make_rig(fam: &'static str, cb: ScriptCb) -> Rig {
    let d = TempDir::new();
    let mut cfg = CoreConfig::new(d.path().join("data"), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    let core = Core::open(cfg).unwrap();
    core.engines.register(Arc::new(RigDriver(fam, cb)));
    let lib = crate::testing::library(&d.path().join("lib"))
        .display()
        .to_string();
    let ws = WorkspaceSetup {
        url: None,
        adopt_path: Some(lib),
    };
    core.workspace.setup(ws).await.unwrap();
    let p = core.new_project("p", false, None).await.unwrap();
    core.store.trust_project(&p.id, "t").unwrap();
    let req = serde_json::from_value(json!({"project_id": p.id, "engine": fam})).unwrap();
    Rig {
        thread: core.create_thread(req).await.unwrap().id,
        core,
        _d: d,
    }
}

pub(in super::super) async fn until_terminal(core: &Core, run: &str) -> RunState {
    let ok = |s| {
        matches!(
            s,
            RunState::Completed | RunState::Failed | RunState::Cancelled
        )
    };
    let check = || core.store.run(run).ok().map(|r| r.state).filter(|&s| ok(s));
    poll_until(Duration::from_secs(10), check).await.unwrap()
}

#[tokio::test]
async fn evaluate_overflow_and_runtime_rotation_guards_and_prompt_rejection() {
    assert_eq!(effective_model_window(None, None), 128_000);
    assert_eq!(effective_model_window(Some(64_000), Some(200_000)), 64_000);
    assert_eq!(effective_model_window(Some(128_000), Some(64_000)), 64_000);
    assert_eq!(estimate_prompt_tokens("abcd", 1, 1), 12_290);
    assert_eq!(work_reserve_tokens(128_000, None), 32_000);
    assert_eq!(work_reserve_tokens(128_000, Some(10)), 16_000);
    assert_eq!(work_reserve_tokens(20_000, Some(10)), 10_000);
    let mut inp = OverflowCheckInput {
        model_window_tokens: Some(128_000),
        native_used_tokens: Some(115_000),
        prompt_text: "n",
        has_active_background_work: true,
        auto_rotate_enabled: true,
        ..Default::default()
    };
    let bg = evaluate_overflow(&inp);
    assert!(matches!(bg, OverflowDecision::WaitForBackgroundWork { .. }));
    (inp.has_active_background_work, inp.prompt_text) = (false, "keep");
    let rot = OverflowDecision::RotateWithHandoff {
        fresh_budget_tokens: 95_998,
        fresh_budget_bytes: 191_996,
    };
    assert_eq!(evaluate_overflow(&inp), rot);
    (inp.model_window_tokens, inp.native_used_tokens) = (None, Some(0));
    (inp.prompt_text, inp.image_attachments) = ("hi", 16);
    let rej = evaluate_overflow(&inp);
    assert!(
        matches!(rej, OverflowDecision::RejectPromptTooLarge { required_tokens: 131_073, model_window_tokens: 128_000, message } if message.contains("Shorten the message or choose a larger-context model."))
    );

    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let u = |t, w| ThreadUsage {
        total_tokens: Some(t),
        context_window: Some(w),
        raw: json!({}),
    };
    let cb: ScriptCb = Arc::new(move |spec, ev| {
        let mut v = log.lock().unwrap();
        let idx = v.len();
        v.push((spec.resume.clone(), spec.context.clone()));
        tokio::spawn(async move {
            let _ = ev.send(EngineEvent::Session(format!("s-{idx}"))).await;
            let (tot, win) = if idx == 0 {
                (115_000, 128_000)
            } else {
                (45_000, 50_000)
            };
            let _ = ev.send(EngineEvent::Usage(u(tot, win))).await;
            let msg = AgUiEvent::TextMessageContent {
                message_id: format!("m{idx}"),
                delta: if idx == 0 { "previous answer" } else { "ok" }.into(),
            };
            let _ = ev.send(msg.into()).await;
            let done = EngineOutcome::Completed;
            let _ = ev.send(EngineEvent::Finished(done)).await;
        })
    });
    let r = make_rig("script", cb).await;
    let admit = |msg: &str| r.core.runs.admit(&r.thread, msg, "t").unwrap().id;
    for msg in ["initial", "continue"] {
        assert_eq!(
            until_terminal(&r.core, &admit(msg)).await,
            RunState::Completed
        );
    }
    let rec = seen.lock().unwrap()[1].clone();
    assert!(rec.0.is_none() && rec.1.contains("previous answer"));
    let st = &r.core.store;
    let hs = st.list_context_handoffs(&r.thread).unwrap();
    assert_eq!(hs[0].strategy, ContextHandoffStrategy::OverflowRotation);
    let has = |n| st.latest_custom_event_seq(&r.thread, n).unwrap().is_some();
    assert!(has("engine.session_rotated") && has("context.handoff"));
    let bg = json!({"taskId": "bg-1"});
    st.note_thread_event(&r.thread, "background.task.started", bg)
        .unwrap();
    let err = |id: &str| st.run(id).unwrap().error.unwrap();
    let r3 = admit("overflow");
    assert_eq!(until_terminal(&r.core, &r3).await, RunState::Failed);
    assert!(err(&r3).contains("Background work is still running"));
    let ses = st.engine_session(&r.thread).unwrap();
    assert_eq!(ses.as_deref(), Some("s-1"));
    let r4 = admit(&"x".repeat(100_002));
    assert_eq!(until_terminal(&r.core, &r4).await, RunState::Failed);
    assert!(err(&r4).contains("exceed this model's context window (50000 tokens)."));
}

#[tokio::test]
async fn has_active_background_work_propagates_store_error_instead_of_false() {
    let cb: ScriptCb = Arc::new(|_, _| tokio::spawn(async {}));
    let r = make_rig("script", cb).await;
    r.core
        .store
        .writer_for_test()
        .execute_batch("DROP TABLE thread_events")
        .unwrap();
    assert!(has_active_background_work(&r.core.store, &r.thread).is_err());
}
