//! The run manager: admission, execution and cleanup. Admission is durable
//! before any process exists. The event loop is the single writer of a run's
//! progress, and cleanup runs on every path out of it.

pub(crate) mod context_sources;
pub(crate) mod link_scan;
pub(crate) mod overflow_rotation;
mod recovery_trigger;
mod shape;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use orbyn_contracts::{
    AgUiEvent, Attachment, AttachmentSource, EngineTier, ForcedStop, ModelSelection,
    PermissionMode, QueuedMessage, Run, RunState, SteerDelivery, SteerResult, SteerState,
    SteerStateEvent, Thread, ThreadGoal,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::agents::driver::diagnostics;
use crate::agents::driver::{
    EngineDriver, EngineEvent, EngineOutcome, GoalAction, PermissionRequest, RunControl, RunHandle,
    RunKind, RunSpec, SteerMessage,
};
use crate::agents::engines::EngineManager;
use crate::agents::selection;
use crate::agents::titles::{self, TitleCall};
use crate::conversation::checkpoints::checkpoint_ref;
use crate::conversation::composer::check_prompt;
use crate::conversation::questions::QuestionDesk;
use crate::error::{CoreError, Result};
use crate::governance::approvals::{ActionAsk, ApprovalGate, RunScope, WriteScope};
use crate::project::workspace::{Workspace, check_target};
use crate::source_control::git::{git, snapshot, text};
use crate::store::{Admission, AuditRecord, LimitStop, Store};
use crate::tools::mcp::{McpBinding, McpService};
use crate::tools::skills::{SkillRoute, SkillService};
use crate::util::new_id;
use shape::EventShaper;

/// Longest a driver gets to stop before its task is aborted, which drops the
/// process owner and kills the tree.
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a forced stop lets a stage finish before dropping it.
const FORCE_GRACE: Duration = Duration::from_secs(1);
/// How long a forced stop waits for a run to close before closing it itself.
const FORCE_WAIT: Duration = Duration::from_secs(4);
const FORCE_POLL: Duration = Duration::from_millis(20);
/// A delegated run this quiet with no tool call in flight is stuck: twice the
/// longest an MCP tool may take.
const SILENCE_LIMIT: Duration = Duration::from_secs(2 * 240);
/// Longest a delegated run may keep an in-flight tool call open without
/// returning a result (such as a native shell build or test suite) before it is
/// treated as hung.
const TOOL_SILENCE_LIMIT: Duration = Duration::from_secs(30 * 60);
/// How often a delegated run emits a `tool.heartbeat` event while a tool call
/// is in flight, so the timeline shows active progress without resetting
/// `TOOL_SILENCE_LIMIT`.
const TOOL_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(60);
const EVENT_BUFFER: usize = 1024;
/// How long a process started for a thread's next turn waits to be adopted.
const WARM_IDLE: Duration = Duration::from_secs(5 * 60);

/// Where a thread's run may write: its checkout, and on a library thread never
/// the nested projects. `engine_cwd` is where the engine's relative paths land.
fn write_scope(data_dir: &Path, root: &Path, checkout: &Path, from_checkout: bool) -> WriteScope {
    WriteScope {
        checkout: checkout.to_path_buf(),
        engine_cwd: if from_checkout { checkout } else { root }.to_path_buf(),
        excluded: if checkout == root {
            vec![root.join("repo")]
        } else {
            Vec::new()
        },
        data_dir: Some(data_dir.to_path_buf()),
    }
}

/// Where a thread's engine process starts for a run, and whether its relative paths
/// then mean the checkout. Claude starts in the checkout, or in the library for a
/// session that began there; Codex's process starts at the root with its turns on the
/// checkout; the rest start in the checkout.
fn engine_start(
    driver: &dyn EngineDriver,
    native: bool,
    root: &Path,
    checkout: &Path,
    session: Option<&str>,
) -> (PathBuf, bool) {
    if let Some(cwd) = driver.start_dir(root, checkout, session) {
        let at_checkout = cwd == checkout;
        return (cwd, at_checkout);
    }
    let cwd = if native { root } else { checkout };
    (cwd.to_path_buf(), driver.resolves_from_checkout())
}

async fn branch_name(checkout: &Path) -> Option<String> {
    let name = git(checkout, &["symbolic-ref", "--short", "-q", "HEAD"])
        .await
        .ok()?;
    Some(text(&name))
}

async fn checkout_revision(checkout: &Path) -> Option<String> {
    let head = git(checkout, &["rev-parse", "HEAD"]).await.ok()?;
    Some(text(&head))
}

/// A worktree's target Git root is its primary clone.
async fn target_root(checkout: &Path) -> PathBuf {
    let common = git(
        checkout,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await;
    common
        .ok()
        .and_then(|path| crate::util::canonicalize(Path::new(&text(&path))).ok())
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| checkout.to_path_buf())
}

struct RunContext<'a> {
    library: &'a Path,
    revision: &'a str,
    dirty: bool,
    target_root: &'a Path,
    checkout: &'a Path,
    branch: Option<&'a str>,
    /// `None` outside Git.
    checkout_revision: Option<&'a str>,
    /// The engine's working directory is the library, not the checkout: a session that
    /// began there before runs started in the checkout.
    runs_at_library: bool,
    library_thread: bool,
    route: &'a SkillRoute,
    /// The engine has the MCP server, and so `skill_search` and `skill_load`.
    skill_tools: bool,
    coauthor_attribution: bool,
    files: &'a [PathBuf],
    handoff: Option<&'a str>,
    pub crew_coordinator: Option<&'a str>,
    pub computer_use: Option<&'a str>,
}

/// The short bootstrap in front of each run's prompt. It leads with what the engine
/// can do, since a first turn that read mostly limits once said it had no files to
/// look at. Nesting does not prove an engine loaded a target's rules, so
/// this tells it to read them.
fn run_context(context: &RunContext<'_>) -> String {
    let library = format!(
        "{} at {}{}",
        context.library.display(),
        context.revision,
        if context.dirty {
            " with local edits"
        } else {
            ""
        },
    );
    let mut text = String::from("<orbyn_context>\n");
    if context.library_thread {
        text.push_str(&format!(
            "Checkout: the shared library, {library}. Leave repo/ alone.\n"
        ));
    } else {
        text.push_str(&format!(
            "Checkout: {} on {}{}.\n",
            context.checkout.display(),
            context
                .branch
                .unwrap_or(if context.checkout_revision.is_some() {
                    "a detached HEAD"
                } else {
                    "no branch"
                }),
            context
                .checkout_revision
                .map_or_else(String::new, |revision| format!(" at {revision}")),
        ));
        if context.target_root != context.checkout {
            text.push_str(&format!(
                "It is a worktree of {}.\n",
                context.target_root.display()
            ));
        }
        text.push_str(&format!(
            "You can read it with your usual file and shell tools, so open its files directly.\n\
             Make changes only in the checkout. The shared library is for reference: {library}.\n\
             Before changing code, read the instructions at the checkout's root and near the \
             files you touch (AGENTS.md, AGENT.md, CLAUDE.md, codex.md, .cursorrules, \
             CONTRIBUTING.md). They specialize shared methods.\n"
        ));
    }
    if !context.library_thread {
        if context.runs_at_library {
            // An older session keeps the folder it began in. Say outright which one is the work.
            text.push_str(&format!(
                "The project you are working on is the checkout above, {}. Your shell starts in the \
                 shared library, which is not the project: do not cd into the library or read it \
                 to answer questions about the project; use absolute paths under the checkout and \
                 run commands from there.\n",
                context.checkout.display()
            ));
        } else {
            text.push_str(&format!(
                "Your working directory is the checkout, {}: that is the project. The library is \
                 for skills only, not the project.\n",
                context.checkout.display()
            ));
        }
    }
    text.push_str(&skills_line(context));
    if context.skill_tools {
        text.push_str(
            "When you create or open a pull request or issue, call orbyn_pull_link or \
             orbyn_issue_link to link it to this thread (and orbyn_pull_watch or \
             orbyn_issue_watch when waiting on CI, reviews, or replies).\n",
        );
    }
    if !context.library_thread {
        let guidance =
            crate::source_control::attribution::run_context_guidance(context.coauthor_attribution);
        if !guidance.is_empty() {
            text.push_str(&guidance);
            if !guidance.ends_with('\n') {
                text.push('\n');
            }
        }
    }
    if !context.files.is_empty() {
        text.push_str("Attached files:\n");
        for file in context.files {
            text.push_str(&format!("- {}\n", file.display()));
        }
    }
    if let Some(handoff) = context.handoff {
        text.push_str("Earlier conversation, carried over from another session:\n");
        text.push_str(handoff);
        text.push('\n');
    }
    let cu = crate::plugins::dedup_computer_use(context.crew_coordinator, context.computer_use);
    for block in [context.crew_coordinator, cu].into_iter().flatten() {
        text.push_str(block);
        if !block.ends_with('\n') {
            text.push('\n');
        }
    }
    text.push_str("</orbyn_context>");
    text
}

/// Names skills only where nothing else can: native discovery and the tools already
/// know the selection, and every name here is read on every first turn.
fn skills_line(context: &RunContext<'_>) -> String {
    let route = context.route;
    let names = route.selection.join(", ");
    if route.selection.is_empty() {
        String::new()
    } else if !route.native && context.skill_tools {
        "Find shared skills with the skill_search and skill_load tools.\n".to_owned()
    } else if !route.native {
        format!("Shared skills, each at skills/<name>/SKILL.md in the library: {names}.\n")
    } else if route.limited {
        format!("Use only these shared skills: {names}.\n")
    } else {
        String::new()
    }
}

/// What the run manager is built from.
pub(crate) struct RunServices {
    pub store: Arc<Store>,
    pub gate: Arc<ApprovalGate>,
    pub questions: Arc<QuestionDesk>,
    pub engines: Arc<EngineManager>,
    pub skills: Arc<SkillService>,
    pub workspace: Arc<Workspace>,
    pub scm_reads: Arc<crate::source_control::scm::read_cache::ScmReads>,
    pub explorer: Arc<crate::project::explorer::ExplorerReads>,
    pub mcp: Arc<McpService>,
    pub base_url: String,
    /// The core's data folder, which owns the protected account files.
    pub data_dir: PathBuf,
    pub runs_dir: PathBuf,
    /// Where published renders live, so an MCP App page joins its thread's renders.
    pub renders_dir: PathBuf,
    pub setups: Arc<crate::project::project_setup::SetupManager>,
    pub terminals: Arc<crate::host::terminal::TerminalManager>,
    pub previews: Arc<crate::browser::preview::PreviewManager>,
}

pub struct RunManager {
    store: Arc<Store>,
    gate: Arc<ApprovalGate>,
    questions: Arc<QuestionDesk>,
    engines: Arc<EngineManager>,
    skills: Arc<SkillService>,
    workspace: Arc<Workspace>,
    scm_reads: Arc<crate::source_control::scm::read_cache::ScmReads>,
    explorer: Arc<crate::project::explorer::ExplorerReads>,
    mcp: Arc<McpService>,
    base_url: String,
    data_dir: PathBuf,
    runs_dir: PathBuf,
    renders_dir: PathBuf,
    setups: Arc<crate::project::project_setup::SetupManager>,
    /// A live engine console owns its thread's session, so no run is admitted.
    terminals: Arc<crate::host::terminal::TerminalManager>,
    previews: Arc<crate::browser::preview::PreviewManager>,
    active: Mutex<HashMap<String, ActiveRun>>,
    /// Runs stopped because their parent was. Reporting back would start the parent
    /// again, undoing the Stop.
    stopped_with_parent: Mutex<HashSet<String>>,
    /// Limits engines reported, until their run ends. Unix seconds, when they said.
    limit_signals: Mutex<HashMap<String, Option<i64>>>,
    /// The latest note an MCP App page left for the model, per thread, until the
    /// thread's next turn takes it. Kept in memory: a restart forgets an unsent note.
    app_notes: Mutex<HashMap<String, crate::tools::mcp_apps::AppNote>>,
    /// Native files a Crew direct-message launch hands to its worker's next run (images that the
    /// target engine takes natively). Taken once, in admission, when that run starts; a restart
    /// re-stages from the durable direct message and queue item.
    worker_files: Mutex<HashMap<String, Vec<PathBuf>>>,
    /// What a run was asked to return (M20), by run id, from admission until its turn is read.
    results: Mutex<HashMap<String, result::ResultRequest>>,
    /// A taken note's timeline record, per run, written once the run is active.
    notes_sent: Mutex<HashMap<String, AgUiEvent>>,
    /// Threads being rewound. An engine rollback rewrites the session a run would
    /// resume, so no run is admitted until the rewind ends.
    rewinding: Mutex<HashSet<String>>,
    /// Crew Preview: told when a run ends, so a worker's task can follow it. Set once the
    /// core exists, which is built after this manager.
    crew: OnceLock<Weak<crate::app::Core>>,
    /// Spawned `crew_worker_run_ended` follow-up tasks, drained on shutdown so their
    /// `Arc<Core>` handles do not outlive teardown.
    crew_end_tasks: Mutex<Vec<JoinHandle<()>>>,
    /// Slice 3: host-triggered compact runs in flight, by run id. The durable attempt marker is
    /// the `host_compaction_requested` event; this only carries the retry prompt for the run.
    pub(crate) host_trigger_runs:
        Mutex<HashMap<String, crate::agents::context_recovery::HostTriggerRun>>,
    /// Slice 3: a context-rejected run waiting for its one reduction before the single retry.
    pub(crate) pending_retries:
        Mutex<HashMap<String, crate::agents::context_recovery::PendingRetry>>,
}

/// Keeps runs off a thread while it is rewound; dropping it lets them in again.
pub(crate) struct RewindHold {
    runs: Arc<RunManager>,
    thread_id: String,
}

impl Drop for RewindHold {
    fn drop(&mut self) {
        self.runs
            .rewinding
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.thread_id);
        self.runs.drain(&self.thread_id);
    }
}

/// How a run is asked to end. `cancel` lets the engine stop itself; `force` ends it
/// now and is for an engine that stopped answering.
#[derive(Clone, Default)]
struct Stops {
    cancel: CancellationToken,
    force: CancellationToken,
}

struct ActiveRun {
    stops: Stops,
    task: Option<JoinHandle<()>>,
    input: Option<mpsc::UnboundedSender<SteerMessage>>,
    control: Option<mpsc::UnboundedSender<RunControl>>,
    /// Steers sent to the engine, as typed, by message id: the engine got them masked, so a
    /// refused one is queued again from here and the person's text is not lost.
    steers: HashMap<String, String>,
    is_compact: bool,
}

/// The `CUSTOM steer.state` marker for one steer, as the timeline reads it.
fn steer_state(message_id: &str, state: SteerDelivery) -> AgUiEvent {
    SteerStateEvent {
        message_id: message_id.to_owned(),
        state,
    }
    .into_event()
}

async fn sleep_until_due(due: Option<tokio::time::Instant>) {
    match due {
        Some(due) => tokio::time::sleep_until(due).await,
        None => std::future::pending().await,
    }
}

impl RunManager {
    /// The text an engine reads: the secrets Settings > Secrets hides from agents become
    /// `[hidden: <label>]`. Fails when the settings cannot be read, so nothing goes out unmasked.
    pub(super) fn mask_for_engine(&self, project_id: &str, text: &str) -> Result<String> {
        let redactor = crate::redaction::redactor_from(
            &self.store,
            crate::redaction::Surface::Agents,
            Some(project_id),
        )?;
        Ok(redactor.labelled(text))
    }

    pub(super) fn coauthor_attribution_for(&self, project_id: &str) -> bool {
        if let Some(core) = self.crew.get().and_then(Weak::upgrade) {
            return core.orbyn_coauthor_attribution_enabled(Some(project_id));
        }
        crate::settings::preferences::stored_preference(
            &self.store,
            "orbyn_coauthor_attribution",
            Some(project_id),
        )
        .ok()
        .and_then(|value| value.as_bool())
        .unwrap_or(true)
    }

    pub(crate) fn new(services: RunServices) -> Self {
        let RunServices {
            store,
            gate,
            questions,
            engines,
            skills,
            workspace,
            scm_reads,
            explorer,
            mcp,
            base_url,
            data_dir,
            runs_dir,
            renders_dir,
            setups,
            terminals,
            previews,
        } = services;
        Self {
            store,
            gate,
            questions,
            engines,
            skills,
            workspace,
            scm_reads,
            explorer,
            mcp,
            base_url,
            data_dir,
            runs_dir,
            renders_dir,
            setups,
            terminals,
            previews,
            active: Mutex::new(HashMap::new()),
            stopped_with_parent: Mutex::new(HashSet::new()),
            limit_signals: Mutex::new(HashMap::new()),
            app_notes: Mutex::new(HashMap::new()),
            worker_files: Mutex::new(HashMap::new()),
            results: Mutex::new(HashMap::new()),
            notes_sent: Mutex::new(HashMap::new()),
            rewinding: Mutex::new(HashSet::new()),
            crew: OnceLock::new(),
            crew_end_tasks: Mutex::new(Vec::new()),
            host_trigger_runs: Mutex::new(HashMap::new()),
            pending_retries: Mutex::new(HashMap::new()),
        }
    }

    /// Hands native files to the next run admitted on `thread_id`. A Crew direct-message launch
    /// calls this right before it queues the worker's run; admission takes them once. Empty files
    /// clear any stale handoff.
    pub(crate) fn register_worker_files(&self, thread_id: &str, files: Vec<PathBuf>) {
        let mut map = self
            .worker_files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if files.is_empty() {
            map.remove(thread_id);
        } else {
            map.insert(thread_id.to_owned(), files);
        }
    }

    /// Drops a handoff that never reached a run (for example, the enqueue failed).
    pub(crate) fn clear_worker_files(&self, thread_id: &str) {
        self.worker_files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(thread_id);
    }

    /// Takes the native files handed to the run admission is about to start on this thread.
    pub(super) fn take_worker_files(&self, thread_id: &str) -> Vec<PathBuf> {
        self.worker_files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(thread_id)
            .unwrap_or_default()
    }

    /// Connects the Crew group, which follows a worker's runs to their end and picks up the
    /// tasks a restart left.
    pub(crate) fn bind_crew(&self, core: &Arc<crate::app::Core>) {
        let _ = self.crew.set(Arc::downgrade(core));
        core.recover_crew_tasks_soon();
    }

    /// Binds the Crew core handle if not already bound, without scheduling startup recovery.
    pub(crate) fn ensure_crew_bound(&self, core: &Arc<crate::app::Core>) {
        let _ = self.crew.set(Arc::downgrade(core));
    }

    /// Tells the Crew group that a run ended. It looks the thread up itself and does nothing
    /// for a thread that is not a Crew worker.
    pub(super) fn crew_run_ended(&self, thread_id: &str, run_id: &str) {
        let Some(core) = self.crew.get().and_then(Weak::upgrade) else {
            return;
        };
        if !core.crew_enabled() {
            return;
        }
        // No refusal can still arrive for a hand-over on this thread: it ended.
        core.crew_forget_live_steers(thread_id);
        let (thread_id, run_id) = (thread_id.to_owned(), run_id.to_owned());
        let handle =
            tokio::spawn(async move { core.crew_worker_run_ended(thread_id, run_id).await });
        let mut tasks = self
            .crew_end_tasks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        tasks.retain(|t| !t.is_finished());
        tasks.push(handle);
    }

    pub(super) fn is_channel_bot(&self, thread: &Thread) -> bool {
        crate::agents::context_recovery::is_channel_bot_child(thread)
            || self
                .crew
                .get()
                .and_then(Weak::upgrade)
                .is_some_and(|c| c.is_channel_bot_thread(&thread.id))
    }

    pub(super) async fn resolve_overflow_window(
        &self,
        thread: &Thread,
        model_id: Option<&str>,
    ) -> (Option<u64>, Option<u64>, Option<u64>) {
        use crate::agents::context_recovery::{
            effective_capacity, pick_model_window, read_occupancy_from_store,
        };
        let cat = self
            .engines
            .models(&thread.engine, false)
            .await
            .ok()
            .and_then(|c| pick_model_window(&c.models, model_id));
        let usage = self.store.usage(&thread.id).ok().flatten();
        let wm = self
            .store
            .provider_session_watermark(&thread.id, &thread.engine)
            .ok()
            .flatten();
        let win = effective_capacity(cat, usage.as_ref().and_then(|u| u.context_window))
            .or_else(|| wm.as_ref().and_then(|w| w.last_max_tokens));
        let used = read_occupancy_from_store(&self.store, &thread.id, usage.as_ref())
            .or_else(|| wm.as_ref().and_then(|w| w.last_used_tokens));
        (win, used, wm.and_then(|w| w.auto_compact_threshold))
    }
}

mod admission;
pub(crate) use admission::check_person_thread;
mod checkpoints;
mod confine;
mod execute;
mod masked_files;
pub mod result;
mod stops;
mod turn;
pub use turn::transition_policy;

#[cfg(test)]
mod never_asks_tests;
#[cfg(test)]
mod tests;
