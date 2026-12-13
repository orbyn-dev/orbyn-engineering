//! `HostDriver{family}`: an `EngineDriver` whose runs go through the engine host. Everything
//! that is not a run (probe, models, tools, updates, sign-in, history) stays with the Rust
//! driver it wraps, so turning the host on changes how a turn runs and nothing else.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::acp::{self, HostAcpAgent};
use super::connection::{Connection, RequestError};
use super::delta::DeltaMapper;
use super::frames::ErrorKind;
use super::outcome::HOST_STOPPED;
use super::pool::{HostStatus, Pool};
use super::run::Run;
use super::{confinement, options};
use crate::agents::driver::pipes::resolve_engine;
use crate::agents::driver::{
    ApprovalSpec, EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog,
    NativeSessionReplay, ProbeDir, RunHandle, RunKind, RunSpec, UpdatePlan, WarmProcess,
};
use crate::error::{CoreError, Result};

/// Which path a run takes: the SDK through the engine host, or the wrapped Rust (CLI) driver.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EnginePath {
    #[default]
    Sdk,
    Cli,
}

impl EnginePath {
    /// The `claude_engine_path` setting's value.
    pub fn from_preference(value: &Value) -> Result<Self> {
        match value.as_str() {
            Some("sdk") => Ok(Self::Sdk),
            Some("cli") => Ok(Self::Cli),
            _ => Err(CoreError::Invalid(
                "claude_engine_path is sdk or cli.".into(),
            )),
        }
    }
}

/// Read at the start of every run, so a change applies to the next run with no restart. An error
/// fails the run: an unreadable choice never becomes the other path.
pub type PathSetting = Arc<dyn Fn() -> Result<EnginePath> + Send + Sync>;

/// The SDK path always: families whose person has no choice.
pub(super) fn always_sdk() -> PathSetting {
    Arc::new(|| Ok(EnginePath::Sdk))
}

/// Non-secret check for whether a credential is saved in the OS keychain.
pub type SavedKeyCheck = Arc<dyn Fn() -> bool + Send + Sync>;

pub struct HostDriver {
    inner: Arc<dyn EngineDriver>,
    pool: Arc<Pool>,
    /// The person's own program (`claude`), which the SDK drives.
    program: String,
    /// The launch arguments the person configured for `program`; only Pi sends them.
    args: Vec<String>,
    /// The ACP agent this driver starts; `None` for every other family.
    acp: Option<HostAcpAgent>,
    path: PathSetting,
    has_saved_key: Option<SavedKeyCheck>,
    /// Tests read the Claude history from a fixture root instead of the person's folder.
    #[cfg(test)]
    history_root: Option<PathBuf>,
}

impl HostDriver {
    fn has_cursor_key(&self) -> bool {
        has_cursor_login_env() || self.has_saved_key.as_ref().is_some_and(|check| check())
    }

    /// Cursor's `models` RPC through the engine host: requires a saved or env API key and
    /// never falls back to `cursor-agent` or notes a start failure.
    async fn cursor_models(&self) -> Result<Option<ModelCatalog>> {
        if !self.has_cursor_key() {
            return Err(CoreError::EngineUnavailable(
                "API key required. Save a Cursor API key under API key storage to load models."
                    .to_owned(),
            ));
        }
        let connection = self
            .pool
            .acquire()
            .await
            .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
        match connection.request("models", json!({})).await {
            Ok(reply) => Ok(Some(cursor_catalog(&reply))),
            Err(RequestError::Unsupported(_)) => Ok(None),
            Err(error) => {
                if self.pool.is_sdk_missing() || error.sdk_missing() {
                    return Err(CoreError::EngineUnavailable(
                        "This build does not include the Cursor SDK.".to_owned(),
                    ));
                }
                if let RequestError::Failed(host_error) = &error
                    && host_error.effective_kind() == ErrorKind::Auth
                {
                    return Err(CoreError::EngineUnavailable(
                        "API key required. Check your saved Cursor API key and try again."
                            .to_owned(),
                    ));
                }
                Err(refused(error))
            }
        }
    }

    /// Pi's host-wide `models`: the host starts a throwaway `pi` in a private folder with the person's program and
    /// launch arguments and lists what it reports. A failed request is the caller's error; only a host that does
    /// not offer the request leaves Pi without a catalog.
    async fn pi_models(&self) -> Result<Option<ModelCatalog>> {
        let connection = self
            .pool
            .acquire()
            .await
            .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
        let probe = ProbeDir::new()?;
        let mut fields = json!({ "cwd": probe.path(), "piPath": self.program });
        if !self.args.is_empty() {
            fields["args"] = json!(self.args);
        }
        match connection.request("models", fields).await {
            Ok(reply) => Ok(Some(acp::catalog(&reply))),
            Err(RequestError::Unsupported(_)) => Ok(None),
            Err(error) => Err(refused(error)),
        }
    }

    /// True for the Claude family while the person's setting is the CLI path: the wrapped Rust driver runs, so it may warm.
    fn warms(&self) -> bool {
        self.pool.family == "claude" && (self.path)().is_ok_and(|path| path == EnginePath::Cli)
    }

    pub fn new(inner: Arc<dyn EngineDriver>, pool: Arc<Pool>, program: String) -> Self {
        // A caller that builds the ACP pool directly gets the host's default agent entry
        // from the program it named; the engine manager passes the known engine's shape
        // through `for_acp` instead.
        let acp = if pool.family == "acp" {
            Some(HostAcpAgent::new(
                "default",
                program.clone(),
                Vec::new(),
                Vec::new(),
                None,
            ))
        } else {
            None
        };
        Self {
            inner,
            pool,
            program,
            args: Vec::new(),
            acp,
            path: always_sdk(),
            has_saved_key: None,
            #[cfg(test)]
            history_root: None,
        }
    }

    /// The ACP family, whose agent the core resolved before the host starts it.
    pub fn for_acp(inner: Arc<dyn EngineDriver>, pool: Arc<Pool>, agent: HostAcpAgent) -> Self {
        Self {
            inner,
            pool,
            program: String::new(),
            args: Vec::new(),
            acp: Some(agent),
            path: always_sdk(),
            has_saved_key: None,
            #[cfg(test)]
            history_root: None,
        }
    }

    /// Checks whether a credential is saved in the OS keychain without reading the secret.
    #[must_use]
    pub fn with_saved_key(mut self, has_saved_key: SavedKeyCheck) -> Self {
        self.has_saved_key = Some(has_saved_key);
        self
    }

    /// The launch arguments the person configured for the program.
    #[must_use]
    pub fn with_args(mut self, args: Vec<String>) -> Self {
        self.args = args;
        self
    }

    /// Lets the person's setting pick the path for each run.
    #[must_use]
    pub fn with_path(mut self, path: PathSetting) -> Self {
        self.path = path;
        self
    }

    /// Reads Claude history from `root` instead of the person's folder, for a test fixture.
    #[cfg(test)]
    #[must_use]
    pub fn with_history_root(mut self, root: PathBuf) -> Self {
        self.history_root = Some(root);
        self
    }

    pub fn pool(&self) -> &Arc<Pool> {
        &self.pool
    }

    pub async fn host_status(&self) -> HostStatus {
        self.pool.status().await
    }

    /// The path of the person's engine, for families that drive one.
    fn engine_path(&self) -> Result<Option<PathBuf>> {
        if self.pool.family == "claude" {
            return Ok(Some(resolve_engine(&self.program)?.program));
        }
        Ok(None)
    }

    /// Probes the engine, checking bundled `@cursor/sdk` and passive Cursor login state when `family == "cursor"`.
    pub(super) async fn probe_with_cursor_key(&self, has_cursor_key: bool) -> EngineProbe {
        if self.pool.family == "cursor" {
            let mut probe = EngineProbe::default();
            let host_status = self.pool.status().await;
            let host_program = self.pool.program();
            if !host_status.sdk_missing
                && host_program.is_file()
                && has_bundled_cursor_sdk(host_program)
            {
                probe.path = Some(host_program.to_path_buf());
            }
            probe.problem = self.pool.state().problem();
            // Hosted Cursor runs @cursor/sdk and API key storage, never `cursor-agent login`.
            probe.sign_in_command = None;
            probe.auth = Some(if probe.path.is_some() {
                if has_cursor_key {
                    orbyn_contracts::AuthState::LoggedIn
                } else {
                    orbyn_contracts::AuthState::LoggedOut
                }
            } else {
                orbyn_contracts::AuthState::Unknown
            });
            return probe;
        }

        let mut probe = self.inner.probe().await;
        if probe.problem.is_none() {
            probe.problem = self.pool.state().problem();
        }
        probe
    }

    /// Whether `family` carries `spec.context` in its own `open`/`send` options channel.
    /// Only Claude does (`options::claude` passes `spec.context` in `sdk.systemPrompt.append`).
    /// Every other hosted family (`acp`, `cursor`, `muse`, `pi`, `opencode`, and any future
    /// family without a dedicated context channel) sends `spec.prompt` on non-compact turns so
    /// workspace context, `<chief_of_staff_coordinator>`, handoffs and held Crew messages are
    /// never silently dropped.
    fn family_carries_context_in_options(family: &str) -> bool {
        match family {
            "claude" => true,
            "acp" | "cursor" | "muse" | "pi" | "opencode" | "fake" => false,
            _ => false,
        }
    }

    /// The turn's text. Orbyn's context goes in the system prompt (`options`) for the families that
    /// carry one (`claude`); every other hosted family receives `spec.prompt` (which prepends
    /// `spec.context`) whenever context is non-empty.
    /// `/compact` runs a compaction command rather than a prompt, so it goes as the user prompt alone.
    fn message<'a>(family: &str, spec: &'a RunSpec) -> &'a str {
        if !Self::family_carries_context_in_options(family)
            && spec.kind != RunKind::Compact
            && !spec.context.trim().is_empty()
        {
            &spec.prompt
        } else {
            &spec.user_prompt
        }
    }
}

fn has_bundled_cursor_sdk(host_program: &Path) -> bool {
    let Some(host_dir) = host_program.parent() else {
        return false;
    };
    [
        "sdk/node_modules/@cursor/sdk",
        "../Resources/sdk/node_modules/@cursor/sdk",
        "../node_modules/@cursor/sdk",
    ]
    .iter()
    .any(|rel| host_dir.join(rel).exists())
}

fn cursor_catalog(value: &Value) -> ModelCatalog {
    use orbyn_contracts::{ModelInfo, ModelOption, ModelOptionValue};

    let models = value
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let id = model.get("id").and_then(Value::as_str)?.to_owned();
            let variants = model.get("variants").and_then(Value::as_array);
            let mut default_variant = false;
            let mut default_params: Vec<(&str, &str)> = Vec::new();
            for variant in variants.into_iter().flatten() {
                if variant.get("isDefault").and_then(Value::as_bool) == Some(true) {
                    default_variant = true;
                    for param in variant
                        .get("params")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        if let (Some(pid), Some(pval)) = (
                            param.get("id").and_then(Value::as_str),
                            param.get("value").and_then(Value::as_str),
                        ) {
                            default_params.push((pid, pval));
                        }
                    }
                }
            }
            let options = match model.get("parameters").and_then(Value::as_array) {
                Some(parameters) => parameters
                    .iter()
                    .filter_map(|param| {
                        let param_id = param.get("id").and_then(Value::as_str)?.to_owned();
                        let param_label = param
                            .get("displayName")
                            .or_else(|| param.get("label"))
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .unwrap_or_else(|| param_id.clone());
                        let values: Vec<ModelOptionValue> = param
                            .get("values")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(|val| {
                                let val_id = val
                                    .get("value")
                                    .or_else(|| val.get("id"))
                                    .and_then(Value::as_str)?
                                    .to_owned();
                                let val_label = val
                                    .get("displayName")
                                    .or_else(|| val.get("label"))
                                    .and_then(Value::as_str)
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| val_id.clone());
                                let default = val.get("isDefault").and_then(Value::as_bool)
                                    == Some(true)
                                    || default_params
                                        .iter()
                                        .any(|(pid, pval)| *pid == param_id && *pval == val_id);
                                Some(ModelOptionValue {
                                    id: val_id,
                                    label: val_label,
                                    default,
                                    description: val
                                        .get("description")
                                        .and_then(Value::as_str)
                                        .map(str::to_owned),
                                })
                            })
                            .collect();
                        (!values.is_empty()).then_some(ModelOption {
                            id: param_id,
                            label: param_label,
                            values,
                        })
                    })
                    .collect(),
                None => acp::efforts_option(model),
            };
            let is_default =
                model.get("isDefault").and_then(Value::as_bool) == Some(true) || default_variant;
            Some(ModelInfo {
                label: model
                    .get("displayName")
                    .or_else(|| model.get("name"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| id.clone()),
                description: model
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                is_default,
                custom: false,
                options,
                input_modalities: Vec::new(),
                upgrade: None,
                id,
            })
        })
        .collect();
    ModelCatalog::engine(models)
}

fn has_cursor_login_env() -> bool {
    std::env::var_os("CURSOR_API_KEY").is_some_and(|value| !value.is_empty())
        || !crate::host::child_env::inherited_login("cursor")
            .0
            .is_empty()
}

/// A request that failed, as the error `start_run` returns.
fn refused(error: RequestError) -> CoreError {
    match error {
        RequestError::Closed => CoreError::EngineUnavailable(HOST_STOPPED.to_owned()),
        RequestError::Unsupported(kind) => {
            CoreError::EngineUnavailable(format!("The engine host does not offer {kind}."))
        }
        RequestError::Failed(error) => match error.effective_kind() {
            ErrorKind::SessionLost => CoreError::SessionLost,
            ErrorKind::Unsupported => CoreError::EngineUnavailable(
                "The engine host cannot restrict this run, so it was not started.".to_owned(),
            ),
            _ => CoreError::EngineUnavailable(
                error
                    .message_text()
                    .unwrap_or("The engine host refused the request.")
                    .to_owned(),
            ),
        },
    }
}

/// An `open` that failed, as the error `start_run` returns. ACP's mapping is one place
/// (`acp::open_failed`) so a later status hook is a one-line change.
fn begin_failed(family: &str, resume: bool, engine_id: &str, error: RequestError) -> CoreError {
    if family == "cursor"
        && let RequestError::Failed(host_error) = &error
        && host_error.effective_kind() == ErrorKind::Auth
    {
        return CoreError::EngineUnavailable(
            "API key required. Save a Cursor API key under API key storage and try again."
                .to_owned(),
        );
    }
    if family != "acp" {
        return refused(error);
    }
    let failed = match &error {
        RequestError::Failed(error) => Some(error),
        _ => None,
    };
    if let Some(error) = failed {
        let kind = error.effective_kind();
        // A resume an agent does not implement is the same sentence the Rust driver gives.
        if resume && kind == ErrorKind::Unsupported {
            return CoreError::Unsupported("This agent cannot resume its saved session.".into());
        }
        return acp::open_failed(engine_id, kind, error.message_text());
    }
    refused(error)
}

enum BeginError {
    Open(RequestError),
    Send(RequestError),
}

impl BeginError {
    fn sdk_missing(&self) -> bool {
        match self {
            Self::Open(error) | Self::Send(error) => error.sdk_missing(),
        }
    }
}

/// A `send` that failed, as the error `start_run` returns.
fn send_failed(family: &str, engine_id: &str, error: RequestError) -> CoreError {
    if let RequestError::Failed(host_error) = &error {
        match host_error.effective_kind() {
            ErrorKind::Unsupported => {
                return CoreError::Unsupported(
                    host_error
                        .message_text()
                        .unwrap_or("This provider does not support this request.")
                        .to_owned(),
                );
            }
            ErrorKind::InvalidRequest => {
                return CoreError::Invalid(
                    host_error
                        .message_text()
                        .unwrap_or("Invalid request.")
                        .to_owned(),
                );
            }
            _ => {}
        }
    }
    begin_failed(family, false, engine_id, error)
}

#[allow(clippy::too_many_arguments)]
async fn begin(
    connection: &Arc<Connection>,
    family: &str,
    spec: &RunSpec,
    options: (Value, Value),
    confinement: Option<Value>,
    send_id: u64,
    message_id: &str,
    resume_at: Option<&str>,
) -> std::result::Result<(Value, Value), BeginError> {
    let operation = if spec.resume.is_some() {
        "resume"
    } else {
        "create"
    };
    let (open_options, send_options) = options;
    let mut open = json!({
        "operation": operation,
        "sessionId": spec.run_id,
        "cwd": spec.cwd,
        "options": open_options,
    });
    if let Some(resume) = &spec.resume {
        open["engineSessionId"] = json!(resume);
    }
    // Only a resume can rewind, and only the Claude family has this field. A create or
    // another family never carries a stale point.
    if operation == "resume"
        && let Some(resume_at) = resume_at
    {
        open["resumeAt"] = json!(resume_at);
    }
    if let Some(confinement) = confinement {
        open["confinement"] = confinement;
    }
    let opened = connection
        .request("open", open)
        .await
        .map_err(BeginError::Open)?;
    let text = HostDriver::message(family, spec);
    let message = if family == "pi" && !spec.attachments.is_empty() {
        let attachments: Vec<String> = spec
            .attachments
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        json!({
            "text": text,
            "attachments": attachments,
        })
    } else {
        json!(text)
    };
    let accepted = connection
        .request_accepting(
            send_id,
            "send",
            json!({
                "sessionId": spec.run_id,
                "message": message,
                "messageId": message_id,
                "options": send_options,
            }),
            send_id,
        )
        .await
        .map_err(BeginError::Send)?;
    Ok((opened, accepted))
}

#[async_trait]
impl EngineDriver for HostDriver {
    fn descriptor(&self) -> EngineDescriptor {
        let mut descriptor = self.inner.descriptor();
        // The Cursor SDK and Pi have no approval request: the one mode is No approvals, whatever the Rust driver offered.
        if matches!(self.pool.family.as_str(), "cursor" | "pi") {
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
        // Named instances keep the Rust driver: the host is one process per family.
        self.inner.instance(instance)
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
            "claude" => options::claude(&spec, claude_path.as_deref()),
            "cursor" => options::cursor(&spec),
            "muse" => options::muse(&spec),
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
        let send_options = if matches!(family.as_str(), "cursor" | "muse" | "pi") {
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
            events,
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
        self.inner.limits().await
    }

    async fn models(&self) -> Result<Option<ModelCatalog>> {
        if self.pool.family == "muse" {
            return Ok(None);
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
        let engine = self.inner.descriptor().id;
        let connection = self
            .pool
            .acquire()
            .await
            .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
        // A live run's session answers for its own catalog; without one the host starts a
        // throwaway agent in a private folder, as the Rust driver's probe does.
        let _probe;
        let fields = match self.pool.open_session(&engine) {
            Some(session) => json!({ "sessionId": session }),
            None => {
                _probe = ProbeDir::new()?;
                agent.probe_fields(_probe.path())?
            }
        };
        match connection.request("models", fields).await {
            Ok(reply) => Ok(Some(acp::catalog(&reply))),
            Err(RequestError::Unsupported(_)) => Ok(None),
            Err(error) => Err(refused(error)),
        }
    }

    async fn mcp_app_tool_call(
        &self,
        cwd: &Path,
        server: &str,
        tool: &str,
        arguments: &Value,
    ) -> Result<Value> {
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
        if self.pool.family == "pi" {
            return super::pi_session::revert(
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
        let engine = self.inner.descriptor().id;
        #[cfg(test)]
        if let Some(root) = self.history_root.as_deref() {
            let at = crate::agents::claude_history::resume_point_in(
                root,
                session,
                before_turn,
                Some(cwd),
            )?;
            self.pool.note_resume_at(&engine, session, &at)?;
            return Ok(None);
        }
        let at = crate::agents::claude_history::resume_point(session, before_turn, Some(cwd))?;
        self.pool.note_resume_at(&engine, session, &at)?;
        Ok(None)
    }

    async fn fork_session(
        &self,
        cwd: &Path,
        session: &str,
        at_turn: Option<&str>,
    ) -> Result<Option<String>> {
        if self.pool.family == "pi" {
            return super::pi_session::fork(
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
        self.inner.supports_writing()
    }

    fn supports_one_shot(&self) -> bool {
        if matches!(self.pool.family.as_str(), "muse" | "pi" | "cursor") {
            return false;
        }
        self.inner.supports_one_shot()
    }

    async fn one_shot(&self, prompt: &str, model: Option<&str>) -> Result<String> {
        if matches!(self.pool.family.as_str(), "muse" | "pi" | "cursor") {
            return Err(CoreError::Unsupported(
                "This engine cannot answer a one-off request.".into(),
            ));
        }
        self.inner.one_shot(prompt, model).await
    }

    async fn write_text(&self, prompt: &str, model: Option<&str>) -> Result<String> {
        self.inner.write_text(prompt, model).await
    }
}

/// Maps each engine-host family's advertised capabilities (`engine-host/src/families/*.mjs`)
/// onto `EngineCapabilities`.
fn apply_host_family_capabilities(
    family: &str,
    capabilities: &mut orbyn_contracts::EngineCapabilities,
) {
    match family {
        "claude" => {
            capabilities.background_tasks = true;
            capabilities.stop_task = true;
            capabilities.steer = true;
            capabilities.fork = true;
            capabilities.revert = true;
        }
        "codex" => {
            capabilities.background_tasks = true;
            capabilities.stop_task = false;
            capabilities.steer = true;
            capabilities.fork = true;
            capabilities.revert = true;
        }
        "opencode" => {
            capabilities.background_tasks = true;
            capabilities.stop_task = true;
            capabilities.steer = true;
            capabilities.fork = true;
            capabilities.revert = false;
        }
        "pi" => {
            capabilities.background_tasks = false;
            capabilities.stop_task = false;
            capabilities.steer = true;
            capabilities.fork = true;
            capabilities.revert = true;
        }
        "cursor" | "muse" | "acp" => {
            capabilities.background_tasks = false;
            capabilities.stop_task = false;
            capabilities.steer = true;
            capabilities.fork = false;
            capabilities.revert = false;
        }
        _ => {}
    }
}
