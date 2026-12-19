//! Claude Code through its own CLI in `-p` stream-json mode. It keeps its own login, so
//! no authentication environment is touched and `--bare` (which ignores OAuth) is never
//! passed. Permissions reach Orbyn through the per-run MCP approve tool.

pub mod account;
mod approval;
pub(crate) mod args;
mod catalog;
mod events;
mod instances;
mod mcp;
pub(crate) mod parity;
mod plan;
mod protocol;
mod sdk;
mod session;
pub(crate) mod settings;
mod usage;
mod workflows;
mod write_text;

pub use args::{capability_args, console_args, run_args, session_cwd};
pub use catalog::parse_capabilities;
pub(crate) use mcp::McpListed;
pub(crate) use protocol::prompt_uuid;
pub(crate) use sdk::SdkMapper;
#[cfg(test)]
pub(crate) use workflows::has_live_task_for_test as protocol_has_live_task_for_test;
pub(crate) use workflows::stop_background_task;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{EngineCapabilities, EngineTier, ProviderInstance, SkillDelivery};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio_util::codec::{FramedRead, LinesCodec};
use tokio_util::sync::CancellationToken;

use super::pipes::{
    EngineProcess, resolve_engine, spawn_engine_confined, spawn_engine_with, track_worker_tree,
};
use super::worker_identity::{with_identity, worker_env};
use super::{
    CompactionRoute, EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, InstanceEnv,
    MCP_SERVER_NAME, ModelCatalog, ProbeDir, RunHandle, RunSpec, UpdatePlan, WarmProcess,
    claude_route,
};
use crate::agents::console::{ConsoleCommand, ConsoleSpec};
use crate::agents::engines::maintenance;
use crate::agents::engines::probe::probe_cli;
use crate::error::{CoreError, Result};
use crate::util::write_private;
use account::env::{instance_env_for_spawn, probe_claude_login, resolve_config_dir};
#[cfg(test)]
use account::env::{parse_auth_account, parse_auth_status};
use args::{CAPABILITY_ENV, run_args_with_config, run_env};
use catalog::{documented_catalog, probe_failed, read_control};
use mcp::{SERVERS_LEARNED, claude_tools, learn_servers, list_mcp};
use protocol::{Inputs, run_protocol};
use settings::{launch_settings, run_settings_path};
use usage::parse_usage_report;
use workflows::register_active_run;

const EXIT_GRACE: Duration = Duration::from_secs(3);
/// How long cancellation waits after sending an `interrupt` control request for the CLI to
/// flush its `result` frame before closing stdin and terminating.
const INTERRUPT_GRACE: Duration = Duration::from_secs(2);
/// How long a run held open for a workflow waits, once the last one ends, for the
/// follow-up turn the CLI starts after a finished workflow. A stopped one starts none.
const HOLD_GRACE: Duration = Duration::from_secs(5);
/// How long a completed turn is held open for background work in all. A `local_agent` that
/// never sends its notification must not keep the run open forever.
const HOLD_LIMIT: Duration = Duration::from_secs(30 * 60);
/// How long the same hold waits with no line from the CLI at all: a finish signal that never
/// comes must not use the whole limit.
const HOLD_IDLE: Duration = Duration::from_secs(5 * 60);
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(10);
const INITIALIZE_ID: &str = "orbyn-capabilities";
const USAGE_ID: &str = "orbyn-usage";
const USAGE_TIMEOUT: Duration = Duration::from_secs(4);
/// More than any real reply. A process that keeps talking is not answering.
const MAX_INITIALIZE_BYTES: usize = 4 * 1024 * 1024;
/// Efforts the docs name, for the stand-in list only.
const DOCUMENTED_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

pub struct ClaudeDriver {
    program: String,
    /// The id and name of an instance, when this is one.
    named: Option<(String, String)>,
    /// Tokens before Claude compacts, from the instance.
    auto_compact_window: Option<u32>,
    /// Custom `CLAUDE_CONFIG_DIR` for this instance.
    config_dir: Option<String>,
    /// Custom `ANTHROPIC_BASE_URL` for this instance.
    base_url: Option<String>,
    /// A person turned the modern task tools on for the service; see `args::run_env`.
    task_tools: bool,
    /// The service's approval timeout; the run's MCP tool timeout is this plus a margin.
    approval_timeout: Duration,
    /// The named connection's non-secret environment and bound keychain secrets for its
    /// CLI process. Empty for the base engine; never printed or logged.
    launch_env: Vec<(String, String)>,
    /// The named connection's bound keychain secrets; withheld from confined runs.
    launch_secrets: Vec<(String, String)>,
}

impl ClaudeDriver {
    pub fn new(program: String, approval_timeout: Duration) -> Self {
        Self {
            program,
            named: None,
            auto_compact_window: None,
            config_dir: None,
            base_url: None,
            task_tools: false,
            approval_timeout,
            launch_env: Vec::new(),
            launch_secrets: Vec::new(),
        }
    }

    /// Sets the person's opt-in to the modern task tools for every run.
    pub fn with_task_tools(mut self, enabled: bool) -> Self {
        self.task_tools = enabled;
        self
    }
}

#[async_trait]
impl EngineDriver for ClaudeDriver {
    fn supports_approval(&self) -> bool {
        true
    }

    fn supports_approval_version(&self, version: Option<&str>) -> bool {
        approval::version_supported(version)
    }

    fn approval_model(&self, selected: &str, effective: Option<&str>) -> Option<String> {
        approval::pinned_model(selected, effective)
    }

    async fn start_approval(
        &self,
        spec: super::ApprovalSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        approval::start(self, spec, events)
    }
    fn descriptor(&self) -> EngineDescriptor {
        let (id, name) = self
            .named
            .clone()
            .unwrap_or_else(|| ("claude".into(), "Claude Code".into()));
        EngineDescriptor {
            id,
            name,
            tier: EngineTier::Native,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: true,
                sandbox: false,
                managed: true,
                skill_delivery: vec![
                    SkillDelivery::NativeSkillRoot,
                    SkillDelivery::McpSkillServer,
                ],
                goal_control: false,
                decline_feedback: true,
                permission_modes: orbyn_contracts::PermissionMode::ALL.to_vec(),
                background_tasks: true,
                stop_task: true,
                steer: true,
                fork: false,
                revert: true,
            },
        }
    }

    fn family(&self) -> String {
        "claude".into()
    }

    fn compaction_route(&self) -> CompactionRoute {
        claude_route()
    }

    fn instance(&self, instance: &ProviderInstance) -> Option<Arc<dyn EngineDriver>> {
        self.instance_with_env(instance, InstanceEnv::default())
    }

    fn instance_with_env(
        &self,
        instance: &ProviderInstance,
        env: InstanceEnv,
    ) -> Option<Arc<dyn EngineDriver>> {
        Some(Arc::new(self.named(instance, env)))
    }

    fn start_dir(&self, root: &Path, checkout: &Path, session: Option<&str>) -> Option<PathBuf> {
        Some(session_cwd(root, checkout, session))
    }

    fn console(&self, console: &ConsoleSpec<'_>) -> Option<ConsoleCommand> {
        Some(ConsoleCommand {
            program: self.program.clone(),
            args: console_args(console),
            cwd: session_cwd(console.root, console.checkout, Some(console.session)),
            title: "Claude console".into(),
        })
    }

    fn sign_in_command(&self) -> Option<String> {
        Some("claude auth login".into())
    }

    async fn tools(
        &self,
        _cwd: &Path,
        init: Option<&Value>,
        refresh: bool,
        probe: &crate::agents::tools_report::ToolsProbe,
    ) -> Result<Option<orbyn_contracts::EngineTools>> {
        // Asked in a neutral folder on purpose: `claude mcp list` starts the servers it
        // checks, and a project's `.mcp.json` must not run just because a page was opened.
        // A project's own servers show through the frame its runs report. The answer is
        // kept per engine id, so every thread of the engine shares it for half a minute.
        let listed = probe
            .claude
            .get(refresh, std::time::Duration::from_secs(30), || {
                list_mcp(&self.program)
            })
            .await;
        Ok(Some(claude_tools(listed.as_ref(), init)))
    }

    fn check_launch_available(&self) -> Result<()> {
        resolve_engine(&self.program).map(|_| ())
    }

    async fn probe(&self) -> EngineProbe {
        let mut probe = probe_cli(&self.program, &["--version"]).await;
        if probe.path.is_some() {
            let (auth, account) = probe_claude_login(
                &self.program,
                self.instance_id(),
                self.config_dir.as_deref(),
                self.base_url.as_deref(),
                &self.launch_env,
                &self.launch_secrets,
            )
            .await;
            probe.auth = Some(auth);
            probe.account = account;
        }
        probe.sign_in_command = Some("claude auth login".into());
        if probe.path.is_some() {
            let program = self.program.clone();
            tokio::spawn(async move { learn_servers(&program).await });
        }
        probe
    }

    async fn update_plan(&self, probe: &EngineProbe) -> Option<UpdatePlan> {
        maintenance::plan_update(probe, &maintenance::CLAUDE).await
    }

    fn manual_hint(&self) -> Option<String> {
        Some("Update Claude Code with the installer you used, then refresh.".into())
    }

    fn npm_package(&self) -> Option<&str> {
        Some(maintenance::CLAUDE.npm_package)
    }

    /// Asks the CLI itself, which works logged out and spends no model usage. If it
    /// cannot say, the aliases its docs name stand in and say so.
    async fn models(&self) -> Result<Option<ModelCatalog>> {
        Ok(Some(match self.initialize().await {
            Ok(response) => parse_capabilities(&response),
            Err(error) => documented_catalog(error.public_message()),
        }))
    }

    async fn limits(&self) -> Result<Option<Value>> {
        parse_usage_report(&self.control_probe(true).await?)
    }

    /// The list follows the CLI and its login: signing in changes which models
    /// appear, and an update can change everything.
    async fn catalog_key(&self) -> Option<String> {
        let probe = self.probe().await;
        Some(format!(
            "{:?}|{:?}|{:?}|{:?}",
            probe.version, probe.auth, self.config_dir, self.base_url
        ))
    }

    fn supports_one_shot(&self) -> bool {
        true
    }

    async fn one_shot(&self, prompt: &str, model: Option<&str>) -> Result<String> {
        // Title generation and the like read nothing and write nothing, so they run as `write_text` does: no tools,
        // strict MCP, hooks off and the permission mode that denies whatever would ask. They used to start with the
        // user's whole config, hooks and servers included.
        self.write_text(prompt, model).await
    }

    async fn write_text(&self, prompt: &str, model: Option<&str>) -> Result<String> {
        write_text::write_text(self, prompt, model).await
    }

    fn supports_writing(&self) -> bool {
        true
    }

    async fn start_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        // An older CLI reads only per-server rules, so a run that comes before the status
        // probe has named the servers waits for it, once, rather than start unguarded.
        if !SERVERS_LEARNED.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(8),
                learn_servers(&self.program),
            )
            .await;
        }
        if let Some(session) = spec.resume.as_deref() {
            self.clear_resume_at_except(session);
        } else {
            self.clear_resume_at();
        }
        let resume_at = spec.resume.as_deref().and_then(|s| self.take_resume_at(s));
        let process = self.launch(&spec, resume_at.as_deref())?;
        Ok(handle_for(process, spec, events, None))
    }

    fn can_warm(&self) -> bool {
        true
    }

    fn warm_key(&self, spec: &RunSpec) -> Option<String> {
        if self.peek_resume_at(spec.resume.as_deref()).is_some() {
            return None;
        }
        let command = resolve_engine(&self.program).ok()?;
        // A reinstall at the same path is a different program.
        let installed = std::fs::metadata(&command.program).ok()?;
        let modified = installed
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        // The run's own folder differs per run; what goes in it is compared instead.
        let mut neutral = spec.clone();
        neutral.run_dir = std::path::PathBuf::from("run");
        let config_dir = resolve_config_dir(self.config_dir.as_deref());
        let args: Vec<String> =
            run_args_with_config(&neutral, Path::new("run/mcp.json"), config_dir.as_deref())
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
        Some(
            json!({
                "program": command.program,
                "prefix": command.prefix.iter().map(|part| part.to_string_lossy()).collect::<Vec<_>>(),
                "size": installed.len(),
                "modified": modified.as_nanos().to_string(),
                "args": args,
                "cwd": spec.cwd,
                "mcp": spec.mcp_url,
                "settings": launch_settings(spec, self.auto_compact_window),
                "config_dir": self.config_dir,
                "base_url": self.base_url,
                "mode": spec.mode,
                "saved_login": crate::host::child_env::prefers_saved_login(),
            })
            .to_string(),
        )
    }

    async fn start_warm(&self, mut spec: RunSpec) -> Result<Option<WarmProcess>> {
        if self.peek_resume_at(spec.resume.as_deref()).is_some() {
            return Ok(None);
        }
        let Some(key) = self.warm_key(&spec) else {
            return Ok(None);
        };
        // The caller names a folder under the runs folder: this one holds the run's token.
        let dir = if spec.run_dir.as_os_str().is_empty() {
            ProbeDir::new()?
        } else {
            ProbeDir::create(spec.run_dir.clone())?
        };
        spec.run_dir = dir.path().to_path_buf();
        let process = self.launch(&spec, None)?;
        Ok(Some(WarmProcess { key, process, dir }))
    }

    async fn adopt_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
        warm: WarmProcess,
    ) -> Result<RunHandle> {
        let WarmProcess { process, dir, .. } = warm;
        Ok(handle_for(process, spec, events, Some(dir)))
    }

    async fn revert_session(
        &self,
        cwd: &Path,
        session: &str,
        before_turn: &str,
    ) -> Result<Option<String>> {
        self.revert_cli(cwd, session, before_turn)
    }

    async fn forget_revert(&self, _cwd: &Path, session: &str) {
        self.forget_resume_at(session);
    }
}

/// Starts `run_protocol` on a process. A warm process's folder lives as long as it.
fn handle_for(
    process: EngineProcess,
    spec: RunSpec,
    events: mpsc::Sender<EngineEvent>,
    dir: Option<ProbeDir>,
) -> RunHandle {
    let cancel = CancellationToken::new();
    let (input, steering) = mpsc::unbounded_channel();
    let (control, controls) = mpsc::unbounded_channel();
    let (live_tasks, active_guard) = register_active_run(&spec.thread_id, control.clone());
    let protocol = run_protocol(
        process,
        spec,
        events,
        Inputs {
            steering,
            controls,
            live_tasks,
        },
        cancel.clone(),
    );
    let task = tokio::spawn(async move {
        let _dir = dir;
        let _active_guard = active_guard;
        protocol.await;
    });
    RunHandle {
        cancel,
        task,
        input: Some(input),
        control: Some(control),
    }
}

/// Margin over the approval timeout, so the service answers (expires) before Claude gives up on the call.
const APPROVAL_MARGIN: Duration = Duration::from_secs(60);
/// Below the 2^31-1 ms a JavaScript timer can hold (about 24.8 days), so a huge approval timeout cannot wrap to zero.
const TIMEOUT_MAX: Duration = Duration::from_secs(24 * 24 * 60 * 60);

/// The run's `--mcp-config`. The permission prompt is one long MCP call that waits for a person, and Claude
/// Code drops an HTTP MCP request that has no response byte after the greater of 60 s, the server's tool
/// `timeout` and `MCP_TIMEOUT`; the same `timeout` raises the idle limit's floor (documented under
/// "MCP_TOOL_TIMEOUT" in https://code.claude.com/docs/en/mcp). Without it the call died at 60 s and the
/// service expired the approval as `system:abandoned`.
pub(super) fn mcp_config(url: Option<&str>, approval_timeout: Duration) -> Value {
    let timeout = approval_timeout
        .saturating_add(APPROVAL_MARGIN)
        .min(TIMEOUT_MAX)
        .as_millis() as u64;
    json!({
        "mcpServers": { (MCP_SERVER_NAME): { "type": "http", "url": url, "timeout": timeout } }
    })
}

impl ClaudeDriver {
    /// Writes a run's files into its folder and starts the CLI on them.
    fn launch(&self, spec: &RunSpec, resume_at: Option<&str>) -> Result<EngineProcess> {
        args::check_effort(spec.effort.as_deref())?;
        let command = resolve_engine(&self.program)?;
        let mcp_path = spec.run_dir.join("mcp.json");
        let servers = mcp_config(spec.mcp_url.as_deref(), self.approval_timeout);
        write_private(&mcp_path, servers.to_string().as_bytes())?;
        if let Some(settings) = launch_settings(spec, self.auto_compact_window) {
            write_private(&run_settings_path(spec), settings.to_string().as_bytes())?;
        }
        let config_dir = resolve_config_dir(self.config_dir.as_deref());
        let args = args::run_args_with_resume_at(spec, &mcp_path, config_dir.as_deref(), resume_at);
        let env = self.build_launch_env(
            spec,
            spec.confine.is_none() && parity::chrome::is_chrome_enabled(config_dir.as_deref()),
        );
        let env_refs: Vec<(&str, &str)> =
            env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let process =
            spawn_engine_confined(&command, &args, &spec.cwd, &env_refs, spec.confine.as_ref())?;
        track_worker_tree(spec, &process);
        Ok(process)
    }

    /// Reads the CLI's `initialize` response from a process that never gets a
    /// prompt, in an empty folder of its own.
    async fn initialize(&self) -> Result<Value> {
        self.control_probe(false).await
    }

    async fn control_probe(&self, usage: bool) -> Result<Value> {
        let command = resolve_engine(&self.program)?;
        let dir = ProbeDir::new()?;
        let mcp_config = dir.path().join("mcp.json");
        let settings = dir.path().join("settings.json");
        write_private(
            &mcp_config,
            json!({ "mcpServers": {} }).to_string().as_bytes(),
        )?;
        write_private(
            &settings,
            json!({ "disableAllHooks": true }).to_string().as_bytes(),
        )?;
        let args = capability_args(&mcp_config, &settings);
        let extra = self.instance_env(false);
        let mut env = CAPABILITY_ENV.to_vec();
        env.extend(extra.iter().map(|(k, v)| (*k, v.as_str())));
        env.extend(
            self.launch_env
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str())),
        );
        env.extend(
            self.launch_secrets
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str())),
        );
        let mut process = spawn_engine_with(&command, &args, dir.path(), &env)?;
        let mut stream = FramedRead::new(
            process.stdout,
            LinesCodec::new_with_max_length(MAX_INITIALIZE_BYTES),
        );
        let response = async {
            let requests = if usage {
                vec![
                    (INITIALIZE_ID, "initialize", INITIALIZE_TIMEOUT),
                    (USAGE_ID, "get_usage", USAGE_TIMEOUT),
                ]
            } else {
                vec![(INITIALIZE_ID, "initialize", INITIALIZE_TIMEOUT)]
            };
            let mut answer = Value::Null;
            for (id, subtype, deadline) in requests {
                let frame = json!({ "type": "control_request", "request_id": id,
                    "request": { "subtype": subtype } });
                answer = tokio::time::timeout(deadline, async {
                    process
                        .stdin
                        .write_all(format!("{frame}\n").as_bytes())
                        .await?;
                    process.stdin.flush().await?;
                    read_control(&mut stream, id).await
                })
                .await
                .map_err(|_| probe_failed())??;
            }
            Ok(answer)
        }
        .await;
        drop(process.stdin);
        drop(stream);
        // A control-only probe has no turn to preserve. Always stop and reap it,
        // including malformed replies and deadline failures, before its cwd goes.
        process.child.terminate();
        if !matches!(
            tokio::time::timeout(EXIT_GRACE, process.child.wait()).await,
            Ok(Ok(_))
        ) && !matches!(
            tokio::time::timeout(EXIT_GRACE, process.child.child_mut().kill()).await,
            Ok(Ok(()))
        ) {
            return Err(probe_failed());
        }
        response
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tools_tests;
