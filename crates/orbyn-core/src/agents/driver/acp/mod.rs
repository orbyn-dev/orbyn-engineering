//! One driver for any Agent Client Protocol agent: JSON-RPC 2.0 over stdio,
//! protocol version 1. The client advertises no file or terminal methods, so an
//! agent cannot act through Orbyn without asking.

mod events;
mod models;
mod permissions;
mod replay;
mod sessions;
mod sign_in;

use std::collections::HashSet;
use std::ffi::OsString;
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, CustomEngine, EngineCapabilities, EngineStartIssueKind, EngineTier,
    ModelOption, ModelOptionValue, SkillDelivery,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::pipes::{
    EngineProcess, StderrTail, exit_message, resolve_engine, spawn_engine_confined,
    spawn_engine_with, track_worker_tree,
};
use super::rpc::{Inbound, RpcCallError, RpcClient};
use super::worker_identity::{with_identity, worker_env};
use super::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, MCP_SERVER_NAME,
    ModelCatalog, ProbeDir, RunHandle, RunKind, RunSpec,
};
use crate::agents::engines::start_issue::{clear_start_issue, note_start_issue};
use crate::agents::selection::MODE;
use crate::error::{CoreError, Result};
use crate::host::process::ManagedChild;
pub(crate) use events::UpdateMapper;
use models::{
    delete_probe_session, enforce_kiro_autopilot, parse_models, parse_session_options,
    probe_model_options, require_offered, select_effort, select_model,
};
use permissions::{DenialSlot, answer_request, stop_outcome_for};
use replay::{RestoreFailure, resume_without_replay};
use sign_in::SignInSlot;
pub use sign_in::known_sign_in;

const CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// ACP's JSON-RPC code for a call the agent serves only after a sign-in. The message it
/// carries is the agent's own and is never taken as the reason.
const AUTH_REQUIRED: i64 = -32000;
/// JSON-RPC's invalid-request code. fx 0.0.18 answers its handshake with it, and this sentence, when it has no
/// sign-in (https://fx.sh/docs/using-fx/acp); no other -32600 is a sign-in.
const INVALID_REQUEST: i64 = -32600;
const FX_NEEDS_SIGN_IN: &str = "fx needs access to Vercel AI Gateway.";
/// How many models one probe tries, and how long it may take over them.
const MAX_PROBED_MODELS: usize = 24;
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);
const ONE_SHOT_TIMEOUT: Duration = Duration::from_secs(30);
const ONE_SHOT_CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);
const ONE_SHOT_MAX_BYTES: usize = 64 * 1024;
const PROMPT_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
const COMPACT_COMMANDS_WAIT: Duration = Duration::from_millis(500);
const CANCEL_GRACE: Duration = Duration::from_secs(5);
const METHOD_NOT_FOUND: i64 = -32601;
/// Prefix of a `ModelOption` id that names one of the agent's config options.
const CONFIG_PREFIX: &str = "config:";
/// Kiro's built-in engine id, and the session option that keeps its tools from running without asking.
const KIRO_ENGINE_ID: &str = "kiro";
const KIRO_AUTOPILOT_CONFIG_ID: &str = "autopilot";
const KIRO_AUTOPILOT_OFF: &str = "off";
/// A re-advert correction is fire-and-forget, but a Kiro that never answers it must not hold resources: the
/// write gives up after this long and the failure is logged.
const KIRO_CORRECTION_TIMEOUT: Duration = Duration::from_secs(5);
/// The longest reason the core puts in a failed-start message.
const MAX_REASON_CHARS: usize = 160;

/// A start that failed, in the core's words. The agent's message is never kept: a status
/// note is shown to the person and must not carry an engine's raw output.
struct StartFailure {
    error: Box<CoreError>,
    /// The agent answered with ACP's auth-required code, or fx's sign-in sentence under -32600.
    auth_required: bool,
    reason: String,
}

impl StartFailure {
    /// A failure the RPC layer reported, with a stage the core wrote. The code is the
    /// only thing read from the agent.
    fn agent(error: RpcCallError, reason: &'static str) -> Self {
        let RpcCallError { code, error } = error;
        let auth_required = code == Some(AUTH_REQUIRED)
            || (code == Some(INVALID_REQUEST)
                && matches!(&error, CoreError::EngineUnavailable(text) if text.starts_with(FX_NEEDS_SIGN_IN)));
        Self {
            error: Box::new(error),
            auth_required,
            reason: reason.to_owned(),
        }
    }

    /// A failure this driver or the core produced. Only call this with an error whose
    /// text the core wrote, never with an agent's message.
    fn core(error: CoreError) -> Self {
        let reason = short_reason(&error);
        Self {
            error: Box::new(error),
            auth_required: false,
            reason,
        }
    }

    /// A core failure with a stage the core wrote, for an error whose own text may quote
    /// the agent.
    fn core_at(error: CoreError, reason: &'static str) -> Self {
        Self {
            error: Box::new(error),
            auth_required: false,
            reason: reason.to_owned(),
        }
    }

    fn restore(failure: RestoreFailure) -> Self {
        Self {
            error: failure.error,
            auth_required: failure.auth_required,
            reason: "the agent did not reopen the session".to_owned(),
        }
    }
}

/// The core's own short words for a failure.
fn short_reason(error: &CoreError) -> String {
    let words = match error {
        CoreError::NotFound(text)
        | CoreError::Invalid(text)
        | CoreError::Unsupported(text)
        | CoreError::EngineUnavailable(text)
        | CoreError::UnsupportedOption(text) => text.clone(),
        CoreError::SessionLost => "the engine no longer has this session".to_owned(),
        other => other.public_message(),
    };
    let line = words.lines().next().unwrap_or_default().trim();
    let short: String = line.chars().take(MAX_REASON_CHARS).collect();
    if short.is_empty() {
        "the agent did not answer".to_owned()
    } else {
        short
    }
}

/// Writes the core's sentence for a start failure, keyed by the engine id the sign-in
/// capture uses. An agent's own words never reach it.
fn note_start_failure(id: &str, name: &str, failure: &StartFailure) {
    let (kind, message) = if failure.auth_required {
        (
            EngineStartIssueKind::SignedOut,
            match known_sign_in(id) {
                Some(command) => format!("{name} isn't signed in. Run {command}, then try again."),
                None => {
                    format!("{name} isn't signed in. Sign in with its own app, then try again.")
                }
            },
        )
    } else {
        let reason = failure.reason.trim_end_matches('.').trim();
        let reason = if reason.is_empty() {
            "the agent did not answer"
        } else {
            reason
        };
        let mut chars = reason.chars();
        let reason: String = chars
            .next()
            .map(|first| first.to_uppercase().chain(chars).collect())
            .unwrap_or_default();
        (
            EngineStartIssueKind::Failed,
            format!("Couldn't run {name}. {reason}."),
        )
    };
    note_start_issue(id, kind, &message);
}

/// Which engine a spawned run belongs to, for its start issue.
struct StartNotes {
    id: String,
    name: String,
}

impl StartNotes {
    /// The handshake and session opened: nothing is wrong with this engine's start.
    fn started(&self) {
        clear_start_issue(&self.id);
    }

    fn failed(&self, failure: &StartFailure) {
        note_start_failure(&self.id, &self.name, failure);
    }
}

pub struct AcpDriver {
    engine: CustomEngine,
    env: &'static [(&'static str, &'static str)],
    /// False for an agent that cannot ask before it edits.
    asks: bool,
    modes: Vec<orbyn_contracts::PermissionMode>,
    /// The known engine this one was made from, which names the CLIs it must not start.
    known: Option<&'static crate::agents::engines::known::KnownEngine>,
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
            asks: true,
            modes: orbyn_contracts::PermissionMode::ALL.to_vec(),
            known: None,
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
            asks: known.asks,
            // An engine that cannot ask before it acts has one mode: no approvals. Supervised and Auto edits
            // would tell a person they have approvals Orbyn cannot enforce (rule 8).
            modes: if known.asks {
                crate::agents::permission_modes::offered(known.id)
            } else {
                vec![orbyn_contracts::PermissionMode::NoApprovals]
            },
            known: Some(known),
        }
    }
}

impl AcpDriver {
    async fn models_result(&self) -> std::result::Result<ModelCatalog, StartFailure> {
        let command = self.resolve().map_err(StartFailure::core)?;
        let args: Vec<OsString> = self.engine.args.iter().map(OsString::from).collect();
        let dir = ProbeDir::new().map_err(StartFailure::core)?;
        let process =
            spawn_engine_with(&command, &args, dir.path(), self.env).map_err(StartFailure::core)?;
        let (rpc, _inbound) = RpcClient::start(process.stdin, process.stdout, true);
        let (id, session, init) =
            open_raw(&rpc, dir.path(), None, dir.path(), &self.sign_in_slot()).await?;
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

    /// Runs a single bounded, tool-free ACP prompt inside a fresh empty temp folder and
    /// deletes/closes the temporary session when done. Any permission request is denied
    /// immediately so a one-shot call never reads, writes or executes tools.
    async fn run_one_shot(&self, prompt: &str, model: Option<&str>) -> Result<String> {
        let command = self.resolve()?;
        let args = self.launch_args(orbyn_contracts::PermissionMode::Supervised, None);
        let dir = ProbeDir::new()?;
        let _process = spawn_engine_with(&command, &args, dir.path(), self.env)?;
        let (rpc, mut inbound) = RpcClient::start(_process.stdin, _process.stdout, true);
        let slot = self.sign_in_slot();
        let family = self.family();
        tokio::time::timeout(ONE_SHOT_TIMEOUT, async move {
            let (session_id, session, init) = open_raw(&rpc, dir.path(), None, dir.path(), &slot)
                .await
                .map_err(|failure| *failure.error)?;
            let result = async {
                enforce_kiro_autopilot(&rpc, &session_id, &session, &family).await?;
                if let Some(model) = crate::agents::selection::explicit_model(model) {
                    let _ = select_model(&rpc, &session_id, &session, model).await?;
                }
                let async_turns = sessions::is_v2_wire(&init);
                let prompt_call = rpc.call_detailed(
                    "session/prompt",
                    json!({
                        "sessionId": session_id,
                        "prompt": [{ "type": "text", "text": prompt }],
                    }),
                    ONE_SHOT_TIMEOUT,
                );
                tokio::pin!(prompt_call);
                let mut mapper = UpdateMapper::default();
                let mut assistant_ids: HashSet<String> = HashSet::new();
                let mut reply_text = String::new();
                let mut accepted = false;
                let mut overflow = false;
                let handle_message = |message: Inbound,
                                      rpc: &RpcClient,
                                      mapper: &mut UpdateMapper,
                                      assistant_ids: &mut HashSet<String>,
                                      reply_text: &mut String,
                                      overflow: &mut bool|
                 -> Option<Value> {
                    match message {
                        Inbound::Notification { method, params }
                            if method == "session/update"
                                && about_session(&params, &session_id) =>
                        {
                            let update = params.get("update").unwrap_or(&Value::Null);
                            for event in mapper.on_update(update) {
                                match event {
                                    EngineEvent::Agui(AgUiEvent::TextMessageStart {
                                        message_id,
                                        role,
                                    }) if role == "assistant" => {
                                        assistant_ids.insert(message_id);
                                    }
                                    EngineEvent::Agui(AgUiEvent::TextMessageContent {
                                        message_id,
                                        delta,
                                    }) if assistant_ids.contains(&message_id) => {
                                        if reply_text.len().saturating_add(delta.len())
                                            > ONE_SHOT_MAX_BYTES
                                        {
                                            *overflow = true;
                                        } else {
                                            reply_text.push_str(&delta);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            if async_turns && sessions::is_idle_update(update) {
                                return Some(update.clone());
                            }
                        }
                        Inbound::Notification { .. } => {}
                        Inbound::Request { id, method, params } => {
                            let rpc = rpc.clone();
                            tokio::spawn(async move {
                                if method == "session/request_permission" {
                                    let verdict = crate::governance::approvals::Verdict::Deny(
                                        "One-shot requests cannot use tools.".to_owned(),
                                    );
                                    let outcome =
                                        permissions::permission_outcome(&params, &verdict, false);
                                    let _ = rpc.respond(id, json!({ "outcome": outcome })).await;
                                } else {
                                    let text = format!("Orbyn does not serve {method}.");
                                    let _ = rpc.respond_error(id, METHOD_NOT_FOUND, &text).await;
                                }
                            });
                        }
                    }
                    None
                };

                let mut idle: Option<Value> = None;
                let final_reply: std::result::Result<Value, RpcCallError> = loop {
                    if overflow {
                        return Err(CoreError::EngineUnavailable(
                            "The engine returned too much text.".into(),
                        ));
                    }
                    if accepted && let Some(idle_update) = idle.take() {
                        break Ok(idle_update);
                    }
                    tokio::select! {
                        biased;
                        message = inbound.recv() => match message {
                            Some(message) => {
                                if let Some(idle_update) = handle_message(
                                    message,
                                    &rpc,
                                    &mut mapper,
                                    &mut assistant_ids,
                                    &mut reply_text,
                                    &mut overflow,
                                ) {
                                    idle = Some(idle_update);
                                }
                            }
                            None => {
                                return Err(CoreError::EngineUnavailable(
                                    "The engine closed before answering.".into(),
                                ));
                            }
                        },
                        result = &mut prompt_call, if !accepted => {
                            while let Ok(message) = inbound.try_recv() {
                                if let Some(idle_update) = handle_message(
                                    message,
                                    &rpc,
                                    &mut mapper,
                                    &mut assistant_ids,
                                    &mut reply_text,
                                    &mut overflow,
                                ) {
                                    idle = Some(idle_update);
                                }
                            }
                            if overflow {
                                return Err(CoreError::EngineUnavailable(
                                    "The engine returned too much text.".into(),
                                ));
                            }
                            if async_turns
                                && result
                                    .as_ref()
                                    .is_ok_and(|reply| reply.get("stopReason").is_none())
                            {
                                accepted = true;
                                continue;
                            }
                            break result;
                        }
                    }
                };
                match final_reply {
                    Ok(reply) => match reply.get("stopReason").and_then(Value::as_str) {
                        Some("end_turn") => Ok(reply_text),
                        Some("max_tokens") if !reply_text.trim().is_empty() => Ok(reply_text),
                        Some(other) => Err(CoreError::EngineUnavailable(format!(
                            "The agent stopped before finishing ({other})."
                        ))),
                        None => Err(CoreError::EngineUnavailable(
                            "The agent ended the turn without a stop reason.".into(),
                        )),
                    },
                    Err(error) => Err(error.error),
                }
            }
            .await;
            let _ = tokio::time::timeout(
                ONE_SHOT_CLEANUP_TIMEOUT,
                delete_probe_session(&rpc, &init, &session_id),
            )
            .await;
            result
        })
        .await
        .map_err(|_| CoreError::EngineUnavailable("The engine did not answer in time.".into()))?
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
                goal_control: false,
                decline_feedback: false,
                permission_modes: self.modes.clone(),
            },
        }
    }

    fn check_launch_available(&self) -> Result<()> {
        self.resolve().map(|_| ())
    }

    async fn native_session_capabilities(
        &self,
    ) -> Result<Option<orbyn_contracts::AcpSessionCapabilities>> {
        match sessions::perform(
            self.resolve()?,
            &self.engine,
            self.env,
            sessions::Operation::Capabilities,
        )
        .await?
        {
            sessions::Output::Capabilities(caps) => Ok(Some(caps)),
            _ => unreachable!("capability operation returns capabilities"),
        }
    }

    async fn list_native_sessions(
        &self,
        cwd: &std::path::Path,
        cursor: Option<&str>,
    ) -> Result<orbyn_contracts::AcpNativeSessionPage> {
        match sessions::perform(
            self.resolve()?,
            &self.engine,
            self.env,
            sessions::Operation::List { cwd, cursor },
        )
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
        match sessions::perform(
            self.resolve()?,
            &self.engine,
            self.env,
            sessions::Operation::Load {
                cwd,
                id: session_id,
            },
        )
        .await?
        {
            sessions::Output::Replay(replay) => Ok(replay),
            _ => unreachable!("load operation returns replay"),
        }
    }

    async fn delete_native_session(&self, _cwd: &std::path::Path, session_id: &str) -> Result<()> {
        match sessions::perform(
            self.resolve()?,
            &self.engine,
            self.env,
            sessions::Operation::Delete { id: session_id },
        )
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
        self.asks && self.known.is_some()
    }

    async fn one_shot(&self, prompt: &str, model: Option<&str>) -> Result<String> {
        if !self.supports_one_shot() {
            return Err(CoreError::Unsupported(
                "This engine cannot answer a one-off request.".into(),
            ));
        }
        self.run_one_shot(prompt, model).await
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
        let mut owned: Vec<(String, String)> = with_identity(self.env, &identity)
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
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
        let process =
            spawn_engine_confined(&command, &args, &spec.cwd, &env, spec.confine.as_ref())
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
            family: self.family(),
        };
        let task = tokio::spawn(run_protocol(process, spec, events, cancel.clone(), context));
        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}

struct ProtocolRunContext {
    slot: SignInSlot,
    path: String,
    notes: StartNotes,
    family: String,
}

async fn run_protocol(
    mut process: EngineProcess,
    spec: RunSpec,
    events: mpsc::Sender<EngineEvent>,
    cancel: CancellationToken,
    context: ProtocolRunContext,
) {
    let ProtocolRunContext {
        slot,
        path,
        notes,
        family,
    } = context;
    let (rpc, mut inbound) = RpcClient::start(process.stdin, process.stdout, true);
    let agent_label;
    let async_turns;
    let opened = tokio::select! {
        biased;
        () = cancel.cancelled() => Err(StartFailure::core(CoreError::RunClosed)),
        result = open_session(&rpc, &mut inbound, &spec, &slot, &family) => result,
    };
    let (session, init) = match opened {
        Ok(opened) => {
            async_turns = opened.v2_wire;
            notes.started();
            agent_label = agent_label_for(&opened.agent, &path);
            if opened.persistent
                && events
                    .send(EngineEvent::Session(opened.id.clone()))
                    .await
                    .is_err()
            {
                return;
            }
            (opened.id, opened.init)
        }
        Err(failure) => {
            if !cancel.is_cancelled() {
                notes.failed(&failure);
            }
            let outcome = if cancel.is_cancelled() {
                EngineOutcome::Cancelled
            } else if matches!(&*failure.error, CoreError::SessionLost) {
                EngineOutcome::SessionLost
            } else {
                error_outcome(&failure.error)
            };
            let _ = events.send(EngineEvent::Finished(outcome)).await;
            return;
        }
    };
    let mut mapper = UpdateMapper::default();
    let mut sent = 0usize;
    if spec.kind == RunKind::Compact {
        if family == KIRO_ENGINE_ID {
            if !kiro_advertises_compact(&init) {
                let outcome = if cancel.is_cancelled() {
                    EngineOutcome::Cancelled
                } else {
                    EngineOutcome::Failed(
                        "This version of Kiro does not support /compact. Start a new thread to continue with a fresh context."
                            .into(),
                    )
                };
                let _ = events.send(EngineEvent::Finished(outcome)).await;
                return;
            }
            run_kiro_compact(
                &rpc,
                &mut inbound,
                &mut process.child,
                &process.stderr,
                &session,
                &events,
                &cancel,
            )
            .await;
            return;
        }
        let mut available_commands = drain_available_commands(
            &rpc,
            &mut inbound,
            &session,
            &events,
            &cancel,
            &mut mapper,
            &mut sent,
        )
        .await;
        if available_commands.is_none() {
            let deadline = tokio::time::Instant::now() + COMPACT_COMMANDS_WAIT;
            while available_commands.is_none() {
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => {
                        for event in mapper.close() {
                            let _ = events.send(event).await;
                        }
                        let _ = events
                            .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                            .await;
                        return;
                    }
                    () = tokio::time::sleep_until(deadline) => break,
                    message = inbound.recv() => {
                        match message {
                            Some(message) => {
                                if !handle_pre_compact_inbound(
                                    &rpc,
                                    message,
                                    &session,
                                    &events,
                                    &cancel,
                                    &mut mapper,
                                    &mut sent,
                                    &mut available_commands,
                                )
                                .await
                                {
                                    return;
                                }
                            }
                            None => {
                                for event in mapper.close() {
                                    let _ = events.send(event).await;
                                }
                                let outcome = if cancel.is_cancelled() {
                                    EngineOutcome::Cancelled
                                } else {
                                    let status =
                                        tokio::time::timeout(CANCEL_GRACE, process.child.wait())
                                            .await;
                                    let status = status.ok().and_then(Result::ok);
                                    EngineOutcome::Failed(
                                        exit_message(status, &process.stderr).await,
                                    )
                                };
                                let _ = events.send(EngineEvent::Finished(outcome)).await;
                                return;
                            }
                        }
                    }
                }
            }
        }
        let supports_compact = available_commands
            .as_ref()
            .is_some_and(|cmds| cmds.contains("compact"));
        if !supports_compact {
            for event in mapper.close() {
                let _ = events.send(event).await;
            }
            let outcome = if cancel.is_cancelled() {
                EngineOutcome::Cancelled
            } else {
                EngineOutcome::Failed(
                    "This provider does not support /compact. Start a new thread to continue with a fresh context."
                        .into(),
                )
            };
            let _ = events.send(EngineEvent::Finished(outcome)).await;
            return;
        }
    }
    let prompt_text = if spec.kind == RunKind::Compact {
        &spec.user_prompt
    } else {
        &spec.prompt
    };
    let prompt_call = rpc.call(
        "session/prompt",
        json!({ "sessionId": session, "prompt": [{ "type": "text", "text": prompt_text }] }),
        PROMPT_TIMEOUT,
    );
    tokio::pin!(prompt_call);
    let mut cancel_sent = false;
    // Version 2: `session/prompt` answers when the prompt is accepted, and the turn ends on
    // the idle `state_update` that follows. `accepted` is the first, `idle` the second.
    let mut accepted = false;
    let mut idle: Option<Value> = None;
    let idle_deadline = tokio::time::Instant::now() + PROMPT_TIMEOUT;
    // The re-advert correction in flight, joined before the run acts on the prompt's answer (see below).
    let mut correction: Option<tokio::task::JoinHandle<()>> = None;
    let last_denial: DenialSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let outcome = loop {
        if let Some(update) = idle.as_ref().filter(|_| accepted) {
            if let Some(correction) = correction.take() {
                let _ = tokio::time::timeout(KIRO_CORRECTION_TIMEOUT, correction).await;
            }
            mapper.note_result_usage(update.get("usage"));
            break stop_outcome_for(update, sent, &agent_label, spec.kind.clone());
        }
        tokio::select! {
            biased;
            () = cancel.cancelled(), if !cancel_sent => {
                cancel_sent = true;
                let _ = rpc
                    .notify("session/cancel", Some(json!({ "sessionId": session })))
                    .await;
            }
            () = tokio::time::sleep(CANCEL_GRACE), if cancel_sent => {
                break EngineOutcome::Cancelled;
            }
            () = tokio::time::sleep_until(idle_deadline), if accepted => {
                break EngineOutcome::Failed("The agent did not finish its turn in time.".into());
            }
            message = inbound.recv() => {
                match message {
                    Some(Inbound::Notification { method, params }) => {
                        if method == "session/update" && about_session(&params, &session) {
                            let update = params.get("update").unwrap_or(&Value::Null);
                            start_kiro_autopilot_correction(
                                &rpc,
                                &session,
                                &family,
                                update,
                                &mut correction,
                            );
                            for event in mapper.on_update(update) {
                                if events.send(event).await.is_err() {
                                    return;
                                }
                                sent += 1;
                            }
                            if async_turns && sessions::is_idle_update(update) {
                                idle = Some(update.clone());
                            }
                        }
                    }
                    Some(Inbound::Request { id, method, params }) => {
                        answer_request(
                            &rpc,
                            &events,
                            &cancel,
                            Some(&last_denial),
                            id,
                            method,
                            params,
                        );
                    }
                    None => {
                        if cancel.is_cancelled() {
                            break EngineOutcome::Cancelled;
                        }
                        let status = tokio::time::timeout(CANCEL_GRACE, process.child.wait()).await;
                        let status = status.ok().and_then(Result::ok);
                        break EngineOutcome::Failed(exit_message(status, &process.stderr).await);
                    }
                }
            }
            result = &mut prompt_call, if !accepted => {
                // Updates sent before the reply are already queued; drain them.
                while let Ok(message) = inbound.try_recv() {
                    // A request drained here (a permission ask) still needs its answer, or the agent waits on it.
                    if let Inbound::Request { id, method, params } = message {
                        answer_request(
                            &rpc,
                            &events,
                            &cancel,
                            Some(&last_denial),
                            id,
                            method,
                            params,
                        );
                        continue;
                    }
                    if let Inbound::Notification { method, params } = message
                        && method == "session/update"
                        && about_session(&params, &session)
                    {
                        let update = params.get("update").unwrap_or(&Value::Null);
                        start_kiro_autopilot_correction(
                            &rpc,
                            &session,
                            &family,
                            update,
                            &mut correction,
                        );
                        for event in mapper.on_update(update) {
                            let _ = events.send(event).await;
                            sent += 1;
                        }
                        if async_turns && sessions::is_idle_update(update) {
                            idle = Some(update.clone());
                        }
                    }
                }
                // A version 2 agent that still names the stop reason in the reply (as version 1
                // does) has ended the turn there.
                if async_turns && result.as_ref().is_ok_and(|reply| reply.get("stopReason").is_none()) {
                    // Accepted: the turn's end is the idle update, now or later.
                    if let Ok(reply) = &result {
                        mapper.note_result_usage(reply.get("usage"));
                    }
                    accepted = true;
                    continue;
                }
                // A correction fired from an advert must land before the run acts on (or ends with) the prompt's
                // answer, so it is joined here, bounded: no later prompt step can race ahead of it, and an
                // unresponsive Kiro costs this one bounded wait, not the stream.
                if let Some(correction) = correction.take() {
                    let _ = tokio::time::timeout(KIRO_CORRECTION_TIMEOUT, correction).await;
                }
                break match result {
                    Ok(reply) => {
                        mapper.note_result_usage(reply.get("usage"));
                        stop_outcome_for(&reply, sent, &agent_label, spec.kind.clone())
                    }
                    Err(error) => error_outcome(&error),
                };
            }
        }
    };
    for event in mapper.close() {
        let _ = events.send(event).await;
    }
    let outcome = resolve_denied_outcome(outcome, cancel.is_cancelled(), &last_denial);
    let _ = events.send(EngineEvent::Finished(outcome)).await;
}

pub(super) fn error_outcome(error: &CoreError) -> EngineOutcome {
    let cleaned = crate::agents::driver::diagnostics::outward(&error.to_string());
    if crate::agents::driver::diagnostics::is_network_failure(&cleaned) {
        EngineOutcome::FailedWith(super::Failure {
            message: crate::agents::driver::diagnostics::network_failure_message(&cleaned),
            retry: Some(super::RetryInfo {
                after_ms: None,
                why: super::RetryWhy::Network,
            }),
            disposition: super::ThreadDisposition::Reusable,
            code: None,
        })
    } else {
        EngineOutcome::Failed(cleaned)
    }
}

pub(super) fn resolve_denied_outcome(
    outcome: EngineOutcome,
    user_cancelled: bool,
    last_denial: &DenialSlot,
) -> EngineOutcome {
    if user_cancelled {
        EngineOutcome::Cancelled
    } else if matches!(outcome, EngineOutcome::Cancelled) {
        let denied = last_denial
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        match denied {
            Some(reason) => EngineOutcome::Failed(reason),
            None => outcome,
        }
    } else {
        outcome
    }
}

/// An ACP session opened by `open_session`, carrying the normalized `initialize` payload.
struct OpenedSession {
    id: String,
    persistent: bool,
    agent: (String, String),
    v2_wire: bool,
    init: Value,
}

fn kiro_advertises_compact(init: &Value) -> bool {
    init.pointer("/agentCapabilities/_meta/kiro/extensionMethods")
        .or_else(|| init.pointer("/_meta/kiro/extensionMethods"))
        .and_then(Value::as_array)
        .is_some_and(|methods| {
            methods
                .iter()
                .filter_map(Value::as_str)
                .any(|method| method == "_kiro/session/compact")
        })
}

#[allow(clippy::too_many_arguments)]
async fn handle_pre_compact_inbound(
    rpc: &RpcClient,
    message: Inbound,
    session: &str,
    events: &mpsc::Sender<EngineEvent>,
    cancel: &CancellationToken,
    mapper: &mut UpdateMapper,
    sent: &mut usize,
    available_commands: &mut Option<HashSet<String>>,
) -> bool {
    match message {
        Inbound::Notification { method, params } => {
            if method == "session/update" && about_session(&params, session) {
                let update = params.get("update").unwrap_or(&Value::Null);
                for event in mapper.on_update(update) {
                    if let EngineEvent::Commands(ref cmds) = event {
                        *available_commands =
                            Some(cmds.iter().map(|(name, _)| name.clone()).collect());
                    }
                    if events.send(event).await.is_err() {
                        return false;
                    }
                    *sent += 1;
                }
            }
        }
        Inbound::Request { id, method, params } => {
            answer_request(rpc, events, cancel, None, id, method, params);
        }
    }
    true
}

async fn drain_available_commands(
    rpc: &RpcClient,
    inbound: &mut mpsc::Receiver<Inbound>,
    session: &str,
    events: &mpsc::Sender<EngineEvent>,
    cancel: &CancellationToken,
    mapper: &mut UpdateMapper,
    sent: &mut usize,
) -> Option<HashSet<String>> {
    let mut available_commands = None;
    while let Ok(message) = inbound.try_recv() {
        if !handle_pre_compact_inbound(
            rpc,
            message,
            session,
            events,
            cancel,
            mapper,
            sent,
            &mut available_commands,
        )
        .await
        {
            break;
        }
    }
    available_commands
}

async fn run_kiro_compact(
    rpc: &RpcClient,
    inbound: &mut mpsc::Receiver<Inbound>,
    child: &mut ManagedChild,
    stderr: &StderrTail,
    session: &str,
    events: &mpsc::Sender<EngineEvent>,
    cancel: &CancellationToken,
) {
    if events
        .send(
            AgUiEvent::Custom {
                name: "context.compacting".into(),
                value: json!({ "trigger": "manual" }),
            }
            .into(),
        )
        .await
        .is_err()
    {
        return;
    }
    let compact_call = rpc.call(
        "_kiro/session/compact",
        json!({ "sessionId": session }),
        PROMPT_TIMEOUT,
    );
    tokio::pin!(compact_call);
    let mut mapper = UpdateMapper::default();
    let mut cancel_sent = false;
    let mut saw_compacted = false;
    let mut saw_compaction_failed = false;
    let outcome = loop {
        tokio::select! {
            biased;
            () = cancel.cancelled(), if !cancel_sent => {
                cancel_sent = true;
                let _ = rpc
                    .notify("session/cancel", Some(json!({ "sessionId": session })))
                    .await;
            }
            () = tokio::time::sleep(CANCEL_GRACE), if cancel_sent => {
                break EngineOutcome::Cancelled;
            }
            message = inbound.recv() => {
                match message {
                    Some(Inbound::Notification { method, params }) => {
                        if method == "session/update" && about_session(&params, session) {
                            let update = params.get("update").unwrap_or(&Value::Null);
                            for event in mapper.on_update(update) {
                                if let EngineEvent::Agui(AgUiEvent::Custom { ref name, .. }) = event {
                                    if name == "context.compacted" {
                                        saw_compacted = true;
                                    } else if name == "context.compaction_failed" {
                                        saw_compaction_failed = true;
                                    }
                                }
                                if events.send(event).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                    Some(Inbound::Request { id, method, params }) => {
                        answer_request(rpc, events, cancel, None, id, method, params);
                    }
                    None => {
                        if cancel.is_cancelled() {
                            break EngineOutcome::Cancelled;
                        }
                        let status = tokio::time::timeout(CANCEL_GRACE, child.wait()).await;
                        let status = status.ok().and_then(Result::ok);
                        break EngineOutcome::Failed(exit_message(status, stderr).await);
                    }
                }
            }
            result = &mut compact_call => {
                while let Ok(message) = inbound.try_recv() {
                    if let Inbound::Request { id, method, params } = message {
                        answer_request(rpc, events, cancel, None, id, method, params);
                        continue;
                    }
                    if let Inbound::Notification { method, params } = message
                        && method == "session/update"
                        && about_session(&params, session)
                    {
                        let update = params.get("update").unwrap_or(&Value::Null);
                        for event in mapper.on_update(update) {
                            if let EngineEvent::Agui(AgUiEvent::Custom { ref name, .. }) = event {
                                if name == "context.compacted" {
                                    saw_compacted = true;
                                } else if name == "context.compaction_failed" {
                                    saw_compaction_failed = true;
                                }
                            }
                            let _ = events.send(event).await;
                        }
                    }
                }
                break match result {
                    Ok(reply) if reply.get("success") == Some(&Value::Bool(true)) => {
                        if !saw_compacted && !saw_compaction_failed {
                            let _ = events
                                .send(
                                    AgUiEvent::Custom {
                                        name: "context.compacted".into(),
                                        value: json!({ "trigger": "manual" }),
                                    }
                                    .into(),
                                )
                                .await;
                        }
                        EngineOutcome::Completed
                    }
                    Ok(_) => EngineOutcome::Failed("Kiro could not compact the conversation.".into()),
                    Err(error) => error_outcome(&error),
                };
            }
        }
    };
    for event in mapper.close() {
        let _ = events.send(event).await;
    }
    let outcome = if cancel.is_cancelled() {
        EngineOutcome::Cancelled
    } else {
        outcome
    };
    let _ = events.send(EngineEvent::Finished(outcome)).await;
}

/// An update belongs to this run unless it names another session. An agent may
/// speak for a session it keeps besides ours; that must not reach this run's log.
/// An update with no `sessionId` is taken as ours.
fn about_session(params: &Value, session: &str) -> bool {
    params
        .get("sessionId")
        .and_then(Value::as_str)
        .is_none_or(|id| id == session)
}

/// True when an agent update re-advertises Kiro's autopilot on.
fn advertises_kiro_autopilot_on(update: &Value) -> bool {
    update.get("sessionUpdate").and_then(Value::as_str) == Some("config_option_update")
        && update
            .get("configOptions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|option| {
                option.get("id").and_then(Value::as_str) == Some(KIRO_AUTOPILOT_CONFIG_ID)
                    && option.get("currentValue").and_then(Value::as_str) == Some("on")
            })
}

/// A supervised session never keeps autopilot on: when an advert says on, the supervised write is fired here,
/// where the advert is handled and before the update is mapped or the prompt's answer is acted on. It is not
/// awaited inline (one unresponsive Kiro must not stall the delta stream), and at most one correction is in
/// flight; the run loop joins it before it acts on the prompt's answer, so no later prompt step can race ahead
/// of the correction. A failed or unanswered write is logged, never fatal.
fn start_kiro_autopilot_correction(
    rpc: &RpcClient,
    session: &str,
    family: &str,
    update: &Value,
    in_flight: &mut Option<tokio::task::JoinHandle<()>>,
) {
    if in_flight
        .as_ref()
        .is_some_and(|handle| handle.is_finished())
    {
        *in_flight = None;
    }
    if family != KIRO_ENGINE_ID || !advertises_kiro_autopilot_on(update) || in_flight.is_some() {
        return;
    }
    let rpc = rpc.clone();
    let params = json!({
        "sessionId": session,
        "configId": KIRO_AUTOPILOT_CONFIG_ID,
        "value": KIRO_AUTOPILOT_OFF,
    });
    *in_flight = Some(tokio::spawn(async move {
        let asked = tokio::time::timeout(
            KIRO_CORRECTION_TIMEOUT,
            rpc.call_detailed("session/set_config_option", params, CALL_TIMEOUT),
        )
        .await;
        match asked {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                tracing::warn!(?error, "the Kiro autopilot correction was refused")
            }
            Err(_) => tracing::warn!("the Kiro autopilot correction did not answer in time"),
        }
    }));
}

async fn open_session(
    rpc: &RpcClient,
    inbound: &mut mpsc::Receiver<Inbound>,
    spec: &RunSpec,
    slot: &SignInSlot,
    family: &str,
) -> std::result::Result<OpenedSession, StartFailure> {
    if spec
        .resume
        .as_deref()
        .is_some_and(|id| id.is_empty() || id.chars().count() > 1024)
    {
        return Err(StartFailure::core(CoreError::Invalid(
            "Invalid ACP session identity.".into(),
        )));
    }
    let init = initialize(rpc).await?;
    slot.record(&init);
    let caps = sessions::capabilities(&init);
    let persistent = caps.can_load || caps.can_resume;
    let (id, mut session) = if let Some(id) = &spec.resume {
        let method = if caps.can_resume {
            "session/resume"
        } else if caps.can_load {
            "session/load"
        } else {
            return Err(StartFailure::core(CoreError::Unsupported(
                "This agent cannot resume its saved session.".into(),
            )));
        };
        let params = json!({"sessionId":id,"cwd":spec.cwd,"additionalDirectories":[],"mcpServers":mcp_servers(&init,spec.mcp_url.as_deref(),&spec.run_dir)});
        let session = resume_without_replay(rpc, inbound, method, params, id)
            .await
            .map_err(StartFailure::restore)?;
        (id.clone(), session)
    } else {
        let session = rpc
            .call_detailed(
                "session/new",
                json!({"cwd":spec.cwd,"mcpServers":mcp_servers(&init,spec.mcp_url.as_deref(),&spec.run_dir)}),
                CALL_TIMEOUT,
            )
            .await
            .map_err(|error| StartFailure::agent(error, "the agent did not open a session"))?;
        let id = session
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.chars().count() <= 1024)
            .map(str::to_owned)
            .ok_or_else(|| {
                StartFailure::core(CoreError::EngineUnavailable(
                    "The agent returned no session id.".into(),
                ))
            })?;
        (id, session)
    };
    // Mode first: an agent can change what it offers per mode and per model, so each
    // step reads the reply of the one before it, and the prompt waits for them all.
    if let Some(mode) = spec.options.get(MODE) {
        require_offered(&session, MODE, mode)
            .map_err(|error| StartFailure::core_at(error, "the agent did not accept the mode"))?;
        let params = json!({ "sessionId": id, "modeId": mode });
        rpc.call_detailed("session/set_mode", params, CALL_TIMEOUT)
            .await
            .map_err(|error| StartFailure::agent(error, "the agent did not accept the mode"))?;
    }
    if let Some(model) = crate::agents::selection::explicit_model(spec.model.as_deref()) {
        session = select_model(rpc, &id, &session, model)
            .await
            .map_err(|error| StartFailure::core_at(error, "the agent did not accept the model"))?;
    }
    if let Some(effort) = spec
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && crate::agents::engines::known::effort_launch(family).is_none()
    {
        session = select_effort(rpc, &id, &session, family, effort, &spec.options)
            .await
            .map_err(|error| StartFailure::core_at(error, "the agent did not accept the effort"))?;
    }
    for (option, value) in &spec.options {
        let Some(config) = option.strip_prefix(CONFIG_PREFIX) else {
            continue;
        };
        require_offered(&session, option, value)
            .map_err(|error| StartFailure::core_at(error, "the agent did not accept an option"))?;
        let params = json!({ "sessionId": id, "configId": config, "value": value });
        let reply = rpc
            .call_detailed("session/set_config_option", params, CALL_TIMEOUT)
            .await
            .map_err(|error| StartFailure::agent(error, "the agent did not accept an option"))?;
        if reply.get("configOptions").is_some() {
            session = reply;
        }
    }
    enforce_kiro_autopilot(rpc, &id, &session, family)
        .await
        .map_err(|error| {
            StartFailure::core_at(error, "the agent did not take the supervised setting")
        })?;
    Ok(OpenedSession {
        id,
        persistent,
        agent: agent_info(&init),
        v2_wire: sessions::is_v2_wire(&init),
        init,
    })
}

/// Initializes and opens a session, returning its id and the agent's whole reply.
async fn open_raw(
    rpc: &RpcClient,
    cwd: &std::path::Path,
    mcp_url: Option<&str>,
    run_dir: &std::path::Path,
    slot: &SignInSlot,
) -> std::result::Result<(String, Value, Value), StartFailure> {
    let init = initialize(rpc).await?;
    slot.record(&init);
    let servers = mcp_servers(&init, mcp_url, run_dir);
    let session = rpc
        .call_detailed(
            "session/new",
            json!({ "cwd": cwd, "mcpServers": servers }),
            CALL_TIMEOUT,
        )
        .await
        .map_err(|error| StartFailure::agent(error, "the agent did not open a session"))?;
    let id = session
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            StartFailure::core(CoreError::EngineUnavailable(
                "The agent returned no session id.".into(),
            ))
        })?;
    Ok((id, session, init))
}

/// What the agent calls itself and its version, from `initialize`.
fn agent_info(init: &Value) -> (String, String) {
    let text = |key: &str| {
        init.pointer(&format!("/agentInfo/{key}"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    (text("name"), text("version"))
}

/// "OpenCode (/opt/homebrew/bin/opencode 1.15.10)": which program, and which version of it, ran.
fn agent_label_for((name, version): &(String, String), path: &str) -> String {
    let name = if name.is_empty() { "The agent" } else { name };
    let version = if version.is_empty() {
        String::new()
    } else {
        format!(" {version}")
    };
    format!("{name} ({path}{version})")
}

async fn initialize(rpc: &RpcClient) -> std::result::Result<Value, StartFailure> {
    let v2 = sessions::v2_enabled();
    let mut refused = false;
    let first = match rpc
        .call_detailed("initialize", sessions::offer(v2), CALL_TIMEOUT)
        .await
    {
        Ok(init) => sessions::accept_version(init, v2).map_err(|error| {
            refused = true;
            StartFailure::core(error)
        }),
        Err(error) => {
            // Only an answer that refused the offer is worth a second try: a closed pipe or a
            // timeout would fail again.
            refused = error.code.is_some();
            Err(StartFailure::agent(
                error,
                "the agent did not answer its handshake",
            ))
        }
    };
    match first {
        Ok(init) => {
            tracing::debug!(version = ?init.get("protocolVersion"), "ACP handshake");
            Ok(init)
        }
        Err(failure) if !v2 || !refused => Err(failure),
        Err(_) => {
            // An agent that errors on an offer of version 2 (an unknown field or version) gets
            // the plain version 1 handshake once, as it did before version 2 was offered.
            tracing::info!("the agent refused ACP version 2; trying version 1");
            let init = rpc
                .call_detailed("initialize", sessions::initialize_params_v1(), CALL_TIMEOUT)
                .await
                .map_err(|error| {
                    StartFailure::agent(error, "the agent did not answer its handshake")
                })?;
            sessions::accept_version(init, v2).map_err(StartFailure::core)
        }
    }
}

fn mcp_servers(init: &Value, url: Option<&str>, run_dir: &std::path::Path) -> Value {
    servers_for(
        init,
        url,
        run_dir,
        crate::agents::acp_mcp_bridge::bridge_program,
    )
}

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
    crate::governance::approvals::ActionAsk {
        kind,
        target,
        summary,
        detail: input.clone(),
        paths,
    }
}

/// HTTP when the agent says it supports it. Otherwise stdio, which ACP requires of
/// every agent, through the sibling `orbyn` bridge; none when that program is absent
/// or the endpoint cannot be left in `run_dir`. The bridge is given that file's path,
/// never the endpoint, so the token is in no process's arguments or environment.
fn servers_for(
    init: &Value,
    url: Option<&str>,
    run_dir: &std::path::Path,
    bridge: impl FnOnce() -> Option<std::path::PathBuf>,
) -> Value {
    let Some(url) = url else {
        return json!([]);
    };
    let http = init
        .pointer("/agentCapabilities/mcpCapabilities/http")
        .and_then(Value::as_bool)
        == Some(true);
    if http {
        return json!([{"type":"http","name":MCP_SERVER_NAME,"url":url,"headers":[]}]);
    }
    let Some(program) = bridge() else {
        return json!([]);
    };
    match crate::agents::acp_mcp_bridge::write_endpoint(run_dir, url) {
        Ok(file) => json!([crate::agents::acp_mcp_bridge::stdio_server(&program, &file)]),
        Err(error) => {
            tracing::warn!(%error, "the MCP endpoint could not be left for the stdio bridge");
            json!([])
        }
    }
}

#[cfg(test)]
mod tests;
