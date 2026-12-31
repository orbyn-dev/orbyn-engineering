//! Isolated native child worker execution for automatic Crew delegation.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use async_trait::async_trait;
use orbyn_harness::{
    AdmittedProviderPlan, HarnessEvent, HostPort, ModelTransport, NormalizedUsage, ToolDefinition,
    ToolOutcome, TurnInput, TurnLimits, TurnOutcome, run_turn_with_host,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::coding::CodingModePolicy;
use super::crew::{DelegatedTaskKind, DelegatedTaskSpec};
use super::crew_worker_host::{ScopedWorkerHost, WorkerState};
use super::routing::RoutedTransport;
use super::{
    edit_file_tool_definition, read_file_tool_definition, run_verification_tool_definition,
};
use crate::agents::driver::harness::credentials::HarnessCredentialResolver;
use crate::agents::driver::harness::crew_delegation::{
    CrewJobContext, CrewJobOutcome, CrewWorkerExecutor, normalize_repo_path,
};
use crate::agents::driver::harness::edit_host::sha256_hex;
use crate::agents::driver::harness::verify_cmd::ApprovedVerificationProfile;
use crate::agents::driver::{EngineEvent, ItemRecord};
use crate::store::Store;
use crate::util::new_id;
use crate::util::primitives::run_types::{is_protected, is_protected_resolved, resolve_existing};

#[derive(Clone)]
pub(crate) struct NativeWorkerEnv {
    pub store: Arc<Store>,
    pub project_id: String,
    pub thread_id: String,
    pub parent_checkout: PathBuf,
    pub run_dir: PathBuf,
    pub data_dir: Option<PathBuf>,
    pub turn_policy: super::TurnPolicy,
    pub admitted_plan: AdmittedProviderPlan,
    pub raw_endpoint_url: String,
    pub credentials: Arc<dyn HarnessCredentialResolver>,
    pub limits: TurnLimits,
    pub coding_policy: CodingModePolicy,
    pub verification_profiles: Vec<ApprovedVerificationProfile>,
    pub events: mpsc::Sender<EngineEvent>,
}

#[cfg(test)]
static LAST_CHECKOUT_THREADS: std::sync::Mutex<(
    Option<std::thread::ThreadId>,
    Option<std::thread::ThreadId>,
)> = std::sync::Mutex::new((None, None));

#[cfg(test)]
pub(super) fn take_checkout_threads()
-> (Option<std::thread::ThreadId>, Option<std::thread::ThreadId>) {
    let mut guard = LAST_CHECKOUT_THREADS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::mem::take(&mut *guard)
}

pub(super) struct TempCheckoutGuard(Option<PathBuf>);

fn clean_seg(s: &str) -> String {
    let out: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    if out.is_empty() { "w".into() } else { out }
}

impl TempCheckoutGuard {
    fn prepare(
        run_dir: &Path,
        run_id: &str,
        task_id: &str,
        src: &Path,
        data_dir: Option<&Path>,
    ) -> Result<Self, String> {
        #[cfg(test)]
        {
            LAST_CHECKOUT_THREADS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0 = Some(std::thread::current().id());
        }
        let base = if !run_dir.as_os_str().is_empty() {
            run_dir.join("crew-workers")
        } else {
            std::env::temp_dir()
                .join("orbyn-crew-workers")
                .join(clean_seg(run_id))
        };
        let path = base.join(format!("{}-{}", clean_seg(task_id), new_id()));
        std::fs::create_dir_all(&path).map_err(|e| format!("create checkout: {e}"))?;
        let guard = Self(Some(path.clone()));
        let src = crate::util::canonicalize(src).map_err(|e| format!("resolve checkout: {e}"))?;
        let data = data_dir
            .map(|dir| resolve_existing(dir).ok_or("resolve service directory"))
            .transpose()?;
        let workers = crate::util::canonicalize(&base)
            .map_err(|e| format!("resolve worker directory: {e}"))?;
        copy_checkout(&src, &path, data.as_deref(), &workers)
            .map_err(|e| format!("populate checkout: {e}"))?;
        Ok(guard)
    }

    pub(super) async fn prepare_async(
        run_dir: PathBuf,
        run_id: String,
        task_id: String,
        src: PathBuf,
        data_dir: Option<PathBuf>,
    ) -> Result<Self, String> {
        tokio::task::spawn_blocking(move || {
            Self::prepare(&run_dir, &run_id, &task_id, &src, data_dir.as_deref())
        })
        .await
        .map_err(|e| format!("prepare checkout task: {e}"))?
    }

    pub(super) fn path(&self) -> &Path {
        self.0.as_deref().unwrap_or_else(|| Path::new(""))
    }

    pub(super) async fn cleanup(mut self) {
        if let Some(path) = self.0.take() {
            let _ = tokio::task::spawn_blocking(move || remove_temp_checkout(&path)).await;
        }
    }
}

fn remove_temp_checkout(path: &Path) {
    #[cfg(test)]
    {
        LAST_CHECKOUT_THREADS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .1 = Some(std::thread::current().id());
    }
    let _ = std::fs::remove_dir_all(path);
}

impl Drop for TempCheckoutGuard {
    fn drop(&mut self) {
        let Some(path) = self.0.take() else {
            return;
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || remove_temp_checkout(&path));
        } else {
            remove_temp_checkout(&path);
        }
    }
}

fn copy_checkout(
    src: &Path,
    dst: &Path,
    data: Option<&Path>,
    workers: &Path,
) -> std::io::Result<()> {
    // A checkout can encompass the service profile and the worker copy itself.
    if src == workers || data.is_some_and(|dir| is_protected_resolved(dir, src)) {
        return Ok(());
    }
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let ft = entry.file_type()?;
        if ft.is_symlink()
            || entry.path() == workers
            || data.is_some_and(|dir| is_protected_resolved(dir, &entry.path()))
            || matches!(
                name.to_string_lossy().as_ref(),
                ".git" | "target" | ".orbyn-crew-tmp"
            )
        {
            continue;
        }
        let target = dst.join(&name);
        if ft.is_dir() {
            std::fs::create_dir_all(&target)?;
            copy_checkout(&entry.path(), &target, data, workers)?;
        } else if ft.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Runs the child harness turn inline (no detached task) so dropping/cancelling
/// immediately drops `run_turn_with_host` before temp checkout cleanup.
async fn run_child_turn(
    input: TurnInput,
    transport: Arc<dyn ModelTransport>,
    host: Arc<dyn HostPort>,
    cancel: CancellationToken,
) -> (String, String, Option<TurnOutcome>) {
    let (tx, mut rx) = mpsc::channel::<HarnessEvent>(input.limits.stream_channel_capacity.max(8));
    let turn = run_turn_with_host(input, transport, host, tx, cancel);
    let drain = async move {
        let (mut text, mut last_tool, mut outcome) = (String::new(), String::new(), None);
        while let Some(ev) = rx.recv().await {
            match ev {
                HarnessEvent::TextDelta { delta, .. } => text.push_str(&delta),
                HarnessEvent::ToolResult { outcome: to, .. } => match to {
                    ToolOutcome::Completed { content, .. } => last_tool = content,
                    ToolOutcome::Denied { reason } | ToolOutcome::Failed { reason } => {
                        last_tool = reason
                    }
                    ToolOutcome::Cancelled => last_tool = "cancelled".into(),
                },
                HarnessEvent::Finished(fin) => {
                    outcome = Some(fin);
                    break;
                }
                _ => {}
            }
        }
        (text, last_tool, outcome)
    };
    tokio::join!(turn, drain).1
}

pub(crate) struct NativeCrewWorkerExecutor {
    pub(crate) env: NativeWorkerEnv,
    pub(crate) specs: BTreeMap<String, DelegatedTaskSpec>,
}

impl NativeCrewWorkerExecutor {
    fn child_tools(&self, spec: &DelegatedTaskSpec) -> Vec<ToolDefinition> {
        let mut tools = vec![read_file_tool_definition()];
        if matches!(spec.kind, DelegatedTaskKind::Edit) {
            tools.push(edit_file_tool_definition());
        } else if let Some(pid) = spec.verify_profile_id.as_deref()
            && matches!(spec.kind, DelegatedTaskKind::Verify)
            && let Some(p) = self
                .env
                .verification_profiles
                .iter()
                .find(|p| p.profile_id == pid)
        {
            tools.push(run_verification_tool_definition(std::slice::from_ref(p)));
        }
        tools
    }

    async fn emit(&self, child_id: &str, status: &str, raw: Value) {
        let exit_code = match status {
            "completed" => Some(0),
            "failed" => Some(1),
            _ => None,
        };
        let item = ItemRecord {
            id: format!("{child_id}:{status}"),
            kind: "crewWorker".into(),
            raw,
            exit_code,
        };
        let _ = self.env.events.send(EngineEvent::Item(item)).await;
    }

    async fn fail(
        &self,
        tid: &str,
        cid: &str,
        usage: Option<NormalizedUsage>,
        err: String,
    ) -> CrewJobOutcome {
        let ev = json!({"child_id": cid, "task_id": tid, "status": "failed", "error": err, "usage": usage});
        self.emit(cid, "failed", ev).await;
        CrewJobOutcome::Failed(err)
    }
}

#[async_trait]
impl CrewWorkerExecutor for NativeCrewWorkerExecutor {
    async fn execute(&self, ctx: CrewJobContext) -> CrewJobOutcome {
        let task_id = ctx.proposal.task_id.clone();
        let child_id = format!("{}:crew:{}", ctx.run_id, task_id);
        let Some(spec) = self.specs.get(&task_id) else {
            return CrewJobOutcome::Failed(format!("missing spec for '{task_id}'"));
        };
        self.emit(&child_id, "started", json!({"child_id": child_id, "task_id": task_id, "status": "started", "kind": spec.kind, "dependencies": ctx.proposal.depends_on})).await;
        if ctx.cancel.is_cancelled() {
            let ev = json!({"child_id": child_id, "task_id": task_id, "status": "cancelled"});
            self.emit(&child_id, "cancelled", ev).await;
            return CrewJobOutcome::Cancelled;
        }
        let (mut temp_guard, worker_checkout) = match spec.kind {
            DelegatedTaskKind::Verify => (None, self.env.parent_checkout.clone()),
            DelegatedTaskKind::Edit | DelegatedTaskKind::ReadOnly => {
                let r = TempCheckoutGuard::prepare_async(
                    self.env.run_dir.clone(),
                    ctx.run_id.clone(),
                    task_id.clone(),
                    self.env.parent_checkout.clone(),
                    self.env.data_dir.clone(),
                )
                .await;
                match r {
                    Ok(g) => {
                        let p = g.path().to_path_buf();
                        (Some(g), p)
                    }
                    Err(e) => return self.fail(&task_id, &child_id, None, e).await,
                }
            }
        };
        let tools = self.child_tools(spec);
        let tr = RoutedTransport::from_plan(
            &self.env.admitted_plan,
            Arc::clone(&self.env.credentials),
            tools,
            &self.env.raw_endpoint_url,
            &self.env.turn_policy,
        );
        let transport = match tr {
            Ok(t) => Arc::new(t),
            Err(e) => {
                return self
                    .fail(&task_id, &child_id, None, format!("transport: {e}"))
                    .await;
            }
        };
        let state = Arc::new(WorkerState::default());
        let host: Arc<dyn HostPort> = Arc::new(ScopedWorkerHost {
            env: self.env.clone(),
            parent_run_id: ctx.run_id.clone(),
            spec: spec.clone(),
            worker_checkout: worker_checkout.clone(),
            state: Arc::clone(&state),
        });
        let mut limits = self.env.limits.clone();
        limits.max_steps = limits.max_steps.clamp(4, 12);
        let input = TurnInput {
            images: Vec::new(),
            run_id: child_id.clone(),
            thread_id: self.env.thread_id.clone(),
            user_prompt: spec.prompt.clone(),
            context: format!(
                "[crew:worker] child_id={child_id} task_id={task_id} preset={} kind={:?}. Nested delegation forbidden.",
                ctx.proposal.owner_preset, spec.kind
            ),
            model: Some(self.env.admitted_plan.requested_model.clone()),
            limits,
            tool_results: Vec::new(),
        };
        let tr: Arc<dyn ModelTransport> = transport.clone();
        let (assistant_text, last_tool, outcome) =
            run_child_turn(input, tr, host, ctx.cancel.clone()).await;
        let usage = transport.take_usage();
        if ctx.cancel.is_cancelled() || matches!(outcome, Some(TurnOutcome::Cancelled)) {
            let ev = json!({"child_id": child_id, "task_id": task_id, "status": "cancelled", "usage": usage});
            self.emit(&child_id, "cancelled", ev).await;
            return CrewJobOutcome::Cancelled;
        }
        match outcome {
            Some(TurnOutcome::Completed) => {}
            Some(TurnOutcome::Failed(err)) => {
                return self.fail(&task_id, &child_id, usage, err).await;
            }
            None => {
                return self
                    .fail(
                        &task_id,
                        &child_id,
                        usage,
                        "child harness loop exited without a terminal event".into(),
                    )
                    .await;
            }
            Some(TurnOutcome::Cancelled) => return CrewJobOutcome::Cancelled,
        }
        if matches!(spec.kind, DelegatedTaskKind::Verify)
            && (state.verify_failed.load(Ordering::SeqCst)
                || !state.verify_ran.load(Ordering::SeqCst))
        {
            let err = if state.verify_failed.load(Ordering::SeqCst) {
                format!("verification failed: {last_tool}")
            } else {
                "verification did not run".into()
            };
            return self.fail(&task_id, &child_id, usage, err).await;
        }
        let modified: Vec<String> = state
            .modified
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default();
        let bases = state.bases.lock().map(|g| g.clone()).unwrap_or_default();
        let rev_mat = if matches!(spec.kind, DelegatedTaskKind::Edit) && !modified.is_empty() {
            let isolated = worker_checkout.clone();
            let parent = self.env.parent_checkout.clone();
            let data = self.env.data_dir.clone();
            let rels = modified.clone();
            let moved_guard = temp_guard.take();
            let joined = tokio::task::spawn_blocking(move || {
                let res = sync_modified(&isolated, &parent, &rels, &bases, data.as_deref());
                (moved_guard, res)
            })
            .await;
            let sync_res = match joined {
                Ok((g, res)) => {
                    temp_guard = g;
                    res
                }
                Err(e) => Err(format!("sync checkout task: {e}")),
            };
            match sync_res {
                Ok(m) => {
                    let _ = self
                        .env
                        .events
                        .send(EngineEvent::Files(modified.clone()))
                        .await;
                    m
                }
                Err(err) => {
                    if let Some(g) = temp_guard.take() {
                        g.cleanup().await;
                    }
                    return self.fail(&task_id, &child_id, usage, err).await;
                }
            }
        } else {
            String::new()
        };
        let evidence = if !assistant_text.trim().is_empty() {
            assistant_text.trim().to_owned()
        } else if !last_tool.is_empty() {
            last_tool
        } else {
            format!("worker {task_id} ok")
        };
        let observed_revision = sha256_hex(if !rev_mat.is_empty() {
            rev_mat.as_bytes()
        } else {
            evidence.as_bytes()
        });
        let spend_usd = ctx.proposal.estimated_cost_usd;
        let done_ev = json!({"child_id": child_id, "task_id": task_id, "status": "completed", "dependencies": ctx.proposal.depends_on, "observed_revision": observed_revision, "spend_usd": spend_usd, "usage": usage, "modified_files": modified, "evidence": evidence});
        self.emit(&child_id, "completed", done_ev).await;
        if let Some(g) = temp_guard {
            g.cleanup().await;
        }
        CrewJobOutcome::Completed {
            observed_revision,
            verified_result: evidence,
            spend_usd,
        }
    }
}

/// Validates every component under `parent_root` against symlinks (including
/// dangling symlinks), checks stale-base SHA-256 drift, and writes atomically
/// via sibling temp file + rename.
fn sync_modified(
    isolated: &Path,
    parent: &Path,
    rels: &[String],
    bases: &BTreeMap<String, Option<String>>,
    data: Option<&Path>,
) -> Result<String, String> {
    let parent_canon =
        crate::util::canonicalize(parent).map_err(|e| format!("canonicalize parent: {e}"))?;
    let mut rev_mat = String::new();
    for rel in rels {
        let norm = normalize_repo_path(rel).ok_or_else(|| format!("invalid path '{rel}'"))?;
        let (mut cur, mut anc) = (parent.to_path_buf(), parent.to_path_buf());
        for seg in norm.split('/') {
            cur.push(seg);
            if let Ok(m) = std::fs::symlink_metadata(&cur) {
                if m.file_type().is_symlink() {
                    return Err(format!("refused symlink at '{norm}'"));
                }
                anc = cur.clone();
            }
        }
        if !crate::util::canonicalize(&anc)
            .map_err(|e| format!("canonicalize '{norm}': {e}"))?
            .starts_with(&parent_canon)
        {
            return Err(format!("refused sync '{norm}' outside parent checkout"));
        }
        let dst = parent.join(&norm);
        if data.is_some_and(|dir| is_protected(dir, &dst)) {
            return Err(format!("refused sync '{norm}' into protected files"));
        }
        let actual_base = match std::fs::read(&dst) {
            Ok(b) => Some(sha256_hex(&b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("read parent '{norm}': {e}")),
        };
        if actual_base != bases.get(&norm).cloned().flatten() {
            return Err(format!("stale parent file '{norm}' changed before sync"));
        }
        let bytes = std::fs::read(isolated.join(&norm))
            .map_err(|e| format!("read isolated '{norm}': {e}"))?;
        let dir = dst
            .parent()
            .ok_or_else(|| format!("missing parent dir for '{norm}'"))?;
        std::fs::create_dir_all(dir).map_err(|e| format!("mkdir '{norm}': {e}"))?;
        let tmp = dir.join(format!(".orbyn-crew-sync-{}.tmp", new_id()));
        if let Err(e) = std::fs::write(&tmp, &bytes).and_then(|()| std::fs::rename(&tmp, &dst)) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("atomic sync '{norm}': {e}"));
        }
        rev_mat.push_str(&format!("{norm}:{}\n", sha256_hex(&bytes)));
    }
    Ok(rev_mat)
}
