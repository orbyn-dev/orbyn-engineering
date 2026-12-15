//! Codex through `codex app-server`: JSONL over stdio, without the `jsonrpc`
//! header. Login stays Codex's own; this driver never calls `account/login/*`.

mod audio;
pub mod auth;
mod background;
mod catalog;
mod events;
mod limits;
mod protocol;
pub mod runtime;
mod sandbox;
mod short_sessions;
mod tools;
mod turn;

use std::collections::HashMap;
use std::ffi::OsString;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AuthState, EngineCapabilities, EngineFeedbackReceipt, EngineFeedbackRequest, EngineTier,
    ProviderInstance, SkillDelivery,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::pipes::{one_shot_at, spawn_engine_confined, track_worker_tree};
use super::worker_identity::{with_identity, worker_env};
use super::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec, UpdatePlan,
};
use crate::agents::console::{ConsoleCommand, ConsoleSpec};
use crate::agents::engines::maintenance;
use crate::agents::engines::probe::{probe_cli, read_login};
use crate::error::{CoreError, Result};
use limits::limit_fields;
pub(crate) use protocol::is_invalid_encrypted_content;
use protocol::{feedback_params, feedback_receipt};
use runtime::{
    codex_home_launch_args, materialize_shadow_home, resolve_codex_executable,
    resolve_shared_codex_home, shadow_home_dir,
};
pub use sandbox::console_args;
use turn::run_protocol;

// A saved provider session is shared even when two Orbyn threads have different
// worktrees. Weak entries let idle session locks disappear instead of accumulating.
static SESSION_WRITERS: OnceLock<Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>> =
    OnceLock::new();

async fn with_session_writer<F: Future>(
    session: Option<&str>,
    cancel: &CancellationToken,
    run: F,
) -> Option<F::Output> {
    let Some(session) = session.filter(|id| !id.is_empty()) else {
        return Some(run.await);
    };
    let lock = {
        let mut writers = SESSION_WRITERS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        writers.retain(|_, writer| writer.strong_count() > 0);
        match writers.get(session).and_then(Weak::upgrade) {
            Some(writer) => writer,
            None => {
                let writer = Arc::new(tokio::sync::Mutex::new(()));
                writers.insert(session.to_owned(), Arc::downgrade(&writer));
                writer
            }
        }
    };
    let _guard = tokio::select! {
        biased;
        () = cancel.cancelled() => return None,
        guard = lock.lock() => guard,
    };
    Some(run.await)
}

const CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// The whole status check: starting an app-server and reading three lists, some with
/// thousands of entries. One deadline for all of it, not one per call.
const TOOLS_DEADLINE: Duration = Duration::from_secs(60);
/// Pages followed for one list. A list longer than this is reported as possibly incomplete.
const TOOLS_MAX_PAGES: usize = 20;
/// An upload is slower than a read, so it does not share the read allowance.
const FEEDBACK_TIMEOUT: Duration = Duration::from_secs(120);
const INTERRUPT_GRACE: Duration = Duration::from_secs(5);
/// An MCP App page read holds the turn's event loop, so it is kept short.
const APP_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// A turn started before tool startup finishes can reach the model with no usable
/// tools, and it then answers that it cannot read the files. The startup status
/// updates end too soon to show this; the status list blocks until it is over.
/// A server that never settles must not hold the run.
const TOOLS_LIMIT: Duration = Duration::from_secs(15);
/// More pages than any real catalog, so a looping cursor still ends.
const MODEL_PAGES: usize = 10;

/// JSON-RPC method-not-found, used to refuse server requests Orbyn does not serve.
const METHOD_NOT_FOUND: i64 = -32601;

pub struct CodexDriver {
    program: String,
    sandbox: String,
    /// The id and name of an instance, when this is one.
    named: Option<(String, String)>,
    data_dir: Option<PathBuf>,
    shadow_home: Option<PathBuf>,
}

impl CodexDriver {
    /// `sandbox` is one of Codex's `SandboxMode` names.
    pub fn new(program: String, sandbox: String) -> Self {
        Self {
            program,
            sandbox,
            named: None,
            data_dir: None,
            shadow_home: None,
        }
    }

    pub fn with_data_dir(mut self, data_dir: Option<PathBuf>) -> Self {
        self.data_dir = data_dir;
        self
    }
}

#[async_trait]
impl EngineDriver for CodexDriver {
    fn native_result_schema(&self) -> bool {
        true
    }

    fn descriptor(&self) -> EngineDescriptor {
        let (id, name) = self
            .named
            .clone()
            .unwrap_or_else(|| ("codex".into(), "Codex".into()));
        EngineDescriptor {
            id,
            name,
            tier: EngineTier::Native,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: true,
                sandbox: true,
                managed: true,
                // A turn builds its skill list from its own cwd, the checkout, so the
                // library's `.agents/skills` never reach the model.
                skill_delivery: vec![SkillDelivery::McpSkillServer],
                goal_control: true,
                decline_feedback: false,
                permission_modes: orbyn_contracts::PermissionMode::ALL.to_vec(),
                background_tasks: true,
                stop_task: false,
                steer: true,
                fork: true,
                revert: true,
            },
        }
    }

    fn family(&self) -> String {
        "codex".into()
    }

    fn instance(&self, instance: &ProviderInstance) -> Option<Arc<dyn EngineDriver>> {
        Some(Arc::new(Self {
            program: instance.program.clone().unwrap_or(self.program.clone()),
            sandbox: self.sandbox.clone(),
            named: Some((
                instance.id.clone(),
                instance.name.clone().unwrap_or(instance.id.clone()),
            )),
            data_dir: self.data_dir.clone(),
            shadow_home: self
                .data_dir
                .as_deref()
                .map(|dir| shadow_home_dir(dir, &instance.id)),
        }))
    }

    fn check_launch_available(&self) -> Result<()> {
        resolve_codex_executable(&self.program, self.data_dir.as_deref()).map(|_| ())
    }

    async fn probe(&self) -> EngineProbe {
        let prog = resolve_codex_executable(&self.program, self.data_dir.as_deref()).map_or_else(
            |_| self.program.clone(),
            |c| c.path.to_string_lossy().into_owned(),
        );
        let mut probe = probe_cli(&prog, &["--version"]).await;
        if probe.path.is_some() {
            let (auth, account) =
                read_login(&prog, &["login", "status"], parse_login, |_| None).await;
            probe.auth = Some(auth);
            probe.account = account;
        }
        probe.sign_in_command = Some("codex login".into());
        probe
    }

    async fn update_plan(&self, probe: &EngineProbe) -> Option<UpdatePlan> {
        maintenance::plan_update(probe, &maintenance::CODEX).await
    }

    fn sign_in_command(&self) -> Option<String> {
        Some("codex login".into())
    }

    fn console(&self, console: &ConsoleSpec<'_>) -> Option<ConsoleCommand> {
        Some(ConsoleCommand {
            program: self.program.clone(),
            args: console_args(console, &self.sandbox),
            cwd: console.checkout.to_path_buf(),
            title: "Codex console".into(),
        })
    }

    fn manual_hint(&self) -> Option<String> {
        Some("Update Codex with the installer you used, then refresh.".into())
    }

    fn npm_package(&self) -> Option<&str> {
        Some(maintenance::CODEX.npm_package)
    }

    fn supports_one_shot(&self) -> bool {
        true
    }

    async fn one_shot(&self, prompt: &str, model: Option<&str>) -> Result<String> {
        let prog = resolve_codex_executable(&self.program, self.data_dir.as_deref())?
            .path
            .to_string_lossy()
            .into_owned();
        let sh_args: Vec<String> = match self.shadow_home.as_deref() {
            Some(sh) => {
                materialize_shadow_home(&resolve_shared_codex_home(), sh)?;
                codex_home_launch_args(sh)
                    .into_iter()
                    .filter_map(|s| s.into_string().ok())
                    .collect()
            }
            None => Vec::new(),
        };
        let mut args = vec![
            "exec",
            "--ephemeral",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            "--color",
            "never",
            "-c",
            "model_reasoning_effort=\"low\"",
        ];
        args.extend(sh_args.iter().map(String::as_str));
        if let Some(model) = model {
            args.extend(["--model", model]);
        }
        args.push("-");
        let dir = super::ProbeDir::new()?;
        let env_home = self
            .shadow_home
            .as_deref()
            .map(|s| s.to_string_lossy().into_owned());
        let env: Vec<(&str, &str)> = env_home
            .as_deref()
            .map(|h| ("CODEX_HOME", h))
            .into_iter()
            .collect();
        one_shot_at(&prog, &args, prompt, dir.path(), &env).await
    }

    /// Asks a short-lived app-server. Codex answers from its own login, and this
    /// never uses `account/login/*`. The plan comes from `account/read`, and only
    /// the plan: a failure there leaves the limits standing.
    async fn limits(&self) -> Result<Option<Value>> {
        let session = self.short_session().await?;
        let mut limits = limit_fields(
            session
                .rpc
                .call("account/rateLimits/read", Value::Null, CALL_TIMEOUT)
                .await?,
        );
        if let Ok(account) = session
            .rpc
            .call(
                "account/read",
                json!({ "refreshToken": false }),
                CALL_TIMEOUT,
            )
            .await
            && let (Some(plan), Some(object)) = (
                account.pointer("/account/planType").cloned(),
                limits.as_object_mut(),
            )
        {
            object.insert("planType".into(), plan);
        }
        Ok(Some(limits))
    }

    async fn models(&self) -> Result<Option<ModelCatalog>> {
        self.read_models().await
    }

    /// A report goes through Codex's own `feedback/upload`, so the Codex login on
    /// this machine owns what reaches OpenAI. No thread is started for it.
    async fn feedback(&self, request: &EngineFeedbackRequest) -> Result<EngineFeedbackReceipt> {
        let session = self.short_session().await?;
        let reply = session
            .rpc
            .call(
                "feedback/upload",
                feedback_params(request),
                FEEDBACK_TIMEOUT,
            )
            .await?;
        feedback_receipt(&reply)
    }

    /// Codex keeps a turn's model, effort and tier for the turns after it.
    fn keeps_turn_overrides(&self) -> bool {
        true
    }

    /// A tool call from an MCP App page, on a short-lived app-server in the thread's
    /// checkout. Codex 0.166.0 answers `mcpServer/tool/call` only for a thread it has
    /// loaded, so an ephemeral, read-only thread is started for the call; nothing is
    /// sent to a model and the thread's own session is not touched.
    async fn mcp_app_tool_call(
        &self,
        cwd: &std::path::Path,
        server: &str,
        tool: &str,
        arguments: &Value,
    ) -> Result<Value> {
        self.call_mcp_app_tool(cwd, server, tool, arguments).await
    }

    /// One tool's descriptor from an MCP App's own server, through a short-lived
    /// app-server in the thread's checkout. It answers `mcpServerStatus/list` for that
    /// one server; no thread is started and nothing is sent to a model.
    async fn mcp_app_tool_info(
        &self,
        cwd: &std::path::Path,
        server: &str,
        tool: &str,
    ) -> Result<Option<Value>> {
        self.app_tool_info(cwd, server, tool).await
    }

    async fn tools(
        &self,
        cwd: &std::path::Path,
        _init: Option<&Value>,
        refresh: bool,
        probe: &crate::agents::tools_report::ToolsProbe,
    ) -> Result<Option<orbyn_contracts::EngineTools>> {
        // Kept per engine id in the probe, so every thread shares it, and one overall
        // deadline covers starting the app-server and all three lists.
        let answer = probe
            .codex
            .get(refresh, std::time::Duration::from_secs(30), || async {
                tokio::time::timeout(TOOLS_DEADLINE, self.read_tools(cwd))
                    .await
                    .ok()
                    .flatten()
            })
            .await;
        answer
            .map(Some)
            .ok_or_else(|| CoreError::Internal("Codex did not answer.".into()))
    }

    async fn fork_session(
        &self,
        cwd: &std::path::Path,
        session: &str,
        at_turn: Option<&str>,
    ) -> Result<Option<String>> {
        self.fork_thread(cwd, session, at_turn).await
    }

    async fn revert_session(
        &self,
        cwd: &std::path::Path,
        session: &str,
        before_turn: &str,
    ) -> Result<Option<String>> {
        self.revert_thread(cwd, session, before_turn).await
    }

    async fn start_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        self.start_run_with(spec, events, crate::host::confine::CODEX_WORKERS_ALLOWED)
            .await
    }
}

impl CodexDriver {
    /// The launch path with the Codex worker gate as a parameter, so the behaviour behind the
    /// constant is reachable by tests without flipping it.
    async fn start_run_with(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
        codex_workers_allowed: bool,
    ) -> Result<RunHandle> {
        let confined =
            confined_home(&spec, codex_workers_allowed)?.map(std::path::Path::to_path_buf);
        let command = resolve_codex_executable(&self.program, self.data_dir.as_deref())?;
        let mut args = vec![OsString::from("app-server")];
        if let Some(sh) = self.shadow_home.as_deref() {
            materialize_shadow_home(&resolve_shared_codex_home(), sh)?;
            args.extend(codex_home_launch_args(sh));
        }
        let codex_home = confined.or_else(|| {
            spec.confine
                .is_none()
                .then(|| self.shadow_home.clone())
                .flatten()
        });
        let identity = spec.crew_task.as_deref().map_or_else(Vec::new, |task| {
            worker_env(task, "codex", spec.model.as_deref())
        });
        let home = match codex_home.as_ref() {
            Some(home) => Some(home.to_str().map(str::to_owned).ok_or_else(|| {
                CoreError::EngineUnavailable(
                    "A crew worker could not be restricted: its Codex home is not valid UTF-8."
                        .into(),
                )
            })?),
            None => None,
        };
        let mut base: Vec<(&str, &str)> = Vec::new();
        if let Some(home) = &home {
            base.push(("CODEX_HOME", home.as_str()));
        }
        let agent = crate::agents::agent_access::env(&spec);
        let mut env = with_identity(&base, &identity);
        env.extend(
            agent
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str())),
        );
        // A worker's process never starts unrestricted: the spawn path fails if it cannot
        // put the profile in front of it.
        let process =
            spawn_engine_confined(&command, &args, &spec.cwd, &env, spec.confine.as_ref())?;
        track_worker_tree(&spec, &process);
        let cancel = CancellationToken::new();
        let (input, steering) = mpsc::unbounded_channel();
        let session = spec.resume.clone();
        let sandbox = self.sandbox.clone();
        let run_cancel = cancel.clone();
        let task = tokio::spawn(async move {
            let run_events = events.clone();
            let run = run_protocol(
                process,
                spec,
                sandbox,
                run_events,
                steering,
                run_cancel.clone(),
            );
            if with_session_writer(session.as_deref(), &run_cancel, run)
                .await
                .is_none()
            {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                    .await;
            }
        });
        Ok(RunHandle {
            cancel,
            task,
            input: Some(input),
            control: None,
        })
    }
}

/// The private home a confined Codex worker starts with, or the gate's refusal. A confined
/// run with no private home is an error, never an unrestricted one.
fn confined_home(spec: &RunSpec, codex_workers_allowed: bool) -> Result<Option<&std::path::Path>> {
    let Some(confinement) = spec.confine.as_ref() else {
        if spec.crew_task.is_some() {
            return Err(CoreError::EngineUnavailable(
                "A crew worker could not be restricted: its rules are missing.".into(),
            ));
        }
        return Ok(None);
    };
    if !codex_workers_allowed {
        return Err(CoreError::EngineUnavailable(
            crate::host::confine::CODEX_REFUSED.into(),
        ));
    }
    confinement.codex_home().map(Some)
}

fn parse_login(status: i32, stdout: &str) -> AuthState {
    if status == 0 && stdout.to_ascii_lowercase().contains("logged in") {
        AuthState::LoggedIn
    } else if status != 0 || stdout.to_ascii_lowercase().contains("not logged in") {
        AuthState::LoggedOut
    } else {
        AuthState::Unknown
    }
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

#[cfg(test)]
mod session_writer_tests {
    use super::*;
    use tokio::sync::oneshot;

    #[tokio::test]
    async fn same_session_waits_and_unrelated_session_proceeds() {
        let cancel = CancellationToken::new();
        let (started_tx, started_rx) = oneshot::channel();
        let (finish_tx, finish_rx) = oneshot::channel::<()>();
        let first_cancel = cancel.clone();
        let first = tokio::spawn(async move {
            with_session_writer(Some("serialize-a"), &first_cancel, async {
                let _ = started_tx.send(());
                let _ = finish_rx.await;
            })
            .await
        });
        started_rx.await.unwrap();
        let second = with_session_writer(Some("serialize-a"), &cancel, async { 2 });
        tokio::pin!(second);
        tokio::select! {
            biased;
            _ = &mut second => panic!("second run entered while the first owned the session"),
            () = tokio::task::yield_now() => {}
        }
        assert!(with_session_writer(Some("serialize-b"), &cancel, async { 7 }).await == Some(7));
        finish_tx.send(()).unwrap();
        first.await.unwrap();
        assert_eq!(second.await, Some(2));
    }

    #[tokio::test]
    async fn cancellation_while_waiting_never_runs_and_aborted_owner_releases_lock() {
        let owner_cancel = CancellationToken::new();
        let (started_tx, started_rx) = oneshot::channel();
        let owner = tokio::spawn(async move {
            with_session_writer(Some("cancel-a"), &owner_cancel, async {
                let _ = started_tx.send(());
                std::future::pending::<()>().await;
            })
            .await
        });
        started_rx.await.unwrap();
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let result = with_session_writer(Some("cancel-a"), &cancelled, async {
            panic!("cancelled work ran")
        })
        .await;
        assert!(result.is_none());
        owner.abort();
        let _ = owner.await;
        assert_eq!(
            with_session_writer(Some("cancel-a"), &CancellationToken::new(), async { 1 }).await,
            Some(1)
        );
    }

    #[test]
    fn codex_driver_declares_explicit_capabilities() {
        let caps = CodexDriver::new("codex".into(), "workspace-write".into())
            .descriptor()
            .capabilities;
        assert!(caps.background_tasks);
        assert!(!caps.stop_task);
        assert!(caps.steer);
        assert!(caps.fork);
        assert!(caps.revert);
    }
}

#[cfg(test)]
mod confined_tests;
#[cfg(test)]
mod tests;
