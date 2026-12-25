use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, CHIEF_COMMS_MODE_EVENT, CHIEF_EMPTY_NOTICE_EVENT,
    CHIEF_INTERNAL_TEXT_EVENT, CHIEF_MESSAGE_EVENT, CHIEF_SILENT_HANDOFF_EVENT,
    ChiefCommsDowngradeReason, ChiefCommsMode, CrewGlobalSettings, CrewThreadMode,
    EngineCapabilities, EngineTier, ModelSelection, PermissionMode, Run, RunState, Thread,
    WorkspaceSetup,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::tool_tests::binding_for;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::conversation::runs::result::{RESULT_EVENT, ResultRequest};
use crate::crew::channel_runner::tests::{TempDir, stub_core};
use crate::crew::channel_wake::BotWakeOutcome;
use crate::error::Result as CoreResult;
use crate::testing::library;

type ScriptFn = Box<dyn FnOnce(RunSpec, mpsc::Sender<EngineEvent>) + Send>;

struct ScriptedDriver {
    id: String,
    mcp: bool,
    scripts: Arc<Mutex<VecDeque<ScriptFn>>>,
}

impl ScriptedDriver {
    fn new(id: &str, mcp: bool) -> Arc<Self> {
        Arc::new(Self {
            id: id.into(),
            mcp,
            scripts: Default::default(),
        })
    }

    fn push(&self, f: impl FnOnce(RunSpec, mpsc::Sender<EngineEvent>) + Send + 'static) {
        self.scripts.lock().unwrap().push_back(Box::new(f));
    }

    fn push_ok(&self, f: impl FnOnce(RunSpec, &mpsc::Sender<EngineEvent>) + Send + 'static) {
        self.push(move |spec, tx| {
            f(spec, &tx);
            let _ = tx.try_send(EngineEvent::Finished(EngineOutcome::Completed));
        });
    }
}

#[async_trait]
impl EngineDriver for ScriptedDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: self.id.clone(),
            name: self.id.clone(),
            tier: EngineTier::Native,
            capabilities: EngineCapabilities {
                mcp: self.mcp,
                resume: true,
                permission_modes: PermissionMode::ALL.to_vec(),
                ..Default::default()
            },
        }
    }
    fn family(&self) -> String {
        self.id.clone()
    }
    fn compaction_route(&self) -> crate::agents::context_recovery::CompactionRoute {
        crate::agents::context_recovery::CompactionRoute::native_auto("scripted")
    }
    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: std::env::current_exe().ok(),
            auth: Some(AuthState::LoggedIn),
            ..Default::default()
        }
    }
    async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }
    async fn start_run(
        &self,
        spec: RunSpec,
        ev: mpsc::Sender<EngineEvent>,
    ) -> CoreResult<RunHandle> {
        let f = self.scripts.lock().unwrap().pop_front().expect("script");
        Ok(RunHandle {
            cancel: CancellationToken::new(),
            task: tokio::spawn(async move { f(spec, ev) }),
            input: None,
            control: None,
        })
    }
}

fn send_text(tx: &mpsc::Sender<EngineEvent>, id: &str, delta: impl Into<String>, end: bool) {
    let _ = tx.try_send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
        message_id: id.into(),
        role: "assistant".into(),
    }));
    let _ = tx.try_send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
        message_id: id.into(),
        delta: delta.into(),
    }));
    if end {
        let _ = tx.try_send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
            message_id: id.into(),
        }));
    }
}

fn send_tool(tx: &mpsc::Sender<EngineEvent>, id: &str, name: &str) {
    let _ = tx.try_send(EngineEvent::Agui(AgUiEvent::ToolCallStart {
        tool_call_id: id.into(),
        tool_call_name: name.into(),
    }));
}

fn tell(core: &Core, t: &Thread, run_id: &str, kind: &str, msg: &str) {
    core.crew_tell_user_tool(
        &binding_for(t, run_id),
        &json!({ "kind": kind, "message": msg }),
    )
    .unwrap();
}

struct Live {
    _data: TempDir,
    proj: TempDir,
    core: Arc<Core>,
    mcp: Arc<ScriptedDriver>,
    project_id: String,
}

impl Live {
    async fn open() -> Self {
        let (data, proj) = (TempDir::new(), TempDir::new());
        let core = stub_core(&data, Vec::new());
        core.mcp.bind_host(&core);
        let lib = library(&data.path().join("library"));
        core.workspace
            .setup(WorkspaceSetup {
                url: None,
                adopt_path: Some(lib.to_string_lossy().into()),
            })
            .await
            .unwrap();
        let mcp = ScriptedDriver::new("claude-script", true);
        core.engines.register(mcp.clone());
        let project_id = super::tests::ready_project(&core, &proj);
        Self {
            _data: data,
            proj,
            core,
            mcp,
            project_id,
        }
    }

    fn set_mode(&self, tid: &str, m: ChiefCommsMode) {
        self.core.set_thread_chief_comms_mode(tid, Some(m)).unwrap();
    }

    fn thread_with(&self, eng: &str, rel: Option<&str>, to: bool) -> Thread {
        let t = self
            .core
            .store
            .create_thread(crate::store::NewThread {
                project_id: self.project_id.clone(),
                title: eng.into(),
                engine: eng.into(),
                model: None,
                cwd: self.proj.path().to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: rel.map(str::to_owned),
                scratch: false,
            })
            .unwrap();
        if to {
            self.set_mode(&t.id, ChiefCommsMode::ToolOnly);
        }
        t
    }

    fn thread(&self, eng: &str) -> Thread {
        self.thread_with(eng, None, true)
    }

    fn on_turn(
        &self,
        t: &Thread,
        f: impl FnOnce(&Core, &Thread, RunSpec, &mpsc::Sender<EngineEvent>) + Send + 'static,
    ) {
        let (core, t) = (Arc::clone(&self.core), t.clone());
        self.mcp.push_ok(move |spec, tx| f(&core, &t, spec, tx));
    }

    async fn wait<T>(&self, mut check: impl FnMut() -> Option<T>) -> T {
        let mut rx = self.core.store.subscribe_run_changes();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(val) = check() {
                    return val;
                }
                let _ = rx.changed().await;
            }
        })
        .await
        .expect("timed out")
    }

    async fn wait_run(&self, id: &str) -> Run {
        self.wait(|| {
            let r = self.core.store.run(id).unwrap();
            r.state.is_terminal().then_some(r)
        })
        .await
    }

    async fn wait_idle(&self, tid: &str, min_runs: i64) -> Run {
        let s = &self.core.store;
        self.wait(|| {
            (s.run_count(tid).unwrap() >= min_runs
                && s.thread(tid).unwrap().active_run.is_none()
                && s.list_queue(tid).unwrap().is_empty())
            .then(|| s.latest_run(tid).unwrap())
            .flatten()
            .filter(|r| r.state.is_terminal())
        })
        .await
    }

    async fn run_on(&self, tid: &str, text: &str) -> Run {
        let id = self.core.runs.admit(tid, text, "user").unwrap().id;
        self.wait_run(&id).await
    }

    async fn run_ok(&self, tid: &str, text: &str) -> Run {
        let r = self.run_on(tid, text).await;
        assert_eq!(r.state, RunState::Completed, "err={:?}", r.error);
        r
    }

    async fn assert_mode(&self, tid: &str, text: &str, mode: ChiefCommsMode) {
        assert_eq!(self.run_ok(tid, text).await.chief_comms_mode, Some(mode));
    }

    fn custom(&self, tid: &str, name: &str) -> Vec<Value> {
        self.core
            .store
            .events_after(tid, 0, 500)
            .unwrap()
            .into_iter()
            .filter_map(|r| match r.event {
                AgUiEvent::Custom { name: n, value } if n == name => Some(value),
                _ => None,
            })
            .collect()
    }

    fn has_msg(&self, tid: &str, needle: &str) -> bool {
        self.core
            .store
            .thread_messages(tid, 50)
            .unwrap()
            .iter()
            .any(|m| m.text.contains(needle))
    }

    fn audits(&self, tid: &str, action: &str) -> Vec<orbyn_contracts::AuditEvent> {
        self.core
            .store
            .list_audit_by_action(action, Some(tid), 10)
            .unwrap()
    }

    fn audit_n(&self, tid: &str, action: &str) -> usize {
        self.audits(tid, action).len()
    }
}

#[tokio::test]
async fn quiet_chief_runtime_modes_scratchpad_settlement_and_guards() {
    let f = Live::open().await;
    let s = &f.core.store;

    // 1. Run start mode snapshot, session-loss retry idempotency, /compact exclusion, downgrade.
    let (to, st) = (ChiefCommsMode::ToolOnly, ChiefCommsMode::Standard);
    let t_mode = f.thread("claude-script");
    let (c_flip, id_flip) = (Arc::clone(&f.core), t_mode.id.clone());
    f.mcp.push(move |_, tx| {
        let _ = tx.try_send(EngineEvent::Session("sess-1".into()));
        c_flip
            .set_thread_chief_comms_mode(&id_flip, Some(st))
            .unwrap();
        let _ = tx.try_send(EngineEvent::Finished(EngineOutcome::SessionLost));
    });
    f.on_turn(&t_mode, |c, t, s, _| {
        assert!(s.prompt.contains("User communication (`tool_only` mode"));
        tell(c, t, &s.run_id, "final", "Recovered cleanly.");
    });
    f.assert_mode(&t_mode.id, "do task", to).await;
    let me = f.custom(&t_mode.id, CHIEF_COMMS_MODE_EVENT);
    assert_eq!((me.len(), &me[0]["mode"]), (1, &json!("tool_only")));

    f.set_mode(&t_mode.id, to);
    f.mcp.push_ok(|_, _| {});
    f.assert_mode(&t_mode.id, "/compact", st).await;
    assert_eq!(f.custom(&t_mode.id, CHIEF_COMMS_MODE_EVENT).len(), 1);

    let no_mcp_drv = ScriptedDriver::new("nomcp-script", false);
    f.core.engines.register(no_mcp_drv.clone());
    let no_mcp = f.thread("nomcp-script");
    no_mcp_drv.push_ok(|_, tx| send_text(tx, "m1", "Standard answer", true));
    f.assert_mode(&no_mcp.id, "hello", st).await;
    let down = f.custom(&no_mcp.id, CHIEF_COMMS_MODE_EVENT);
    let reason = serde_json::to_value(ChiefCommsDowngradeReason::EngineWithoutMcp).unwrap();
    assert_eq!((down.len(), &down[0]["downgradeReason"]), (1, &reason));

    // 2. Case 1: scratchpad isolation + LinkCollector & M20 ResultRequest only from tell_user.
    let lead = f.thread("claude-script");
    f.on_turn(&lead, |c, t, spec, tx| {
        let _ = tx.try_send(EngineEvent::Agui(AgUiEvent::ReasoningMessageStart {
            message_id: "r1".into(),
            role: "assistant".into(),
        }));
        send_text(
            tx,
            "raw-1",
            "Scratchpad https://github.com/acme/app/pull/999 ```json\n{\"answer\":\"decoy\"}\n```",
            true,
        );
        send_tool(tx, "tc-1", "Read");
        tell(
            c,
            t,
            &spec.run_id,
            "final",
            "Shipped https://github.com/acme/app/pull/42\n```json\n{\"answer\":\"real\"}\n```",
        );
    });
    let schema = json!({
        "type": "object", "properties": { "answer": { "type": "string" } },
        "required": ["answer"], "additionalProperties": false
    });
    let req = ResultRequest::from_body(Some(schema), None).unwrap();
    let r1 = f
        .core
        .runs
        .admit_with_result(&lead.id, "ship it", &[], "user", req)
        .unwrap();
    let r = f.wait_run(&r1.id).await;
    assert_eq!(
        (r.state, r.chief_silent_handoff),
        (RunState::Completed, false)
    );
    let c1_int = f.custom(&lead.id, CHIEF_INTERNAL_TEXT_EVENT);
    assert!(
        c1_int
            .iter()
            .any(|v| v["text"].as_str().unwrap().contains("Scratchpad"))
    );
    assert!(
        !f.has_msg(&lead.id, "Scratchpad")
            && !f.has_msg(&lead.id, "decoy")
            && f.has_msg(&lead.id, "pull/42")
    );
    let links = f.core.list_link_suggestions(&lead.id).unwrap();
    assert_eq!(
        (links.len(), links[0].target_key.as_str()),
        (1, "acme/app#42")
    );
    assert_eq!(
        f.custom(&lead.id, RESULT_EVENT),
        vec![json!({ "ok": true, "value": { "answer": "real" } })]
    );

    // 3. Case 2: fast-worker pending wake batch -> silent handoff, exempt from NO_REPLY.
    f.on_turn(&lead, |c, t, spec, _| {
        let mut reg = c.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&t.id, &spec.run_id, "task-fast");
        let tr = reg.wake.on_bot_settled(
            &t.id,
            BotWakeOutcome {
                bot_id: "builder".into(),
                bot_name: "Builder".into(),
                task_id: "task-fast".into(),
                status: "Done".into(),
                review_notice: None,
                summary: Some("Done".into()),
                error: None,
            },
            5,
        );
        assert!(tr.ready.is_none());
    });
    f.on_turn(&lead, |c, t, s, _| {
        tell(c, t, &s.run_id, "final", "Builder finished.");
    });
    assert!(
        f.run_ok(&lead.id, "delegate fast")
            .await
            .chief_silent_handoff
    );
    let ho = f.custom(&lead.id, CHIEF_SILENT_HANDOFF_EVENT);
    assert_eq!((ho.len(), &ho[0]["activeWorkers"]), (1, &json!(0)));
    assert_eq!(
        (&ho[0]["pendingWakeBatches"], &ho[0]["delegatedBots"]),
        (&json!(1), &json!(["builder"]))
    );
    assert_eq!(f.audit_n(&lead.id, "crew.chief_comms.silent_handoff"), 1);
    let _ = f.wait_idle(&lead.id, 3).await;

    // 4. Case 3: redacted post-tool fallback promotion on t_fb.
    let t_fb = f.thread("claude-script");
    let raw_gh = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8");
    let gh_c = raw_gh.clone();
    f.mcp.push_ok(move |_, tx| {
        send_text(tx, "pre", "PRE_TOOL_DRAFT_MUST_NOT_PROMOTE", true);
        send_tool(tx, "tc-1", "Read");
        send_text(
            tx,
            "post",
            format!("Post-tool answer {gh_c} https://github.com/acme/app/issues/77"),
            true,
        );
    });
    let r_fb = f.run_ok(&t_fb.id, "answer me").await;
    let cm = f.custom(&t_fb.id, CHIEF_MESSAGE_EVENT);
    assert_eq!(
        (cm.len(), &cm[0]["kind"], &cm[0]["fallbackReason"]),
        (1, &json!("fallback"), &json!("omitted_comms_tool"))
    );
    let fb_id = format!("chief-msg-{}-fallback", r_fb.id);
    assert_eq!(cm[0]["messageId"], fb_id);
    assert!(
        !f.has_msg(&t_fb.id, "PRE_TOOL_DRAFT_MUST_NOT_PROMOTE")
            && !f.has_msg(&t_fb.id, &raw_gh)
            && f.has_msg(&t_fb.id, "[redacted]")
    );
    let fb_links = f.core.list_link_suggestions(&t_fb.id).unwrap();
    assert!(fb_links.iter().any(|l| l.target_key == "acme/app#77"));
    let fb_audits = f.audits(&t_fb.id, "crew.chief_comms.fallback");
    assert_eq!(fb_audits.len(), 1);
    assert!(!fb_audits[0].detail.to_string().contains("Post-tool answer"));

    // 5. Case 4 (1-shot bounded nudge + empty notice) & Case 5 (failed run skips fallback).
    let t2 = f.thread("claude-script");
    f.mcp.push_ok(|_, tx| {
        send_text(tx, "pre", "checking...", false);
        send_tool(tx, "tc1", "Read");
    });
    f.mcp
        .push_ok(|spec, _| assert!(spec.user_prompt.starts_with("<crew-chief-nudge ")));
    let n1 = f.core.runs.admit(&t2.id, "hello", "user").unwrap();
    let nudge_run = f.wait_idle(&t2.id, 2).await;
    assert_eq!(s.run_count(&t2.id).unwrap(), 2);
    assert!(s.run(&n1.id).unwrap().chief_silent_handoff);
    assert!(s.run_is_crew_note(&nudge_run.id).unwrap() && !nudge_run.chief_silent_handoff);
    assert_eq!(f.audit_n(&t2.id, "crew.chief_comms.empty_nudge"), 1);
    let notices = f.custom(&t2.id, CHIEF_EMPTY_NOTICE_EVENT);
    assert_eq!(notices.len(), 1);
    let notice_msg = notices[0]["message"].as_str().unwrap();
    assert!(notice_msg.contains("Open Activity"));

    // 6. M1: queued human follow-up prevents stale Case-4 nudge.
    let t_q = f.thread("claude-script");
    f.on_turn(&t_q, |c, t, _, _| {
        c.store
            .enqueue(&t.id, "queued follow-up", &[], &ModelSelection::default())
            .unwrap();
    });
    f.on_turn(&t_q, |c, t, spec, _| {
        assert_eq!(spec.user_prompt, "queued follow-up");
        tell(c, t, &spec.run_id, "final", "Handled queued.");
    });
    let _ = f.core.runs.admit(&t_q.id, "first", "user").unwrap();
    let _ = f.wait_idle(&t_q.id, 2).await;
    assert_eq!(f.audit_n(&t_q.id, "crew.chief_comms.empty_nudge"), 0);
    assert_eq!(s.run_count(&t_q.id).unwrap(), 2);
    assert!(f.has_msg(&t_q.id, "Handled queued."));

    // 7. Case 5: failed run flushes scratchpad, skips fallback, preserves prior tell_user.
    let (c_err, t2_c) = (Arc::clone(&f.core), t2.clone());
    f.mcp.push(move |spec, tx| {
        tell(&c_err, &t2_c, &spec.run_id, "update", "Started check");
        send_text(&tx, "err-scratch", "unfinished scratch", false);
        let _ = tx.try_send(EngineEvent::Finished(EngineOutcome::Failed("boom".into())));
    });
    let failed = f.run_on(&t2.id, "run failing").await;
    assert_eq!(failed.state, RunState::Failed);
    let t2_int = f.custom(&t2.id, CHIEF_INTERNAL_TEXT_EVENT);
    assert!(
        t2_int
            .iter()
            .any(|v| v["internalMessageId"] == "err-scratch" && v["done"] == true)
    );
    assert_eq!(f.audit_n(&t2.id, "crew.chief_comms.fallback"), 0);
    assert_eq!(s.run_count(&t2.id).unwrap(), 3);
    assert!(f.has_msg(&t2.id, "Started check"));

    // 8. M3: Global ToolOnly must NOT emit crew.chief_comms_mode onto subagent or Solo runs.
    let g = CrewGlobalSettings {
        chief_comms_mode: Some(to),
        ..Default::default()
    };
    s.save_crew_global_settings(&g, "tester").unwrap();
    let sub = f.thread_with("claude-script", Some("subagent"), false);
    let solo = f.thread_with("claude-script", None, false);
    s.set_crew_thread_mode(&solo.id, CrewThreadMode::Solo)
        .unwrap();
    for (tid, actor) in [(&sub.id, "system:subagent"), (&solo.id, "user")] {
        f.mcp.push_ok(|_, tx| send_text(tx, "s1", "ok", true));
        let id = f.core.runs.admit(tid, "ping", actor).unwrap().id;
        let r = f.wait_run(&id).await;
        assert_eq!(r.state, RunState::Completed);
        assert_eq!(r.chief_comms_mode, Some(st));
        assert!(f.custom(tid, CHIEF_COMMS_MODE_EVENT).is_empty());
    }

    // 9. Case 3 fail-closed redaction refuses unredacted promotion and emits empty notice.
    s.set_setting("redaction", "{not-json").unwrap();
    f.mcp
        .push_ok(|_, tx| send_text(tx, "m", "UNREDACTED_SECRET_BODY", true));
    let _ = f.run_ok(&t_fb.id, "second").await;
    assert!(!f.has_msg(&t_fb.id, "UNREDACTED_SECRET_BODY"));
    assert_eq!(f.custom(&t_fb.id, CHIEF_EMPTY_NOTICE_EVENT).len(), 1);
    f.core.runs.shutdown().await;
}
