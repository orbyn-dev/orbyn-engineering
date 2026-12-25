//! Shared async driver, MCP, Voice, and Store harness for Quiet Chief E2E tests (`#4668` / `#4677`).

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, ChiefCommsMode, CrewBotRole, EngineCapabilities, EngineTier,
    PermissionMode, Run, Thread, VoiceConfig, WorkspaceSetup,
};
use orbyn_voice::live::{
    FakeLiveTalkerBackend, FakeLiveTalkerHandle, LiveTalkerProvider as VoiceLiveProvider,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::tests::ready_project;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::{Core, CoreConfig};
use crate::crew::TELL_USER_TOOL;
use crate::crew::channel_runner::tests::{TempDir, test_bot, test_profile};
use crate::error::Result as CoreResult;
use crate::plugins::voice::{LiveTalkerStartRequest, VoiceService};
use crate::store::{NewThread, Store, search::SearchScope};
use crate::testing::library;

type BoxFut = Pin<Box<dyn Future<Output = ()> + Send>>;
type Script =
    Box<dyn FnOnce(RunSpec, mpsc::Sender<EngineEvent>, CancellationToken) -> BoxFut + Send>;

pub(super) struct E2eDriver(Arc<Mutex<VecDeque<Script>>>);

impl E2eDriver {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self(Default::default()))
    }
    pub(super) fn push<F, Fut>(&self, f: F)
    where
        F: FnOnce(RunSpec, mpsc::Sender<EngineEvent>, CancellationToken) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.0
            .lock()
            .unwrap()
            .push_back(Box::new(move |s, tx, c| Box::pin(f(s, tx, c))));
    }
}

#[async_trait]
impl EngineDriver for E2eDriver {
    fn descriptor(&self) -> EngineDescriptor {
        let caps = EngineCapabilities {
            mcp: true,
            resume: true,
            permission_modes: PermissionMode::ALL.to_vec(),
            ..Default::default()
        };
        EngineDescriptor {
            id: "claude-e2e".into(),
            name: "claude-e2e".into(),
            tier: EngineTier::Native,
            capabilities: caps,
        }
    }
    fn family(&self) -> String {
        "claude-e2e".into()
    }
    fn compaction_route(&self) -> crate::agents::context_recovery::CompactionRoute {
        crate::agents::context_recovery::CompactionRoute::native_auto("e2e")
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
    async fn start_run(&self, s: RunSpec, tx: mpsc::Sender<EngineEvent>) -> CoreResult<RunHandle> {
        let f = self.0.lock().unwrap().pop_front().expect("script");
        let cancel = CancellationToken::new();
        let child = cancel.clone();
        Ok(RunHandle {
            cancel,
            task: tokio::spawn(async move { f(s, tx, child).await }),
            input: None,
            control: None,
        })
    }
}

pub(super) async fn mcp_tell(
    c: &Core,
    spec: &RunSpec,
    kind: &str,
    msg: &str,
    refs: &[&str],
) -> Value {
    let tok = spec.mcp_url.as_deref().unwrap().rsplit('/').next().unwrap();
    let list_req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let listed = c.mcp.handle(tok, &list_req).await.unwrap().unwrap();
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == TELL_USER_TOOL));
    let mut args = json!({ "kind": kind, "message": msg });
    if !refs.is_empty() {
        args["worker_refs"] = json!(refs);
    }
    let call_req = json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": TELL_USER_TOOL, "arguments": args }
    });
    let resp = c.mcp.handle(tok, &call_req).await.unwrap().unwrap();
    assert!(resp.get("error").is_none() && resp["result"]["isError"] != true);
    serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

pub(super) fn agui(tx: &mpsc::Sender<EngineEvent>, ev: AgUiEvent) {
    let _ = tx.try_send(EngineEvent::Agui(ev));
}

pub(super) fn finish(tx: &mpsc::Sender<EngineEvent>, out: EngineOutcome) {
    let _ = tx.try_send(EngineEvent::Finished(out));
}

pub(super) fn scratch(tx: &mpsc::Sender<EngineEvent>, id: &str, delta: &str, end: bool) {
    let mid = id.to_owned();
    agui(
        tx,
        AgUiEvent::TextMessageStart {
            message_id: mid.clone(),
            role: "assistant".into(),
        },
    );
    agui(
        tx,
        AgUiEvent::TextMessageContent {
            message_id: mid.clone(),
            delta: delta.into(),
        },
    );
    if end {
        agui(tx, AgUiEvent::TextMessageEnd { message_id: mid });
    }
}

pub(super) async fn wait_live(live: &FakeLiveTalkerHandle, needle: &str) {
    let mut rx = live.subscribe_activity();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !live.sent_texts().iter().any(|t| t.contains(needle)) {
            rx.changed().await.expect("live talker");
        }
    })
    .await
    .unwrap_or_else(|_| panic!("missing '{needle}' in {:?}", live.sent_texts()));
}

pub(super) async fn wait_store<T>(core: &Core, mut check: impl FnMut() -> Option<T>) -> T {
    let mut rx = core.store.subscribe_run_changes();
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

pub(super) async fn wait_run_terminal(core: &Core, id: &str) -> Run {
    wait_store(core, || {
        let r = core.store.run(id).unwrap();
        r.state.is_terminal().then_some(r)
    })
    .await
}

pub(super) async fn wait_thread_idle(core: &Core, tid: &str, min_runs: i64) -> Run {
    let s = &core.store;
    wait_store(core, || {
        (s.run_count(tid).unwrap() >= min_runs
            && s.thread(tid).unwrap().active_run.is_none()
            && s.list_queue(tid).unwrap().is_empty())
        .then(|| s.latest_run(tid).unwrap())
        .flatten()
        .filter(|r| r.state.is_terminal())
    })
    .await
}

pub(super) fn custom_events(core: &Core, tid: &str, name: &str) -> Vec<Value> {
    core.store
        .events_after(tid, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|r| match r.event {
            AgUiEvent::Custom { name: n, value } if n == name => Some(value),
            _ => None,
        })
        .collect()
}

pub(super) fn assert_zero_leak(
    s: &Store,
    tid: &str,
    rids: &[&str],
    public: &str,
    canaries: &[&str],
) {
    let scope = SearchScope {
        thread_id: Some(tid.into()),
        ..Default::default()
    };
    assert_eq!(s.search_messages(public, &scope).unwrap().hits.len(), 1);
    let msgs = s.thread_messages(tid, 100).unwrap();
    let (tr, _) = s.transcript_messages(tid, 100).unwrap();
    let handoff = s.recovery_handoff(tid).unwrap();
    assert!(msgs.iter().any(|m| m.text.contains(public)));
    assert!(tr.iter().any(|m| m.text.contains(public)) && handoff.contains(public));
    for c in canaries {
        assert!(s.search_messages(c, &scope).unwrap().hits.is_empty(), "{c}");
        assert!(msgs.iter().all(|m| !m.text.contains(c)), "{c}");
        assert!(tr.iter().all(|m| !m.text.contains(c)), "{c}");
        assert!(!handoff.contains(c), "{c}");
        for rid in rids {
            assert!(
                s.run_messages(rid, 50)
                    .unwrap()
                    .iter()
                    .all(|m| !m.text.contains(c)),
                "{c}"
            );
        }
    }
}

pub(super) fn mk_thread(
    s: &Store,
    pid: &str,
    cwd: &str,
    parent: Option<&str>,
    rel: Option<&str>,
) -> Thread {
    s.create_thread(NewThread {
        project_id: pid.into(),
        title: "Quiet Chief E2E".into(),
        engine: "claude-e2e".into(),
        model: None,
        cwd: cwd.into(),
        worktree: None,
        skill_profile: None,
        parent_thread_id: parent.map(str::to_owned),
        relation: rel.map(str::to_owned),
        scratch: false,
    })
    .unwrap()
}

pub(super) struct Harness {
    _data: TempDir,
    _proj: TempDir,
    pub(super) core: Arc<Core>,
    pub(super) drv: Arc<E2eDriver>,
    pub(super) lead: Thread,
    pub(super) live: FakeLiveTalkerHandle,
}

impl Harness {
    pub(super) async fn open() -> Self {
        let (data, proj) = (TempDir::new(), TempDir::new());
        let mut cfg = CoreConfig::new(data.path().join("data"), "http://127.0.0.1:1".into());
        cfg.engines.lookup_latest = false;
        cfg.engines.claude_program = "orbyn-test-no-such-claude".into();
        cfg.engines.codex_program = "orbyn-test-no-such-codex".into();
        cfg.engines.known_engine_ids = Some(Vec::new());
        (cfg.crew_preview, cfg.crew_confine_workers) = (true, false);
        let mut raw = Core::open(cfg).unwrap();
        let tts = Arc::new(orbyn_voice::tts::FakeTtsEngine::new());
        raw.voice = Arc::new(VoiceService::new_with_tts(&data.path().join("data"), tts));
        let core = Arc::new(raw);
        core.runs.ensure_crew_bound(&core);
        core.mcp.bind_host(&core);
        let lib = library(&data.path().join("library"));
        let adopt = Some(lib.to_string_lossy().into());
        let setup = WorkspaceSetup {
            url: None,
            adopt_path: adopt,
        };
        core.workspace.setup(setup).await.unwrap();
        let drv = E2eDriver::new();
        core.engines.register(drv.clone());
        let pid = ready_project(&core, &proj);
        let mut rev = test_bot(BotEffort::Default);
        (rev.id, rev.name, rev.role) =
            ("reviewer".into(), "Reviewer".into(), CrewBotRole::Reviewer);
        let mut prof = test_profile(&pid, test_bot(BotEffort::Default));
        prof.roster.push(rev);
        core.store
            .save_project_crew_profile(&prof, "tester")
            .unwrap();
        let cwd = proj.path().to_string_lossy().into_owned();
        let lead = mk_thread(&core.store, &pid, &cwd, None, None);
        core.set_thread_chief_comms_mode(&lead.id, Some(ChiefCommsMode::ToolOnly))
            .unwrap();
        let vc = VoiceConfig {
            enabled: true,
            tts_replies: true,
            ..Default::default()
        };
        core.set_voice_config(vc).unwrap();
        let (backend, live) = FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
        let req = LiveTalkerStartRequest {
            thread_id: Some(lead.id.clone()),
            ..Default::default()
        };
        core.start_live_talker_with_backend(req, Box::new(backend))
            .await
            .unwrap();
        Self {
            _data: data,
            _proj: proj,
            core,
            drv,
            lead,
            live,
        }
    }

    pub(super) async fn wait_run(&self, id: &str) -> Run {
        wait_run_terminal(&self.core, id).await
    }

    pub(super) async fn admit_wait(&self, prompt: &str) -> Run {
        let r = self.core.runs.admit(&self.lead.id, prompt, "user").unwrap();
        self.wait_run(&r.id).await
    }

    pub(super) async fn wake_wait(&self, bot: &str, body: &str, min_runs: i64) -> Run {
        let xml = format!(
            "<crew-bot-results><bot id=\"{bot}\" status=\"Done\">{body}</bot></crew-bot-results>"
        );
        self.core
            .runs
            .enqueue_crew_note(&self.lead.id, &xml, &[])
            .unwrap();
        wait_thread_idle(&self.core, &self.lead.id, min_runs).await
    }

    pub(super) fn custom(&self, tid: &str, name: &str) -> Vec<Value> {
        custom_events(&self.core, tid, name)
    }

    pub(super) fn has_custom(&self, tid: &str, name: &str, pred: impl Fn(&Value) -> bool) -> bool {
        self.custom(tid, name).iter().any(pred)
    }

    pub(super) fn has_ev(&self, rid: &str, pred: impl Fn(&AgUiEvent) -> bool) -> bool {
        let rows = self.core.store.events_after(&self.lead.id, 0, 500).unwrap();
        rows.iter()
            .any(|r| r.run_id.as_deref() == Some(rid) && pred(&r.event))
    }

    pub(super) fn audit_n(&self, action: &str) -> usize {
        let rows = self
            .core
            .store
            .list_audit_by_action(action, Some(&self.lead.id), 10);
        rows.unwrap().len()
    }

    pub(super) async fn shutdown(self) {
        let _ = self.core.stop_live_talker().await;
        self.core.runs.shutdown().await;
    }
}
