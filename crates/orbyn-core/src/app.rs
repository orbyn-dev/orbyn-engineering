//! Assembles the core from its parts and owns process-wide startup rules.

mod config;
mod facade;
mod owner_lock;
mod threads;

#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::agents::engines::EngineManager;
use crate::agents::usage::UsageCenter;
use crate::browser::preview::PreviewManager;
use crate::conversation::questions::QuestionDesk;
use crate::conversation::runs::{RunManager, RunServices};
use crate::error::{CoreError, Result};
use crate::governance::approvals::ApprovalGate;
use crate::governance::computer::{ComputerBackend, ComputerConfig, ComputerGateway, LocalBackend};
use crate::host::{ide::IdeState, shell::ShellBridge, terminal::TerminalManager};
use crate::operations::updates::UpdateCenter;
use crate::project::{project_setup::SetupManager, projects::ClonePool, workspace::Workspace};
use crate::store::{Recovery, Store};
use crate::tools::mcp::McpService;
use crate::tools::skills::SkillService;
use crate::util::new_id;

pub use config::{CoreConfig, DEFAULT_APPROVAL_TIMEOUT, default_data_dir};

use owner_lock::{OwnerLock, clean_stale_run_dirs, restrict_data_dir, take_owner_lock};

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
    /// Code shells never share a namespace or command history with a thread.
    pub(crate) code_terminals: Arc<TerminalManager>,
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
    /// Pushes published global `default_theme` changes to streaming environment subscribers.
    pub(crate) environment_theme_tx:
        tokio::sync::watch::Sender<Option<orbyn_contracts::EnvironmentTheme>>,
    _lock: OwnerLock,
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
        let terminals = Arc::new(TerminalManager::with_blocks(
            crate::operations::host_facade::terminal_block_store(store.clone()),
        ));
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
        let environment_theme_tx = tokio::sync::watch::channel(
            crate::settings::environment::read_environment_theme(&store)
                .ok()
                .flatten(),
        )
        .0;
        account.set_environment_theme_tx(environment_theme_tx.clone());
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
            code_terminals: Arc::default(),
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
            environment_theme_tx,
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
}
