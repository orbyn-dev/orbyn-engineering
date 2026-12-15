//! One driver for any Agent Client Protocol agent: JSON-RPC 2.0 over stdio,
//! protocol version 1. The client advertises no file or terminal methods, so an
//! agent cannot act through Orbyn without asking.

mod antigravity;
mod compact;
mod events;
mod handshake;
mod models;
mod one_shot;
mod permissions;
mod replay;
mod run;
mod sessions;
mod sign_in;

use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AuthState, CustomEngine, EngineCapabilities, EngineTier, ModelOption, ModelOptionValue,
    SkillDelivery,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[cfg(test)]
use super::EngineOutcome;
use super::pipes::{resolve_engine, spawn_engine_confined, spawn_engine_with, track_worker_tree};
use super::rpc::RpcClient;
use super::worker_identity::worker_env;
use super::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, MCP_SERVER_NAME, ModelCatalog,
    ProbeDir, RunHandle, RunSpec,
};
use crate::agents::engines::start_issue::clear_start_issue;
#[cfg(test)]
use crate::agents::selection::MODE;
use crate::error::{CoreError, Result};
pub(crate) use antigravity::{
    attach_security_warning, host_wire_mode as antigravity_host_wire_mode,
};
pub(crate) use events::UpdateMapper;
use handshake::{StartFailure, StartNotes, note_start_failure, open_raw};
#[cfg(test)]
use handshake::{servers_for, servers_for_family};
use models::{delete_probe_session, parse_models, parse_session_options, probe_model_options};
use run::{ProtocolRunContext, run_protocol};
#[cfg(test)]
use run::{about_session, error_outcome, resolve_denied_outcome};
use sign_in::SignInSlot;
pub use sign_in::known_sign_in;

const CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// ACP's JSON-RPC code for a call the agent serves only after a sign-in. The message it
/// carries is the agent's own and is never taken as the reason.
const AUTH_REQUIRED: i64 = -32000;
/// How many models one probe tries, and how long it may take over them.
const MAX_PROBED_MODELS: usize = 24;
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);
const PROMPT_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
const CANCEL_GRACE: Duration = Duration::from_secs(5);
const METHOD_NOT_FOUND: i64 = -32601;
/// Prefix of a `ModelOption` id that names one of the agent's config options.
const CONFIG_PREFIX: &str = "config:";
/// Kiro's built-in engine id, and the session option that keeps its tools from running without asking.
const KIRO_ENGINE_ID: &str = "kiro";
const KIRO_AUTOPILOT_CONFIG_ID: &str = "autopilot";
const KIRO_AUTOPILOT_OFF: &str = "off";

pub struct AcpDriver {
    engine: CustomEngine,
    env: &'static [(&'static str, &'static str)],
    launch_env: Vec<(String, String)>,
    secret_source: Option<crate::agents::driver::host::SecretSource>,
    /// False for an agent that cannot ask before it edits.
    asks: bool,
    modes: Vec<orbyn_contracts::PermissionMode>,
    /// The known engine this one was made from, which names the CLIs it must not start.
    known: Option<&'static crate::agents::engines::known::KnownEngine>,
    advertises_auto: AtomicBool,
}

/// Why `command` must not be started for this engine, when it is another CLI. Every
/// start of the engine goes through here, native or hosted, so none can run the wrong program.
pub(crate) fn refusal(
    known: Option<&crate::agents::engines::known::KnownEngine>,
    command: &crate::host::process::ResolvedCommand,
) -> Option<CoreError> {
    let known = known.filter(|known| known.is_other(command))?;
    Some(CoreError::EngineUnavailable(format!(
        "Found a program at {} with the name of {}, but it is another program, so Orbyn did not start it. Get {} from its official page.",
        command.path.display(),
        known.name,
        known.name
    )))
}

/// The program to start for an ACP engine, and never one that is another CLI under the
/// engine's name.
pub(crate) fn resolve_agent(
    target: &str,
    known: Option<&crate::agents::engines::known::KnownEngine>,
) -> Result<crate::host::process::ResolvedCommand> {
    let found = resolve_engine(target)?;
    match refusal(known, &found) {
        Some(error) => Err(error),
        None => Ok(found),
    }
}

impl AcpDriver {
    /// The program to start, and never one that is another CLI under this engine's name.
    /// Every start of this engine goes through here, so none can run the wrong program.
    fn resolve(&self) -> Result<crate::host::process::ResolvedCommand> {
        resolve_agent(&self.engine.target, self.known)
    }

    fn sign_in_slot(&self) -> SignInSlot {
        SignInSlot {
            id: self.engine.id.clone(),
            launch: std::iter::once(self.engine.target.clone())
                .chain(self.engine.args.iter().cloned())
                .collect(),
        }
    }

    fn note_start_failure(&self, failure: &StartFailure) {
        note_start_failure(&self.engine.id, &self.engine.name, failure);
    }

    pub fn new(engine: CustomEngine) -> Self {
        Self {
            engine,
            env: &[],
            launch_env: Vec::new(),
            secret_source: None,
            asks: true,
            modes: orbyn_contracts::PermissionMode::ALL.to_vec(),
            known: None,
            advertises_auto: AtomicBool::new(false),
        }
    }

    /// `engine`, launched the way the table says that agent has to be.
    pub fn known(
        engine: CustomEngine,
        known: &'static crate::agents::engines::known::KnownEngine,
    ) -> Self {
        Self {
            engine,
            env: known.env,
            launch_env: Vec::new(),
            secret_source: None,
            asks: known.asks,
            // An engine that cannot ask before it acts has one mode: no approvals. Supervised and Auto edits
            // would tell a person they have approvals Orbyn cannot enforce (rule 8).
            modes: if known.asks {
                crate::agents::permission_modes::offered(known.id)
            } else {
                vec![orbyn_contracts::PermissionMode::NoApprovals]
            },
            known: Some(known),
            advertises_auto: AtomicBool::new(false),
        }
    }

    pub(crate) fn with_launch_env(mut self, env: Vec<(String, String)>) -> Self {
        self.launch_env = env;
        self
    }

    pub(crate) fn with_secret_source(
        mut self,
        source: crate::agents::driver::host::SecretSource,
    ) -> Self {
        self.secret_source = Some(source);
        self
    }

    pub(super) fn base_env(&self) -> Vec<(String, String)> {
        let mut owned: Vec<(String, String)> = self
            .env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        if !self.launch_env.is_empty() {
            crate::agents::agent_access::merge_env(&mut owned, self.launch_env.clone());
        }
        owned
    }

    async fn session_op(&self, op: sessions::Operation<'_>) -> Result<sessions::Output> {
        let owned = self.base_env();
        let env: Vec<(&str, &str)> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        sessions::perform(
            self.resolve()?,
            &self.engine,
            &env,
            &self.family(),
            self.secret_source.as_ref(),
            op,
        )
        .await
    }
}

impl AcpDriver {
    async fn models_result(&self) -> std::result::Result<ModelCatalog, StartFailure> {
        let command = self.resolve().map_err(StartFailure::core)?;
        let family = self.family();
        if family == "fx"
            && let Some(catalog) = crate::agents::engines::probe::fx_probe::probe_fx_models(
                &command.path.to_string_lossy(),
            )
            .await
            .map_err(StartFailure::core)?
        {
            return Ok(catalog);
        }
        if family == "kiro"
            && let Some(catalog) = crate::agents::engines::probe::kiro_probe::probe_kiro_catalog(
                &command.path.to_string_lossy(),
                &self.engine.args,
            )
            .await
        {
            return Ok(catalog);
        }
        let args: Vec<OsString> = self.engine.args.iter().map(OsString::from).collect();
        let dir = ProbeDir::new().map_err(StartFailure::core)?;
        let family = self.family();
        let owned = self.base_env();
        let env: Vec<(&str, &str)> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let process = spawn_confined_for(
            &family,
            &command,
            &args,
            dir.path(),
            &env,
            None,
            self.secret_source.as_ref(),
        )
        .map_err(StartFailure::core)?;
        let (rpc, _inbound) = RpcClient::start(process.stdin, process.stdout, true);
        let (id, session, init) =
            open_raw(&rpc, dir.path(), None, dir.path(), &self.sign_in_slot()).await?;
        if antigravity::is_antigravity(&family) {
            self.advertises_auto.store(
                antigravity::advertises_auto_mode(&session),
                Ordering::Relaxed,
            );
        }
        let options = parse_session_options(&session);
        let mut models = parse_models(&session);
        let probing = probe_model_options(&rpc, &id, &session, &options, &mut models);
        if tokio::time::timeout(PROBE_TIMEOUT, probing).await.is_err() {
            tracing::debug!("an agent took too long to list its models' options");
        }
        delete_probe_session(&rpc, &init, &id).await;
        let mut options = options;
        options.extend(self.effort_option());
        Ok(ModelCatalog {
            options,
            ..ModelCatalog::engine(models)
        })
    }

    /// The engine's own arguments, its permission-mode arguments, and its effort flag when it
    /// takes effort at launch and the level is one it knows.
    fn launch_args(
        &self,
        mode: orbyn_contracts::PermissionMode,
        effort: Option<&str>,
    ) -> Vec<OsString> {
        let mut args: Vec<OsString> = self.engine.args.iter().map(OsString::from).collect();
        if let Some(known) = self.known {
            args.extend(
                crate::agents::engines::known::mode_args(known.id, mode)
                    .iter()
                    .map(OsString::from),
            );
        }
        let launch = self
            .known
            .and_then(|known| crate::agents::engines::known::effort_launch(known.id));
        if let (Some(launch), Some(level)) = (launch, effort)
            && launch.levels.contains(&level)
        {
            args.push(launch.flag.into());
            args.push(level.into());
        }
        args
    }

    /// The effort choice for an engine that takes it as a launch flag, since it advertises none over ACP.
    fn effort_option(&self) -> Option<ModelOption> {
        let launch = self
            .known
            .and_then(|known| crate::agents::engines::known::effort_launch(known.id))?;
        Some(ModelOption {
            id: crate::agents::selection::EFFORT.to_owned(),
            label: "Thinking".to_owned(),
            values: launch
                .levels
                .iter()
                .map(|level| ModelOptionValue {
                    id: (*level).to_owned(),
                    label: (*level).to_owned(),
                    default: false,
                    description: None,
                })
                .collect(),
        })
    }
}

#[async_trait]
impl EngineDriver for AcpDriver {
    fn descriptor(&self) -> EngineDescriptor {
        let permission_modes = if self.asks
            && antigravity::is_antigravity(&self.family())
            && self.advertises_auto.load(Ordering::Relaxed)
        {
            crate::agents::permission_modes::offered_for_session(antigravity::FAMILY, &["auto"])
        } else {
            self.modes.clone()
        };
        EngineDescriptor {
            id: self.engine.id.clone(),
            name: self.engine.name.clone(),
            tier: EngineTier::Acp,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: self.asks,
                resume: true,
                mcp: true,
                sandbox: false,
                managed: self.asks,
                skill_delivery: vec![SkillDelivery::McpSkillServer],
                permission_modes,
                ..EngineCapabilities::default()
            },
        }
    }

    fn check_launch_available(&self) -> Result<()> {
        self.resolve().map(|_| ())
    }

    async fn native_session_capabilities(
        &self,
    ) -> Result<Option<orbyn_contracts::AcpSessionCapabilities>> {
        match self.session_op(sessions::Operation::Capabilities).await? {
            sessions::Output::Capabilities(caps) => Ok(Some(caps)),
            _ => unreachable!("capability operation returns capabilities"),
        }
    }

    async fn list_native_sessions(
        &self,
        cwd: &std::path::Path,
        cursor: Option<&str>,
    ) -> Result<orbyn_contracts::AcpNativeSessionPage> {
        match self
            .session_op(sessions::Operation::List { cwd, cursor })
            .await?
        {
            sessions::Output::Page(page) => Ok(page),
            _ => unreachable!("list operation returns a page"),
        }
    }

    async fn load_native_session(
        &self,
        cwd: &std::path::Path,
        session_id: &str,
    ) -> Result<super::NativeSessionReplay> {
        match self
            .session_op(sessions::Operation::Load {
                cwd,
                id: session_id,
            })
            .await?
        {
            sessions::Output::Replay(replay) => Ok(replay),
            _ => unreachable!("load operation returns replay"),
        }
    }

    async fn delete_native_session(&self, _cwd: &std::path::Path, session_id: &str) -> Result<()> {
        match self
            .session_op(sessions::Operation::Delete { id: session_id })
            .await?
        {
            sessions::Output::Deleted => Ok(()),
            _ => unreachable!("delete operation returns acknowledgement"),
        }
    }

    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: crate::host::process::resolve(&self.engine.target).map(|command| command.path),
            auth: Some(AuthState::NotApplicable),
            sign_in_command: known_sign_in(&self.engine.id),
            ..EngineProbe::default()
        }
    }

    fn sign_in_command(&self) -> Option<String> {
        known_sign_in(&self.engine.id)
    }

    fn manual_hint(&self) -> Option<String> {
        crate::agents::engines::known::manual_hint(&self.family()).map(str::to_owned)
    }

    fn npm_package(&self) -> Option<&str> {
        crate::agents::engines::known::npm_package(&self.family())
    }

    fn family(&self) -> String {
        self.known
            .map_or_else(|| self.engine.id.clone(), |known| known.id.to_owned())
    }

    fn supports_one_shot(&self) -> bool {
        self.asks
    }

    async fn one_shot(&self, prompt: &str, model: Option<&str>) -> Result<String> {
        if !self.supports_one_shot() {
            return Err(CoreError::Unsupported(
                "This engine cannot answer a one-off request.".into(),
            ));
        }
        one_shot::run_one_shot(self, prompt, model).await
    }

    /// ACP has no listing call, so this opens a session in a temp folder, reads
    /// what the agent reports for it, and ends the process. No prompt is sent.
    async fn models(&self) -> Result<Option<ModelCatalog>> {
        match self.models_result().await {
            Ok(catalog) => {
                clear_start_issue(&self.engine.id);
                Ok(Some(catalog))
            }
            Err(failure) => {
                if failure.auth_required {
                    self.note_start_failure(&failure);
                }
                Err(*failure.error)
            }
        }
    }

    async fn start_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        let command = self.resolve().map_err(|error| {
            let failure = StartFailure::core(error);
            self.note_start_failure(&failure);
            *failure.error
        })?;
        let args = self.launch_args(spec.mode, spec.effort.as_deref());
        let identity = spec.crew_task.as_deref().map_or_else(Vec::new, |task| {
            worker_env(task, &self.engine.id, spec.model.as_deref())
        });
        let mut owned = self.base_env();
        if !identity.is_empty() {
            crate::agents::agent_access::merge_env(&mut owned, identity);
        }
        if let Some(known) = self.known {
            let mode_env = crate::agents::engines::known::mode_env(known.id, spec.mode);
            if !mode_env.is_empty() {
                crate::agents::agent_access::merge_env(
                    &mut owned,
                    mode_env
                        .iter()
                        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                        .collect(),
                );
            }
        }
        crate::agents::agent_access::merge_env(&mut owned, crate::agents::agent_access::env(&spec));
        let env: Vec<(&str, &str)> = owned
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let family = self.family();
        let mode = spec.mode;
        let process = spawn_confined_for(
            &family,
            &command,
            &args,
            &spec.cwd,
            &env,
            spec.confine.as_ref(),
            self.secret_source.as_ref(),
        )
        .map_err(|error| {
            let failure = StartFailure::core(error);
            self.note_start_failure(&failure);
            *failure.error
        })?;
        track_worker_tree(&spec, &process);
        let cancel = CancellationToken::new();
        let context = ProtocolRunContext {
            slot: self.sign_in_slot(),
            path: command.path.display().to_string(),
            notes: StartNotes {
                id: self.engine.id.clone(),
                name: self.engine.name.clone(),
            },
            family: family.clone(),
        };
        let task = tokio::spawn(antigravity::with_run_context(
            &family,
            mode,
            run_protocol(process, spec, events, cancel.clone(), context),
        ));
        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}

pub(super) fn spawn_confined_for(
    family: &str,
    command: &crate::host::process::ResolvedCommand,
    args: &[OsString],
    cwd: &std::path::Path,
    env: &[(&str, &str)],
    confine: Option<&crate::host::confine::Confinement>,
    secret_source: Option<&crate::agents::driver::host::SecretSource>,
) -> Result<super::pipes::EngineProcess> {
    if antigravity::is_antigravity(family) {
        antigravity::spawn_confined_with_secret(command, args, cwd, env, confine, secret_source)
    } else if confine.is_some() {
        spawn_engine_confined(command, args, cwd, env, confine)
    } else {
        spawn_engine_with(command, args, cwd, env)
    }
}

#[cfg(test)]
use handshake::agent_label_for;

/// The MCP servers an `open` over the engine host carries. The host negotiates the
/// transports the agent advertised, so this side cannot pick HTTP for an agent that
/// supports it. The stdio bridge, which ACP requires every agent to support, is used
/// whenever this build can start it; HTTP is the fallback for a build without the
/// bridge, and the host skips it when the agent does not advertise HTTP.
pub(crate) fn host_mcp_servers(url: Option<&str>, run_dir: &std::path::Path) -> Value {
    let Some(url) = url else {
        return json!([]);
    };
    if let Some(program) = crate::agents::acp_mcp_bridge::bridge_program()
        && let Ok(file) = crate::agents::acp_mcp_bridge::write_endpoint(run_dir, url)
    {
        return json!([crate::agents::acp_mcp_bridge::stdio_server(&program, &file)]);
    }
    json!([{"type":"http","name":MCP_SERVER_NAME,"url":url,"headers":[]}])
}

/// A `session/request_permission` as the approval gate sees it. The host puts the
/// request's own parameters in the frame's `input`, with the tool call it names.
pub(crate) fn permission_action(input: &Value) -> crate::governance::approvals::ActionAsk {
    let (kind, target, summary) = permissions::classify(input);
    let paths = permissions::gate_paths(input, kind);
    let mut detail = input.clone();
    antigravity::attach_security_warning(&mut detail);
    crate::governance::approvals::ActionAsk {
        kind,
        target,
        summary,
        detail,
        paths,
    }
}

#[cfg(test)]
mod tests;
