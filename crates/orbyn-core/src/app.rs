//! Assembles the core from its parts and owns process-wide startup rules.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{PermissionMode, Thread, UpdateThread};

use crate::agents::driver::EngineDriver;
use crate::agents::engines::{EngineConfig, EngineManager};
use crate::agents::usage::UsageCenter;
use crate::browser::preview::PreviewManager;
use crate::conversation::questions::QuestionDesk;
use crate::conversation::runs::{RunManager, RunServices};
use crate::error::{CoreError, Result};
use crate::governance::approvals::ApprovalGate;
use crate::governance::computer::{ComputerBackend, ComputerConfig, ComputerGateway, LocalBackend};
use crate::host::{
    blocks::BlockStore, ide::IdeState, shell::ShellBridge, terminal::TerminalManager,
};
use crate::operations::updates::UpdateCenter;
use crate::project::{project_setup::SetupManager, projects::ClonePool, workspace::Workspace};
use crate::source_control::branch_names::{Naming, NamingMode};
use crate::source_control::git;
use crate::store::{AuditRecord, NewSetup, NewThread, Recovery, Store};
use crate::tools::mcp::McpService;
use crate::tools::skills::SkillService;
use crate::util::new_id;

/// A wait of this length covers an unattended person without a run hanging forever.
pub const DEFAULT_APPROVAL_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// How long a new worktree's custom branch name waits for the engine. Thread creation does
/// not wait past it: the worktree's purpose is used as the complete name instead.
const BRANCH_NAME_TIMEOUT: Duration = Duration::from_secs(20);

/// Where the service keeps its data unless told otherwise, so the CLI finds it too.
pub fn default_data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ORBYN_DATA_DIR") {
        return Some(PathBuf::from(dir));
    }
    let home = || {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
    };
    #[cfg(target_os = "macos")]
    let dir = home().map(|home| home.join("Library/Application Support/Orbyn"));
    #[cfg(windows)]
    let dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(home)
        .map(|base| base.join("Orbyn"));
    #[cfg(not(any(target_os = "macos", windows)))]
    let dir = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(".local/share")))
        .map(|base| base.join("orbyn"));
    dir
}

#[derive(Clone, Debug)]
pub struct CoreConfig {
    pub data_dir: PathBuf,
    /// Loopback origin the per-run MCP URL is built from.
    pub base_url: String,
    /// Where the clone that replaces the shipped snapshot comes from.
    pub workspace_url: String,
    /// The folder of the library snapshot that ships with the app.
    pub library_bundle: Option<PathBuf>,
    /// Release manifest for a server with no desktop shell.
    pub update_manifest: Option<String>,
    pub engines: EngineConfig,
    pub approval_timeout: Duration,
    pub desktop_program: Option<String>,
    pub browser_path: Option<PathBuf>,
    /// Where the ACP registry is read from.
    pub acp_registry_url: String,
    pub browser_headless: bool,
    /// Forces `--in-process-gpu`, which the headless shell gets by itself.
    pub browser_in_process_gpu: bool,
    /// Whether the account may do anything. Ships `Off`.
    pub account_gate: crate::account::AccountGate,
    /// What the account talks to. Ships `None`; the development stand-in exists in
    /// debug builds only.
    pub account_backend: crate::account::AccountBackendKind,
    /// Whether the Crew tools exist. Ships `true` (`ORBYN_CREW_PREVIEW=0` or `=false` opts out).
    pub crew_preview: bool,
    /// Debug builds only: whether the test seam `POST /api/crew/dev/seed-proposal` is registered
    /// (`ORBYN_DEV_SEED_PROPOSALS` at service start). A release build has no field and no route.
    #[cfg(debug_assertions)]
    pub dev_seed_proposals: bool,
    /// Debug builds only: whether the test seam `POST /api/crew/dev/seed-merges` is registered
    /// (`ORBYN_DEV_SEED_MERGES` at service start). A release build has no field and no route.
    #[cfg(debug_assertions)]
    pub dev_seed_merges: bool,
    /// Debug builds only: the length in seconds of a watch's window in place of `every_hours` hours
    /// (`ORBYN_CREW_WATCH_WINDOW_SECS` at service start), so a real-service test need not wait up to an
    /// hour. A release build has no field and ignores the variable.
    #[cfg(debug_assertions)]
    pub crew_watch_window_secs: Option<i64>,
    /// Debug builds only: a local listener that the optional agent-device install downloads from,
    /// so a route test can hold one install open. A release build has no field and no flag.
    #[cfg(debug_assertions)]
    pub dev_agent_device_install_url: Option<String>,
    /// Whether the Code Mode tools (`orbyn_code_search`, `orbyn_code_describe`, `orbyn_code_run`) exist. Ships `true` (`ORBYN_CODE_MODE=0` or `=false` opts out).
    pub code_mode: bool,
    /// Whether the issue routes exist (docs/issues.md). Ships `true` (`ORBYN_ISSUES=0` or `=false` opts out); when off, every issue route answers 404.
    pub issues: bool,
    /// Whether the multi-repository routes exist (docs/multi-repo.md). Ships `true` (`ORBYN_MULTI_REPO=0` or `=false` opts out); when off, every one answers 404.
    pub multi_repo: bool,
    /// How engines map to tiers for the Crew router. `None` is the built-in map (Claude and Codex); an engine
    /// outside the map is a builder only. Settings will fill this in a later slice; tests use it for fake engines.
    pub crew_tiers: Option<crate::crew::RouterConfig>,
    /// Person-owned CI names for forge merging. Empty disables forge merge effects.
    pub crew_merge_required_checks: Vec<String>,
    /// Explicit in-service watch schedule, never publication/merging. None is off; 60s..24h only.
    pub crew_merge_watch_interval: Option<Duration>,
    /// The background listeners' periodic pass (schedule windows due and CI heads watched), behind the Crew Preview
    /// flag. None is off: no pass runs, not even at startup; 60s..24h only.
    pub crew_background_watch_interval: Option<Duration>,
    /// Debug and test builds only: overrides `crew_background_watch_interval` down to milliseconds
    /// (`ORBYN_DEV_BACKGROUND_WATCH_INTERVAL_MS` at service start), so real-service watch tests can
    /// poll in seconds instead of waiting 60s. Release builds have neither field nor env var.
    #[cfg(any(test, debug_assertions))]
    pub dev_background_watch_interval: Option<Duration>,
    /// Whether a crew worker's process starts under the restriction (and is refused where
    /// none exists). Ships `true`; only tests of crew logic with fake engines turn it off.
    pub crew_confine_workers: bool,
    /// Whether a writing crew worker runs in its own worktree instead of the lead's checkout
    /// (issue #436). Ships `true`: a writing worker gets `<repo>-wt/crew-<member>` on branch
    /// `crew-<member>` and the protected-file and index-flag baselines are recorded from it.
    pub crew_writer_worktrees: bool,
    /// How often the lifecycle asks whether automatic cleanup is due. Ships one hour; only a
    /// debug build's `ORBYN_AUTO_CLEANUP_CHECK_MS` shortens it, so a real-service test need not wait.
    pub auto_cleanup_check: Duration,
}

impl CoreConfig {
    pub fn new(data_dir: PathBuf, base_url: String) -> Self {
        Self {
            data_dir,
            base_url,
            workspace_url: crate::project::workspace::DEFAULT_LIBRARY_URL.to_owned(),
            library_bundle: None,
            update_manifest: None,
            engines: EngineConfig::default(),
            approval_timeout: DEFAULT_APPROVAL_TIMEOUT,
            desktop_program: None,
            browser_path: None,
            acp_registry_url: crate::agents::acp_registry::REGISTRY_URL.to_owned(),
            browser_headless: false,
            browser_in_process_gpu: false,
            account_gate: crate::account::AccountGate::default(),
            account_backend: crate::account::AccountBackendKind::default(),
            crew_preview: true,
            #[cfg(debug_assertions)]
            dev_seed_proposals: false,
            #[cfg(debug_assertions)]
            dev_seed_merges: false,
            #[cfg(debug_assertions)]
            crew_watch_window_secs: None,
            #[cfg(debug_assertions)]
            dev_agent_device_install_url: None,
            code_mode: true,
            issues: true,
            multi_repo: true,
            crew_tiers: None,
            crew_merge_required_checks: Vec::new(),
            crew_merge_watch_interval: None,
            crew_background_watch_interval: None,
            #[cfg(any(test, debug_assertions))]
            dev_background_watch_interval: None,
            crew_confine_workers: true,
            crew_writer_worktrees: true,
            auto_cleanup_check: Duration::from_secs(60 * 60),
        }
    }

    /// Effective background listener interval: production `60s..=24h` config, or in debug/test
    /// builds the optional `dev_background_watch_interval` override.
    pub fn effective_background_watch_interval(&self) -> Option<Duration> {
        #[cfg(any(test, debug_assertions))]
        if let Some(dev) = self.dev_background_watch_interval {
            return Some(dev);
        }
        self.crew_background_watch_interval
    }
}

pub struct Core {
    pub config: CoreConfig,
    pub timings: Arc<crate::operations::local_trace::LocalTrace>,
    pub store: Arc<Store>,
    pub gate: Arc<ApprovalGate>,
    pub questions: Arc<QuestionDesk>,
    pub engines: Arc<EngineManager>,
    pub workspace: Arc<Workspace>,
    pub skills: Arc<SkillService>,
    pub computer: Arc<ComputerGateway>,
    pub mcp: Arc<McpService>,
    pub runs: Arc<RunManager>,
    pub terminals: Arc<TerminalManager>,
    pub(crate) setups: Arc<SetupManager>,
    pub updates: Arc<UpdateCenter>,
    pub shell: Arc<ShellBridge>,
    /// In-memory ADE ↔ IDE mode state and handoff coordinator (`host::ide`).
    pub(crate) ide: IdeState,
    /// W10: one active waiting item per terminal, with the per-thread and
    /// per-service caps, so a clear can name an item another watcher dropped.
    pub(crate) attention: Arc<crate::agents::attention::AttentionHub>,
    /// A person's approvals given in the desktop app, in memory only.
    pub(crate) presence: crate::host::presence::PresenceBook,
    pub usage: Arc<UsageCenter>,
    pub clones: ClonePool,
    pub previews: Arc<PreviewManager>,
    /// Local AVDs and simulators, their actions and one writer per device (`devices`).
    pub devices: Arc<crate::devices::Devices>,
    /// For requests a person asked for, such as reading the ACP registry.
    pub http: reqwest::Client,
    pub recovery: Recovery,
    pub(crate) keybinding_writer: Arc<Mutex<()>>,
    /// Settings that follow the person across computers; inactive under the `Off` gate.
    pub account: Arc<crate::account::AccountCenter>,
    /// Pull request details asked of GitHub, reused while a pull request is unchanged.
    pub(crate) pull_details: Mutex<crate::source_control::forge::cache::DetailCache>,
    /// Pull request and forge reads answered from the last known value, refreshed in the
    /// background: asking a forge costs a process and a round trip.
    pub(crate) scm_reads: Arc<crate::source_control::scm::read_cache::ScmReads>,
    /// The last lists of tools and connectors each engine reported.
    /// What each engine's tools check last said, served at once while it is asked again.
    pub(crate) health_reads: crate::util::swr::Swr<orbyn_contracts::DependencyHealth>,
    /// The project scope catalog's observations, shared by the settings reads that
    /// ask together. No answer is kept between calls (`project_scopes`).
    pub(crate) project_scope_reads: crate::util::swr::Swr<orbyn_contracts::ProjectScopeCatalog>,
    /// The explorer's worktree lists and Git statuses, served from the last known value.
    pub explorer: Arc<crate::project::explorer::ExplorerReads>,
    /// What the scope catalog last observed of each project folder's Git identity, kept
    /// while the files that decided it hold (`project_scopes::git_facts`).
    pub(crate) scope_git: Arc<crate::project::project_scopes::git_facts::ScopeGitFacts>,
    pub(crate) tool_reads: crate::util::swr::Swr<Option<orbyn_contracts::EngineTools>>,
    pub(crate) tool_lists: Mutex<crate::agents::engine_tools::ToolsCache>,
    /// What each engine id's tools check keeps between calls: one per id, because an engine
    /// instance is a new driver on every lookup.
    pub(crate) tool_probes:
        Mutex<std::collections::HashMap<String, Arc<crate::agents::tools_report::ToolsProbe>>>,
    /// Fences a cleanup pass (write) from thread creation that makes a worktree (read).
    /// Lock order: creation takes the read side and never awaits the write side; a pass
    /// takes the write side for its whole pass and never creates a thread.
    pub(crate) cleanup_policy_gate: tokio::sync::RwLock<()>,
    /// One workspace restore at a time: a second one could snapshot the folders the first has already moved and not
    /// the rest, recording half a restore as the point to come back to.
    pub(crate) workspace_restores: tokio::sync::Mutex<()>,
    /// Crew Preview: one `crew_start` at a time, so two briefs cannot both be granted a path.
    pub(crate) crew_starts: tokio::sync::Mutex<()>,
    /// Crew Preview: the last unix second a person started a task from a brief in a project, for the five second gap. In memory
    /// only: it is a guard against a double click, not a record.
    pub(crate) crew_brief_starts: std::sync::Mutex<std::collections::HashMap<String, i64>>,
    /// Crew Preview: one lease step at a time, so the live-lease read and the grant or terminal
    /// objects it allows are one step, whether a member's request, a start, a correction or a
    /// release writes it.
    pub(crate) crew_lease_grants: tokio::sync::Mutex<()>,
    /// Crew Preview: serialises creation/reading of the device's run-proof signing key file.
    pub(crate) run_signing_lock: std::sync::Mutex<()>,
    /// The desktop app's browser for Crew page checks, when this device has one (`crew::BrowserHost`).
    pub(crate) browser_host: std::sync::Mutex<Option<std::sync::Arc<dyn crate::crew::BrowserHost>>>,
    /// Crew Preview: the bus's guards, its wake-up for a waiting `crew_ask` and who is waited on.
    pub(crate) crew_bus: crate::crew::Bus,
    /// Code Mode: the live and finished script runs (`tools::mcp::code`).
    pub(crate) code_runs: crate::tools::mcp::code::CodeRuns,
    /// Issue trackers: the keychain tokens, the sources and a short read cache (`issues`).
    pub(crate) issues: crate::issues::IssueDesk,
    /// Project repositories: the clones in flight (`repos`).
    pub(crate) repos: crate::repos::RepoDesk,
    /// Crew Preview: who approves for the lead and who may be a second key (Autopilot).
    pub(crate) crew_autopilot: crate::crew::Autopilot,
    /// Crew Preview: one merge or revert at a time, so the queue moves a branch in order.
    pub(crate) crew_merges: tokio::sync::Mutex<()>,
    /// Crew Preview: the progress of the bisect a watch is running now. In memory only; the outcome is stored.
    pub(crate) crew_bisect: std::sync::Mutex<Option<orbyn_contracts::AutopilotBisect>>,
    /// Crew Preview: the reviewer replay's runner and its run in progress.
    pub(crate) crew_backtest: crate::crew::backtest::Slot,
    /// Crew Preview: optional test hook for independent oracle probing and execution.
    pub(crate) crew_oracle: crate::crew::oracle::Slot,
    /// Crew Preview: per-(thread, bot) FIFO drain scheduler (Region D).
    pub(crate) crew_bot_drain: Arc<crate::crew::bot_drain::BotDrainScheduler>,
    /// Crew Preview: Chief of Staff thread channel router & delegated bot summaries (Region B).
    pub(crate) crew_channels: Arc<crate::crew::channel_router::ThreadChannelService>,
    /// Crew Preview: serialises draining queued channel bot sessions per project.
    pub(crate) crew_drain_lock: tokio::sync::Mutex<()>,
    /// Crew Preview: tracks active and reusable persistent child threads for channel bots.
    pub(crate) crew_channel_runs:
        Arc<std::sync::Mutex<crate::crew::channel_runner::ChannelRunRegistry>>,
    /// Crew Preview: serialises persisting `ChannelWakeCoordinator` snapshots to SQLite.
    pub(crate) crew_wake_persist_lock: Arc<std::sync::Mutex<()>>,
    /// Engine API keys, kept in the OS keychain only (`credentials`).
    pub(crate) credentials: crate::credentials::Credentials,
    /// Personal-library environment-set values, kept in the OS keychain only, in their own service (`credentials::env_sets`).
    pub(crate) env_sets: crate::credentials::EnvSets,
    _lock: OwnerLock,
}

/// A title a caller or person set, as opposed to the default the store fills in. Semantic
/// branch naming uses it; a default title names nothing, so the purpose is the seed instead.
fn real_title(title: Option<&str>) -> Option<String> {
    title
        .map(str::trim)
        .filter(|title| !title.is_empty() && *title != crate::agents::titles::NEW_THREAD_TITLE)
        .map(str::to_owned)
}

impl Core {
    /// Opens the data directory, takes its owner lock and fences dead owners.
    pub fn open(config: CoreConfig) -> Result<Self> {
        let backend: Arc<dyn ComputerBackend> = Arc::new(LocalBackend::new(ComputerConfig {
            desktop_program: config.desktop_program.clone(),
            browser_path: config.browser_path.clone(),
            profile_dir: config.data_dir.join("browser-profile"),
            headless: config.browser_headless,
            in_process_gpu: config.browser_in_process_gpu,
        }));
        Self::open_with(config, backend)
    }

    pub fn open_with(config: CoreConfig, backend: Arc<dyn ComputerBackend>) -> Result<Self> {
        std::fs::create_dir_all(&config.data_dir)?;
        restrict_data_dir(&config.data_dir);
        let lock = take_owner_lock(&config.data_dir)?;
        let timings = crate::operations::local_trace::LocalTrace::open(&config.data_dir)?;
        // A preview outlives no process, so any profile here is a leftover.
        let _ = std::fs::remove_dir_all(config.data_dir.join("preview-profiles"));
        // A new epoch per process start fences anything the last process left.
        let epoch = new_id();
        let store = Arc::new(Store::open(&config.data_dir.join("orbyn.sqlite3"), epoch)?);
        let recovery = store.recover()?;
        if recovery != Recovery::default() {
            tracing::info!(?recovery, "recovered runs from a previous process");
        }
        let gate = Arc::new(ApprovalGate::new(store.clone(), config.approval_timeout));
        let questions = Arc::new(QuestionDesk::new(store.clone(), config.approval_timeout));
        let terminals = Arc::new(TerminalManager::with_blocks(Arc::new(BlockStore::new(
            store.clone(),
        ))));
        let setups = Arc::new(SetupManager::new(store.clone())?);
        let http = reqwest::Client::builder()
            .user_agent(concat!("orbyn/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| CoreError::Internal(error.to_string()))?;
        let mut engine_config = config.engines.clone();
        engine_config.cache_dir = Some(config.data_dir.join("model-cache"));
        engine_config.approval_timeout = config.approval_timeout;
        let engines = Arc::new(EngineManager::new(
            store.clone(),
            terminals.clone(),
            http.clone(),
            engine_config,
        ));
        let workspace = Arc::new(Workspace::new(
            store.clone(),
            config.data_dir.clone(),
            config.workspace_url.clone(),
            config.library_bundle.clone(),
        )?);
        let skills = Arc::new(SkillService::new(
            store.clone(),
            workspace.clone(),
            config.data_dir.clone(),
        ));
        let computer = Arc::new(ComputerGateway::new(store.clone(), gate.clone(), backend));
        let mcp = Arc::new(McpService::new(
            gate.clone(),
            questions.clone(),
            skills.clone(),
            computer.clone(),
        ));
        let scm_reads: Arc<crate::source_control::scm::read_cache::ScmReads> = Arc::default();
        let explorer: Arc<crate::project::explorer::ExplorerReads> = Arc::default();
        let previews = Arc::new(PreviewManager::default());
        let runs = Arc::new(RunManager::new(RunServices {
            store: store.clone(),
            gate: gate.clone(),
            questions: questions.clone(),
            engines: engines.clone(),
            skills: skills.clone(),
            workspace: workspace.clone(),
            mcp: mcp.clone(),
            base_url: config.base_url.clone(),
            scm_reads: scm_reads.clone(),
            explorer: explorer.clone(),
            data_dir: config.data_dir.clone(),
            runs_dir: config.data_dir.join("runs"),
            renders_dir: crate::conversation::renders::renders_root(&config.data_dir),
            setups: setups.clone(),
            terminals: terminals.clone(),
            previews: previews.clone(),
        }));
        clean_stale_run_dirs(&config.data_dir.join("runs"));
        let usage = Arc::new(UsageCenter::new(&config.data_dir)?);
        let updates = Arc::new(UpdateCenter::new(
            store.clone(),
            workspace.clone(),
            engines.clone(),
            http.clone(),
            config.update_manifest.clone(),
            !config.engines.lookup_latest,
        ));
        let keybinding_writer = Arc::new(Mutex::new(()));
        #[cfg(debug_assertions)]
        let devices = Arc::new(
            crate::devices::Devices::new(config.data_dir.clone())
                .with_install_base_url(config.dev_agent_device_install_url.clone()),
        );
        #[cfg(not(debug_assertions))]
        let devices = Arc::new(crate::devices::Devices::new(config.data_dir.clone()));
        let account = Arc::new(crate::account::AccountCenter::new(
            config.account_gate,
            config.account_backend.clone(),
            store.clone(),
            config.data_dir.join("keybindings.json"),
            keybinding_writer.clone(),
        ));
        account.set_host_id(usage.host_id());
        let crew_bot_drain = Arc::new(crate::crew::bot_drain::BotDrainScheduler::with_store(
            store.clone(),
        )?);
        let crew_channels = Arc::new(crate::crew::channel_router::ThreadChannelService::new(
            crew_bot_drain.clone(),
        ));
        crew_channels.rehydrate_persisted_queues(&store);
        let crew_channel_runs = Arc::new(std::sync::Mutex::new(
            crate::crew::channel_runner::ChannelRunRegistry::load(&store),
        ));
        let crew_wake_persist_lock = Arc::new(std::sync::Mutex::new(()));
        {
            let stop_runs = Arc::clone(&crew_channel_runs);
            let stop_persist = Arc::clone(&crew_wake_persist_lock);
            let stop_store = Arc::clone(&store);
            crew_channels.set_on_stop_all(Arc::new(move |thread_id| {
                let changed = {
                    let mut reg = stop_runs
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    reg.wake.clear_thread(thread_id)
                };
                if changed {
                    let _persist = stop_persist
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let snapshot = {
                        let reg = stop_runs
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        reg.wake.snapshot()
                    };
                    crate::crew::channel_wake::save_wake_snapshot(&stop_store, &snapshot);
                }
            }));
        }
        let core = Self {
            config,
            timings,
            store,
            gate,
            questions,
            engines,
            workspace,
            skills,
            computer,
            mcp,
            runs,
            terminals,
            setups,
            updates,
            shell: Arc::new(ShellBridge::default()),
            ide: IdeState::from_env(),
            attention: Arc::default(),
            presence: crate::host::presence::PresenceBook::default(),
            usage,
            clones: ClonePool::default(),
            previews,
            devices,
            http,
            recovery,
            keybinding_writer,
            account,
            pull_details: Mutex::new(Default::default()),
            scm_reads,
            explorer,
            scope_git: Arc::new(
                crate::project::project_scopes::git_facts::ScopeGitFacts::default(),
            ),
            health_reads: crate::util::swr::Swr::<orbyn_contracts::DependencyHealth>::new(
                crate::operations::health::HEALTH_FRESH,
                crate::operations::health::HEALTH_MAX_AGE,
                2,
            )
            .same_as(crate::operations::health::same_health),
            // Concurrent identical scope reads share one observation; a completed one is
            // never served, so every settings read still observes the workspace now.
            project_scope_reads:
                crate::util::swr::Swr::<orbyn_contracts::ProjectScopeCatalog>::new(
                    Duration::ZERO,
                    Duration::ZERO,
                    8,
                )
                .keeping(|_| false),
            tool_reads: crate::util::swr::Swr::<Option<orbyn_contracts::EngineTools>>::new(
                crate::agents::engine_tools::TOOLS_FRESH,
                crate::agents::engine_tools::TOOLS_MAX_AGE,
                64,
            )
            .keeping(|tools| tools.as_ref().is_none_or(|tools| tools.error.is_none()))
            .same_as(|old, new| match (old, new) {
                (Some(old), Some(new)) => {
                    let mut new = new.clone();
                    new.checked_at.clone_from(&old.checked_at);
                    *old == new
                }
                (old, new) => old == new,
            }),
            tool_lists: Mutex::new(Default::default()),
            tool_probes: Mutex::new(Default::default()),
            cleanup_policy_gate: tokio::sync::RwLock::new(()),
            workspace_restores: tokio::sync::Mutex::new(()),
            crew_starts: tokio::sync::Mutex::new(()),
            crew_brief_starts: std::sync::Mutex::new(std::collections::HashMap::new()),
            crew_lease_grants: tokio::sync::Mutex::new(()),
            run_signing_lock: std::sync::Mutex::new(()),
            browser_host: std::sync::Mutex::new(None),
            crew_bus: crate::crew::Bus::default(),
            code_runs: crate::tools::mcp::code::CodeRuns::new(),
            issues: crate::issues::IssueDesk::new(Self::issue_credentials()),
            repos: crate::repos::RepoDesk::default(),
            crew_autopilot: crate::crew::Autopilot::default(),
            crew_merges: tokio::sync::Mutex::new(()),
            crew_bisect: std::sync::Mutex::new(None),
            crew_backtest: Default::default(),
            crew_oracle: Default::default(),
            crew_bot_drain,
            crew_channels,
            crew_drain_lock: tokio::sync::Mutex::new(()),
            crew_channel_runs,
            crew_wake_persist_lock,
            credentials: Self::system_credentials(),
            env_sets: Self::issue_env_sets(),
            _lock: lock,
        };
        // No verification is alive yet, so a Crew claim found now is from one that died. Cleared
        // here, before any run can end and claim another.
        core.store.clear_crew_claims()?;
        // A Codex worker's home outlives no task. Anything left from the last process whose
        // task is not live is removed before a new worker can use the folder.
        core.sweep_crew_codex_homes();
        core.crew_backtest_recover();
        core.code_runs_recover();
        core.repos_recover();
        // Settled here, with nothing left in this function that can fail before the held tasks get their results: a failed open after
        // this commit would leave them with no result and their leases granted, since the next open finds no run to recover.
        let background_starts = core.store.recover_background_starts()?;
        if background_starts.runs > 0 {
            tracing::info!(
                background_starts = background_starts.runs,
                "recovered interrupted background starts"
            );
        }
        for (task, why) in background_starts.held {
            core.settle_held_background_task(task, why);
        }
        core.apply_login_preference()?;
        core.wire_changes();
        Ok(core)
    }

    /// Lets every answer kept for later tell the windows, through the shell's event
    /// stream, when a background refresh changed it.
    fn wire_changes(&self) {
        let notify = self.shell.notifier();
        self.scm_reads.set_notify(&notify);
        self.engines.set_notify(&notify);
        self.workspace.set_notify(&notify);
        self.updates.set_notify(&notify);
        self.usage.set_notify(&notify);
        self.account.set_notify(&notify);
        self.explorer.set_notify(&notify);
        self.tool_reads.set_notify(notify.clone());
        self.health_reads.set_notify(notify.clone());
    }

    /// Records a user action without exposing store types to transport.
    pub fn record_user_audit(
        &self,
        actor: &str,
        action: &str,
        target: &str,
        thread_id: &str,
        detail: serde_json::Value,
    ) -> Result<i64> {
        self.store.append_audit(&crate::store::AuditRecord {
            actor: actor.to_owned(),
            action: action.to_owned(),
            target: target.to_owned(),
            decision: None,
            source: "user".to_owned(),
            thread_id: Some(thread_id.to_owned()),
            run_id: None,
            detail,
        })
    }

    /// Records a refused request to a person-only route. The row names the route pattern (and, for a handler-level refusal, the name of the field) and the caller class, and holds
    /// no body, header or token. `thread_id` is empty: a refusal belongs to no thread.
    pub fn record_person_route_refusal(
        &self,
        method: &str,
        route: &str,
        field: Option<&str>,
        caller: &str,
        code: &str,
    ) -> Result<i64> {
        let target = match field {
            Some(field) => format!("{method} {route} [{field}]"),
            None => format!("{method} {route}"),
        };
        self.store.append_audit(&crate::store::AuditRecord {
            actor: caller.to_owned(),
            action: "person_route.refused".to_owned(),
            target,
            decision: Some(orbyn_contracts::PolicyEffect::Deny),
            source: "access".to_owned(),
            thread_id: None,
            run_id: None,
            detail: serde_json::json!({
                "route": route,
                "method": method,
                "field": field,
                "caller": caller,
                "code": code,
                "note": "A person-only route was refused. Repeats inside a minute write no new row.",
            }),
        })
    }

    /// Creates a thread, with a worktree when asked. `git worktree add` runs repo
    /// hooks, so it needs a trusted folder like an engine does.
    pub async fn create_thread(&self, request: orbyn_contracts::CreateThread) -> Result<Thread> {
        self.create_thread_in(request, None).await
    }

    /// `create_thread`, optionally in a folder the caller made and under an id it chose: a multi-repository
    /// thread's task folder, which is not a repository.
    pub(crate) async fn create_thread_in(
        &self,
        request: orbyn_contracts::CreateThread,
        task_folder: Option<(String, String)>,
    ) -> Result<Thread> {
        self.workspace.root()?;
        let project = match self.scratch_request(&request)? {
            Some(scratch) => scratch,
            None => self
                .store
                .project(request.project_id.as_deref().unwrap_or_default())?,
        };
        let driver = self.engines.driver(&request.engine)?;
        self.check_engine_enabled(&request.engine, &project.id)?;
        if let Some(profile) = request.skill_profile.as_deref()
            && profile != crate::tools::skills::DEFAULT_PROFILE
            && self.store.profile(profile)?.is_none()
        {
            return Err(CoreError::NotFound("skill profile".into()));
        }
        // Taken at the last moment before `git worktree add`: naming can wait on an
        // engine, and a cleanup pass need not wait for that. It is held through thread
        // registration so a pass either misses the new worktree or sees its thread.
        let mut admission: Option<tokio::sync::RwLockReadGuard<'_, ()>> = None;
        let worktree = match &request.worktree {
            Some(purpose) => {
                if !project.trusted {
                    return Err(CoreError::FolderUntrusted);
                }
                if !project.is_git {
                    return Err(CoreError::Invalid(
                        "Worktrees need a Git repository.".into(),
                    ));
                }
                let mut options = self.worktree_options(&project.id, &request)?;
                // A reused worktree keeps the branch it already has, so its name is not
                // written. The purpose is checked first, so a purpose Git would refuse
                // never spends an engine call.
                let named = options.naming.mode == NamingMode::Custom
                    && !git::reuses_worktree(Path::new(&project.path), purpose).await?;
                if named {
                    if !git::valid_purpose(purpose) {
                        return Err(CoreError::Invalid(git::PURPOSE_RULE.into()));
                    }
                    options.naming.custom = self
                        .custom_branch_name(&project.id, purpose, &request, driver.as_ref())
                        .await?;
                }
                // Lock order: this read side never awaits the write side, and a cleanup
                // pass never creates a thread, so neither can wait on the other.
                admission = Some(self.cleanup_policy_gate.read().await);
                Some(git::create_worktree(Path::new(&project.path), purpose, &options).await?)
            }
            None => None,
        };
        let (thread_id_chosen, cwd) = match task_folder {
            Some((id, folder)) => (Some(id), folder),
            None => (
                None,
                worktree
                    .as_ref()
                    .map_or_else(|| project.path.clone(), |worktree| worktree.path.clone()),
            ),
        };
        let project_id = project.id.clone();
        let remembered = self.store.remembered_selection(&request.engine)?;
        let chief_default = if project.scratch {
            None
        } else {
            self.chief_default_selection(&project_id, &request.engine)
        };
        let default =
            chief_default.or(self.project_default_selection(&request.engine, &project_id)?);
        let model = request
            .model
            .clone()
            .or(default.as_ref().and_then(|default| default.model.clone()))
            .or(remembered.model.clone());
        // Effort and options belong to a model, so they carry only with that model:
        // the project's default effort and options with its default model, else what
        // was last chosen with the same model.
        let defaulted = default.filter(|default| default.model == model);
        let carried = (model == remembered.model).then_some(remembered);
        let effort = request
            .effort
            .clone()
            .or(defaulted
                .as_ref()
                .and_then(|default| default.effort.clone()))
            .or(carried.as_ref().and_then(|last| last.effort.clone()));
        let options = if !request.options.is_empty() {
            request.options.clone()
        } else if let Some(default) = defaulted.filter(|default| !default.options.is_empty()) {
            default.options
        } else {
            carried.map(|last| last.options).unwrap_or_default()
        };
        let setup_script = if worktree.is_some() {
            self.project_file_at(&project_id, Path::new(&cwd))?
                .scripts
                .into_iter()
                .find(|script| script.run_on_worktree_create)
        } else {
            None
        };
        let setup = setup_script.as_ref().map(|script| NewSetup {
            name: script.name.clone(),
            wait_for_exit: !script.asynchronous,
            script: Some(script.clone()),
        });
        let thread_id = thread_id_chosen.unwrap_or_else(new_id);
        let registration = setup.as_ref().map(|_| self.setups.registration(&thread_id));
        let mode = self.preference("default_permission_mode", Some(&project_id))?;
        let mode: PermissionMode = serde_json::from_value(mode)?;
        let thread = self.store.create_registered_thread_with_mode(
            &thread_id,
            NewThread {
                project_id: project.id,
                title: request
                    .title
                    .unwrap_or_else(|| crate::agents::titles::NEW_THREAD_TITLE.to_owned()),
                engine: request.engine,
                model,
                cwd,
                worktree,
                skill_profile: request.skill_profile,
                parent_thread_id: None,
                relation: None,
                scratch: project.scratch,
            },
            setup.as_ref(),
            mode,
        )?;
        // The worktree now belongs to a stored thread, which a pass can see and keep.
        drop(admission);
        let patch = UpdateThread {
            effort,
            options: Some(options).filter(|options| !options.is_empty()),
            ..UpdateThread::default()
        };
        let thread = if patch == UpdateThread::default() {
            thread
        } else {
            self.store.update_thread(&thread.id, &patch, "system")?
        };
        if let Some((script, registration)) = setup_script.zip(registration) {
            match self.start_setup_script(&thread, &script) {
                Ok(()) => registration.complete(),
                Err(error) => tracing::warn!(%error, "could not start project setup"),
            }
        }
        Ok(thread)
    }

    /// The settings for a new worktree use the shared preference resolver.
    fn worktree_options(
        &self,
        project_id: &str,
        request: &orbyn_contracts::CreateThread,
    ) -> Result<git::WorktreeOptions> {
        self.worktree_options_for(
            project_id,
            request.base_branch.as_deref(),
            real_title(request.branch_name_seed.as_deref())
                .or_else(|| real_title(request.title.as_deref())),
        )
    }

    /// [`Self::worktree_options`] from the commit to start at and the title naming may read,
    /// shared by a thread's worktree and a crew writer's (issue #436): one resolver, no second
    /// copy of the preference reads.
    pub(crate) fn worktree_options_for(
        &self,
        project_id: &str,
        base: Option<&str>,
        seed: Option<String>,
    ) -> Result<git::WorktreeOptions> {
        let text = |key: &str| -> Result<String> {
            Ok(self
                .preference(key, Some(project_id))?
                .as_str()
                .unwrap_or_default()
                .to_owned())
        };
        Ok(git::WorktreeOptions {
            naming: Naming {
                mode: NamingMode::parse(&text("branch_naming_mode")?),
                prefix: text("branch_name_prefix")?,
                custom: None,
            },
            base: base.map(str::to_owned),
            from_origin: self.preference("new_worktrees_start_from_origin", Some(project_id))?
                == serde_json::json!(true),
            submodules: text("worktree_submodules")?,
            seed,
        })
    }

    /// The name an engine writes for custom branch naming, from the request's
    /// `branch_name_seed` (or its title, then the worktree's purpose) and the project's
    /// `branch_name_instructions`. `None` keeps the purpose as the complete name: no
    /// instruction is set, the engine has no one-shot path, its one-shot path refuses
    /// or fails, its reply is not one valid ref, or the wait runs out. A model that
    /// cannot answer never fails the thread. The name is still checked against the
    /// project's branches when it is used.
    async fn custom_branch_name(
        &self,
        project_id: &str,
        purpose: &str,
        request: &orbyn_contracts::CreateThread,
        driver: &dyn EngineDriver,
    ) -> Result<Option<String>> {
        let engine = request.engine.as_str();
        let instructions = self
            .preference("branch_name_instructions", Some(project_id))?
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        if instructions.is_empty() {
            return Ok(None);
        }
        if !driver.supports_one_shot() {
            return Ok(None);
        }
        let message = real_title(request.branch_name_seed.as_deref())
            .or_else(|| real_title(request.title.as_deref()))
            .unwrap_or_else(|| purpose.to_owned());
        let model = crate::agents::text_models::text_model_for(
            &self.store,
            &self.engines,
            engine,
            Some(project_id),
            request.model.as_deref(),
        )
        .await
        .ok()
        .flatten()
        .map(|choice| choice.model);
        // The attempt is audited before it is tried, as the title call's is, so an engine
        // that refuses the one-shot still leaves the row that says usage was asked for.
        self.store.append_audit(&AuditRecord {
            actor: "system:branch_name".into(),
            action: "engine.one_shot".into(),
            target: engine.to_owned(),
            decision: None,
            source: "system".into(),
            thread_id: None,
            run_id: None,
            detail: serde_json::json!({
                "purpose": "branch_name",
                "model": model,
                "project_id": project_id,
            }),
        })?;
        let prompt =
            crate::source_control::branch_names::generation_prompt(&instructions, &message);
        let reply = match tokio::time::timeout(
            BRANCH_NAME_TIMEOUT,
            driver.one_shot(&prompt, model.as_deref()),
        )
        .await
        {
            Ok(Ok(reply)) => reply,
            Ok(Err(error)) => {
                tracing::warn!(%error, "the engine could not write a branch name");
                return Ok(None);
            }
            Err(_) => {
                tracing::warn!("the engine did not answer the branch-name prompt in time");
                return Ok(None);
            }
        };
        match crate::source_control::branch_names::generated_name(&reply) {
            Some(name) => Ok(Some(name)),
            None => {
                tracing::warn!("the engine's branch name was not one valid ref");
                Ok(None)
            }
        }
    }

    pub async fn thread_diff(&self, thread_id: &str) -> Result<Vec<orbyn_contracts::FileDiff>> {
        let thread = self.scoped_thread(thread_id)?;
        let project = self.store.project(&thread.project_id)?;
        if !project.is_git {
            let Some(root) =
                crate::source_control::jj::root(Path::new(&thread.cwd), Path::new(&project.path))
            else {
                return Ok(Vec::new());
            };
            if !project.trusted {
                return Err(CoreError::FolderUntrusted);
            }
            return crate::source_control::jj::diff(&root).await;
        }
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let base = thread
            .worktree
            .as_ref()
            .map(|worktree| worktree.base.as_str());
        git::diff(Path::new(&thread.cwd), base).await
    }

    pub async fn staged_diff(&self, thread_id: &str) -> Result<Vec<orbyn_contracts::FileDiff>> {
        let thread = self.scoped_thread(thread_id)?;
        let project = self.store.project(&thread.project_id)?;
        if !project.is_git {
            return Ok(Vec::new());
        }
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        git::staged_diff(Path::new(&thread.cwd)).await
    }

    pub async fn unstage_hunk(
        &self,
        thread_id: &str,
        path: &str,
        patch: &str,
        actor: &str,
    ) -> Result<()> {
        let thread = self.scm_idle(thread_id)?;
        let project = self.store.project(&thread.project_id)?;
        if !project.is_git {
            return Err(CoreError::Invalid(
                "Unstaging is only available in Git repositories.".into(),
            ));
        }
        git::validate_unstage_hunk(path, patch)?;
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "git.unstage_hunk".into(),
            target: path.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: Some(thread.id.clone()),
            run_id: None,
            detail: serde_json::Value::Null,
        })?;
        git::unstage_hunk(Path::new(&thread.cwd), path, patch).await
    }

    /// The Jujutsu working-copy change of a thread's checkout, or `None` when it
    /// is not a jj checkout of its own. Reading lets jj snapshot, so it needs trust.
    pub async fn thread_jj_status(
        &self,
        thread_id: &str,
    ) -> Result<Option<orbyn_contracts::JjStatus>> {
        let thread = self.scoped_thread(thread_id)?;
        let project = self.store.project(&thread.project_id)?;
        if project.is_git {
            return Ok(None);
        }
        let Some(root) =
            crate::source_control::jj::root(Path::new(&thread.cwd), Path::new(&project.path))
        else {
            return Ok(None);
        };
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        crate::source_control::jj::status(&root).await.map(Some)
    }

    /// Publishes this machine's usage snapshot and refreshes peer snapshots when usage sync is active.
    pub async fn sync_usage_now(&self) -> Result<usize> {
        let settings = self.store.settings()?;
        if !self.account.is_usage_sync_active() {
            return Ok(0);
        }
        let snapshot = self
            .usage
            .local_snapshot(Some(&self.store), &settings)
            .await?;
        self.account.sync_usage_snapshot(&snapshot).await
    }

    /// Installs a missing engine using its official non-interactive installer.
    pub async fn install_engine(
        &self,
        id: &str,
        actor: &str,
    ) -> Result<orbyn_contracts::EngineStatus> {
        self.engines.install_engine(id, actor).await
    }

    /// Stops every engine, terminal and browser this process owns.
    pub async fn shutdown(&self) {
        self.runs.shutdown().await;
        self.setups.shutdown();
        self.terminals.close_all();
        self.previews.close_all();
        self.computer.shutdown().await;
        crate::operations::telemetry_export::finish().await;
    }
}

/// Releases ownership even while a child between fork and exec holds a duplicate.
struct OwnerLock(File);

impl Drop for OwnerLock {
    fn drop(&mut self) {
        if let Err(error) = self.0.unlock() {
            tracing::warn!(%error, "could not release the data-directory owner lock");
        }
    }
}

/// Keeps the data folder owner-only: the account files and `service.json` sit
/// directly in it. Windows keeps the per-user app-data ACL.
#[cfg(unix)]
fn restrict_data_dir(data_dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = std::fs::metadata(data_dir) else {
        return;
    };
    if meta.permissions().mode() & 0o777 != 0o700 {
        let _ = std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700));
    }
}

#[cfg(not(unix))]
fn restrict_data_dir(_: &Path) {}

/// One live owner per data directory: a second process must not fence the first.
fn take_owner_lock(data_dir: &Path) -> Result<OwnerLock> {
    let path = data_dir.join("orbynd.lock");
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)?;
    let give_up = std::time::Instant::now() + OWNER_LOCK_WAIT;
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                let owner = std::fs::read_to_string(&path).ok();
                if owner_is_alive(owner.as_deref()) || std::time::Instant::now() >= give_up {
                    return Err(CoreError::DataDirLocked);
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    // Own the unlock before either fallible PID write, including startup failures.
    let mut owner = OwnerLock(file);
    owner.0.set_len(0)?;
    owner
        .0
        .write_all(std::process::id().to_string().as_bytes())?;
    Ok(owner)
}

/// How long a lock whose owner has died may stay held. A child caught between fork and
/// exec when its parent died shares the lock until the exec finishes, and on macOS a
/// first exec can be scanned for seconds.
const OWNER_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

/// True when the lock file names a live process, or says nothing usable.
#[cfg(unix)]
fn owner_is_alive(owner: Option<&str>) -> bool {
    let Some(pid) = owner.and_then(|text| text.trim().parse::<i32>().ok()) else {
        return true;
    };
    // SAFETY: signal 0 delivers nothing; it only asks whether the process exists.
    let result = unsafe { libc::kill(pid, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// Windows drops the lock with the process, and a child does not inherit it.
#[cfg(not(unix))]
fn owner_is_alive(_owner: Option<&str>) -> bool {
    true
}

/// Run directories can hold an MCP token, which died with its process anyway.
fn clean_stale_run_dirs(runs_dir: &Path) {
    if let Err(error) = std::fs::remove_dir_all(runs_dir)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "could not clear old run directories");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn the_data_directory_is_created_private_and_tightened_when_it_exists() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testing::TempDir::new();
        let fresh = dir.path().join("fresh");
        let mut config = CoreConfig::new(fresh.clone(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        assert_eq!(
            std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777,
            0o700
        );
        drop(core);

        let existing = dir.path().join("existing");
        std::fs::create_dir(&existing).unwrap();
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut config = CoreConfig::new(existing.clone(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        assert_eq!(
            std::fs::metadata(&existing).unwrap().permissions().mode() & 0o777,
            0o700
        );
        drop(core);
    }

    #[test]
    fn the_data_directory_has_one_owner_until_its_guard_is_dropped() {
        let dir = crate::testing::TempDir::new();
        let owner = take_owner_lock(dir.path()).unwrap();
        assert!(matches!(
            take_owner_lock(dir.path()),
            Err(CoreError::DataDirLocked)
        ));
        drop(owner);
        assert!(take_owner_lock(dir.path()).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn releasing_the_owner_unlocks_a_file_description_inherited_by_a_child() {
        let dir = crate::testing::TempDir::new();
        let owner = take_owner_lock(dir.path()).unwrap();
        // dup shares the open file description, just as fork does before exec.
        let inherited = owner.0.try_clone().unwrap();
        assert!(matches!(
            take_owner_lock(dir.path()),
            Err(CoreError::DataDirLocked)
        ));
        drop(owner);
        let next = take_owner_lock(dir.path()).unwrap();
        // Closing the old child's copy must not unlock the new owner's file.
        drop(inherited);
        assert!(matches!(
            take_owner_lock(dir.path()),
            Err(CoreError::DataDirLocked)
        ));
        drop(next);
        assert!(take_owner_lock(dir.path()).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_left_by_a_dead_owner_clears_and_a_live_owner_refuses_at_once() {
        let dir = crate::testing::TempDir::new();
        let path = dir.path().join("orbynd.lock");
        let holder = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .unwrap();
        holder.lock().unwrap();

        std::fs::write(&path, std::process::id().to_string()).unwrap();
        let started = std::time::Instant::now();
        assert!(matches!(
            take_owner_lock(dir.path()),
            Err(CoreError::DataDirLocked)
        ));
        assert!(started.elapsed() < std::time::Duration::from_secs(1));

        let mut gone = std::process::Command::new("true").spawn().unwrap();
        let dead = gone.id();
        gone.wait().unwrap();
        std::fs::write(&path, dead.to_string()).unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(holder);
        });
        let file = take_owner_lock(dir.path()).unwrap();
        release.join().unwrap();
        drop(file);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            std::process::id().to_string()
        );
    }
}

#[cfg(test)]
mod preference_consumer_tests {
    use super::*;
    use crate::{CoreConfig, store::NewProject, testing::TempDir};
    use serde_json::json;

    #[tokio::test]
    async fn retired_location_preferences_cannot_redirect_new_worktrees() {
        let dir = TempDir::new();
        let root = dir.path().join("project");
        std::fs::create_dir(&root).unwrap();
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec![
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.test",
                "commit",
                "--allow-empty",
                "-qm",
                "Initial",
            ],
        ] {
            git::git(&root, &args).await.unwrap();
        }
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: root.to_str().unwrap(),
                name: "Project",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let old_value = json!(dir.path().join("elsewhere").to_str().unwrap()).to_string();
        core.store
            .change_settings(|_| {
                Ok((
                    (),
                    vec![
                        crate::store::scoped_settings::SettingWrite::Global {
                            key: "pref:worktree_location".into(),
                            value: Some(old_value.clone()),
                        },
                        crate::store::scoped_settings::SettingWrite::Project {
                            project_id: project.id.clone(),
                            key: "worktree_location".into(),
                            value: Some(old_value.clone()),
                        },
                    ],
                ))
            })
            .unwrap();
        assert!(
            core.preferences(Some(&project.id))
                .unwrap()
                .iter()
                .all(|row| row.key != "worktree_location")
        );
        assert!(
            core.set_preferences(
                None,
                &[("worktree_location".into(), json!("elsewhere"))].into()
            )
            .is_err()
        );
        let request =
            serde_json::from_value(json!({"project_id":project.id,"engine":"codex"})).unwrap();
        let options = core.worktree_options(&project.id, &request).unwrap();
        let worktree = git::create_worktree(&root, "fixed-location", &options)
            .await
            .unwrap();
        assert_eq!(
            Path::new(&worktree.path),
            dir.path().join("project-wt/fixed-location")
        );
        assert!(!dir.path().join("elsewhere").exists());
        assert_eq!(
            core.store.setting("pref:worktree_location").unwrap(),
            Some(old_value.clone())
        );
        assert!(
            core.store
                .project_preferences(&project.id)
                .unwrap()
                .contains(&("worktree_location".into(), old_value))
        );
        core.shutdown().await;
    }

    #[tokio::test]
    async fn worktree_creation_uses_the_same_submodule_precedence_as_preference_views() {
        let dir = TempDir::new();
        let root = dir.path().join("project");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("orbyn.json"), r#"{"worktreeSubmodules":"skip"}"#).unwrap();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: root.to_str().unwrap(),
                name: "Project",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let request: orbyn_contracts::CreateThread =
            serde_json::from_value(json!({ "project_id":project.id,"engine":"codex" })).unwrap();
        let current = || {
            core.worktree_options(&project.id, &request)
                .unwrap()
                .submodules
        };
        assert_eq!(current(), "none");
        core.set_preferences(
            None,
            &[("worktree_submodules".into(), json!("recursive"))].into(),
        )
        .unwrap();
        assert_eq!(current(), "recursive");
        core.set_preferences(
            Some(&project.id),
            &[("worktree_submodules".into(), json!("top_level"))].into(),
        )
        .unwrap();
        assert_eq!(current(), "top-level");
        core.set_preferences(
            Some(&project.id),
            &[("worktree_submodules".into(), serde_json::Value::Null)].into(),
        )
        .unwrap();
        assert_eq!(current(), "recursive");
        core.set_preferences(
            None,
            &[("worktree_submodules".into(), serde_json::Value::Null)].into(),
        )
        .unwrap();
        assert_eq!(current(), "none");
        core.shutdown().await;
    }

    /// A real `Core` with one trusted Git project, for worktree naming through `create_thread`.
    async fn naming_core(dir: &TempDir) -> (Core, String) {
        let library = crate::testing::library(&dir.path().join("library"));
        let root = dir.path().join("project");
        std::fs::create_dir(&root).unwrap();
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec![
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.test",
                "commit",
                "--allow-empty",
                "-qm",
                "Initial",
            ],
        ] {
            git::git(&root, &args).await.unwrap();
        }
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(library.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: root.to_str().unwrap(),
                name: "Project",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "t").unwrap();
        (core, project.id)
    }

    fn set_naming(core: &Core, mode: &str) {
        core.set_preferences(None, &[("branch_naming_mode".into(), json!(mode))].into())
            .unwrap();
    }

    async fn make_worktree_thread(
        core: &Core,
        project_id: &str,
        purpose: &str,
        title: Option<&str>,
    ) -> orbyn_contracts::Thread {
        let request: orbyn_contracts::CreateThread = serde_json::from_value(json!({
            "project_id": project_id,
            "engine": "codex",
            "title": title,
            "worktree": purpose,
        }))
        .unwrap();
        core.create_thread(request).await.unwrap()
    }

    #[tokio::test]
    async fn static_naming_keeps_the_prefix_and_the_purpose() {
        let dir = TempDir::new();
        let (core, project) = naming_core(&dir).await;
        core.set_preferences(
            None,
            &[("branch_name_prefix".into(), json!("team/feat"))].into(),
        )
        .unwrap();
        let thread = make_worktree_thread(&core, &project, "fix-login", Some("Add login")).await;
        assert_eq!(thread.worktree.unwrap().branch, "team/feat/fix-login");
        core.shutdown().await;
    }

    #[tokio::test]
    async fn semantic_naming_slugs_the_title_and_numbers_collisions() {
        let dir = TempDir::new();
        let (core, project) = naming_core(&dir).await;
        set_naming(&core, "semantic");

        let thread =
            make_worktree_thread(&core, &project, "signup-one", Some("Add sign-up screen")).await;
        assert_eq!(thread.worktree.unwrap().branch, "feat/add-sign-up-screen");
        // The same title twice makes two branches rather than reusing one.
        let thread =
            make_worktree_thread(&core, &project, "signup-two", Some("Add sign-up screen")).await;
        assert_eq!(thread.worktree.unwrap().branch, "feat/add-sign-up-screen-2");

        // A default title names nothing, so the purpose is the seed.
        let thread = make_worktree_thread(&core, &project, "wire-login", Some("New thread")).await;
        assert_eq!(thread.worktree.unwrap().branch, "feat/wire-login");
        // A real title no slug can keep falls back to the purpose too.
        let thread = make_worktree_thread(&core, &project, "fix-parser", Some("!!! ???")).await;
        assert_eq!(thread.worktree.unwrap().branch, "feat/fix-parser");
        core.shutdown().await;
    }

    #[tokio::test]
    async fn semantic_naming_uses_the_branch_name_seed_and_the_title_stays_default() {
        let dir = TempDir::new();
        let (core, project) = naming_core(&dir).await;
        set_naming(&core, "semantic");
        let request: orbyn_contracts::CreateThread = serde_json::from_value(json!({
            "project_id": project,
            "engine": "codex",
            "branch_name_seed": "Add sign-up screen",
            "worktree": "wire-login",
        }))
        .unwrap();
        let thread = core.create_thread(request).await.unwrap();
        assert_eq!(thread.title, "New thread");
        assert_eq!(thread.worktree.unwrap().branch, "feat/add-sign-up-screen");
        core.shutdown().await;
    }

    #[tokio::test]
    async fn custom_naming_uses_the_purpose_as_the_complete_branch_name() {
        let dir = TempDir::new();
        let (core, project) = naming_core(&dir).await;
        set_naming(&core, "custom");

        // The title is not involved, and the name carries no prefix.
        let thread =
            make_worktree_thread(&core, &project, "fix-signup", Some("Add sign-up screen")).await;
        assert_eq!(thread.worktree.unwrap().branch, "fix-signup");

        // A purpose at the worktree-name limit is still the whole branch name.
        let longest = "b".repeat(64);
        let thread = make_worktree_thread(&core, &project, longest.as_str(), None).await;
        assert_eq!(thread.worktree.unwrap().branch, longest);
        core.shutdown().await;
    }

    #[tokio::test]
    async fn an_unusable_branch_prefix_is_refused_rather_than_replaced() {
        let dir = TempDir::new();
        let (core, project) = naming_core(&dir).await;
        core.set_preferences(
            None,
            &[("branch_name_prefix".into(), json!("feat..x"))].into(),
        )
        .unwrap();
        let request: orbyn_contracts::CreateThread = serde_json::from_value(json!({
            "project_id": project,
            "engine": "codex",
            "worktree": "fix-login",
        }))
        .unwrap();
        let error = core.create_thread(request).await.unwrap_err();
        assert_eq!(error.code(), "invalid_input");
        assert!(error.to_string().contains("branch name"), "{error}");
        core.shutdown().await;
    }

    #[tokio::test]
    async fn a_worktree_thread_waits_for_a_cleanup_pass_and_the_next_pass_keeps_it() {
        let dir = TempDir::new();
        let (core, project) = naming_core(&dir).await;
        let request: orbyn_contracts::CreateThread = serde_json::from_value(json!({
            "project_id": project,
            "engine": "codex",
            "worktree": "admitted",
        }))
        .unwrap();

        let held = core.cleanup_policy_gate.write().await;
        let waited = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            core.create_thread(request.clone()),
        )
        .await;
        assert!(
            waited.is_err(),
            "thread creation must wait while a cleanup pass holds the gate"
        );
        drop(held);

        let thread = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            core.create_thread(request),
        )
        .await
        .expect("creation finishes once the pass releases the gate")
        .unwrap();
        let worktree = thread.worktree.expect("the thread made a worktree");
        assert!(Path::new(&worktree.path).exists());

        core.set_preferences(
            None,
            &[(
                "storage_cleanup".into(),
                json!({"worktree_settled_after_days": 0}),
            )]
            .into(),
        )
        .unwrap();
        let report = core.storage_cleanup(false, None).await.unwrap();
        assert!(
            Path::new(&worktree.path).exists(),
            "a pass keeps an unsettled thread's worktree"
        );
        assert!(
            !report
                .entries
                .iter()
                .any(|entry| entry.path == worktree.path),
            "the pass sees the new thread, not an orphan"
        );
        core.shutdown().await;
    }
}
