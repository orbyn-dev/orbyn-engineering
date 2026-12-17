use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::agents::driver::host::delta::DeltaMapper;
use crate::agents::driver::host::run::Run;
use crate::agents::driver::host::{confinement, muse_opencode, options};
use crate::agents::driver::{
    ApprovalSpec, EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog,
    NativeSessionReplay, RunHandle, RunSpec, UpdatePlan, WarmProcess,
};
use crate::error::Result;
#[async_trait]
impl EngineDriver for HostDriver {
    fn descriptor(&self) -> EngineDescriptor {
        let mut descriptor = self.inner.descriptor();
        // The Cursor SDK has no approval request: the one mode is No approvals, whatever the Rust driver offered.
        if self.pool.family == "cursor" {
            descriptor.capabilities.permission_modes =
                vec![orbyn_contracts::PermissionMode::NoApprovals];
        }
        // When configured for the CLI path, the wrapped Rust driver runs and owns its capabilities.
        let cli_path = (self.path)().is_ok_and(|path| path == EnginePath::Cli);
        if !cli_path {
            apply_host_family_capabilities(&self.pool.family, &mut descriptor.capabilities);
        }
        // Pi reaches Orbyn's MCP tools (skill tools included) through Orbyn's own extension (`pi_extension`).
        descriptor
    }
    fn supports_approval(&self) -> bool {
        self.inner.supports_approval()
    }
    fn supports_approval_version(&self, version: Option<&str>) -> bool {
        self.inner.supports_approval_version(version)
    }
    fn approval_model(&self, selected: &str, effective: Option<&str>) -> Option<String> {
        self.inner.approval_model(selected, effective)
    }
    async fn start_approval(
        &self,
        spec: ApprovalSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        self.inner.start_approval(spec, events).await
    }
    fn check_launch_available(&self) -> Result<()> {
        if self.pool.family == "cursor" {
            if self.pool.is_sdk_missing() {
                return Err(CoreError::EngineUnavailable(
                    "This build does not include the Cursor SDK.".into(),
                ));
            }
            return Ok(());
        }
        self.inner.check_launch_available()
    }
    async fn native_session_capabilities(
        &self,
    ) -> Result<Option<orbyn_contracts::AcpSessionCapabilities>> {
        if matches!(self.pool.family.as_str(), "muse" | "pi" | "cursor") {
            return Ok(None);
        }
        self.inner.native_session_capabilities().await
    }
    async fn list_native_sessions(
        &self,
        cwd: &Path,
        cursor: Option<&str>,
    ) -> Result<orbyn_contracts::AcpNativeSessionPage> {
        if matches!(self.pool.family.as_str(), "muse" | "pi" | "cursor") {
            return Err(CoreError::Unsupported(
                "This engine cannot list native sessions.".into(),
            ));
        }
        self.inner.list_native_sessions(cwd, cursor).await
    }
    async fn load_native_session(
        &self,
        cwd: &Path,
        session_id: &str,
    ) -> Result<NativeSessionReplay> {
        if matches!(self.pool.family.as_str(), "muse" | "pi" | "cursor") {
            return Err(CoreError::Unsupported(
                "This engine cannot load native sessions.".into(),
            ));
        }
        self.inner.load_native_session(cwd, session_id).await
    }
    async fn delete_native_session(&self, cwd: &Path, session_id: &str) -> Result<()> {
        if matches!(self.pool.family.as_str(), "muse" | "pi" | "cursor") {
            return Err(CoreError::Unsupported(
                "This engine cannot delete native sessions.".into(),
            ));
        }
        self.inner.delete_native_session(cwd, session_id).await
    }

    async fn probe(&self) -> EngineProbe {
        self.probe_with_cursor_key(self.has_cursor_key()).await
    }

    fn family(&self) -> String {
        self.inner.family()
    }

    fn instance(
        &self,
        instance: &orbyn_contracts::ProviderInstance,
    ) -> Option<Arc<dyn EngineDriver>> {
        if self.pool.family == "cursor" {
            return Some(self.cursor_instance(instance));
        }
        let inner = self.inner.instance(instance)?;
        if self.pool.family == "claude" {
            return Some(self.claude_instance(inner, instance));
        }
        // Non-Claude named instances keep the Rust driver: the host is one process per family.
        Some(inner)
    }

    fn instance_with_env(
        &self,
        instance: &orbyn_contracts::ProviderInstance,
        env: InstanceEnv,
    ) -> Option<Arc<dyn EngineDriver>> {
        if self.pool.family == "cursor" {
            return Some(self.cursor_instance(instance));
        }
        let inner = self.inner.instance_with_env(instance, env.clone())?;
        if self.pool.family == "claude" {
            return Some(self.claude_instance_with_env(inner, instance, env));
        }
        // Non-Claude named instances keep the Rust driver: the host is one process per family.
        Some(inner)
    }

    fn resolves_from_checkout(&self) -> bool {
        self.inner.resolves_from_checkout()
    }

    fn start_dir(&self, root: &Path, checkout: &Path, session: Option<&str>) -> Option<PathBuf> {
        self.inner.start_dir(root, checkout, session)
    }

    async fn update_plan(&self, probe: &EngineProbe) -> Option<UpdatePlan> {
        self.inner.update_plan(probe).await
    }

    fn manual_hint(&self) -> Option<String> {
        self.inner.manual_hint()
    }

    async fn latest_version(&self) -> Option<String> {
        self.inner.latest_version().await
    }

    fn npm_package(&self) -> Option<&str> {
        self.inner.npm_package()
    }

    async fn start_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        let cli = (self.path)()? == EnginePath::Cli;
        let family = self.pool.family.clone();
        let engine = self.inner.descriptor().id;
        // A run that is not the rewound resume makes a waiting point stale: a create starts
        // a new session, and any other session is not the one the point names.
        if family == "claude" {
            match spec.resume.as_deref() {
                Some(session) if !cli => self.pool.clear_resume_at_except(&engine, session),
                _ => self.pool.clear_resume_at(&engine),
            }
        }
        // The person chose the CLI: the run is the Rust driver's, as if no host were here. Never a fallback.
        if cli {
            return self.inner.start_run(spec, events).await;
        }
        let mapper = DeltaMapper::for_family(&family)
            .ok_or_else(|| {
                CoreError::EngineUnavailable("This engine has no engine host mapping yet.".into())
            })?
            .with_cwd(&spec.cwd);
        // Refused here, before any process: a restriction that cannot be built is no run.
        let confinement = confinement::build(&spec, &family)?;
        // Claude prompt modifiers are prompt text, not native effort settings.
        if family == "claude" {
            crate::agents::driver::claude::args::check_effort(spec.effort.as_deref())?;
        }
        let claude_path = self.engine_path()?;
        let connection = self
            .pool
            .acquire()
            .await
            .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
        let send_id = connection.next_id();
        let route = connection
            .register(
                send_id,
                &spec.run_id,
                &spec.thread_id,
                self.pool.background_sink(),
            )
            .map_err(|_| {
                CoreError::EngineUnavailable(
                    "The engine host is stopping. Send your message again.".into(),
                )
            })?;
        let message_id = crate::agents::driver::claude::prompt_uuid();
        // A rewind is one open, on the Claude family and a resume only. Taking it here
        // consumes it, so a failed open or a later run never sends it again.
        let resume_at = if family == "claude" {
            spec.resume.as_deref().and_then(|session| {
                self.pool
                    .take_resume_at(&engine, session)
                    .filter(|at| crate::agents::claude_history::valid_uuid(at))
            })
        } else {
            None
        };
        let options = match family.as_str() {
            "claude" => self.claude_options(&spec, claude_path.as_deref(), &engine),
            "cursor" => self.cursor_open_options(&spec),
            "muse" => options::muse(&spec),
            "opencode" => options::opencode(&spec, &self.instance_env),
            "pi" => options::pi(&spec, &self.program, &self.args)?,
            "acp" => match self.acp.as_ref() {
                Some(agent) => options::acp(&spec, agent)?,
                None => {
                    return Err(CoreError::EngineUnavailable(
                        "The ACP engine was not given an agent.".into(),
                    ));
                }
            },
            _ => json!({}),
        };
        // Cursor's model and mode are per-send overrides as well as per-agent options; the
        // host hands them to `agent.send`. Muse takes the effort the same way.
        let send_options = if matches!(family.as_str(), "cursor" | "muse" | "opencode" | "pi") {
            options.clone()
        } else {
            json!({})
        };
        let (opened, accepted) = match begin(
            &connection,
            &family,
            &spec,
            (options, send_options),
            confinement,
            send_id,
            &message_id,
            resume_at.as_deref(),
        )
        .await
        {
            Ok(pair) => {
                // The SDK loaded before the host accepted the turn, so this build carries it.
                self.pool.note_sdk_present();
                pair
            }
            Err(error) => {
                let sdk_missing = error.sdk_missing();
                if sdk_missing {
                    self.pool.note_sdk_missing();
                }
                let error = match error {
                    BeginError::Open(err) => {
                        begin_failed(&family, spec.resume.is_some(), &engine, err)
                    }
                    BeginError::Send(err) => send_failed(&family, &engine, err),
                };
                connection.fire("closeSession", json!({ "sessionId": spec.run_id }));
                if sdk_missing {
                    // Say what is wrong: the SDK is not in this build, not that the run could not be restricted.
                    return Err(CoreError::EngineUnavailable(
                        "This build does not include the engine's SDK.".into(),
                    ));
                }
                return Err(error);
            }
        };
        let open_session = opened
            .get("engineSessionId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let accepted_session = accepted
            .get("engineSessionId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(session) = accepted_session.as_ref().or(open_session.as_ref()) {
            self.pool.note_session(&engine, &spec.thread_id, session);
        }
        let cancel = CancellationToken::new();
        let (input, steering) = mpsc::unbounded_channel();
        let can_stop_task = connection.has_capability("stopTask");
        let (control, controls) = if can_stop_task {
            let (tx, rx) = mpsc::unbounded_channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let run = Run {
            pool: self.pool.clone(),
            connection,
            route,
            send_id,
            session: spec.run_id.clone(),
            open_session,
            family,
            thread: spec.thread_id.clone(),
            engine,
            mapper,
            events: super::compaction::watch_hosted(self.acp.as_ref(), events, &spec.cwd),
            cancel: cancel.clone(),
            steering,
            controls,
            cancel_grace: self.pool.timings().cancel_grace,
            accepted,
            message_id,
            prompt_accepted: self.pool.family != "acp",
        };
        Ok(RunHandle {
            cancel,
            task: tokio::spawn(run.drive()),
            input: Some(input),
            control,
        })
    }

    async fn tools(
        &self,
        cwd: &Path,
        init: Option<&Value>,
        refresh: bool,
        probe: &crate::agents::tools_report::ToolsProbe,
    ) -> Result<Option<orbyn_contracts::EngineTools>> {
        // Muse Code, Pi, and hosted Cursor do not expose ACP tools through a CLI subprocess.
        if matches!(self.pool.family.as_str(), "muse" | "pi" | "cursor") {
            return Ok(None);
        }
        self.inner.tools(cwd, init, refresh, probe).await
    }

    async fn limits(&self) -> Result<Option<Value>> {
        match self.pool.family.as_str() {
            "cursor" => crate::agents::driver::host::cursor::limits_for(self).await,
            "muse" => muse_opencode::muse_limits(self).await,
            "opencode" => muse_opencode::opencode_limits(self).await,
            _ => self.inner.limits().await,
        }
    }

    async fn models(&self) -> Result<Option<ModelCatalog>> {
        // OpenCode's native host lists real per-model limits and tool capability; an
        // unsupported, failed or empty host answer falls through to the existing ACP list.
        if self.pool.family == "opencode" {
            if let Ok(Some(catalog)) = muse_opencode::opencode_models(self).await {
                return Ok(Some(catalog));
            }
        }
        if self.pool.family == "muse" {
            return muse_opencode::muse_models(self).await;
        }
        if self.pool.family == "pi" {
            return self.pi_models().await;
        }
        if self.pool.family == "cursor" {
            return self.cursor_models().await;
        }
        let Some(agent) = &self.acp else {
            return self.inner.models().await;
        };
        self.acp_models(agent).await
    }

    /// OpenCode's native family reads its model catalog from the wrapped ACP driver (the same
    /// `opencode acp` session), so an on-demand variant probe for a selected model delegates there.
    async fn probe_model_options(
        &self,
        model: &str,
    ) -> Result<Option<orbyn_contracts::ModelOption>> {
        if self.pool.family == "opencode" {
            return self.inner.probe_model_options(model).await;
        }
        Ok(None)
    }

    async fn mcp_app_tool_call(
        &self,
        cwd: &Path,
        server: &str,
        tool: &str,
        arguments: &Value,
    ) -> Result<Value> {
        if self.pool.family == "claude" && (self.path)()? == EnginePath::Sdk {
            return self.claude_mcp_call(cwd, server, tool, arguments).await;
        }
        self.inner
            .mcp_app_tool_call(cwd, server, tool, arguments)
            .await
    }

    async fn mcp_app_tool_info(
        &self,
        cwd: &Path,
        server: &str,
        tool: &str,
    ) -> Result<Option<Value>> {
        if self.pool.family == "claude" && (self.path)()? == EnginePath::Sdk {
            return self.claude_mcp_tool_info(cwd, server, tool).await;
        }
        self.inner.mcp_app_tool_info(cwd, server, tool).await
    }

    async fn feedback(
        &self,
        request: &orbyn_contracts::EngineFeedbackRequest,
    ) -> Result<orbyn_contracts::EngineFeedbackReceipt> {
        self.inner.feedback(request).await
    }

    async fn revert_session(
        &self,
        cwd: &Path,
        session: &str,
        before_turn: &str,
    ) -> Result<Option<String>> {
        if self.pool.family == "cursor" {
            return self.cursor_revert_session(cwd, session, before_turn).await;
        }
        if self.pool.family == "pi" {
            return crate::agents::driver::host::pi_session::revert(
                &self.pool,
                &self.program,
                &self.args,
                cwd,
                session,
                before_turn,
            )
            .await;
        }
        if self.pool.family != "claude" {
            return self.inner.revert_session(cwd, session, before_turn).await;
        }
        // The CLI path resumes the same file but has no `resumeAt`; a rewind there must
        // leave the handoff rather than claim a native rollback it cannot apply.
        if (self.path)()? == EnginePath::Cli {
            return Err(CoreError::Unsupported(
                "The Claude CLI path cannot rewind its saved session natively.".into(),
            ));
        }
        self.revert_claude_session(cwd, session, before_turn)
    }

    async fn fork_session(
        &self,
        cwd: &Path,
        session: &str,
        at_turn: Option<&str>,
    ) -> Result<Option<String>> {
        if self.pool.family == "pi" {
            return crate::agents::driver::host::pi_session::fork(
                &self.pool,
                &self.program,
                &self.args,
                cwd,
                session,
                at_turn,
            )
            .await;
        }
        self.inner.fork_session(cwd, session, at_turn).await
    }

    async fn forget_revert(&self, _cwd: &Path, session: &str) {
        if self.pool.family != "claude" {
            return;
        }
        let engine = self.inner.descriptor().id;
        self.pool.forget_resume_at(&engine, session);
    }

    async fn catalog_key(&self) -> Option<String> {
        if self.pool.family == "cursor" {
            return Some(if self.has_cursor_key() {
                "key".to_owned()
            } else {
                "no-key".to_owned()
            });
        }
        self.inner.catalog_key().await
    }

    fn console(
        &self,
        console: &crate::agents::console::ConsoleSpec<'_>,
    ) -> Option<crate::agents::console::ConsoleCommand> {
        self.inner.console(console)
    }

    fn sign_in_command(&self) -> Option<String> {
        if self.pool.family == "cursor" {
            return None;
        }
        self.inner.sign_in_command()
    }

    fn keeps_turn_overrides(&self) -> bool {
        self.pool.family == "pi" || self.inner.keeps_turn_overrides()
    }

    // A warm process is a CLI process. It exists only while the person's setting is the CLI path (read each time, as a run reads
    // it); on the SDK path the host starts its own, so nothing is warmed and an early process is never adopted.
    fn can_warm(&self) -> bool {
        self.warms() && self.inner.can_warm()
    }

    fn warm_key(&self, spec: &RunSpec) -> Option<String> {
        self.warms().then(|| self.inner.warm_key(spec)).flatten()
    }

    async fn start_warm(&self, spec: RunSpec) -> Result<Option<WarmProcess>> {
        if !self.warms() {
            return Ok(None);
        }
        self.inner.start_warm(spec).await
    }

    async fn adopt_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
        warm: WarmProcess,
    ) -> Result<RunHandle> {
        if self.warms() {
            // A CLI run invalidates a rewind point noted on the SDK path, as `start_run` does for every CLI run.
            self.pool.clear_resume_at(&self.inner.descriptor().id);
            return self.inner.adopt_run(spec, events, warm).await;
        }
        // The setting changed after the process was started: the run goes the SDK way and the early process is ended unused.
        drop(warm);
        self.start_run(spec, events).await
    }

    fn supports_writing(&self) -> bool {
        matches!(
            self.pool.family.as_str(),
            "cursor" | "muse" | "opencode" | "pi"
        ) || self.inner.supports_writing()
    }

    fn supports_one_shot(&self) -> bool {
        match self.pool.family.as_str() {
            "cursor" | "muse" | "opencode" | "pi" => true,
            _ => self.inner.supports_one_shot(),
        }
    }

    async fn one_shot(&self, prompt: &str, model: Option<&str>) -> Result<String> {
        match self.pool.family.as_str() {
            "cursor" => self.cursor_one_shot(prompt, model, None).await,
            "muse" | "opencode" => muse_opencode::host_one_shot(self, prompt, model).await,
            "pi" => {
                crate::agents::driver::host::pi_one_shot::one_shot(
                    &self.pool,
                    &self.program,
                    &self.args,
                    prompt,
                    model,
                    None,
                    None,
                )
                .await
            }
            _ => self.inner.one_shot(prompt, model).await,
        }
    }

    async fn write_text(&self, prompt: &str, model: Option<&str>) -> Result<String> {
        match self.pool.family.as_str() {
            "cursor" => {
                let dir = crate::agents::driver::ProbeDir::new()?;
                self.cursor_one_shot(prompt, model, Some(dir.path())).await
            }
            "muse" | "opencode" => muse_opencode::host_one_shot(self, prompt, model).await,
            "pi" => {
                crate::agents::driver::host::pi_one_shot::one_shot(
                    &self.pool,
                    &self.program,
                    &self.args,
                    prompt,
                    model,
                    None,
                    None,
                )
                .await
            }
            _ => self.inner.write_text(prompt, model).await,
        }
    }
}
