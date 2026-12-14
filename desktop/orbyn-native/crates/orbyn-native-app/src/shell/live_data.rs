//! Live `orbynd` snapshot hydration, action dispatchers, and multiplexed `/api/stream`
//! SSE forwarding for `orbyn-native-app`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use orbyn_contracts::*;
use orbyn_native_client::sse::*;
use orbyn_native_client::{
    ClientError, OrbyndClient, OrbyndSupervisor, api::CrossProviderModelCatalog,
};
use tokio::{runtime::Runtime, sync::mpsc, task::JoinSet};

use super::*;

/// Full initial snapshot hydrated concurrently from `orbynd` upon connection or `Refresh`.
#[derive(Debug, Clone, Default)]
pub struct LiveSnapshot {
    pub info: Option<ServerInfo>,
    pub workspace: Option<WorkspaceStatus>,
    pub projects: Vec<Project>,
    pub threads: Vec<Thread>,
    pub model_catalog: CrossProviderModelCatalog,
    pub pending_approvals: Vec<Approval>,
    pub crew_settings: Option<CrewGlobalSettings>,
    pub crew_projects: Option<CrewDashboardProjects>,
    pub crew_profiles: BTreeMap<String, ProjectCrewProfile>,
    pub crew_needs_you: Option<NeedsYouList>,
    pub pulls: Option<PullList>,
    pub issues: Option<IssueList>,
    pub usage: Option<UsageReport>,
    pub limits: Option<LimitsOverview>,
    pub skills_status: Option<SkillPackStatus>,
    pub skill_profiles: Vec<SkillProfile>,
    pub warnings: Vec<String>,
}

/// Full per-thread payload hydrated concurrently on `ShellAction::LoadThread`.
#[derive(Debug, Clone)]
pub struct ThreadHydration {
    pub thread_id: String,
    pub thread: Option<Thread>,
    pub messages: Vec<ThreadMessage>,
    pub items: Vec<ThreadItemRecord>,
    pub session_plan: Option<SessionPlanState>,
    pub vcs_status: Option<VcsStatus>,
    pub diff: Vec<FileDiff>,
    pub bots: Option<ThreadBotsResponse>,
    pub warnings: Vec<String>,
}

/// Outbound UI/shell actions dispatched asynchronously to the live `orbynd` worker.
#[derive(Debug, Clone)]
pub enum ShellAction {
    Refresh,
    LoadThread {
        thread_id: String,
    },
    CreateThread {
        project_id: String,
        title: Option<String>,
        provider_id: String,
        model_id: Option<String>,
        effort: Option<String>,
    },
    SendTurn {
        thread_id: String,
        text: String,
        provider_id: Option<String>,
        model_id: Option<String>,
        effort: Option<String>,
        attachment_ids: Vec<String>,
    },
    CancelTurn {
        thread_id: String,
        run_id: Option<String>,
    },
    ResolveApproval {
        request_id: String,
        approved: bool,
        remember: bool,
        feedback: Option<String>,
    },
    LoadExplorer {
        thread_id: Option<String>,
        project_id: Option<String>,
        worktree_id: Option<String>,
        path: Option<String>,
    },
    ReadFile {
        thread_id: Option<String>,
        project_id: Option<String>,
        worktree_id: Option<String>,
        path: String,
    },
    SaveCrewSetup {
        project_id: String,
        profile: Box<ProjectCrewProfile>,
    },
    SubscribeThread {
        thread_id: String,
    },
}

/// Inbound events emitted by the live `orbynd` worker to the GPUI shell.
#[derive(Debug, Clone)]
pub enum LiveDaemonEvent {
    Connected {
        endpoint: String,
        info: Box<ServerInfo>,
    },
    Disconnected {
        reason: String,
    },
    Hydrated {
        snapshot: Box<LiveSnapshot>,
    },
    ThreadLoaded {
        data: Box<ThreadHydration>,
    },
    ThreadCreated {
        thread: Box<Thread>,
    },
    TurnStarted {
        thread_id: String,
        run: Box<Run>,
    },
    TurnCancelled {
        thread_id: String,
        run_id: Option<String>,
    },
    ApprovalResolved {
        approval: Box<Approval>,
    },
    ExplorerLoaded {
        path: Option<String>,
        thread_entries: Vec<FileEntry>,
        tree: Option<ExplorerTree>,
    },
    FileLoaded {
        path: String,
        content: Option<FileContent>,
        explorer_file: Option<ExplorerFile>,
    },
    CrewSetupSaved {
        project_id: String,
        profile: Box<ProjectCrewProfile>,
    },
    StreamDelta {
        thread_id: String,
        run_id: Option<String>,
        message_id: String,
        delta: String,
        is_reasoning: bool,
    },
    StreamEvent {
        event: Box<StreamEvent>,
    },
    ActionFailed {
        action: String,
        error: String,
    },
}

/// Handle controlling a running live `orbynd` background worker. Dropping aborts the worker.
#[derive(Debug)]
pub struct LiveDaemonHandle {
    action_tx: mpsc::UnboundedSender<ShellAction>,
    abort_handle: tokio::task::AbortHandle,
}

impl LiveDaemonHandle {
    /// Enqueues a [`ShellAction`] for asynchronous execution by the live worker.
    pub fn send(&self, action: ShellAction) -> Result<(), String> {
        self.action_tx
            .send(action)
            .map_err(|_| "live daemon worker is no longer running".to_owned())
    }
    /// Returns a cloneable sender for dispatching [`ShellAction`]s from UI callbacks.
    pub fn action_sender(&self) -> mpsc::UnboundedSender<ShellAction> {
        self.action_tx.clone()
    }
    /// Aborts the background worker task immediately.
    pub fn abort(&self) {
        self.abort_handle.abort();
    }
}

impl Drop for LiveDaemonHandle {
    fn drop(&mut self) {
        self.abort_handle.abort();
    }
}

type Ev = LiveDaemonEvent;
type EvTx = mpsc::UnboundedSender<Ev>;
type ActRx = mpsc::UnboundedReceiver<ShellAction>;

#[derive(Clone)]
pub(crate) struct SessionCtx {
    pub(crate) client: OrbyndClient,
    pub(crate) info: Option<ServerInfo>,
    pub(crate) active_runs: Arc<Mutex<ActiveRunTracker>>,
    pub(crate) stream_state: Arc<Mutex<StreamSessionState>>,
    pub(crate) tx: EvTx,
}

impl SessionCtx {
    pub(crate) fn runs(&self) -> std::sync::MutexGuard<'_, ActiveRunTracker> {
        self.active_runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
    pub(crate) fn stream(&self) -> std::sync::MutexGuard<'_, StreamSessionState> {
        self.stream_state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
    pub(crate) fn fail(&self, act: &str, err: impl std::fmt::Display) {
        let _ = self.tx.send(Ev::ActionFailed {
            action: act.to_owned(),
            error: err.to_string(),
        });
    }
    pub(crate) fn emit<T>(&self, a: &str, r: Result<T, ClientError>, f: impl FnOnce(T) -> Ev) {
        match r {
            Ok(v) => {
                let _ = self.tx.send(f(v));
            }
            Err(e) => self.fail(a, e),
        }
    }
}

pub(crate) fn disc(tx: &EvTx, reason: String) {
    let _ = tx.send(Ev::Disconnected { reason });
}

/// Concurrently fetches the full workspace snapshot (including fresh `/api/info`) from `orbynd`.
pub async fn hydrate_snapshot(client: &OrbyndClient, info: Option<ServerInfo>) -> LiveSnapshot {
    let mut w = Vec::new();
    let r = tokio::join!(
        client.workspace_status(),
        client.list_projects(),
        client.list_threads(None, false),
        client.cross_provider_model_catalog(false),
        client.list_approvals(Some(ApprovalState::Pending)),
        client.crew_settings(),
        client.crew_home_projects(),
        client.crew_needs_you(),
        client.list_pulls(None, None, false),
        client.list_issues(None, None, None),
        client.usage_report(None, None),
        client.limits_overview(false),
        client.skills_status(),
        client.list_skill_profiles(),
        client.info(),
    );
    let projects = grab("projects", r.1, false, &mut w).unwrap_or_default();
    let futs = projects
        .iter()
        .map(|p| async { (p.id.clone(), client.crew_profile(&p.id).await) });
    let crew_profiles = futures_util::future::join_all(futs)
        .await
        .into_iter()
        .filter_map(|(id, r)| {
            grab(&format!("crew_profile({id})"), r, true, &mut w).map(|p| (id, p))
        })
        .collect();
    LiveSnapshot {
        info: r.14.ok().or(info),
        workspace: grab("workspace", r.0, false, &mut w),
        projects,
        threads: grab("threads", r.2, false, &mut w).unwrap_or_default(),
        model_catalog: grab("model_catalog", r.3, false, &mut w).unwrap_or_default(),
        pending_approvals: grab("pending_approvals", r.4, false, &mut w).unwrap_or_default(),
        crew_settings: grab("crew_settings", r.5, true, &mut w),
        crew_projects: grab("crew_projects", r.6, true, &mut w),
        crew_profiles,
        crew_needs_you: grab("crew_needs_you", r.7, true, &mut w),
        pulls: grab("pulls", r.8, false, &mut w),
        issues: grab("issues", r.9, true, &mut w),
        usage: grab("usage", r.10, false, &mut w),
        limits: grab("limits", r.11, false, &mut w),
        skills_status: grab("skills_status", r.12, false, &mut w),
        skill_profiles: grab("skill_profiles", r.13, false, &mut w).unwrap_or_default(),
        warnings: w,
    }
}

async fn execute_action(action: ShellAction, ctx: SessionCtx) {
    use self::ShellAction::*;
    use LiveDaemonEvent::*;
    let c = &ctx.client;
    match action {
        Refresh => {
            let _ = ctx.tx.send(Hydrated {
                snapshot: Box::new(hydrate_snapshot(c, ctx.info).await),
            });
        }
        LoadThread { thread_id } => {
            ensure_and_subscribe(&ctx, &thread_id).await;
            let _ = ctx.tx.send(ThreadLoaded {
                data: Box::new(load_thread_hydration(c, &thread_id).await),
            });
        }
        SubscribeThread { thread_id } => ensure_and_subscribe(&ctx, &thread_id).await,
        CreateThread {
            project_id: p,
            title,
            provider_id: e,
            model_id: m,
            effort,
        } => {
            let b = orbyn_contracts::CreateThread {
                project_id: (!p.is_empty()).then_some(p),
                engine: e,
                model: m,
                title,
                worktree: None,
                branch_name_seed: None,
                skill_profile: None,
                base_branch: None,
                effort,
                options: BTreeMap::new(),
            };
            ctx.emit("CreateThread", c.create_thread(&b).await, |t| {
                ThreadCreated {
                    thread: Box::new(t),
                }
            });
        }
        SendTurn {
            thread_id: tid,
            text,
            model_id: m,
            effort,
            attachment_ids,
            ..
        } => {
            ensure_and_subscribe(&ctx, &tid).await;
            let b = StartRun {
                prompt: text,
                attachment_ids,
                permission_mode: None,
                model: m,
                effort,
                options: BTreeMap::new(),
                result_schema: None,
                purpose: None,
            };
            match c.send_turn(&tid, &b).await {
                Ok(run) if ctx.runs().complete_pending(&tid, &run.id) => {
                    let id = run.id;
                    ctx.emit("CancelTurn", c.cancel_run(&id).await, |()| TurnCancelled {
                        thread_id: tid,
                        run_id: Some(id),
                    });
                }
                Ok(run) => {
                    let _ = ctx.tx.send(TurnStarted {
                        thread_id: tid,
                        run: Box::new(run),
                    });
                }
                Err(e) => {
                    ctx.runs().fail_pending(&tid);
                    ctx.fail("SendTurn", e);
                }
            }
        }
        CancelTurn {
            thread_id: tid,
            run_id,
        } => {
            let taken = ctx.runs().take_run_for_cancel(&tid);
            let r = match run_id.or(taken) {
                Some(rid) => c.cancel_run(&rid).await.map(|()| Some(rid)),
                None => c.force_stop_thread(&tid).await.map(|s| s.run_id),
            };
            ctx.emit("CancelTurn", r, |run_id| TurnCancelled {
                thread_id: tid,
                run_id,
            });
        }
        ResolveApproval {
            request_id: id,
            approved,
            remember,
            feedback,
        } => {
            let r = if approved {
                c.approve_request(&id, remember, feedback).await
            } else {
                c.deny_request(&id, feedback).await
            };
            ctx.emit("ResolveApproval", r, |a| ApprovalResolved {
                approval: Box::new(a),
            });
        }
        a @ (LoadExplorer { .. } | ReadFile { .. }) => run_fs(&ctx, a).await,
        SaveCrewSetup {
            project_id: pid,
            profile,
        } => {
            ctx.emit(
                "SaveCrewSetup",
                c.update_crew_profile(&pid, &profile).await,
                |p| CrewSetupSaved {
                    project_id: pid,
                    profile: Box::new(p),
                },
            );
        }
    }
}

fn forward_stream_event(evt: StreamEvent, ctx: &SessionCtx, js: &mut JoinSet<()>) -> bool {
    let sub = match &evt {
        StreamEvent::Hello(h) => {
            let t = ctx.stream().on_hello(&h.stream_id, &h.epoch);
            (!t.is_empty()).then(|| (h.stream_id.clone(), Some(h.epoch.clone()), t))
        }
        StreamEvent::Control(c) => ctx
            .stream()
            .on_control(&c.topic.as_topic_str(), c.kind)
            .map(|(s, e, sp)| (s, e, vec![sp])),
        _ => None,
    };
    if let Some((sid, ep, topics)) = sub {
        let cx = ctx.clone();
        js.spawn(async move { sub_topics(&cx, &sid, ep, topics).await });
    }
    match &evt {
        StreamEvent::CrewChannel {
            topic,
            seq: Some(s),
            ..
        } => ctx.stream().record_seq(topic, *s),
        StreamEvent::Thread {
            topic,
            seq,
            event: ev,
        } => {
            ctx.stream().record_seq(topic, seq.unwrap_or(ev.seq));
            use AgUiEvent::*;
            match &ev.event {
                RunStarted {
                    thread_id: t,
                    run_id: r,
                } => ctx.runs().mark_started(t, r),
                RunFinished {
                    thread_id: t,
                    run_id: r,
                    ..
                } => ctx.runs().mark_ended(t, Some(r)),
                RunError { .. } => ctx.runs().mark_ended(&ev.thread_id, ev.run_id.as_deref()),
                TextMessageContent {
                    message_id: m,
                    delta: d,
                }
                | ReasoningMessageContent {
                    message_id: m,
                    delta: d,
                } => {
                    let msg = Ev::StreamDelta {
                        thread_id: ev.thread_id.clone(),
                        run_id: ev.run_id.clone(),
                        message_id: m.clone(),
                        delta: d.clone(),
                        is_reasoning: matches!(ev.event, ReasoningMessageContent { .. }),
                    };
                    if ctx.tx.send(msg).is_err() {
                        return false;
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    let ev = Ev::StreamEvent {
        event: Box::new(evt),
    };
    ctx.tx.send(ev).is_ok()
}

/// Runs the multiplexed `/api/stream` + `ShellAction` dispatch loop until closed or fatal.
pub async fn run_live_session(
    client: OrbyndClient,
    info: Option<ServerInfo>,
    tx: mpsc::UnboundedSender<LiveDaemonEvent>,
    mut action_rx: mpsc::UnboundedReceiver<ShellAction>,
) {
    use self::ShellAction::*;
    let initial_topics = ["environment", "shell", "engine-updates"]
        .map(Into::into)
        .to_vec();
    let cfg = ResilientSseConfig {
        path: "/api/stream".into(),
        initial_topics,
        ..Default::default()
    };
    let mut sse = ResilientSseStream::connect(client.clone(), cfg);
    let ctx = SessionCtx {
        client,
        info,
        active_runs: Arc::new(Mutex::new(ActiveRunTracker::default())),
        stream_state: Arc::new(Mutex::new(StreamSessionState::default())),
        tx,
    };
    let mut js = JoinSet::<()>::new();
    loop {
        tokio::select! {
            maybe_action = action_rx.recv() => {
                let Some(action) = maybe_action else { break; };
                if let SendTurn { thread_id: t, .. } = &action { ctx.runs().begin_pending(t); }
                if let LoadThread { thread_id: t } | SubscribeThread { thread_id: t } | SendTurn { thread_id: t, .. } = &action {
                    let _ = ctx.stream().ensure_thread_topics(t);
                }
                js.spawn(execute_action(action, ctx.clone()));
            }
            maybe_sse = sse.next_event() => match maybe_sse {
                Some(ResilientEvent::Event(e)) => {
                    if !forward_stream_event(e, &ctx, &mut js) {
                        break;
                    }
                }
                Some(ResilientEvent::Status(_)) => {}
                Some(ResilientEvent::Fatal { status, message }) => {
                    let p = status.map_or_else(String::new, |c| format!(" (HTTP {c})"));
                    return disc(&ctx.tx, format!("SSE stream fatal error{p}: {message}"));
                }
                None => return disc(&ctx.tx, "SSE event stream closed".into()),
            },
            Some(res) = js.join_next(), if !js.is_empty() => {
                if let Err(err) = res && !err.is_cancelled() { tracing::warn!(%err, "live action task failed"); }
            }
        }
    }
}

async fn start_worker(c: OrbyndClient, ep: String, tx: EvTx, rx: ActRx) {
    let info = match c.info().await {
        Ok(i) => i,
        Err(e) => return disc(&tx, format!("Failed to reach {ep}/api/info: {e}")),
    };
    let ev = Ev::Connected {
        endpoint: ep,
        info: Box::new(info.clone()),
    };
    if tx.send(ev).is_err() {
        return;
    }
    let snapshot = Box::new(hydrate_snapshot(&c, Some(info.clone())).await);
    if tx.send(Ev::Hydrated { snapshot }).is_ok() {
        run_live_session(c, Some(info), tx, rx).await;
    }
}

/// Discovers or spawns `orbynd`, verifies `/api/info`, emits `Connected` + `Hydrated`,
/// and runs the live SSE + action dispatch loop.
pub fn spawn_live_daemon_worker(
    runtime: &Arc<Runtime>,
    supervisor_slot: Arc<Mutex<Option<OrbyndSupervisor>>>,
    tx: mpsc::UnboundedSender<LiveDaemonEvent>,
) -> LiveDaemonHandle {
    let (action_tx, action_rx) = mpsc::unbounded_channel();
    let abort_handle = runtime
        .spawn(async move {
            match acquire_supervisor_client(supervisor_slot).await {
                Ok((ep, c)) => start_worker(c, ep, tx, action_rx).await,
                Err(reason) => disc(&tx, reason),
            }
        })
        .abort_handle();
    LiveDaemonHandle {
        action_tx,
        abort_handle,
    }
}

/// Spawns the live worker against an explicit [`OrbyndClient`] and `endpoint`.
pub fn spawn_live_daemon_worker_with_client(
    runtime: &Arc<Runtime>,
    client: OrbyndClient,
    endpoint: impl Into<String>,
    tx: mpsc::UnboundedSender<LiveDaemonEvent>,
) -> LiveDaemonHandle {
    let (action_tx, action_rx) = mpsc::unbounded_channel();
    let ep = endpoint.into().trim_end_matches('/').to_owned();
    let abort_handle = runtime
        .spawn(start_worker(client, ep, tx, action_rx))
        .abort_handle();
    LiveDaemonHandle {
        action_tx,
        abort_handle,
    }
}
