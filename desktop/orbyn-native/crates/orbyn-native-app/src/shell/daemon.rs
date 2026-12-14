//! Loopback `orbynd` discovery, optional bundled/env spawning, and `/api/info` + `/api/events`
//! SSE background worker for the Orbyn Native GPUI shell.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use orbyn_contracts::ServerInfo;
use orbyn_native_client::api::{DiffScope, SubscribeTopicRequest};
use orbyn_native_client::sse::StreamControlKind;
use orbyn_native_client::{ClientError, OrbyndClient, OrbyndSupervisor};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

#[path = "live_data.rs"]
pub mod live_data;

use live_data::SessionCtx;
pub use live_data::{
    LiveDaemonEvent, LiveDaemonHandle, LiveSnapshot, ShellAction, ThreadHydration,
    spawn_live_daemon_worker, spawn_live_daemon_worker_with_client,
};

/// Live connection state of the native shell toward `orbynd`.
#[derive(Debug, Clone)]
pub enum ConnectionState {
    Connecting,
    Connected {
        endpoint: String,
        info: Box<ServerInfo>,
        sse_events: u64,
        last_event: Option<String>,
    },
    Disconnected {
        reason: String,
    },
}

impl ConnectionState {
    /// Returns `true` when attached to a healthy `orbynd` daemon.
    pub const fn is_connected(&self) -> bool {
        matches!(self, Self::Connected { .. })
    }

    /// Concise status pill label shown in the titlebar.
    pub const fn status_label(&self) -> &'static str {
        match self {
            Self::Connected { .. } => "Connected",
            Self::Connecting => "Connecting…",
            Self::Disconnected { .. } => "Offline (Demo)",
        }
    }

    /// Compact summary string for sidebar/footer inspection.
    pub fn detail_summary(&self) -> String {
        match self {
            Self::Connected {
                endpoint,
                info,
                sse_events,
                ..
            } => format!("{} ({}) · {sse_events} SSE", info.version, endpoint),
            Self::Connecting => "Checking local service.json…".to_owned(),
            Self::Disconnected { reason } => reason.clone(),
        }
    }
}

/// Messages emitted by the background `orbynd` worker back to the GPUI shell view.
pub enum ShellDaemonEvent {
    Connected {
        endpoint: String,
        info: Box<ServerInfo>,
    },
    SseEvent {
        label: String,
    },
    Disconnected {
        reason: String,
    },
}

/// Returns ordered candidate paths for `orbynd`'s `service.json` discovery file.
pub fn default_service_file_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(explicit) = std::env::var("ORBYN_SERVICE_FILE")
        && !explicit.trim().is_empty()
    {
        candidates.push(PathBuf::from(explicit));
    }
    if let Ok(data_dir) = std::env::var("ORBYN_DATA_DIR")
        && !data_dir.trim().is_empty()
    {
        candidates.push(PathBuf::from(data_dir).join("service.json"));
    }

    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        let base = PathBuf::from(home).join("Library/Application Support");
        for sub in [
            "Orbyn/service.json",
            "orbyn/service.json",
            "Orbyn Engineering/service.json",
            "orbyn-engineering/service.json",
        ] {
            candidates.push(base.join(sub));
        }
    }

    #[cfg(target_os = "windows")]
    if let Ok(local_appdata) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local_appdata)
                .join("Orbyn")
                .join("service.json"),
        );
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            candidates.push(PathBuf::from(xdg).join("orbyn/service.json"));
        }
        if let Ok(home) = std::env::var("HOME") {
            candidates.push(PathBuf::from(home).join(".local/share/orbyn/service.json"));
        }
    }

    candidates
}

/// Resolves a bundled `orbynd` binary relative to the running executable (for `.app` bundles).
pub fn bundled_orbynd_candidate() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    #[cfg(target_os = "windows")]
    let names = ["../Resources/bin/orbynd.exe", "orbynd.exe"];
    #[cfg(not(target_os = "windows"))]
    let names = ["../Resources/bin/orbynd"];
    names
        .iter()
        .map(|rel| exe_dir.join(rel))
        .find(|p| p.is_file())
}

const REACHABILITY_TIMEOUT: Duration = Duration::from_millis(250);

/// Attaches to the first candidate `service.json` whose loopback endpoint is actively reachable,
/// skipping unreadable or stale files left behind by dead processes.
pub(crate) fn attach_first_reachable_service_file(
    candidates: &[PathBuf],
) -> Option<OrbyndSupervisor> {
    for path in candidates.iter().filter(|p| p.is_file()) {
        match OrbyndSupervisor::attach_service_file(path) {
            Ok(supervisor) if supervisor.is_endpoint_reachable(REACHABILITY_TIMEOUT) => {
                return Some(supervisor);
            }
            Ok(supervisor) => {
                tracing::warn!(path = %path.display(), url = %supervisor.startup().url, "ignoring stale service.json (endpoint unreachable)")
            }
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "ignoring unreadable service.json")
            }
        }
    }
    None
}

/// Discovers a running `orbynd` via `service.json`, or spawns one from `ORBYND_BIN` or the
/// packaged bundle's `../Resources/bin/orbynd`.
pub fn discover_or_spawn_orbynd() -> Result<OrbyndSupervisor, String> {
    let candidates = default_service_file_candidates();
    if let Some(supervisor) = attach_first_reachable_service_file(&candidates) {
        return Ok(supervisor);
    }
    if let Ok(bin) = std::env::var("ORBYND_BIN")
        && !bin.trim().is_empty()
    {
        return OrbyndSupervisor::spawn(&PathBuf::from(bin), &["serve", "--parent-stdin"])
            .map_err(|err| format!("failed to spawn orbynd from ORBYND_BIN: {err}"));
    }
    if let Some(bundled) = bundled_orbynd_candidate() {
        return OrbyndSupervisor::spawn(&bundled, &["serve", "--parent-stdin"])
            .map_err(|err| format!("failed to spawn bundled orbynd: {err}"));
    }
    Err("No running orbynd service.json found. Offline demo workspace active — start orbynd or set ORBYND_BIN / ORBYN_SERVICE_FILE, then click Reconnect.".to_owned())
}

pub(crate) async fn acquire_supervisor_client(
    supervisor_slot: Arc<Mutex<Option<OrbyndSupervisor>>>,
) -> Result<(String, OrbyndClient), String> {
    tokio::task::spawn_blocking(move || {
        let mut guard = supervisor_slot
            .lock()
            .map_err(|_| "internal supervisor lock poisoned".to_owned())?;
        if let Some(mut old) = guard.take() {
            old.shutdown();
        }
        let sup = discover_or_spawn_orbynd()?;
        let endpoint = sup.startup().url.as_str().trim_end_matches('/').to_owned();
        let client = sup.client().map_err(|err| err.to_string())?;
        *guard = Some(sup);
        Ok::<_, String>((endpoint, client))
    })
    .await
    .map_err(|err| format!("connection worker failed: {err}"))
    .and_then(|res| res)
}

/// Spawns the loopback `/api/info` + `/api/events` SSE task on `runtime`, returning an
/// [`tokio::task::AbortHandle`] so callers can abort cleanly on reconnect or drop.
pub fn spawn_daemon_worker(
    runtime: &Arc<Runtime>,
    supervisor_slot: Arc<Mutex<Option<OrbyndSupervisor>>>,
    tx: mpsc::UnboundedSender<ShellDaemonEvent>,
) -> tokio::task::AbortHandle {
    runtime
        .spawn(async move {
            let (ep, client) = match acquire_supervisor_client(supervisor_slot).await {
                Ok(pair) => pair,
                Err(reason) => {
                    let _ = tx.send(ShellDaemonEvent::Disconnected { reason });
                    return;
                }
            };
            let info = match client.info().await {
                Ok(info) => info,
                Err(e) => {
                    let _ = tx.send(ShellDaemonEvent::Disconnected {
                        reason: format!("Failed to reach {ep}/api/info: {e}"),
                    });
                    return;
                }
            };
            let _ = tx.send(ShellDaemonEvent::Connected {
                endpoint: ep,
                info: Box::new(info),
            });
            let Ok(mut stream) = client.stream_events().await else {
                return;
            };
            while let Some(item) = stream.next().await {
                match item {
                    Ok(ev) => {
                        if tx
                            .send(ShellDaemonEvent::SseEvent {
                                label: ev.event.unwrap_or_else(|| "message".into()),
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(ShellDaemonEvent::Disconnected {
                            reason: format!("SSE stream ended: {e}"),
                        });
                        return;
                    }
                }
            }
            let _ = tx.send(ShellDaemonEvent::Disconnected {
                reason: "SSE event stream closed by orbynd".into(),
            });
        })
        .abort_handle()
}

#[derive(Default)]
struct ThreadRunSlot {
    active_run_id: Option<String>,
    pending_starts: usize,
    cancel_requested: bool,
    ended_runs: VecDeque<String>,
}

fn dec_pending(s: &mut ThreadRunSlot) -> bool {
    s.pending_starts = s.pending_starts.saturating_sub(1);
    let c = s.cancel_requested;
    if s.pending_starts == 0 {
        s.cancel_requested = false;
    }
    c
}

#[derive(Default)]
pub(crate) struct ActiveRunTracker {
    runs: BTreeMap<String, ThreadRunSlot>,
}

impl ActiveRunTracker {
    pub(crate) fn begin_pending(&mut self, tid: &str) {
        let s = self.runs.entry(tid.to_owned()).or_default();
        if s.pending_starts == 0 {
            s.cancel_requested = false;
        }
        s.pending_starts += 1;
    }
    pub(crate) fn fail_pending(&mut self, tid: &str) {
        if let Some(s) = self.runs.get_mut(tid) {
            let _ = dec_pending(s);
        }
    }
    /// Returns `true` when `CancelTurn` was requested while this start was in flight.
    pub(crate) fn complete_pending(&mut self, tid: &str, rid: &str) -> bool {
        let s = self.runs.entry(tid.to_owned()).or_default();
        let cancel = dec_pending(s);
        if s.ended_runs.iter().any(|id| id == rid) {
            return false;
        }
        if !cancel {
            s.active_run_id = Some(rid.to_owned());
        }
        cancel
    }
    pub(crate) fn take_run_for_cancel(&mut self, tid: &str) -> Option<String> {
        let s = self.runs.get_mut(tid)?;
        s.cancel_requested = s.pending_starts > 0;
        s.active_run_id.take()
    }
    pub(crate) fn mark_started(&mut self, tid: &str, rid: &str) {
        let s = self.runs.entry(tid.to_owned()).or_default();
        if !s.cancel_requested && !s.ended_runs.iter().any(|id| id == rid) {
            s.active_run_id = Some(rid.to_owned());
        }
    }
    pub(crate) fn mark_ended(&mut self, tid: &str, run_id: Option<&str>) {
        let s = self.runs.entry(tid.to_owned()).or_default();
        if let Some(rid) = run_id {
            if s.active_run_id.as_deref() == Some(rid) {
                s.active_run_id = None;
            }
            if !s.ended_runs.iter().any(|id| id == rid) {
                if s.ended_runs.len() >= 16 {
                    s.ended_runs.pop_front();
                }
                s.ended_runs.push_back(rid.to_owned());
            }
        } else {
            s.active_run_id = None;
        }
    }
}

pub(crate) type TopicSubSpec = (String, Option<i64>, bool);
pub(crate) type SubBatch = (Option<String>, Option<String>, Vec<TopicSubSpec>);
pub(crate) type CtrlSub = (String, Option<String>, TopicSubSpec);

#[derive(Default)]
pub(crate) struct StreamSessionState {
    stream_id: Option<String>,
    epoch: Option<String>,
    topics: BTreeMap<String, (Option<i64>, Option<String>)>,
}

impl StreamSessionState {
    pub(crate) fn ensure_thread_topics(&mut self, tid: &str) -> SubBatch {
        let cur = self.stream_id.as_deref();
        let mut pending = Vec::new();
        for (k, opt) in [
            (format!("thread:{tid}"), false),
            (format!("crew-channel:{tid}"), true),
        ] {
            let t = self.topics.entry(k.clone()).or_default();
            if cur.is_some() && t.1.as_deref() != cur {
                pending.push((k, t.0, opt));
            }
        }
        (self.stream_id.clone(), self.epoch.clone(), pending)
    }
    pub(crate) fn on_hello(&mut self, sid: &str, epoch: &str) -> Vec<TopicSubSpec> {
        let reset = self.epoch.as_deref() != Some(epoch);
        for t in self.topics.values_mut() {
            t.1 = None;
            if reset {
                t.0 = None;
            }
        }
        self.stream_id = Some(sid.to_owned());
        self.epoch = Some(epoch.to_owned());
        self.topics
            .iter()
            .map(|(k, t)| (k.clone(), t.0, k.starts_with("crew-channel:")))
            .collect()
    }
    pub(crate) fn record_seq(&mut self, topic: &str, seq: i64) {
        if let Some(t) = self.topics.get_mut(topic) {
            t.0 = Some(t.0.map_or(seq, |p| p.max(seq)));
        }
    }
    pub(crate) fn mark_subscribed(&mut self, topic: &str, sid: &str) {
        if self.stream_id.as_deref() == Some(sid)
            && let Some(t) = self.topics.get_mut(topic)
        {
            t.1 = Some(sid.to_owned());
        }
    }
    pub(crate) fn on_control(&mut self, topic: &str, kind: StreamControlKind) -> Option<CtrlSub> {
        match kind {
            StreamControlKind::Resync => {
                *self.topics.get_mut(topic)? = (None, None);
                let spec = (topic.to_owned(), None, topic.starts_with("crew-channel:"));
                Some((self.stream_id.clone()?, self.epoch.clone(), spec))
            }
            StreamControlKind::Closed => {
                self.topics.remove(topic);
                None
            }
            StreamControlKind::Unknown => None,
        }
    }
}

pub(crate) async fn sub_topics(
    ctx: &SessionCtx,
    sid: &str,
    ep: Option<String>,
    topics: Vec<TopicSubSpec>,
) {
    for (topic, last_seq, opt) in topics {
        let req = SubscribeTopicRequest {
            topic: topic.clone(),
            last_seq,
            epoch: ep.clone(),
        };
        match ctx.client.subscribe_stream_topic(sid, &req).await {
            Ok(()) => ctx.stream().mark_subscribed(&topic, sid),
            Err(e)
                if (opt && matches!(e, ClientError::UnexpectedStatus { status: 404, .. }))
                    || ctx.stream().stream_id.as_deref() != Some(sid) => {}
            Err(e) => ctx.fail(&format!("SubscribeTopic({topic})"), e),
        }
    }
}

pub(crate) fn grab<T>(
    k: &str,
    r: Result<T, ClientError>,
    opt: bool,
    w: &mut Vec<String>,
) -> Option<T> {
    match r {
        Ok(val) => Some(val),
        Err(ClientError::UnexpectedStatus { status: 404, .. }) if opt => None,
        Err(err) => {
            w.push(format!("{k}: {err}"));
            None
        }
    }
}

pub(crate) async fn ensure_and_subscribe(ctx: &SessionCtx, tid: &str) {
    let (sid, ep, topics) = ctx.stream().ensure_thread_topics(tid);
    if let Some(sid) = sid
        && !topics.is_empty()
    {
        sub_topics(ctx, &sid, ep, topics).await;
    }
}

pub(crate) async fn load_thread_hydration(c: &OrbyndClient, tid: &str) -> ThreadHydration {
    let mut w = Vec::new();
    let r = tokio::join!(
        c.get_thread(tid),
        c.list_thread_messages(tid, None),
        c.list_thread_items(tid),
        c.session_plan(tid),
        c.git_refresh_status(tid),
        c.thread_diff(tid, DiffScope::Worktree, None),
        c.crew_thread_bots(tid),
    );
    ThreadHydration {
        thread_id: tid.to_owned(),
        thread: grab("thread", r.0, false, &mut w),
        messages: grab("messages", r.1, false, &mut w).unwrap_or_default(),
        items: grab("items", r.2, false, &mut w).unwrap_or_default(),
        session_plan: grab("session_plan", r.3, false, &mut w),
        vcs_status: grab("vcs_status", r.4, false, &mut w),
        diff: grab("diff", r.5, false, &mut w).unwrap_or_default(),
        bots: grab("bots", r.6, true, &mut w),
        warnings: w,
    }
}

async fn wid(ctx: &SessionCtx, pid: &str, w: Option<String>, a: &str) -> Option<String> {
    if w.is_some() {
        return w;
    }
    match ctx.client.explorer_worktrees(pid, None, false).await {
        Ok(l) => l.worktrees.into_iter().next().map(|x| x.id).or_else(|| {
            ctx.fail(a, format!("no worktrees for project {pid}"));
            None
        }),
        Err(e) => {
            ctx.fail(a, e);
            None
        }
    }
}

pub(crate) async fn run_fs(ctx: &SessionCtx, action: ShellAction) {
    let (tid, pid, w, path, read) = match action {
        ShellAction::LoadExplorer {
            thread_id: t,
            project_id: p,
            worktree_id: w,
            path,
        } => (t, p, w, path, false),
        ShellAction::ReadFile {
            thread_id: t,
            project_id: p,
            worktree_id: w,
            path,
        } => (t, p, w, Some(path), true),
        _ => return,
    };
    let (act, c) = (if read { "ReadFile" } else { "LoadExplorer" }, &ctx.client);
    let tree = |p, e, t| LiveDaemonEvent::ExplorerLoaded {
        path: p,
        thread_entries: e,
        tree: t,
    };
    let file = |p, cn, f| LiveDaemonEvent::FileLoaded {
        path: p,
        content: cn,
        explorer_file: f,
    };
    let res: Result<LiveDaemonEvent, ClientError> = if let Some(tid) = tid {
        if read {
            let p = path.unwrap_or_default();
            c.read_thread_file(&tid, &p, None, false)
                .await
                .map(|f| file(p, Some(f), None))
        } else {
            c.thread_files(&tid, path.as_deref(), None)
                .await
                .map(|e| tree(path, e, None))
        }
    } else {
        let Some(pid) = pid else {
            return ctx.fail(act, "missing thread_id or project_id");
        };
        let Some(w) = wid(ctx, &pid, w, act).await else {
            return;
        };
        if read {
            let p = path.unwrap_or_default();
            c.explorer_file(&pid, &w, &p, None)
                .await
                .map(|f| file(p, None, Some(f)))
        } else {
            c.explorer_tree(&pid, &w, path.as_deref(), None, false, None)
                .await
                .map(|t| tree(path, Vec::new(), Some(t)))
        }
    };
    ctx.emit(act, res, |ev| ev);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_stale_service_json_pointing_to_closed_loopback_port() {
        let stale_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind stale");
        let stale_port = stale_listener.local_addr().expect("stale addr").port();
        drop(stale_listener);
        let live_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind live");
        let live_port = live_listener.local_addr().expect("live addr").port();
        let dir = std::env::temp_dir().join(format!(
            "orbyn-native-daemon-test-{}-{stale_port}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let (stale_path, live_path) = (
            dir.join("stale-service.json"),
            dir.join("live-service.json"),
        );
        std::fs::write(
            &stale_path,
            format!(r#"{{"url":"http://127.0.0.1:{stale_port}","token":"tok-stale"}}"#),
        )
        .expect("write stale");
        std::fs::write(
            &live_path,
            format!(r#"{{"url":"http://127.0.0.1:{live_port}","token":"tok-live"}}"#),
        )
        .expect("write live");
        assert!(attach_first_reachable_service_file(std::slice::from_ref(&stale_path)).is_none());
        let sup = attach_first_reachable_service_file(&[stale_path.clone(), live_path.clone()])
            .expect("attach live");
        assert_eq!(sup.startup().credentials.token(), "tok-live");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
