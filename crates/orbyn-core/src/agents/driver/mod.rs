//! Engine drivers. A driver turns one engine's protocol into `EngineEvent`s and
//! carries `PermissionRequest`s back and forth. It holds no store, policy or UI
//! logic: the run manager owns all of that.

pub mod acp;
pub mod agui;
pub mod claude;
pub mod codex;
pub mod diagnostics;
pub mod failure;
pub mod host;
pub(crate) mod pipes;
pub mod rpc;
pub mod terminal;
pub mod worker_identity;

use std::collections::BTreeMap;
use std::path::PathBuf;

use async_trait::async_trait;
use orbyn_contracts::{
    ActionKind, AgUiEvent, AuthState, EngineAgent, EngineCapabilities, EngineFeedbackReceipt,
    EngineFeedbackRequest, EngineTier, InstallerKind, ModelInfo, ModelOption, ModelOptionValue,
};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub use failure::{Failure, RetryInfo, RetryWhy, ThreadDisposition};

use crate::conversation::questions::Answers;
use crate::error::Result;
use crate::governance::approvals::Verdict;

/// The per-run MCP server's name in every engine. It is distinct from `orbyn`
/// because a user's own engine config can already define a server by that name,
/// and an engine merges same-named entries.
pub const MCP_SERVER_NAME: &str = "orbyn_engineering";

/// Claude's name for this server's permission tool.
pub const CLAUDE_APPROVE_TOOL: &str = "mcp__orbyn_engineering__approve";

#[derive(Clone, Debug)]
pub struct EngineDescriptor {
    pub id: String,
    pub name: String,
    pub tier: EngineTier,
    pub capabilities: EngineCapabilities,
}

/// What a read-only probe learned. Probing never opens a session.
#[derive(Clone, Debug, Default)]
pub struct EngineProbe {
    pub path: Option<PathBuf>,
    pub version: Option<String>,
    pub auth: Option<AuthState>,
    /// Who is signed in, when the CLI says.
    pub account: Option<String>,
    pub problem: Option<String>,
    pub sign_in_command: Option<String>,
}

/// An update through the installer that provably owns the binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatePlan {
    pub installer: InstallerKind,
    pub program: String,
    pub args: Vec<String>,
    pub lock_key: String,
}

impl UpdatePlan {
    pub fn display(&self) -> String {
        std::iter::once(self.program.as_str())
            .chain(self.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Everything a driver needs for one run.
#[derive(Clone, Debug)]
pub struct RunSpec {
    pub run_id: String,
    pub thread_id: String,
    /// Where the engine process starts. Claude starts in the checkout, so the project's
    /// own instructions are the primary ones; Codex's process starts at the workspace
    /// root and its turns name the checkout; every other engine starts in the checkout.
    pub cwd: PathBuf,
    /// The selected checkout, which is the only place this run may write.
    pub checkout: PathBuf,
    /// The shared skills library. An engine that does not start there may add it as an
    /// extra folder, for its skills and reference only.
    pub library: PathBuf,
    /// A per-run read-only copy of the device-local skills, laid out as a
    /// `.claude/skills` root, for an engine that discovers skills natively.
    pub local_skills: Option<PathBuf>,
    /// The prompt, with its workspace context already in front of it.
    pub prompt: String,
    /// The prompt alone, for engines that cannot take context.
    pub user_prompt: String,
    /// The Orbyn context alone, for engines with a separate instructions channel.
    pub context: String,
    pub kind: RunKind,
    pub mode: orbyn_contracts::PermissionMode,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Choices beyond model and effort, by `ModelOption` id.
    pub options: BTreeMap<String, String>,
    /// The engine's own session id from an earlier run of this thread.
    pub resume: Option<String>,
    /// Per-run MCP URL; the token inside it is revoked at run end.
    pub mcp_url: Option<String>,
    /// Private scratch directory for this run, removed at run end.
    pub run_dir: PathBuf,
    /// Set for a crew worker: the engine process starts under this restriction. A driver
    /// that cannot apply it must not start the run.
    pub confine: Option<crate::host::confine::Confinement>,
    /// Set for a crew worker: the task it works. Its engine process carries a git identity that names the task
    /// (`worker_identity`), so a commit it makes can be told from a person's.
    pub crew_task: Option<String>,
    /// A JSON Schema the engine enforces on this turn's final message itself (M20), for an engine that takes one natively
    /// (`EngineDriver::native_result_schema`). The core still validates the message it gets; this only constrains it.
    pub result_schema: Option<serde_json::Value>,
    /// Paths to files attached to this turn (masked copies where applicable).
    pub attachments: Vec<PathBuf>,
}

/// A separate, ephemeral approval turn. It has no checkout, session, attachments,
/// MCP binding or tools. Budgets distinguish the provider's output cap and
/// estimated-spend stop from post-usage acceptance limits. Neither total input
/// usage nor billed spend has a hard pre-spend ceiling.
#[derive(Clone, Debug)]
pub struct ApprovalSpec {
    pub run_id: String,
    pub thread_id: String,
    pub prompt: String,
    pub family: String,
    pub model: String,
    pub effort: Option<String>,
    pub options: BTreeMap<String, String>,
    /// Version obtained by the registry's ordinary status path, never inferred.
    pub engine_version: Option<String>,
    pub deadline: std::time::Instant,
    pub max_output_tokens: u32,
    /// Reject an answer whose reported total usage exceeds this; usage may
    /// already have been spent before it is reported.
    pub max_reported_tokens: u64,
    /// Provider estimated-spend stop, which can overshoot. Core also rejects a
    /// completed answer reporting estimated cost above this amount.
    pub estimated_spend_stop_usd: f64,
}

/// Historical replay captured without admitting a run or sending a prompt.
#[derive(Debug)]
pub struct NativeSessionReplay {
    pub events: Vec<AgUiEvent>,
}

/// An action the engine needs answered. Dropping `reply` is a denial.
#[derive(Debug)]
pub struct PermissionRequest {
    pub kind: ActionKind,
    pub target: String,
    pub summary: String,
    pub detail: Value,
    /// Files a write touches; empty means `target` names the file.
    pub paths: Vec<String>,
    pub reply: oneshot::Sender<Verdict>,
}

/// A question for the person. Dropping `reply` is a dismissal.
#[derive(Debug)]
pub struct QuestionAsk {
    pub questions: Vec<orbyn_contracts::Question>,
    pub reply: oneshot::Sender<Option<Answers>>,
}

/// What an engine says it offers, and where the list came from: `engine` or
/// `documented`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelCatalog {
    pub source: &'static str,
    pub models: Vec<ModelInfo>,
    /// Choices that apply to every model.
    pub options: Vec<ModelOption>,
    /// Why this is a stand-in for what the engine would have said.
    pub fallback: Option<String>,
    /// Slash commands, as `(name, description)`.
    pub commands: Vec<(String, String)>,
    pub agents: Vec<EngineAgent>,
    pub output_styles: Vec<String>,
    pub output_style: Option<String>,
}

impl ModelCatalog {
    /// A list the engine itself gave.
    pub fn engine(models: Vec<ModelInfo>) -> Self {
        Self {
            source: "engine",
            models,
            ..Self::default()
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum EngineOutcome {
    Completed,
    Cancelled,
    Failed(String),
    /// A failure the engine described beyond its message (the engine host does).
    FailedWith(Failure),
    /// The engine does not have the session this run tried to resume.
    SessionLost,
}

/// A steer handed to a running engine. Its id travels with the text so a refusal
/// can be recorded against the message the steer logged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SteerMessage {
    pub message_id: String,
    pub prompt: String,
}

#[derive(Debug)]
pub enum EngineEvent {
    Agui(AgUiEvent),
    /// The engine refused a message sent mid-turn.
    SteerFailed(SteerMessage),
    /// The engine says the turn stopped on a usage or rate limit.
    Limited {
        /// Unix seconds, when it says.
        resets_at: Option<i64>,
    },
    /// The engine's resumable session id.
    Session(String),
    /// The engine's own id for the turn this run started, for a native revert.
    Turn(String),
    Permission(PermissionRequest),
    /// A raw item for the inspector.
    Item(ItemRecord),
    /// Files a tool just finished writing.
    Files(Vec<String>),
    Usage(orbyn_contracts::ThreadUsage),
    /// Slash commands the engine says it has, as `(name, description)`.
    Commands(Vec<(String, String)>),
    Question(QuestionAsk),
    /// The goal as the engine reports it; `None` means it was cleared.
    Goal(Option<orbyn_contracts::ThreadGoal>),
    /// An MCP App page for a finished tool call, read while the engine was alive.
    McpApp(crate::tools::mcp_apps::McpAppSnapshot),
    /// An event from a turn the engine ran for its own leftovers (a background agent that finished while
    /// the process was down) ahead of the prompt's. The run shows it as it shows any event, but it never
    /// counts as the engine answering the prompt (docs/engine-run-contract.md, rule 3).
    Leftover(Box<EngineEvent>),
    Finished(EngineOutcome),
}

/// A plan an engine proposed, as one finished assistant message in the
/// `<proposed_plan>` form clients already show as a card. Being text, it also reaches
/// a handoff and message search. A closing tag inside the plan is broken so it cannot
/// end the card early.
pub(crate) fn proposed_plan_events(id: &str, plan: &str) -> Vec<EngineEvent> {
    let plan = plan.trim();
    if plan.is_empty() {
        return Vec::new();
    }
    let message_id = format!("proposed-plan-{id}");
    let plan = plan.replace("</proposed_plan>", "<\\/proposed_plan>");
    vec![
        AgUiEvent::TextMessageStart {
            message_id: message_id.clone(),
            role: "assistant".into(),
        }
        .into(),
        AgUiEvent::TextMessageContent {
            message_id: message_id.clone(),
            delta: format!("<proposed_plan>\n{plan}\n</proposed_plan>"),
        }
        .into(),
        AgUiEvent::TextMessageEnd { message_id }.into(),
    ]
}

#[derive(Clone, Debug, PartialEq)]
pub struct ItemRecord {
    pub id: String,
    pub kind: String,
    pub raw: Value,
    pub exit_code: Option<i64>,
}

impl From<AgUiEvent> for EngineEvent {
    fn from(event: AgUiEvent) -> Self {
        Self::Agui(event)
    }
}

/// A started engine. Cancelling asks the driver to stop; the task owns the
/// process, so ending it or dropping it cleans up the process tree.
pub struct RunHandle {
    pub cancel: CancellationToken,
    pub task: JoinHandle<()>,
    /// Takes steering messages while the run works, for engines that accept them.
    pub input: Option<mpsc::UnboundedSender<SteerMessage>>,
    /// Takes run controls other than text, for engines that accept them.
    pub control: Option<mpsc::UnboundedSender<RunControl>>,
}

/// The item that keeps an engine workflow's handles next to the tool call that
/// launched it.
pub fn workflow_item_id(tool_call_id: &str) -> String {
    format!("{tool_call_id}:workflow")
}

/// A request to a running engine that is not a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunControl {
    /// Stop the engine's own workflow task that this tool call launched.
    StopWorkflow { tool_call_id: String },
}

/// What this run asks of the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunKind {
    Turn,
    /// `/compact`.
    Compact,
    Goal(GoalAction),
}

/// What a `/goal` message asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoalAction {
    Set(String),
    Clear,
    Pause,
    Resume,
}

fn compact_remainder(text: &str) -> Option<&str> {
    let prefix = text.get(..8)?;
    if !prefix.eq_ignore_ascii_case("/compact") {
        return None;
    }
    let rest = &text[8..];
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest)
    } else {
        None
    }
}

impl RunKind {
    pub fn parse(prompt: &str) -> Self {
        let text = prompt.trim();
        if compact_remainder(text).is_some() {
            return Self::Compact;
        }
        match text.strip_prefix("/goal ").map(str::trim) {
            Some("clear") => Self::Goal(GoalAction::Clear),
            Some("pause") => Self::Goal(GoalAction::Pause),
            Some("resume") => Self::Goal(GoalAction::Resume),
            Some(objective) if !objective.is_empty() => {
                Self::Goal(GoalAction::Set(objective.to_owned()))
            }
            _ => Self::Turn,
        }
    }

    /// Returns the trimmed non-empty remainder after `/compact` when `prompt` parses as `Self::Compact`.
    pub fn compact_instructions(prompt: &str) -> Option<&str> {
        let rest = compact_remainder(prompt.trim())?.trim();
        (!rest.is_empty()).then_some(rest)
    }
}

#[async_trait]
pub trait EngineDriver: Send + Sync {
    fn descriptor(&self) -> EngineDescriptor;

    /// Only true when `start_approval` implements the complete tool-free,
    /// bounded-turn contract. Unsupported providers fail closed.
    fn supports_approval(&self) -> bool {
        false
    }

    fn supports_approval_version(&self, _version: Option<&str>) -> bool {
        self.supports_approval()
    }

    /// Bind a requested model to an exact approval receipt identity. Native
    /// drivers may require effective-run metadata to resolve mutable aliases.
    fn approval_model(&self, selected: &str, _effective: Option<&str>) -> Option<String> {
        Some(selected.to_owned())
    }

    async fn start_approval(
        &self,
        _spec: ApprovalSpec,
        _events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        Err(crate::error::CoreError::Unsupported(
            "This engine cannot run a bounded tool-free approval.".into(),
        ))
    }

    /// Local-process drivers resolve their configured executable here without
    /// starting it. Endpoint and synthetic drivers have no executable to check.
    fn check_launch_available(&self) -> Result<()> {
        Ok(())
    }

    async fn native_session_capabilities(
        &self,
    ) -> Result<Option<orbyn_contracts::AcpSessionCapabilities>> {
        Ok(None)
    }

    async fn list_native_sessions(
        &self,
        _cwd: &std::path::Path,
        _cursor: Option<&str>,
    ) -> Result<orbyn_contracts::AcpNativeSessionPage> {
        Err(crate::error::CoreError::Unsupported(
            "This engine cannot list native sessions.".into(),
        ))
    }

    async fn load_native_session(
        &self,
        _cwd: &std::path::Path,
        _session_id: &str,
    ) -> Result<NativeSessionReplay> {
        Err(crate::error::CoreError::Unsupported(
            "This engine cannot load native sessions.".into(),
        ))
    }

    async fn delete_native_session(&self, _cwd: &std::path::Path, _session_id: &str) -> Result<()> {
        Err(crate::error::CoreError::Unsupported(
            "This engine cannot delete native sessions.".into(),
        ))
    }

    async fn probe(&self) -> EngineProbe;

    /// The engine this is, whatever it is called here: an instance of Claude is run,
    /// gated and limited as Claude.
    fn family(&self) -> String {
        self.descriptor().id
    }

    /// This driver under an instance's id, name and program, for a native driver.
    /// Every other engine is rebuilt from its launch instead.
    fn instance(
        &self,
        _instance: &orbyn_contracts::ProviderInstance,
    ) -> Option<std::sync::Arc<dyn EngineDriver>> {
        None
    }

    /// True when a relative path in this engine's tool calls means the checkout.
    fn resolves_from_checkout(&self) -> bool {
        true
    }

    /// Where this engine's process must start for a run, when that depends on the
    /// session it resumes. `None` leaves the choice to the run manager. Relative
    /// paths in the engine's tool calls mean this folder.
    fn start_dir(
        &self,
        _root: &std::path::Path,
        _checkout: &std::path::Path,
        _session: Option<&str>,
    ) -> Option<PathBuf> {
        None
    }

    /// The update this driver would run for `probe`, when ownership is provable.
    async fn update_plan(&self, _probe: &EngineProbe) -> Option<UpdatePlan> {
        None
    }

    /// A manual update hint for when no plan exists.
    fn manual_hint(&self) -> Option<String> {
        None
    }

    /// The latest version, for an engine with its own way of knowing.
    async fn latest_version(&self) -> Option<String> {
        None
    }

    /// The registry package name used to look up the latest version.
    fn npm_package(&self) -> Option<&str> {
        None
    }

    async fn start_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle>;

    /// What this engine reports as available (servers, connectors, plugins, tools), asked
    /// of the engine itself. `init` is what its last run reported, for what only a run
    /// shows. `Ok(None)` means it has no way to say. Names and states only.
    async fn tools(
        &self,
        _cwd: &std::path::Path,
        _init: Option<&Value>,
        _refresh: bool,
        _probe: &crate::agents::tools_report::ToolsProbe,
    ) -> Result<Option<orbyn_contracts::EngineTools>> {
        Ok(None)
    }

    /// Subscription limits, when the engine reports them without Orbyn touching
    /// a credential. Reading them spends no model usage.
    async fn limits(&self) -> Result<Option<Value>> {
        Ok(None)
    }

    /// Models this engine offers, from the engine itself where it can say.
    /// `Ok(None)` means it has no way to report them.
    async fn models(&self) -> Result<Option<ModelCatalog>> {
        Ok(None)
    }

    /// Calls one tool on an MCP server the engine has configured, for an MCP App
    /// page, in `cwd`. The default says this engine reports no MCP Apps.
    async fn mcp_app_tool_call(
        &self,
        _cwd: &std::path::Path,
        _server: &str,
        _tool: &str,
        _arguments: &Value,
    ) -> Result<Value> {
        Err(crate::error::CoreError::Unsupported(
            "This engine cannot call an MCP App's tools.".into(),
        ))
    }

    /// One tool's descriptor on an MCP server the engine has configured, for an MCP
    /// App page. `Ok(None)` means the server answered and does not advertise that
    /// tool; a server that cannot be asked is an error, never `None`. The default
    /// says this engine reports no MCP Apps.
    async fn mcp_app_tool_info(
        &self,
        _cwd: &std::path::Path,
        _server: &str,
        _tool: &str,
    ) -> Result<Option<Value>> {
        Err(crate::error::CoreError::Unsupported(
            "This engine cannot read an MCP App's tools.".into(),
        ))
    }

    /// Sends a feedback report through the engine's own route. The default says
    /// this engine has none.
    async fn feedback(&self, _request: &EngineFeedbackRequest) -> Result<EngineFeedbackReceipt> {
        Err(crate::error::CoreError::Unsupported(
            "This engine has no feedback route.".into(),
        ))
    }

    /// Drops `before_turn` and every later turn from `session`'s own history, for a
    /// rewind that keeps the session. Files are not touched. For the Claude host,
    /// `before_turn` is the run's prompt message id: the host's own turn id is a counter
    /// and never appears in the session file. Returns `Ok(None)` when the session stayed
    /// in place, or `Ok(Some(new_session))` when the engine moved to a new session id/file
    /// (as Pi's fork-based rollback does). The default says this engine has no native
    /// rollback, and the rewind leaves a handoff instead.
    async fn revert_session(
        &self,
        _cwd: &std::path::Path,
        _session: &str,
        _before_turn: &str,
    ) -> Result<Option<String>> {
        Err(crate::error::CoreError::Unsupported(
            "This engine has no native rollback.".into(),
        ))
    }

    /// Forks `session` into a new native engine session up to `at_turn` (or the whole
    /// session when `None`). `Ok(None)` means this engine has no native fork and the
    /// thread falls back to a handoff.
    async fn fork_session(
        &self,
        _cwd: &std::path::Path,
        _session: &str,
        _at_turn: Option<&str>,
    ) -> Result<Option<String>> {
        Ok(None)
    }

    /// Drops a rewind point this driver noted for `session`, when the rewind that noted
    /// it could not finish. Files are not touched. The default has nothing to drop.
    async fn forget_revert(&self, _cwd: &std::path::Path, _session: &str) {}

    /// What a cached list depends on. An engine with a key keeps its list until the
    /// key changes; without one the list simply ages out.
    async fn catalog_key(&self) -> Option<String> {
        None
    }

    /// The engine's own interactive console resumed on `console.session`, when its
    /// CLI has one. Orbyn starts it unmodified in a terminal and reads nothing from it.
    fn console(
        &self,
        _console: &crate::agents::console::ConsoleSpec<'_>,
    ) -> Option<crate::agents::console::ConsoleCommand> {
        None
    }

    /// The vendor's own sign-in command, to name when a run fails for want of a login.
    fn sign_in_command(&self) -> Option<String> {
        None
    }

    /// True when a value set on one turn stays for the next unless it is replaced,
    /// so each run has to state the catalog's default instead of leaving it out.
    fn keeps_turn_overrides(&self) -> bool {
        false
    }

    /// True for an engine that can start the next turn's process ahead of time.
    fn can_warm(&self) -> bool {
        false
    }

    /// Every input this engine's run process is launched with, for an engine that can
    /// start the next turn's process ahead of time. `None` means it cannot.
    /// Whether this engine enforces a result schema on a turn itself. An engine that does not gets Orbyn's fixed prompt
    /// instruction instead.
    fn native_result_schema(&self) -> bool {
        false
    }

    fn warm_key(&self, _spec: &RunSpec) -> Option<String> {
        None
    }

    /// Starts the process `spec` would launch, idle until a run adopts it. Nothing
    /// is sent to it, so it spends no usage.
    async fn start_warm(&self, _spec: RunSpec) -> Result<Option<WarmProcess>> {
        Ok(None)
    }

    /// Runs `spec` on a process started ahead of time, whose key the caller checked.
    async fn adopt_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
        warm: WarmProcess,
    ) -> Result<RunHandle> {
        drop(warm);
        self.start_run(spec, events).await
    }

    /// Whether repository-derived text may enter this driver's strict tool-free
    /// one-shot path. Unsupported drivers retain manual source control text.
    fn supports_writing(&self) -> bool {
        false
    }

    /// True only for a driver that overrides `one_shot`, so a caller can skip an
    /// engine that cannot answer a one-off before it looks up a model or audits
    /// usage it would not spend.
    fn supports_one_shot(&self) -> bool {
        false
    }

    /// One prompt, one reply, no tools and no session. This spends the user's
    /// engine usage, so a caller that does so unasked needs a setting and a row in
    /// the network list.
    async fn one_shot(&self, _prompt: &str, _model: Option<&str>) -> Result<String> {
        Err(crate::error::CoreError::Unsupported(
            "This engine cannot answer a one-off request.".into(),
        ))
    }

    /// A hardened one-shot for repository-derived text, used only when
    /// `supports_writing` is true. Title generation keeps `one_shot`.
    async fn write_text(&self, _prompt: &str, _model: Option<&str>) -> Result<String> {
        Err(crate::error::CoreError::Unsupported(
            "This engine cannot safely generate source control text. Enter text manually.".into(),
        ))
    }
}

/// An `effort` option from the levels a model reports, in its order.
pub(crate) fn effort_option<'a>(
    levels: impl IntoIterator<Item = &'a str>,
    default: Option<&str>,
) -> ModelOption {
    ModelOption {
        id: crate::agents::selection::EFFORT.into(),
        label: "Effort".into(),
        values: levels
            .into_iter()
            .map(|id| ModelOptionValue {
                id: id.to_owned(),
                label: effort_label(id),
                default: Some(id) == default,
                description: None,
            })
            .collect(),
    }
}

fn effort_label(id: &str) -> String {
    match id {
        "xhigh" => "Extra high".to_owned(),
        other => {
            let mut chars = other.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        }
    }
}

/// An engine process started ahead of the turn it is for, idle on its input. Its
/// files live in `dir`. Dropping it ends the process and removes the folder.
pub struct WarmProcess {
    /// Every launch input the process was started with. A run adopts it only when
    /// its own inputs give the same key.
    pub key: String,
    pub(crate) process: pipes::EngineProcess,
    pub(crate) dir: ProbeDir,
}

/// A long-lived stand-in process, for tests of what happens to a warm one.
#[cfg(all(test, unix))]
pub(crate) fn stand_in_warm(key: &str) -> Result<WarmProcess> {
    let command = crate::host::process::resolve("sh")
        .ok_or_else(|| crate::error::CoreError::Internal("no sh".into()))?;
    let args = [std::ffi::OsString::from("-c"), "sleep 60".into()];
    Ok(WarmProcess {
        key: key.to_owned(),
        process: pipes::spawn_engine(&command, &args, &std::env::temp_dir())?,
        dir: ProbeDir::new()?,
    })
}

impl WarmProcess {
    /// False once the process has ended on its own.
    pub fn is_alive(&mut self) -> bool {
        matches!(self.process.child.child_mut().try_wait(), Ok(None))
    }
}

/// A private empty folder for asking an engine what it offers, so no project's
/// config applies. It goes when the probe is done.
pub(crate) struct ProbeDir(PathBuf);

impl ProbeDir {
    pub(crate) fn new() -> Result<Self> {
        Self::create(std::env::temp_dir().join(format!("orbyn-probe-{}", crate::util::new_id())))
    }

    /// A private folder at `path`, for a process that holds a run's token before the run
    /// exists. `path` is under Orbyn's runs folder, never a shared temporary one: the
    /// worker profile denies the data folder, and a start-up sweep removes what is left.
    /// A folder the caller already made there (it holds the token file) is taken over
    /// and set to owner-only; a symlink or a file at `path` is refused.
    pub(crate) fn create(path: PathBuf) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
                }
            }
            Ok(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "the private folder's path is taken by something that is not a folder",
                )
                .into());
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let builder = std::fs::DirBuilder::new();
                #[cfg(unix)]
                let builder = {
                    use std::os::unix::fs::DirBuilderExt;
                    let mut builder = builder;
                    builder.mode(0o700);
                    builder
                };
                builder.create(&path)?;
            }
            Err(error) => return Err(error.into()),
        }
        Ok(Self(path))
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for ProbeDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Sends a request to the run owner and waits for its verdict. A closed channel
/// or dropped reply is a denial.
pub(crate) async fn ask(
    events: &mpsc::Sender<EngineEvent>,
    kind: ActionKind,
    target: String,
    summary: String,
    detail: Value,
) -> Verdict {
    ask_paths(events, kind, target, summary, detail, Vec::new()).await
}

/// Puts questions to the person. A closed channel or dropped reply is no answer.
pub(crate) async fn ask_question(
    events: &mpsc::Sender<EngineEvent>,
    questions: Vec<orbyn_contracts::Question>,
) -> Option<Answers> {
    let (reply, answer) = oneshot::channel();
    let ask = QuestionAsk { questions, reply };
    events.send(EngineEvent::Question(ask)).await.ok()?;
    answer.await.ok().flatten()
}

/// `ask` for a write with known file paths.
pub(crate) async fn ask_paths(
    events: &mpsc::Sender<EngineEvent>,
    kind: ActionKind,
    target: String,
    summary: String,
    detail: Value,
    paths: Vec<String>,
) -> Verdict {
    let (reply, verdict) = oneshot::channel();
    let request = PermissionRequest {
        kind,
        target,
        summary,
        detail,
        paths,
        reply,
    };
    if events.send(EngineEvent::Permission(request)).await.is_err() {
        return Verdict::Deny("The run has ended.".to_owned());
    }
    verdict
        .await
        .unwrap_or_else(|_| Verdict::Deny("The run has ended.".to_owned()))
}

/// Summarizes a unified diff for the activity log as `{files: [...]}`.
pub(crate) fn diff_activity(diff: &str) -> Value {
    let mut files: Vec<(String, u32, u32)> = Vec::new();
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            let path = rest.rsplit(" b/").next().unwrap_or(rest).to_owned();
            files.push((path, 0, 0));
        } else if let Some(file) = files.last_mut() {
            if line.starts_with('+') && !line.starts_with("+++") {
                file.1 += 1;
            } else if line.starts_with('-') && !line.starts_with("---") {
                file.2 += 1;
            }
        }
    }
    serde_json::json!({
        "files": files
            .into_iter()
            .map(|(path, additions, deletions)| serde_json::json!({
                "path": path,
                "additions": additions,
                "deletions": deletions,
            }))
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_probe_dir_is_created_private_and_removed_on_drop() {
        let root = crate::testing::TempDir::new();
        let path = root.path().join("runs").join("warm-1");
        let dir = ProbeDir::create(path.clone()).unwrap();
        assert!(path.is_dir());
        #[cfg(unix)]
        {
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        drop(dir);
        assert!(!path.exists());
    }

    #[test]
    fn a_probe_dir_takes_over_a_folder_that_already_holds_the_token() {
        let root = crate::testing::TempDir::new();
        let path = root.path().join("warm-2");
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("agent-device-token"), "t").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let dir = ProbeDir::create(path.clone()).unwrap();
        assert!(path.join("agent-device-token").is_file(), "the token stays");
        #[cfg(unix)]
        {
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        drop(dir);
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_probe_dir_refuses_a_symlink_at_its_path() {
        let root = crate::testing::TempDir::new();
        let (target, link) = (root.path().join("elsewhere"), root.path().join("warm-3"));
        std::fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let Err(crate::error::CoreError::Io(e)) = ProbeDir::create(link) else {
            panic!()
        };
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert!(target.is_dir(), "the link's target is left alone");
    }

    #[test]
    fn slash_commands_are_recognized_only_when_exact() {
        assert_eq!(RunKind::parse("/compact"), RunKind::Compact);
        assert_eq!(RunKind::parse(" /compact "), RunKind::Compact);
        assert_eq!(RunKind::parse("/COMPACT"), RunKind::Compact);
        assert_eq!(RunKind::parse("/Compact"), RunKind::Compact);
        assert_eq!(RunKind::parse("/compact keep errors"), RunKind::Compact);
        assert_eq!(
            RunKind::parse("/COMPACT\n  keep errors  "),
            RunKind::Compact
        );
        assert_eq!(
            RunKind::parse("/goal tests pass"),
            RunKind::Goal(GoalAction::Set("tests pass".into()))
        );
        assert_eq!(
            RunKind::parse("/goal clear"),
            RunKind::Goal(GoalAction::Clear)
        );
        assert_eq!(
            RunKind::parse("/goal pause"),
            RunKind::Goal(GoalAction::Pause)
        );
        assert_eq!(
            RunKind::parse("/goal resume"),
            RunKind::Goal(GoalAction::Resume)
        );
        assert_eq!(RunKind::parse("/goal"), RunKind::Turn);
        assert_eq!(RunKind::parse("/compaction"), RunKind::Turn);
        assert_eq!(RunKind::parse("/compactfoo"), RunKind::Turn);
        assert_eq!(RunKind::parse("/compactly please"), RunKind::Turn);
        assert_eq!(RunKind::parse("please /compact"), RunKind::Turn);
        assert_eq!(RunKind::parse("é"), RunKind::Turn);
    }

    #[test]
    fn compact_instructions_returns_trimmed_non_empty_remainder() {
        assert_eq!(RunKind::compact_instructions("/compact"), None);
        assert_eq!(RunKind::compact_instructions("  /COMPACT  "), None);
        assert_eq!(
            RunKind::compact_instructions("/compact keep errors"),
            Some("keep errors")
        );
        assert_eq!(
            RunKind::compact_instructions("  /Compact\t keep\nerrors  "),
            Some("keep\nerrors")
        );
        assert_eq!(RunKind::compact_instructions("/compaction foo"), None);
        assert_eq!(RunKind::compact_instructions("/compactfoo bar"), None);
        assert_eq!(RunKind::compact_instructions("please /compact foo"), None);
    }

    #[test]
    fn diff_activity_counts_changed_lines() {
        let diff = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1,2 @@\n-a\n+b\n+c\n";
        assert_eq!(
            diff_activity(diff),
            serde_json::json!({"files":[{"path":"x.rs","additions":2,"deletions":1}]})
        );
    }

    #[tokio::test]
    async fn closed_channel_is_a_denial() {
        let (sender, receiver) = mpsc::channel(1);
        drop(receiver);
        let verdict = ask(
            &sender,
            ActionKind::Tool,
            "t".into(),
            "s".into(),
            Value::Null,
        )
        .await;
        assert!(!verdict.is_allowed());
    }

    #[tokio::test]
    async fn dropped_reply_is_a_denial() {
        let (sender, mut receiver) = mpsc::channel(1);
        let asker = tokio::spawn(async move {
            ask(
                &sender,
                ActionKind::Tool,
                "t".into(),
                "s".into(),
                Value::Null,
            )
            .await
        });
        drop(receiver.recv().await);
        assert!(!asker.await.unwrap().is_allowed());
    }
}
