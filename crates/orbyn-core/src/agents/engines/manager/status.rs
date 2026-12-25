#[path = "latest_swr.rs"]
mod latest_swr;
#[cfg(test)]
#[path = "status_tests.rs"]
mod status_tests;

use orbyn_contracts::{
    AuthState, EngineCompatibility, EngineInstalls, EngineStartIssueKind, EngineStatus, EngineTier,
    InstallOutcome,
};

use super::super::known::known_engine;
use super::super::manifest::TestedManifest;
use super::super::{
    EngineManager, install, lock, maintenance, notice, probe, start_issue, vendor_pages,
};
use super::latest_versions::ProviderLatestVersions;
use crate::agents::driver::{EngineDriver, UpdatePlan};
use crate::error::{CoreError, Result};

impl EngineManager {
    /// Limits-only discovery: ids of all installed engines (including Claude and its
    /// instances). Only checks the CLI path, so it never waits on an update lookup.
    pub(crate) async fn limits_engine_ids(&self) -> Result<Vec<String>> {
        let drivers = self.all_drivers()?;
        let probes = drivers.iter().map(|driver| driver.probe());
        let probed = futures_util::future::join_all(probes).await;
        Ok(drivers
            .iter()
            .zip(probed)
            .filter(|(_, probe)| probe.path.is_some())
            .map(|(driver, _)| driver.descriptor().id)
            .collect())
    }

    /// Resolves `(cursor_auth_dir, claude_instance_config_dir)` for non-secret credential
    /// fingerprinting without touching or creating files on disk.
    pub(crate) fn limit_fingerprint_paths(
        &self,
        id: &str,
        family: &str,
    ) -> (Option<std::path::PathBuf>, Option<std::path::PathBuf>) {
        let cursor_auth_dir = self.config.cursor_auth_dir.clone();
        let instance_config_dir = if family == "claude" && id != "claude" {
            self.instances()
                .ok()
                .and_then(|list| list.into_iter().find(|one| one.id == id))
                .and_then(|one| one.config_dir)
                .and_then(|raw| {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() || trimmed.contains('\0') {
                        None
                    } else if let Some(rest) = trimmed.strip_prefix("~/") {
                        crate::util::home_dir().map(|home| home.join(rest))
                    } else if trimmed == "~" {
                        crate::util::home_dir()
                    } else {
                        Some(std::path::PathBuf::from(trimmed))
                    }
                })
        } else {
            None
        };
        (cursor_auth_dir, instance_config_dir)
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
        let lookup = refresh || self.provider_checks_on();
        let mut statuses = {
            let cached = self.statuses.lock().await;
            if !refresh
                && latest_swr::is_fresh(&self.native_operations)
                && let Some(existing) = cached.as_ref()
            {
                Some(existing.clone())
            } else {
                None
            }
        };
        if statuses.is_none() {
            let start_gen = latest_swr::probe_gen(&self.native_operations);
            let drivers = self.all_drivers()?;
            if lookup
                && self.config.lookup_latest
                && let Some(data_dir) = self
                    .config
                    .cursor_auth_dir
                    .as_deref()
                    .and_then(std::path::Path::parent)
            {
                let acp_ids: Vec<String> = drivers
                    .iter()
                    .map(|driver| driver.descriptor().id)
                    .filter(|id| id.starts_with("acp-"))
                    .collect();
                if !acp_ids.is_empty() {
                    crate::agents::acp_registry::spawn_background_update_check(
                        self.http.clone(),
                        crate::agents::acp_registry::REGISTRY_URL.to_owned(),
                        data_dir.to_path_buf(),
                        acp_ids,
                    );
                }
            }
            // Probe drivers concurrently outside the mutex so reads and invalidations never block on I/O.
            let probed = futures_util::future::join_all(
                drivers
                    .iter()
                    .map(|driver| self.probe_status(driver.as_ref(), lookup)),
            )
            .await;
            let mut cached = self.statuses.lock().await;
            if latest_swr::commit_if_current(&self.native_operations, start_gen) {
                *cached = Some(probed.clone());
                statuses = Some(probed);
            } else if !refresh
                && latest_swr::is_fresh(&self.native_operations)
                && let Some(fresh) = cached.as_ref()
            {
                statuses = Some(fresh.clone());
            } else {
                statuses = Some(probed);
            }
        }
        let mut statuses = statuses.unwrap_or_default();
        let updating = lock(&self.updating);
        for status in &mut statuses {
            if lookup
                && self.config.lookup_latest
                && status.installed
                && let Some(latest) =
                    latest_swr::overlay_last_known(&self.native_operations, &status.id)
            {
                status.latest = Some(latest);
            }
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

    pub(in crate::agents::engines) async fn provider_list_with_discovery(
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
        latest_swr::bump_and_clear(&self.native_operations, true);
        *self.statuses.lock().await = None;
        ProviderLatestVersions::global().clear();
        // An engine added, removed or updated: its old model list no longer holds.
        self.model_reads.invalidate_all();
        self.model_reads.announce("models");
        lock(&self.variant_probes).clear();
        self.changes.send_modify(|count| *count += 1);
    }

    /// Drops one engine's cached model catalog and known-models snapshot along with
    /// the shared engine status/SWR caches so mutations (such as harness profile
    /// edits or deletions) are visible immediately.
    pub async fn invalidate_engine_catalog(&self, engine_id: &str) {
        self.models.lock().await.remove(engine_id);
        lock(&self.known_models).remove(engine_id);
        self.invalidate().await;
    }

    /// Synchronous counterpart for credential mutations: drops cached statuses without awaiting
    /// and bumps the probe generation so subsequent non-refresh reads re-probe even if locked.
    pub(crate) fn invalidate_statuses_sync(&self) {
        latest_swr::bump_and_clear(&self.native_operations, false);
        if let Ok(mut cached) = self.statuses.try_lock() {
            *cached = None;
        }
        self.model_reads.invalidate_all();
        self.model_reads.announce("models");
        lock(&self.variant_probes).clear();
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

    pub async fn status(&self, id: &str) -> Result<EngineStatus> {
        let driver = self.driver(id)?;
        Ok(self
            .status_of(driver.as_ref(), self.provider_checks_on())
            .await)
    }

    /// Resolves non-secret usage identity (`backend`, `endpoint`, `runtime_version`) from
    /// the cached engine status, configured instance, and driver family without probing.
    pub(crate) async fn run_usage_context(
        &self,
        engine_id: &str,
        driver: &dyn EngineDriver,
        model: Option<String>,
    ) -> crate::store::RunUsageContext {
        let cached = self
            .statuses
            .lock()
            .await
            .as_ref()
            .and_then(|list| list.iter().find(|s| s.id == engine_id).cloned());
        let instance = self
            .instances()
            .ok()
            .and_then(|list| list.into_iter().find(|one| one.id == engine_id));
        let family = driver.family();
        let backend = instance
            .as_ref()
            .map(|one| one.driver.trim().to_owned())
            .filter(|text| !text.is_empty())
            .or_else(|| cached.as_ref().and_then(|s| s.instance_of.clone()))
            .or_else(|| (!family.trim().is_empty()).then_some(family));
        let endpoint = instance
            .as_ref()
            .and_then(|one| one.base_url.as_deref().or(one.server_url.as_deref()))
            .and_then(sanitize_endpoint_origin)
            .or_else(|| cached.as_ref().and_then(|s| s.endpoint_origin.clone()));
        let runtime_version = cached
            .as_ref()
            .and_then(|s| s.version.clone())
            .filter(|v| !v.trim().is_empty());
        crate::store::RunUsageContext {
            model,
            backend,
            endpoint,
            runtime_version,
        }
    }

    /// The driver's status with the last start issue over it.
    pub(in crate::agents::engines) async fn status_of(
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
        // A saved executable override that is missing or cannot run is explained here, so
        // the provider list says why the chosen program failed instead of only that the
        // engine was not found.
        if let Ok(Some(override_path)) = self.executable_override_for(&descriptor.id, &family) {
            let (validation, explanation) =
                crate::agents::providers::executable::validate_executable(&override_path);
            if validation != orbyn_contracts::ExecutableValidation::Ok
                && let Some(explanation) = explanation
            {
                probe.problem = Some(explanation);
            }
        }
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
                let fx_status = probe::fx_probe::probe_fx_full(&program).await;
                if fx_status.auth != AuthState::NotApplicable {
                    probe.auth = Some(fx_status.auth);
                }
                probe.account = fx_status.auth_label;
                if probe.problem.is_none() {
                    probe.problem = fx_status.problem;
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
        let driver_plan = driver.update_plan(&probe).await;
        let resolved = maintenance::resolve_provider(&family, &probe, driver_plan).await;
        let plan = resolved.plan;
        let installed = probe.path.is_some();
        let installer = resolved.installer;
        if probe.version.is_none()
            && descriptor.id.starts_with("acp-")
            && let Some(data_dir) = self
                .config
                .cursor_auth_dir
                .as_deref()
                .and_then(std::path::Path::parent)
        {
            probe.version =
                crate::agents::acp_registry::installed_version_for_engine(data_dir, &descriptor.id);
        }
        let latest = if lookup_latest_version {
            match driver.latest_version().await {
                Some(latest) => Some(latest),
                None if descriptor.id.starts_with("acp-") => {
                    crate::agents::acp_registry::cached_latest_version(&descriptor.id)
                }
                None if self.config.lookup_latest && installed => resolved
                    .latest_source
                    .or_else(|| {
                        driver
                            .npm_package()
                            .map(|pkg| maintenance::LatestVersionSource::Npm(pkg.to_owned()))
                    })
                    .and_then(|source| {
                        latest_swr::fetch_latest_swr(
                            &self.http,
                            &source,
                            &self.native_operations,
                            &descriptor.id,
                        )
                    }),
                None => None,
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
            resolved.manual_hint.or_else(|| driver.manual_hint())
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
}

/// The signed manifest's warning about an installed version, with the version it
/// recommends and whether the owning installer can install exactly that version.
/// Only a signed manifest can produce one, and only for a version it mentions.
pub(in crate::agents::engines) fn compatibility(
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

fn sanitize_endpoint_origin(raw: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(raw.trim()).ok()?;
    let host = parsed.host_str()?;
    let scheme = parsed.scheme();
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    match parsed.port() {
        Some(port) => Some(format!("{scheme}://{host}:{port}")),
        None => Some(format!("{scheme}://{host}")),
    }
}

#[cfg(test)]
mod run_usage_context_tests {
    use super::sanitize_endpoint_origin;

    #[test]
    fn sanitize_endpoint_origin_strips_userinfo_path_and_query() {
        assert_eq!(
            sanitize_endpoint_origin("https://user:secret@api.example.com:8443/v1/chat?key=1#frag"),
            Some("https://api.example.com:8443".to_owned())
        );
        assert_eq!(
            sanitize_endpoint_origin("http://127.0.0.1:4096/session"),
            Some("http://127.0.0.1:4096".to_owned())
        );
        assert_eq!(sanitize_endpoint_origin("ftp://example.com/file"), None);
        assert_eq!(sanitize_endpoint_origin("not-a-url"), None);
    }
}
