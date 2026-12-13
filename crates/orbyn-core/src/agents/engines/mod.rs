//! Engine registry, status and updates. Updates run only through the installer
//! that provably owns the binary, and never while a run is active.

pub mod catalog_cache;
mod escapes;
pub mod host_status;
pub mod install;
pub mod instances;
pub mod known;
pub mod maintenance;
pub mod manifest;
pub mod notice;
pub mod outcomes;
pub(crate) mod pi_args;
pub mod probe;
#[cfg(any(test, feature = "test-support"))]
pub mod stand_in;
pub mod start_issue;
pub mod vendor_pages;
pub mod warm;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use orbyn_contracts::{
    AuthState, CustomEngine, EngineCompatibility, EngineFeedbackReceipt, EngineFeedbackRequest,
    EngineInstalls, EngineModels, EngineStartIssueKind, EngineStatus, EngineTier,
    EngineUpdateProgress, InstallKind, InstallOutcome, InstallerKind, ModelSelection,
    ProviderInstance,
};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;

use self::escapes::strip_escapes;
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::agui::AguiDriver;
use crate::agents::driver::claude::ClaudeDriver;
use crate::agents::driver::codex::CodexDriver;
use crate::agents::driver::terminal::TerminalDriver;
use crate::agents::driver::{EngineDriver, ModelCatalog, UpdatePlan};
use crate::error::{CoreError, Result};
use crate::host::process::{ManagedChild, engine_command, resolve};
use crate::host::terminal::TerminalManager;
use crate::store::{AuditRecord, Store};
use crate::util::tail;
use catalog_cache::{CatalogCache, Entry};
use known::{KNOWN_ENGINES, known_engine};
use manifest::TestedManifest;
use outcomes::{Attempt, Ran};

const LATEST_TIMEOUT: Duration = Duration::from_secs(4);
pub const UPDATE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const MODELS_TTL: Duration = Duration::from_secs(5 * 60);
/// How often an engine's catalog key is compared. Reading it starts processes.
const MODELS_KEY_CHECK: Duration = Duration::from_secs(60);
/// A model list is served without a refresh for this long; after it, the next call
/// answers from the kept list and has the engine's catalog key checked in the background.
const MODELS_FRESH: Duration = Duration::from_secs(30);
/// Past this, a kept list is no longer shown without a read.
const MODELS_MAX_AGE: Duration = Duration::from_secs(30 * 60);
/// A stand-in list is kept only long enough not to start a process per read.
const MODELS_RETRY: Duration = Duration::from_secs(30);
const MODELS_TIMEOUT: Duration = Duration::from_secs(20);
/// The longest installer line sent as progress, in characters.
const PROGRESS_LINE: usize = 500;

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub claude_program: String,
    pub codex_program: String,
    pub codex_sandbox: String,
    /// A person turned on Claude's modern task tools for the service
    /// (`ORBYN_CLAUDE_TASK_TOOLS=1`). Off by default.
    pub claude_task_tools: bool,
    pub lookup_latest: bool,
    pub update_timeout: Duration,
    /// Automatic known-provider discovery; explicit registrations remain available.
    pub known_engine_ids: Option<Vec<String>>,
    /// Where the last good model lists are kept. `None` keeps them in memory only.
    pub cache_dir: Option<PathBuf>,
    /// How long the service waits for a person to answer an approval. Claude's permission prompt is a long
    /// poll to the service, so its own MCP timeout has to outlast this.
    pub approval_timeout: Duration,
    /// The engine host the desktop shell found, when the service was told to use one.
    pub engine_host: Option<crate::agents::driver::host::HostConfig>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            claude_program: "claude".into(),
            codex_program: "codex".into(),
            codex_sandbox: "workspace-write".into(),
            claude_task_tools: false,
            lookup_latest: true,
            update_timeout: UPDATE_TIMEOUT,
            known_engine_ids: None,
            cache_dir: None,
            approval_timeout: crate::app::DEFAULT_APPROVAL_TIMEOUT,
            engine_host: None,
        }
    }
}

pub struct EngineManager {
    store: Arc<Store>,
    terminals: Arc<TerminalManager>,
    http: reqwest::Client,
    config: EngineConfig,
    manifest: TestedManifest,
    drivers: Mutex<Vec<Arc<dyn EngineDriver>>>,
    /// The engine host's pools, when the service uses the host.
    host: Option<Arc<crate::agents::driver::host::HostHub>>,
    /// Engines being updated. This lock also serializes the admission check
    /// against the update check, so neither can slip past the other.
    updating: Mutex<HashSet<String>>,
    /// Short native-session operations and run startup. Configuration and updates
    /// cannot replace the command until the operation has settled.
    native_operations: Arc<Mutex<HashSet<String>>>,
    installer_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    statuses: tokio::sync::Mutex<Option<Vec<EngineStatus>>>,
    models: tokio::sync::Mutex<HashMap<String, CachedModels>>,
    /// What `models` answers from while a fresher list is read in the background, so a
    /// screen or a turn never waits on an engine's process.
    model_reads: crate::util::swr::Swr<EngineModels>,
    /// Counts what changes an engine's status: an update starting or ending, a changed
    /// engine set. What shows engine status (the update status) follows it.
    changes: tokio::sync::watch::Sender<u64>,
    /// The last good list of each engine, for checks that cannot wait for an engine.
    known_models: Mutex<HashMap<String, EngineModels>>,
    /// The same lists on disk, so a restart keeps what the engine last said.
    catalog: CatalogCache,
    /// Processes started ahead of each thread's next turn, by thread.
    warm: Mutex<HashMap<String, warm::WarmEntry>>,
    /// Warm processes being started. An update cannot begin while any is.
    warming: Arc<Mutex<usize>>,
    /// Each step of an update while it runs. Nothing is kept for a late listener.
    progress: tokio::sync::broadcast::Sender<EngineUpdateProgress>,
}

/// A warm process being started; updates wait until it is dropped.
pub struct WarmStart(Arc<Mutex<usize>>);

impl Drop for WarmStart {
    fn drop(&mut self) {
        let mut count = lock(&self.0);
        *count = count.saturating_sub(1);
    }
}

struct CachedModels {
    checked: Instant,
    key: Option<String>,
    models: EngineModels,
}

impl EngineManager {
    pub fn new(
        store: Arc<Store>,
        terminals: Arc<TerminalManager>,
        http: reqwest::Client,
        config: EngineConfig,
    ) -> Self {
        let host = config
            .engine_host
            .as_ref()
            .map(|host| Arc::new(crate::agents::driver::host::HostHub::new(host)));
        let claude: Arc<dyn EngineDriver> = Arc::new(
            ClaudeDriver::new(config.claude_program.clone(), config.approval_timeout)
                .with_task_tools(config.claude_task_tools),
        );
        let claude = match &host {
            Some(hub) => {
                let settings = store.clone();
                // Decided per run, with no restart; a read that fails fails the run rather than picking a path.
                let path: crate::agents::driver::host::PathSetting = Arc::new(move || {
                    crate::agents::driver::host::EnginePath::from_preference(
                        &crate::settings::preferences::stored_preference(
                            &settings,
                            crate::settings::preferences::CLAUDE_ENGINE_PATH,
                            None,
                        )?,
                    )
                });
                hub.wrap_with("claude", claude, config.claude_program.clone(), path)
            }
            None => claude,
        };
        let mut drivers: Vec<Arc<dyn EngineDriver>> = vec![
            claude,
            Arc::new(CodexDriver::new(
                config.codex_program.clone(),
                config.codex_sandbox.clone(),
            )),
        ];
        // Cursor runs through the host by default; when its flag is off or it is filtered out,
        // the known ACP engine handles discovery if installed.
        let cursor_allowed = config
            .known_engine_ids
            .as_ref()
            .is_none_or(|ids| ids.iter().any(|id| id == "cursor"));
        if cursor_allowed
            && let Some(hub) = host.as_ref().filter(|hub| hub.runs_on_host("cursor"))
            && let Some(known) = known_engine("cursor")
        {
            let rust: Arc<dyn EngineDriver> = Arc::new(AcpDriver::known(known.as_custom(), known));
            drivers.push(
                hub.wrap(
                    "cursor",
                    rust,
                    known
                        .programs
                        .first()
                        .copied()
                        .unwrap_or("cursor-agent")
                        .to_owned(),
                ),
            );
        }
        Self {
            catalog: CatalogCache::new(config.cache_dir.clone()),
            store,
            terminals,
            http,
            config,
            manifest: TestedManifest::embedded(),
            drivers: Mutex::new(drivers),
            host,
            updating: Mutex::new(HashSet::new()),
            native_operations: Arc::default(),
            installer_locks: Mutex::new(HashMap::new()),
            warm: Mutex::new(HashMap::new()),
            warming: Arc::new(Mutex::new(0)),
            progress: tokio::sync::broadcast::channel(256).0,
            statuses: tokio::sync::Mutex::new(None),
            models: tokio::sync::Mutex::new(HashMap::new()),
            model_reads: crate::util::swr::Swr::<EngineModels>::new(
                MODELS_FRESH,
                MODELS_MAX_AGE,
                64,
            )
            .keeping(|models| models.error.is_none() || models.fallback)
            .same_as(|old, new| {
                let mut new = new.clone();
                new.checked_at.clone_from(&old.checked_at);
                *old == new
            }),
            known_models: Mutex::new(HashMap::new()),
            changes: tokio::sync::watch::channel(0).0,
        }
    }

    /// Adds a driver alongside the built-ins.
    pub fn register(&self, driver: Arc<dyn EngineDriver>) {
        lock(&self.drivers).push(driver);
    }

    fn custom_driver(&self, engine: CustomEngine) -> Result<Arc<dyn EngineDriver>> {
        let id = engine.id.clone();
        self.custom_driver_for(engine, &id)
    }

    /// `engine`, launched the way the known engine `base` has to be, if it is one.
    fn custom_driver_for(&self, engine: CustomEngine, base: &str) -> Result<Arc<dyn EngineDriver>> {
        let known = known_engine(base);
        if known.is_some_and(|known| known.id == "pi") {
            pi_args::check(&engine.args)?;
        }
        let tier = engine.tier;
        let rust: Arc<dyn EngineDriver> = match tier {
            EngineTier::Acp => Arc::new(match known {
                Some(known) => AcpDriver::known(engine.clone(), known),
                None => AcpDriver::new(engine.clone()),
            }),
            EngineTier::Agui => Arc::new(AguiDriver::new(engine.clone(), self.http.clone())),
            EngineTier::Terminal => {
                Arc::new(TerminalDriver::new(engine.clone(), self.terminals.clone()))
            }
            EngineTier::Native => {
                return Err(CoreError::Invalid(
                    "Custom engines use the ACP, AG-UI or terminal tier.".into(),
                ));
            }
        };
        Ok(self.hosted(rust, &engine, known))
    }

    /// Every engine the native ACP driver serves goes through the ACP host when its flag
    /// is on. Cursor keeps its own family flag, and non-ACP tiers are untouched.
    fn hosted(
        &self,
        inner: Arc<dyn EngineDriver>,
        engine: &CustomEngine,
        known: Option<&'static crate::agents::engines::known::KnownEngine>,
    ) -> Arc<dyn EngineDriver> {
        if engine.tier != EngineTier::Acp || known.is_some_and(|known| known.id == "cursor") {
            return inner;
        }
        let Some(hub) = &self.host else {
            return inner;
        };
        if known.is_some_and(|known| known.id == "muse") {
            return hub.wrap("muse", inner, engine.target.clone());
        }
        if known.is_some_and(|known| known.id == "pi") {
            return hub.wrap_args("pi", inner, engine.target.clone(), engine.args.clone());
        }
        hub.wrap_acp(
            inner,
            crate::agents::driver::host::HostAcpAgent::for_engine(engine, known),
        )
    }

    /// A known engine this manager can launch. Muse Code and Pi have no Rust driver, so each
    /// exists only while the engine host can wrap its family (on by default; `ORBYN_ENGINE_HOST_PI=0`
    /// or `=false` opts out for Pi).
    fn known_engine_for(
        &self,
        id: &str,
    ) -> Option<&'static crate::agents::engines::known::KnownEngine> {
        known_engine(id).filter(|known| {
            !matches!(known.id, "muse" | "pi")
                || self
                    .host
                    .as_ref()
                    .is_some_and(|hub| hub.runs_on_host(known.id))
        })
    }

    pub fn driver(&self, id: &str) -> Result<Arc<dyn EngineDriver>> {
        if let Some(driver) = self.base_driver(id)? {
            return Ok(driver);
        }
        let instance = self
            .instances()?
            .into_iter()
            .find(|instance| instance.id == id)
            .ok_or_else(|| CoreError::NotFound(format!("engine {id}")))?;
        self.instance_driver(&instance)
    }

    pub(crate) fn engine_tier_and_family(
        &self,
        id: &str,
    ) -> Option<(orbyn_contracts::EngineTier, String)> {
        let driver = self.driver(id).ok()?;
        let tier = driver.descriptor().tier;
        let family = self
            .instances()
            .ok()
            .and_then(|list| list.into_iter().find(|i| i.id == id).map(|i| i.driver))
            .unwrap_or_else(|| driver.family());
        Some((tier, family))
    }

    /// A built-in, custom or known engine: anything that is not an instance. Custom
    /// comes before known, so a person's own launch of an agent wins.
    fn base_driver(&self, id: &str) -> Result<Option<Arc<dyn EngineDriver>>> {
        if let Some(driver) = lock(&self.drivers)
            .iter()
            .find(|driver| driver.descriptor().id == id)
        {
            return Ok(Some(driver.clone()));
        }
        let custom = self
            .store
            .list_custom_engines()?
            .into_iter()
            .find(|engine| engine.id == id);
        match custom.or_else(|| self.known_engine_for(id).map(known::KnownEngine::as_custom)) {
            Some(engine) => self.custom_driver(engine).map(Some),
            None => Ok(None),
        }
    }

    fn instance_driver(&self, instance: &ProviderInstance) -> Result<Arc<dyn EngineDriver>> {
        let base = self.base_driver(&instance.driver)?;
        if instance.driver == instances::LOCAL_ACP_DRIVER && base.is_none() {
            let target = instance
                .program
                .clone()
                .filter(|program| {
                    !program.trim().is_empty() && !program.contains('\0') && program.len() <= 4096
                })
                .ok_or_else(|| {
                    CoreError::Invalid("A local ACP instance needs a program.".into())
                })?;
            let engine = CustomEngine {
                id: instance.id.clone(),
                name: instance.name.clone().unwrap_or_else(|| instance.id.clone()),
                tier: EngineTier::Acp,
                target,
                args: instance.args.clone(),
            };
            let rust: Arc<dyn EngineDriver> = Arc::new(AcpDriver::new(engine.clone()));
            return Ok(self.hosted(rust, &engine, None));
        }
        let base =
            base.ok_or_else(|| CoreError::NotFound(format!("engine {}", instance.driver)))?;
        if let Some(driver) = base.instance(instance) {
            return Ok(driver);
        }
        let custom = self
            .store
            .list_custom_engines()?
            .into_iter()
            .find(|engine| engine.id == instance.driver)
            .or_else(|| {
                known_engine(&instance.driver).map(|known| {
                    instance
                        .program
                        .as_deref()
                        .map_or_else(|| known.as_custom(), |program| known.as_custom_for(program))
                })
            })
            .ok_or_else(|| {
                CoreError::Invalid(format!("{} cannot have instances.", instance.driver))
            })?;
        let mut args = custom.args;
        args.extend(instance.args.iter().cloned());
        let target = instance.program.clone().unwrap_or(custom.target);
        let name = instance.name.clone().unwrap_or(custom.name);
        self.custom_driver_for(
            CustomEngine {
                id: instance.id.clone(),
                name,
                tier: custom.tier,
                target,
                args,
            },
            &instance.driver,
        )
    }

    fn instances(&self) -> Result<Vec<ProviderInstance>> {
        let value = crate::settings::preferences::stored_preference(
            &self.store,
            instances::PREFERENCE,
            None,
        )?;
        instances::parse(&value)
    }

    /// Refuses a list of instances that could not launch as written.
    pub fn check_instances(&self, list: &[ProviderInstance]) -> Result<()> {
        instances::check(list, |id| {
            self.base_driver(id)
                .ok()
                .flatten()
                .map(|driver| driver.descriptor().tier)
        })
    }

    /// The name the status list shows for an engine, or its id when none is known.
    pub(crate) fn display_name(&self, id: &str) -> String {
        self.driver(id)
            .ok()
            .map(|driver| driver.descriptor().name)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| id.to_owned())
    }

    /// Refuses a new run on an instance that was turned off.
    pub fn check_enabled(&self, id: &str) -> Result<()> {
        let off = self
            .instances()?
            .iter()
            .any(|instance| instance.id == id && !instance.enabled);
        if off {
            return Err(CoreError::Invalid(format!(
                "{} is turned off.",
                self.display_name(id)
            )));
        }
        Ok(())
    }

    fn all_drivers(&self) -> Result<Vec<Arc<dyn EngineDriver>>> {
        self.all_drivers_with(|engine| engine.is_installed())
    }

    fn all_drivers_with(
        &self,
        mut is_installed: impl FnMut(&known::KnownEngine) -> bool,
    ) -> Result<Vec<Arc<dyn EngineDriver>>> {
        let mut drivers = lock(&self.drivers).clone();
        let custom = self.store.list_custom_engines()?;
        for engine in KNOWN_ENGINES {
            if self
                .config
                .known_engine_ids
                .as_ref()
                .is_none_or(|ids| ids.iter().any(|id| id == engine.id))
                && self.known_engine_for(engine.id).is_some()
                && is_installed(engine)
                && !drivers
                    .iter()
                    .any(|existing| existing.descriptor().id == engine.id)
                && !custom.iter().any(|own| own.id == engine.id)
            {
                drivers.push(self.custom_driver(engine.as_custom())?);
            }
        }
        let custom_ids: HashSet<String> = custom.iter().map(|own| own.id.clone()).collect();
        for engine in custom {
            if let Some(registry_id) = engine.id.strip_prefix("acp-")
                && let Some(known_id) =
                    crate::agents::acp_registry::built_in_engine_for_registry_agent(registry_id)
                && (drivers
                    .iter()
                    .any(|existing| existing.descriptor().id == known_id)
                    || custom_ids.contains(known_id))
            {
                continue;
            }
            drivers.push(self.custom_driver(engine)?);
        }
        for instance in self.instances()? {
            if !instance.enabled {
                continue;
            }
            // A driver since removed leaves the instance listed nowhere, not the
            // whole engine list failed.
            if let Ok(driver) = self.instance_driver(&instance) {
                drivers.push(driver);
            }
        }
        Ok(drivers)
    }

    /// Holds off every engine update while a warm process starts, or refuses while
    /// one is running.
    pub fn begin_warm(&self) -> Option<WarmStart> {
        let updating = lock(&self.updating);
        if !updating.is_empty() {
            return None;
        }
        *lock(&self.warming) += 1;
        Some(WarmStart(self.warming.clone()))
    }

    /// True while `thread` has a process waiting for its next turn.
    pub fn has_warm(&self, thread: &str) -> bool {
        lock(&self.warm).contains_key(thread)
    }

    /// Keeps a process for `thread`'s next turn, replacing any earlier one. Refused
    /// while an engine updates, since it would hold the binary being replaced.
    pub fn park_warm(&self, thread: &str, entry: warm::WarmEntry) -> bool {
        let updating = lock(&self.updating);
        if !updating.is_empty() {
            return false;
        }
        lock(&self.warm).insert(thread.to_owned(), entry);
        true
    }

    /// The process kept for `thread`, which is no longer kept either way.
    pub fn take_warm(&self, thread: &str) -> Option<warm::WarmEntry> {
        lock(&self.warm).remove(thread)
    }

    /// Ends `thread`'s warm process if it is still the one named `id`.
    pub fn expire_warm(&self, thread: &str, id: &str) {
        let mut warm = lock(&self.warm);
        if warm.get(thread).is_some_and(|entry| entry.id == id) {
            let entry = warm.remove(thread);
            drop(warm);
            drop(entry);
        }
    }

    /// Ends every warm process, as the service stops.
    pub fn end_warm(&self) {
        let warm = std::mem::take(&mut *lock(&self.warm));
        drop(warm);
    }

    /// Instances may share a binary, so no run starts during any engine update.
    pub fn admit_with<T>(&self, engine: &str, admit: impl FnOnce() -> Result<T>) -> Result<T> {
        let updating = lock(&self.updating);
        let operations = lock(&self.native_operations);
        if !updating.is_empty() || operations.contains(engine) {
            return Err(CoreError::EngineBusy(engine.to_owned()));
        }
        admit()
    }

    /// Begins one bounded operation for an effective instance. An active model
    /// turn alone does not block management of other native session IDs.
    pub fn begin_native_operation(&self, engine: &str) -> Result<NativeOperation> {
        let updating = lock(&self.updating);
        let mut operations = lock(&self.native_operations);
        if !updating.is_empty() || !operations.insert(engine.to_owned()) {
            return Err(CoreError::EngineBusy(engine.to_owned()));
        }
        Ok(NativeOperation {
            set: self.native_operations.clone(),
            id: engine.to_owned(),
        })
    }

    /// Holds admission exclusion while provider configuration is committed, so no
    /// command is replaced under a native-session operation or an update. Keep the
    /// gate only across the synchronous commit.
    pub fn configuration_gate(&self) -> Result<ConfigurationGate<'_>> {
        let updating = lock(&self.updating);
        let operations = lock(&self.native_operations);
        if let Some(engine) = operations.iter().next().or_else(|| updating.iter().next()) {
            return Err(CoreError::EngineBusy(engine.clone()));
        }
        Ok(ConfigurationGate {
            _updating: updating,
            _operations: operations,
        })
    }

    /// Runs `change` under the configuration gate.
    pub fn change_provider_configuration<T>(
        &self,
        change: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let _gate = self.configuration_gate()?;
        change()
    }

    /// Limits-only discovery: ids of installed non-Claude engines. It filters by
    /// family before any probe (Claude and its instances are never started) and
    /// only checks the CLI path, so it never waits on an update lookup.
    pub(crate) async fn limits_engine_ids(&self) -> Result<Vec<String>> {
        let drivers: Vec<_> = self
            .all_drivers()?
            .into_iter()
            .filter(|driver| driver.family() != "claude")
            .collect();
        let probes = drivers.iter().map(|driver| driver.probe());
        let probed = futures_util::future::join_all(probes).await;
        Ok(drivers
            .iter()
            .zip(probed)
            .filter(|(_, probe)| probe.path.is_some())
            .map(|(driver, _)| driver.descriptor().id)
            .collect())
    }

    /// The `enable_provider_update_checks` setting: whether engine CLI versions and model
    /// lists are looked up on their own. Asked-for refreshes ignore it.
    pub fn provider_checks_on(&self) -> bool {
        crate::settings::preferences::stored_preference(
            &self.store,
            "enable_provider_update_checks",
            None,
        )
        .map_or(true, |value| value != false)
    }

    pub async fn statuses(&self, refresh: bool) -> Result<Vec<EngineStatus>> {
        let mut cached = self.statuses.lock().await;
        if refresh || cached.is_none() {
            // With provider checks off, only an asked-for refresh looks up the latest version.
            let lookup = refresh || self.provider_checks_on();
            let mut statuses = Vec::new();
            for driver in self.all_drivers()? {
                // The cache holds what the probe saw: the start issue is overlaid on
                // every read, so a start that failed since then still shows at once.
                statuses.push(self.probe_status(driver.as_ref(), lookup).await);
            }
            *cached = Some(statuses);
        }
        let mut statuses = cached.clone().unwrap_or_default();
        let updating = lock(&self.updating);
        for status in &mut statuses {
            status.updating = updating.contains(&status.id);
            if status.tier == EngineTier::Acp
                && !(status.id == "cursor"
                    && self
                        .host
                        .as_ref()
                        .is_some_and(|hub| hub.runs_on_host("cursor")))
            {
                status.sign_in_command = crate::agents::driver::acp::known_sign_in(&status.id);
            }
        }
        // A start issue is read fresh on every status, never kept with the probe.
        Ok(statuses.into_iter().map(Self::with_start_issue).collect())
    }

    /// The grouped provider list the Providers page shows, from the same statuses and
    /// facts the crew router reads.
    pub async fn provider_list(&self) -> Result<orbyn_contracts::ProviderList> {
        let statuses = self.statuses(false).await?;
        Self::provider_list_with_discovery(statuses, || {
            (
                crate::agents::provider_list::installed_apps(),
                crate::agents::provider_list::refused_programs(),
            )
        })
        .await
    }

    async fn provider_list_with_discovery(
        statuses: Vec<EngineStatus>,
        discover: impl FnOnce() -> (
            Vec<&'static str>,
            Vec<crate::agents::provider_list::Refused>,
        ) + Send
        + 'static,
    ) -> Result<orbyn_contracts::ProviderList> {
        tokio::task::spawn_blocking(move || {
            let (apps, refused) = discover();
            crate::agents::provider_list::list(&statuses, &apps, &refused)
        })
        .await
        .map_err(|error| CoreError::Internal(error.to_string()))
    }

    /// Drops the cached list so the next read sees a changed engine set.
    pub async fn invalidate(&self) {
        *self.statuses.lock().await = None;
        // An engine added, removed or updated: its old model list no longer holds.
        self.model_reads.invalidate_all();
        self.model_reads.announce("models");
        self.changes.send_modify(|count| *count += 1);
    }

    /// Stops `family`'s engine host when its API key or opt-in changes so the next spawn
    /// picks up the updated credential, and drops cached status and model lists.
    pub async fn recycle_host_for_credentials(&self, family: &str) {
        if let Some(hub) = &self.host {
            let _ = hub.stop(family, false).await;
        }
        self.models.lock().await.remove(family);
        lock(&self.known_models).remove(family);
        self.invalidate().await;
    }

    /// The number of changes to engine status so far.
    pub fn change_epoch(&self) -> u64 {
        *self.changes.borrow()
    }

    pub fn subscribe_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// An instance id can now launch another driver, whose old models cannot apply.
    pub async fn instances_changed(&self) {
        self.model_reads.invalidate_all();
        self.model_reads.announce("models");
        self.invalidate().await;
        // Keep the catalog lock until both caches are cleared: an in-flight read
        // must not restore the old driver's validation after this returns.
        let mut models = self.models.lock().await;
        models.clear();
        lock(&self.known_models).clear();
    }

    /// Sends a report through the engine's own feedback route.
    pub async fn feedback(
        &self,
        id: &str,
        request: &EngineFeedbackRequest,
    ) -> Result<EngineFeedbackReceipt> {
        self.driver(id)?.feedback(request).await
    }

    /// What the engine says it offers. A failure is reported with the list empty,
    /// so custom models still work, and only a good answer is kept for long.
    /// The last list answers at once and is checked again in the background after
    /// 30 seconds, announcing `models:<engine>` when it changed. `refresh` reads now.
    pub async fn models(self: &Arc<Self>, id: &str, refresh: bool) -> Result<EngineModels> {
        // A removed engine must not answer with the list it had.
        self.driver(id)?;
        let manager = self.clone();
        let engine = id.to_owned();
        self.model_reads
            .get(
                &crate::util::swr::key(&[id]),
                &format!("models:{id}"),
                refresh,
                move || async move { manager.read_models(&engine, refresh).await },
            )
            .await
    }

    pub fn set_notify(&self, notify: &crate::util::swr::Notify) {
        self.model_reads.set_notify(notify.clone());
    }

    async fn read_models(&self, id: &str, refresh: bool) -> Result<EngineModels> {
        let mut cache = self.models.lock().await;
        let driver = self.driver(id)?;
        // With provider checks off, a kept list is not read again on its own.
        if !refresh
            && let Some(cached) = cache.get(id)
            && !self.provider_checks_on()
        {
            return Ok(cached.models.clone());
        }
        if !refresh
            && let Some(cached) = cache.get(id)
            && cached.key.is_some()
            && cached.checked.elapsed() < MODELS_KEY_CHECK
        {
            return Ok(cached.models.clone());
        }
        let key = driver.catalog_key().await;
        if !refresh
            && let Some(cached) = cache.get_mut(id)
            && still_good(cached, key.as_ref())
        {
            return Ok(cached.models.clone());
        }
        let report = tokio::time::timeout(MODELS_TIMEOUT, driver.models()).await;
        let (catalog, error) = match report {
            Ok(Ok(Some(catalog))) => (catalog, None),
            Ok(Ok(None)) => (empty_catalog(), None),
            Ok(Err(error)) => (empty_catalog(), Some(error.public_message())),
            Err(_) => (
                empty_catalog(),
                Some("The engine did not list its models in time.".to_owned()),
            ),
        };
        // An answer that lost every model says less than the list already held, so it
        // cannot replace it. Nor can a stand-in or a failure.
        if !refresh_can_replace(&catalog, &error) {
            let failure = catalog.fallback.clone().or_else(|| error.clone());
            let mut known = lock(&self.known_models);
            if let Some(stored) = known.get(id) {
                let mut kept = stored.clone();
                kept.error = failure;
                return Ok(kept);
            }
            // A list from another key belongs to a binary or login that is no longer
            // there, so it cannot answer for this one. Only a failed or stand-in
            // read may fall back: a good empty answer means the engine really has
            // no models, and an old list would hide that.
            if failure.is_some()
                && let Some(entry) = self
                    .catalog
                    .load(id)
                    .filter(|entry| entry.key.as_ref() == key.as_ref())
            {
                let mut kept = entry.models;
                kept.error = failure;
                known.insert(id.to_owned(), kept.clone());
                return Ok(kept);
            }
        }
        let fallback = catalog.fallback.is_some();
        let models = EngineModels {
            engine: id.to_owned(),
            source: catalog.source.to_owned(),
            models: catalog.models,
            error: catalog.fallback.or(error),
            checked_at: crate::util::now(),
            fallback,
            options: catalog.options,
            agents: catalog.agents,
            output_styles: catalog.output_styles,
            output_style: catalog.output_style,
            remembered: None,
        };
        if models.error.is_none() {
            if !catalog.commands.is_empty() {
                self.store.add_engine_commands(id, &catalog.commands)?;
            }
            self.store.set_engine_agents(id, &models.agents)?;
            lock(&self.known_models).insert(id.to_owned(), models.clone());
            // An empty answer is not a list worth restoring, so it does not replace
            // the last non-empty one a later failure would fall back to.
            if !models.models.is_empty() {
                self.catalog.save(
                    id,
                    &Entry {
                        key: key.clone(),
                        models: models.clone(),
                    },
                );
            }
        }
        if models.error.is_none() || fallback {
            let cached = CachedModels {
                checked: Instant::now(),
                key: key.filter(|_| !fallback),
                models: models.clone(),
            };
            cache.insert(id.to_owned(), cached);
        }
        Ok(models)
    }

    /// Refuses what the last good list says the model does not offer, without
    /// waiting on an engine. With no list yet, the run's own start checks it.
    pub fn check_selection(&self, engine: &str, selection: &ModelSelection) -> Result<()> {
        match lock(&self.known_models).get(engine) {
            Some(catalog) => crate::agents::selection::check(catalog, selection),
            None => Ok(()),
        }
    }

    /// The last good list an engine gave, without waiting on it. `None` means it has
    /// not answered yet, so a check that cannot wait learns nothing and must accept.
    pub(crate) fn known_models(&self, engine: &str) -> Option<EngineModels> {
        lock(&self.known_models).get(engine).cloned()
    }

    pub async fn status(&self, id: &str) -> Result<EngineStatus> {
        let driver = self.driver(id)?;
        Ok(self
            .status_of(driver.as_ref(), self.provider_checks_on())
            .await)
    }

    /// The driver's status with the last start issue over it.
    async fn status_of(
        &self,
        driver: &dyn EngineDriver,
        lookup_latest_version: bool,
    ) -> EngineStatus {
        Self::with_start_issue(self.probe_status(driver, lookup_latest_version).await)
    }

    /// The probe's status with the last start issue, when one is recorded for it. The
    /// issue is keyed by the status id, the same id the ACP sign-in capture uses.
    fn with_start_issue(mut status: EngineStatus) -> EngineStatus {
        let Some(issue) = start_issue::start_issue(&status.id) else {
            return status;
        };
        if issue.kind == EngineStartIssueKind::SignedOut {
            status.auth = AuthState::LoggedOut;
        }
        if status.problem.as_deref().is_none_or(str::is_empty) {
            status.problem = Some(issue.message.clone());
        }
        status.start_issue = Some(issue);
        status
    }

    fn is_engine_host_binary(path: &std::path::Path) -> bool {
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem.eq_ignore_ascii_case("orbyn-engine-host"))
    }

    /// `lookup_latest_version` is whether the latest version may be asked for over the
    /// network; the installed version is always read locally.
    async fn probe_status(
        &self,
        driver: &dyn EngineDriver,
        lookup_latest_version: bool,
    ) -> EngineStatus {
        let mut descriptor = driver.descriptor();
        let instance = self
            .instances()
            .unwrap_or_default()
            .into_iter()
            .find(|instance| instance.id == descriptor.id);
        let family = instance
            .as_ref()
            .map_or_else(|| driver.family(), |one| one.driver.clone());
        let mut probe = driver.probe().await;
        if let Some(path) = probe
            .path
            .as_ref()
            .filter(|path| !Self::is_engine_host_binary(path))
            .cloned()
        {
            let program = path.to_string_lossy();
            if matches!(
                family.as_str(),
                "opencode"
                    | "kiro"
                    | "fx"
                    | "antigravity"
                    | "muse"
                    | "pi"
                    | "grok"
                    | "gemini"
                    | "deepseek"
            ) && probe.version.is_none()
            {
                probe.version = probe::probe_cli(&program, &["--version"]).await.version;
            }
            if family == "kiro" {
                let (auth, account) = probe::probe_kiro_auth(&program).await;
                if auth != AuthState::NotApplicable {
                    probe.auth = Some(auth);
                    probe.account = account;
                }
            }
            if family == "fx" {
                let fx_status = probe::probe_fx_status(&program).await;
                if fx_status.auth != AuthState::NotApplicable {
                    probe.auth = Some(fx_status.auth);
                }
                if fx_status.modes.as_ref().is_some_and(|modes| {
                    !modes.is_empty()
                        && !modes
                            .iter()
                            .any(|mode| mode.eq_ignore_ascii_case("full-access"))
                }) {
                    descriptor
                        .capabilities
                        .permission_modes
                        .retain(|mode| *mode != orbyn_contracts::PermissionMode::FullAccess);
                }
            }
        }
        let plan = driver.update_plan(&probe).await;
        let installed = probe.path.is_some();
        let installer = plan
            .as_ref()
            .map_or(InstallerKind::Unknown, |plan| plan.installer);
        let latest = if lookup_latest_version {
            match (driver.latest_version().await, driver.npm_package()) {
                (Some(latest), _) => Some(latest),
                (None, Some(package)) if self.config.lookup_latest && installed => {
                    self.latest_version(package).await
                }
                _ => None,
            }
        } else {
            None
        };
        let support = self.manifest.support(&family, probe.version.as_deref());
        let compatibility = probe
            .version
            .as_deref()
            .and_then(|installed| compatibility(&self.manifest, &family, installed, plan.as_ref()));
        let manual_hint = if plan.is_none() {
            driver.manual_hint()
        } else {
            None
        };
        let (inherited_credentials, endpoint_origin) =
            crate::host::child_env::inherited_login(&family);
        let (crew_role, crew_role_reason) = notice::crew_role(
            &descriptor.capabilities.permission_modes,
            descriptor.capabilities.managed,
        );
        EngineStatus {
            crew_role,
            crew_role_reason,
            instance_of: instance.as_ref().map(|one| one.driver.clone()),
            accent: instance.and_then(|one| one.accent),
            inherited_credentials,
            endpoint_origin,
            id: descriptor.id,
            name: descriptor.name,
            tier: descriptor.tier,
            capabilities: descriptor.capabilities,
            installed,
            path: probe.path.map(|path| path.to_string_lossy().into_owned()),
            version: probe.version,
            auth: probe.auth.unwrap_or(AuthState::Unknown),
            installer,
            latest,
            support,
            compatibility,
            update_command: plan.as_ref().map(UpdatePlan::display),
            manual_hint,
            sign_in_command: probe.sign_in_command,
            updating: false,
            problem: probe.problem,
            account: probe.account,
            // A start issue is overlaid when a status is read, never kept with the probe.
            start_issue: None,
        }
    }

    async fn latest_version(&self, package: &str) -> Option<String> {
        let url = format!(
            "https://registry.npmjs.org/{}/latest",
            package.replace('/', "%2f")
        );
        let body: Value = self
            .http
            .get(url)
            .timeout(LATEST_TIMEOUT)
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        body.get("version")
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    /// Keeps an outcome for the provider page. Failing to keep it never fails the work it
    /// describes: the work already happened.
    pub(crate) fn keep_outcome(&self, outcome: &InstallOutcome) {
        if let Err(error) = self.store.record_install(outcome) {
            tracing::warn!(%error, engine = %outcome.engine, "an install outcome was not kept");
        }
    }

    /// What a provider page shows of installs: the kept outcomes, newest first, and the
    /// vendor's install page while the engine is not installed.
    pub async fn installs(&self, id: &str) -> Result<EngineInstalls> {
        let outcomes = self.store.engine_installs(id)?;
        let vendor_page = match vendor_pages::vendor_page(id) {
            Some(page) if !self.status(id).await.is_ok_and(|status| status.installed) => Some(page),
            _ => None,
        };
        Ok(EngineInstalls {
            engine: id.to_owned(),
            vendor_page,
            outcomes,
        })
    }

    /// The official non-interactive install command for `id`, when the engine is
    /// missing and an automated installer exists on this platform.
    pub async fn install_command(&self, id: &str) -> Option<String> {
        if known_engine(id).is_some() && self.known_engine_for(id).is_none() {
            return None;
        }
        let command = install::install_command(id)?;
        (!self.status(id).await.is_ok_and(|status| status.installed)).then_some(command)
    }

    /// Each step of every update from now on: the installer's command, the lines
    /// it prints, then how it ended.
    pub fn update_events(&self) -> tokio::sync::broadcast::Receiver<EngineUpdateProgress> {
        self.progress.subscribe()
    }

    /// One lock per installer or agent, so two installs of the same thing never overlap.
    pub(crate) fn installer_lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        lock(&self.installer_locks)
            .entry(key.to_owned())
            .or_default()
            .clone()
    }

    pub(crate) fn emit(&self, event: EngineUpdateProgress) {
        // No listener is not an error: progress is only for whoever is watching.
        let _ = self.progress.send(event);
    }

    /// Updates an engine through its owning installer, then verifies by probing.
    pub async fn update(&self, id: &str, actor: &str) -> Result<EngineStatus> {
        self.update_to(id, actor, None).await
    }

    /// Updates, one at a time, every engine reporting a newer version that an owning
    /// installer can update. Instances and engines sharing one binary update once, and
    /// an engine with a signed warning is left to its recommended install. Each one
    /// goes through `update`, so a busy engine or a failed installer is reported and
    /// the rest still run.
    pub async fn update_all(
        &self,
        actor: &str,
    ) -> Result<Vec<orbyn_contracts::EngineUpdateOutcome>> {
        let mut binaries = std::collections::HashSet::new();
        let mut outcomes = Vec::new();
        for status in self.statuses(true).await? {
            if !wants_update(&status) {
                continue;
            }
            if let Some(path) = &status.path
                && !binaries.insert(path.clone())
            {
                continue;
            }
            let outcome = match self.update(&status.id, actor).await {
                Ok(after) => orbyn_contracts::EngineUpdateOutcome {
                    id: status.id,
                    name: status.name,
                    version: after.version,
                    error: None,
                },
                Err(error) => orbyn_contracts::EngineUpdateOutcome {
                    id: status.id,
                    name: status.name,
                    version: None,
                    error: Some(error.to_string()),
                },
            };
            outcomes.push(outcome);
        }
        Ok(outcomes)
    }

    /// Installs the version the signed manifest recommends, through the installer
    /// that owns the binary. Refused when the manifest recommends nothing, when
    /// that installer cannot install one exact version, or while a run is active.
    pub async fn install_recommended(&self, id: &str, actor: &str) -> Result<EngineStatus> {
        let driver = self.driver(id)?;
        let recommended = self.manifest.recommended(&driver.family()).ok_or_else(|| {
            CoreError::UpdateUnavailable(format!("No recommended version is recorded for {id}."))
        })?;
        self.update_to(id, actor, Some(&recommended)).await
    }

    async fn update_to(
        &self,
        id: &str,
        actor: &str,
        version: Option<&str>,
    ) -> Result<EngineStatus> {
        let driver = self.driver(id)?;
        let before = driver.probe().await;
        let plan = driver.update_plan(&before).await.ok_or_else(|| {
            CoreError::UpdateUnavailable(driver.manual_hint().unwrap_or_else(|| {
                "Orbyn cannot prove which installer owns this engine.".to_owned()
            }))
        })?;
        let plan = match version {
            None => plan,
            Some(version) => {
                if self.manifest.recommended(&driver.family()).as_deref() != Some(version) {
                    return Err(CoreError::Invalid(format!(
                        "{version} is not the recommended version for {id}."
                    )));
                }
                if before.version.as_deref() == Some(version) {
                    return Err(CoreError::UpdateUnavailable(format!(
                        "{id} is already on {version}."
                    )));
                }
                maintenance::pinned(&plan, version).ok_or_else(|| {
                    CoreError::UpdateUnavailable(driver.manual_hint().unwrap_or_else(|| {
                        "Orbyn cannot prove which installer owns this engine.".to_owned()
                    }))
                })?
            }
        };
        let _marker = self.begin_update(id)?;
        let installer_lock = {
            let mut locks = lock(&self.installer_locks);
            locks.entry(plan.lock_key.clone()).or_default().clone()
        };
        let _installer = installer_lock.lock().await;
        self.emit(EngineUpdateProgress::Started {
            engine: id.to_owned(),
            command: outcomes::hide(&plan.display()),
        });
        let attempt = Attempt::begin(
            id,
            if version.is_some() {
                InstallKind::Install
            } else {
                InstallKind::Update
            },
            Some(&plan.display()),
            before.version.clone(),
        );
        let mut finish = Finish {
            engines: self,
            id: id.to_owned(),
            attempt: Some(attempt),
            sent: false,
        };
        let mut ran = Ran::default();
        let result = self
            .apply_update(id, driver.as_ref(), &plan, before.version, actor, &mut ran)
            .await;
        finish.sent = true;
        if let Some(attempt) = finish.attempt.take() {
            self.keep_outcome(&attempt.finish(
                &ran,
                result.as_ref().err(),
                result.as_ref().ok().and_then(|after| after.version.clone()),
            ));
        }
        self.emit(EngineUpdateProgress::Finished {
            engine: id.to_owned(),
            version: result.as_ref().ok().and_then(|after| after.version.clone()),
            error: result
                .as_ref()
                .err()
                .map(|error| outcomes::hide(&error.to_string())),
        });
        result
    }

    /// Runs the installer and checks what it did. The caller holds the update marker
    /// and the installer lock.
    async fn apply_update(
        &self,
        id: &str,
        driver: &dyn EngineDriver,
        plan: &UpdatePlan,
        before: Option<String>,
        actor: &str,
        ran: &mut Ran,
    ) -> Result<EngineStatus> {
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "engine.update".into(),
            target: outcomes::hide(&plan.display()),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: json!({ "engine": id, "from": before }),
        })?;
        let result = self.run_update(id, plan, ran).await;
        let after = driver.probe().await;
        self.store.append_audit(&AuditRecord {
            actor: "system:update".into(),
            action: "engine.update.result".into(),
            target: id.to_owned(),
            decision: None,
            source: "system".into(),
            thread_id: None,
            run_id: None,
            detail: json!({
                "ok": result.is_ok(),
                "from": before,
                "to": after.version,
                // The audit log is read back too, so it holds the same hidden text.
                "output": outcomes::hide(
                    &result.as_ref().map_or_else(|error| error.to_string(), Clone::clone),
                ),
            }),
        })?;
        result?;
        if after.version.is_none() {
            return Err(CoreError::UpdateFailed(
                "The update ran, but the engine no longer reports a version.".into(),
            ));
        }
        // An installer's exit code says it finished, not that anything changed.
        if after.version == before {
            self.invalidate().await;
            return Err(CoreError::UpdateFailed(format!(
                "The update ran, but this is still version {}.",
                after.version.unwrap_or_default()
            )));
        }
        self.invalidate().await;
        // Instances may share the installation, so every engine's list is read again.
        self.model_reads.invalidate_all();
        self.model_reads.announce("models");
        self.status(id).await
    }

    /// Instances may share the installation being updated. Admission holds this
    /// same lock through its durable write, so either the run or update wins.
    fn begin_update(&self, id: &str) -> Result<UpdateMarker<'_>> {
        let mut updating = lock(&self.updating);
        let operations = lock(&self.native_operations);
        if updating.contains(id)
            || !operations.is_empty()
            || *lock(&self.warming) > 0
            || !self.store.active_runs()?.is_empty()
        {
            return Err(CoreError::EngineBusy(id.to_owned()));
        }
        updating.insert(id.to_owned());
        // Instances can share the binary, and Windows cannot replace a running one.
        let warm = std::mem::take(&mut *lock(&self.warm));
        drop(warm);
        self.changes.send_modify(|count| *count += 1);
        Ok(UpdateMarker {
            set: &self.updating,
            changes: &self.changes,
            id: id.to_owned(),
        })
    }

    /// Installs a missing engine using its official non-interactive installer, then
    /// re-probes immediately so newly installed engines become available.
    pub async fn install_engine(&self, id: &str, actor: &str) -> Result<EngineStatus> {
        if known_engine(id).is_some() && self.known_engine_for(id).is_none() {
            return Err(CoreError::UpdateUnavailable(format!(
                "{id} is not available in this configuration."
            )));
        }
        self.install_with_plan(id, actor, install::install_plan(id))
            .await
    }

    pub(crate) async fn install_with_plan(
        &self,
        id: &str,
        actor: &str,
        plan: Option<install::InstallPlan>,
    ) -> Result<EngineStatus> {
        let plan = plan.ok_or_else(|| {
            CoreError::UpdateUnavailable(format!(
                "No automatic installer is available for {id} on this platform."
            ))
        })?;
        let _marker = self.begin_update(id)?;
        let installer_lock = self.installer_lock(&plan.lock_key);
        let _installer = installer_lock.lock().await;
        self.emit(EngineUpdateProgress::Started {
            engine: id.to_owned(),
            command: outcomes::hide(&plan.display_command),
        });
        let attempt = Attempt::begin(id, InstallKind::Install, Some(&plan.display_command), None);
        let mut finish = Finish {
            engines: self,
            id: id.to_owned(),
            attempt: Some(attempt),
            sent: false,
        };
        let mut ran = Ran::default();
        let result = self.apply_install(id, &plan, actor, &mut ran).await;
        finish.sent = true;
        if let Some(attempt) = finish.attempt.take() {
            self.keep_outcome(&attempt.finish(
                &ran,
                result.as_ref().err(),
                result.as_ref().ok().and_then(|after| after.version.clone()),
            ));
        }
        self.emit(EngineUpdateProgress::Finished {
            engine: id.to_owned(),
            version: result.as_ref().ok().and_then(|after| after.version.clone()),
            error: result
                .as_ref()
                .err()
                .map(|error| outcomes::hide(&error.to_string())),
        });
        result
    }

    /// Runs the install command, records its audit rows, and immediately re-probes
    /// so newly installed known engines are discovered.
    async fn apply_install(
        &self,
        id: &str,
        plan: &install::InstallPlan,
        actor: &str,
        ran: &mut Ran,
    ) -> Result<EngineStatus> {
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "engine.install".into(),
            target: outcomes::hide(&plan.display_command),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: json!({ "engine": id }),
        })?;
        let result = self
            .run_plan_command(id, &plan.program, &plan.args, "install", ran)
            .await;
        let outcome = match result {
            Ok(output) => {
                self.invalidate().await;
                match self.statuses(true).await {
                    Ok(statuses) => match statuses
                        .into_iter()
                        .find(|status| status.id == id && status.installed)
                    {
                        Some(mut status) => {
                            status.updating = false;
                            Ok((status, output))
                        }
                        None => Err(CoreError::UpdateFailed(format!(
                            "The install ran, but {id} was not found."
                        ))),
                    },
                    Err(error) => Err(error),
                }
            }
            Err(error) => Err(error),
        };
        self.store.append_audit(&AuditRecord {
            actor: "system:install".into(),
            action: "engine.install.result".into(),
            target: id.to_owned(),
            decision: None,
            source: "system".into(),
            thread_id: None,
            run_id: None,
            detail: json!({
                "ok": outcome.is_ok(),
                "to": outcome
                    .as_ref()
                    .ok()
                    .and_then(|(status, _)| status.version.as_deref()),
                "output": outcomes::hide(&outcome.as_ref().map_or_else(
                    |error| error.to_string(),
                    |(_, output)| output.clone(),
                )),
            }),
        })?;
        outcome.map(|(status, _)| status)
    }

    /// Runs the installer to the end, sending each line it prints as progress. It is
    /// never stopped partway by a person: that could leave a half-written engine.
    async fn run_update(&self, id: &str, plan: &UpdatePlan, ran: &mut Ran) -> Result<String> {
        self.run_plan_command(id, &plan.program, &plan.args, "update", ran)
            .await
    }

    async fn run_plan_command(
        &self,
        id: &str,
        program: &str,
        args: &[String],
        verb: &str,
        ran: &mut Ran,
    ) -> Result<String> {
        let command = resolve(program)
            .ok_or_else(|| CoreError::UpdateFailed(format!("{program} was not found.")))?;
        let args: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
        let mut builder = engine_command(&command, &args, &std::env::temp_dir());
        builder.stdin(Stdio::null());
        let mut child = ManagedChild::spawn(builder)?;
        let mut stdout = child.child_mut().stdout.take();
        let mut stderr = child.child_mut().stderr.take();
        // Kept outside the timed block, so a timeout still leaves what the installer printed.
        let mut out = Vec::new();
        let mut err = Vec::new();
        let outcome = tokio::time::timeout(self.config.update_timeout, async {
            let progress = |line: String| {
                self.emit(EngineUpdateProgress::Output {
                    engine: id.to_owned(),
                    line: outcomes::hide(&line),
                });
            };
            let (_, _, status) = tokio::join!(
                read_lines(stdout.as_mut(), &mut out, progress),
                read_lines(stderr.as_mut(), &mut err, progress),
                child.wait()
            );
            status
        })
        .await;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&err)
        );
        ran.output = tail(&text, 4096);
        let Ok(status) = outcome else {
            return Err(CoreError::UpdateFailed(format!(
                "The {verb} did not finish in time and was stopped."
            )));
        };
        ran.exit = status
            .as_ref()
            .ok()
            .and_then(std::process::ExitStatus::code);
        match status {
            Ok(status) if status.success() => Ok(tail(&text, 4096)),
            _ => {
                ran.failed = true;
                // Hidden at the source: this text reaches the error body, the audit row and the stream.
                Err(CoreError::UpdateFailed(outcomes::hide(&tail(&text, 1024))))
            }
        }
    }
}

fn refresh_can_replace(catalog: &ModelCatalog, error: &Option<String>) -> bool {
    error.is_none() && catalog.fallback.is_none() && !catalog.models.is_empty()
}

/// The signed manifest's warning about an installed version, with the version it
/// recommends and whether the owning installer can install exactly that version.
/// Only a signed manifest can produce one, and only for a version it mentions.
fn compatibility(
    manifest: &TestedManifest,
    family: &str,
    installed: &str,
    plan: Option<&UpdatePlan>,
) -> Option<EngineCompatibility> {
    let (status, base) = manifest.problem(family, installed)?;
    let recommended = manifest
        .recommended(family)
        .filter(|recommended| recommended != installed);
    let message = match &recommended {
        Some(recommended) => format!("{base} Use {recommended}."),
        None => base,
    };
    let recommended_command = recommended
        .as_deref()
        .and_then(|version| plan.and_then(|plan| maintenance::pinned(plan, version)))
        .map(|plan| plan.display());
    Some(EngineCompatibility {
        status,
        message,
        recommended_version: recommended,
        recommended_command,
    })
}

fn empty_catalog() -> ModelCatalog {
    ModelCatalog {
        source: "none",
        ..ModelCatalog::default()
    }
}

/// A keyed list lasts until its key changes. Anything else ages out.
fn still_good(cached: &mut CachedModels, key: Option<&String>) -> bool {
    let age = cached.checked.elapsed();
    match &cached.key {
        Some(known) if key == Some(known) => {
            cached.checked = Instant::now();
            true
        }
        Some(_) => false,
        None if cached.models.fallback => age < MODELS_RETRY,
        None => age < MODELS_TTL,
    }
}

/// Reads to the end, keeping every byte, and hands over each line as it finishes.
/// A carriage return ends a line too, because progress bars redraw with one.
async fn read_lines(
    source: Option<&mut (impl tokio::io::AsyncRead + Unpin)>,
    into: &mut Vec<u8>,
    line: impl Fn(String),
) {
    let Some(source) = source else { return };
    let mut chunk = [0u8; 4096];
    let mut start = into.len();
    loop {
        let read = match source.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        into.extend_from_slice(&chunk[..read]);
        while let Some(end) = into[start..]
            .iter()
            .position(|byte| *byte == b'\n' || *byte == b'\r')
        {
            send_line(&into[start..start + end], &line);
            start += end + 1;
        }
    }
    send_line(&into[start..], &line);
}

/// One printable line, without colour codes or other control characters, cut to
/// `PROGRESS_LINE` characters. Blank lines are skipped.
fn send_line(bytes: &[u8], line: &impl Fn(String)) {
    let text = strip_escapes(&String::from_utf8_lossy(bytes));
    let text = text.trim();
    if !text.is_empty() {
        line(text.chars().take(PROGRESS_LINE).collect());
    }
}

/// Exclusion held for one configuration commit.
pub struct ConfigurationGate<'a> {
    _updating: MutexGuard<'a, HashSet<String>>,
    _operations: MutexGuard<'a, HashSet<String>>,
}

/// Dropping the operation releases admission even on cancellation or failure.
pub struct NativeOperation {
    set: Arc<Mutex<HashSet<String>>>,
    id: String,
}

impl Drop for NativeOperation {
    fn drop(&mut self) {
        lock(&self.set).remove(&self.id);
    }
}

/// Sends `finished` for an update dropped before it ended, so no listener is left
/// showing it as running.
pub(crate) struct Finish<'a> {
    pub(crate) engines: &'a EngineManager,
    pub(crate) id: String,
    pub(crate) attempt: Option<Attempt>,
    pub(crate) sent: bool,
}

impl Drop for Finish<'_> {
    fn drop(&mut self) {
        if !self.sent {
            if let Some(attempt) = self.attempt.take() {
                let error = CoreError::UpdateFailed("It stopped before it finished.".into());
                self.engines
                    .keep_outcome(&attempt.finish(&Ran::default(), Some(&error), None));
            }
            self.engines.emit(EngineUpdateProgress::Finished {
                engine: std::mem::take(&mut self.id),
                version: None,
                error: Some("It stopped before it finished.".into()),
            });
        }
    }
}

struct UpdateMarker<'a> {
    set: &'a Mutex<HashSet<String>>,
    changes: &'a tokio::sync::watch::Sender<u64>,
    id: String,
}

impl Drop for UpdateMarker<'_> {
    fn drop(&mut self) {
        lock(self.set).remove(&self.id);
        self.changes.send_modify(|count| *count += 1);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// An engine `update_all` takes: not an instance, with an update an owning installer
/// can run, a newer version than the installed one, and no signed warning.
fn wants_update(status: &EngineStatus) -> bool {
    status.instance_of.is_none()
        && status.update_command.is_some()
        && status.compatibility.is_none()
        && status
            .latest
            .as_deref()
            .is_some_and(|latest| status.version.as_deref() != Some(latest))
}

#[cfg(test)]
mod gemini_tests;
#[cfg(test)]
mod tests;
