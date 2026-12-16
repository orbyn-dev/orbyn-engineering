//! Background and on-demand update checks for installed ACP Registry agents.
//!
//! Compares `receipt.json` versions recorded under `<data_dir>/acp-agents/<id>/receipt.json`
//! against the ACP Registry index, caches discovered updates for `EngineManager::statuses`,
//! and provides `Core::check_acp_registry_updates` / `Core::update_acp_agent`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use orbyn_contracts::CustomEngine;
use serde::{Deserialize, Serialize};

use super::tool_dirs::{InstallReceipt, read_receipt};
use super::{
    Agent, REGISTRY_CACHE, engine_id, fetch_registry_agents, fetchable, installable, safe_name,
};
use crate::app::Core;
use crate::error::{CoreError, Result};

/// A newer version available in the ACP Registry for an installed agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpRegistryUpdate {
    pub agent_id: String,
    pub engine_id: String,
    pub installed_version: String,
    pub latest_version: String,
    pub distribution: String,
}

static LATEST_UPDATES: LazyLock<Mutex<HashMap<String, AcpRegistryUpdate>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

static BACKGROUND_CHECK_RUNNING: AtomicBool = AtomicBool::new(false);

/// Returns the cached latest registry version for `engine_id` (e.g. `"acp-foo"`), if a newer
/// version was found during a background or explicit registry check.
pub(crate) fn cached_latest_version(engine_id: &str) -> Option<String> {
    let map = LATEST_UPDATES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.get(engine_id)
        .map(|update| update.latest_version.clone())
}

/// Clears any cached update entry for `engine_id` after an install, update, or removal.
pub(crate) fn clear_cached_update(engine_id: &str) {
    let mut map = LATEST_UPDATES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.remove(engine_id);
}

fn replace_cached_updates(updates: &[AcpRegistryUpdate], checked_engines: &HashSet<String>) {
    let mut map = LATEST_UPDATES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for engine in checked_engines {
        map.remove(engine);
    }
    for update in updates {
        map.insert(update.engine_id.clone(), update.clone());
    }
}

/// Returns the installed version recorded in `receipt.json` for an `acp-*` engine, if any.
pub(crate) fn installed_version_for_engine(data_dir: &Path, id: &str) -> Option<String> {
    let agent_id = id.strip_prefix("acp-")?;
    read_receipt(data_dir, agent_id).map(|receipt| receipt.version)
}

/// Compares two version strings. Uses numeric semver ordering when both parse cleanly,
/// falling back to inequality for non-semver tags so updates are never silently missed.
pub(super) fn version_is_newer(installed: &str, candidate: &str) -> bool {
    let installed = installed.trim();
    let candidate = candidate.trim();
    if installed.is_empty() || candidate.is_empty() || installed == candidate {
        return false;
    }
    if let (Some(a), Some(b)) = (parse_semver_tuple(installed), parse_semver_tuple(candidate)) {
        return b > a;
    }
    true
}

fn parse_semver_tuple(raw: &str) -> Option<(Vec<u64>, bool, String)> {
    let without_build = raw.split('+').next().unwrap_or(raw);
    let (core, pre) = match without_build.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (without_build, None),
    };
    let nums: Option<Vec<u64>> = core
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect();
    let mut nums = nums?;
    if nums.is_empty() {
        return None;
    }
    while nums.len() < 3 {
        nums.push(0);
    }
    // In semver, a stable release (`pre.is_none()`, i.e. `is_stable == true`) sorts higher
    // than a prerelease of the same numeric tuple.
    Some((nums, pre.is_none(), pre.unwrap_or_default().to_owned()))
}

/// Computes available updates by comparing installed receipts against registry agents.
pub(super) fn diff_registry_updates(
    receipts: &[InstallReceipt],
    agents: &[Agent],
) -> Vec<AcpRegistryUpdate> {
    let by_id: HashMap<&str, &Agent> = agents
        .iter()
        .map(|agent| (agent.id.as_str(), agent))
        .collect();
    let mut updates = Vec::new();
    for receipt in receipts {
        let Some(agent) = by_id.get(receipt.agent_id.as_str()) else {
            continue;
        };
        if version_is_newer(&receipt.version, &agent.version) {
            updates.push(AcpRegistryUpdate {
                agent_id: receipt.agent_id.clone(),
                engine_id: engine_id(&receipt.agent_id),
                installed_version: receipt.version.clone(),
                latest_version: agent.version.clone(),
                distribution: receipt.distribution.clone(),
            });
        }
    }
    updates.sort_by(|a, b| a.agent_id.cmp(&b.agent_id));
    updates
}

/// Spawns a non-blocking background registry update check for installed `acp-*` agents.
/// Concurrent calls while a check is already running are skipped cleanly.
pub(crate) fn spawn_background_update_check(
    http: reqwest::Client,
    registry_url: String,
    data_dir: PathBuf,
    installed_engine_ids: Vec<String>,
) {
    let acp_agent_ids: Vec<String> = installed_engine_ids
        .into_iter()
        .filter_map(|id| id.strip_prefix("acp-").map(str::to_owned))
        .filter(|id| safe_name(id))
        .collect();
    if acp_agent_ids.is_empty() || !fetchable(&registry_url) {
        return;
    }
    if BACKGROUND_CHECK_RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    tokio::spawn(async move {
        struct Guard;
        impl Drop for Guard {
            fn drop(&mut self) {
                BACKGROUND_CHECK_RUNNING.store(false, Ordering::Release);
            }
        }
        let _guard = Guard;

        let receipts: Vec<InstallReceipt> = acp_agent_ids
            .iter()
            .filter_map(|agent_id| read_receipt(&data_dir, agent_id))
            .collect();
        if receipts.is_empty() {
            return;
        }
        let agents = match REGISTRY_CACHE.get_fresh(&registry_url, Instant::now()) {
            Some(cached) => cached,
            None => match fetch_registry_agents(&http, &registry_url).await {
                Ok(fresh) => {
                    REGISTRY_CACHE.put(&registry_url, fresh.clone(), Instant::now());
                    fresh
                }
                Err(_) => match REGISTRY_CACHE.get_stale(&registry_url, Instant::now()) {
                    Some(stale) => stale,
                    None => return,
                },
            },
        };
        let checked: HashSet<String> = receipts
            .iter()
            .map(|receipt| engine_id(&receipt.agent_id))
            .collect();
        let updates = diff_registry_updates(&receipts, &agents);
        replace_cached_updates(&updates, &checked);
    });
}

impl Core {
    /// Checks all installed `acp-*` registry agents against the ACP Registry index
    /// and returns those with a newer version available.
    pub async fn check_acp_registry_updates(&self) -> Result<Vec<AcpRegistryUpdate>> {
        let custom_engines = self.store.list_custom_engines()?;
        let receipts: Vec<InstallReceipt> = custom_engines
            .iter()
            .filter_map(|engine| engine.id.strip_prefix("acp-"))
            .filter(|agent_id| safe_name(agent_id))
            .filter_map(|agent_id| read_receipt(&self.config.data_dir, agent_id))
            .collect();
        if receipts.is_empty() {
            return Ok(Vec::new());
        }
        let agents = self.registry_agents().await?;
        let checked: HashSet<String> = receipts
            .iter()
            .map(|receipt| engine_id(&receipt.agent_id))
            .collect();
        let updates = diff_registry_updates(&receipts, &agents);
        replace_cached_updates(&updates, &checked);
        Ok(updates)
    }

    /// Re-installs an already installed ACP Registry agent using the latest registry entry.
    pub async fn update_acp_agent(&self, id: &str) -> Result<CustomEngine> {
        self.update_acp_agent_as(id, "local").await
    }

    /// Re-installs an already installed ACP Registry agent under an explicit audit `actor`.
    pub async fn update_acp_agent_as(&self, id: &str, actor: &str) -> Result<CustomEngine> {
        let agent_id = id.strip_prefix("acp-").unwrap_or(id);
        if !safe_name(agent_id) {
            return Err(CoreError::NotFound("agent".into()));
        }
        let target_engine_id = engine_id(agent_id);
        let installed = self
            .store
            .list_custom_engines()?
            .into_iter()
            .any(|engine| engine.id == target_engine_id);
        if !installed {
            return Err(CoreError::NotFound("agent".into()));
        }
        let agent = self
            .registry_agents()
            .await?
            .into_iter()
            .find(|agent| agent.id == agent_id)
            .ok_or_else(|| CoreError::NotFound("agent".into()))?;
        let usable = installable(&agent);
        let preferred = read_receipt(&self.config.data_dir, agent_id)
            .map(|receipt| receipt.distribution)
            .filter(|dist| usable.contains(&dist.as_str()));
        self.install_acp_agent(agent_id, preferred.as_deref(), actor)
            .await?;
        clear_cached_update(&target_engine_id);
        self.store
            .list_custom_engines()?
            .into_iter()
            .find(|engine| engine.id == target_engine_id)
            .ok_or_else(|| CoreError::NotFound("agent".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::acp_registry::Distribution;

    fn sample_agent(id: &str, version: &str) -> Agent {
        Agent {
            id: id.into(),
            name: id.into(),
            version: version.into(),
            description: String::new(),
            distribution: Distribution::default(),
        }
    }

    fn sample_receipt(id: &str, version: &str) -> InstallReceipt {
        InstallReceipt {
            agent_id: id.into(),
            version: version.into(),
            distribution: "npx".into(),
            package: Some(format!("{id}@{version}")),
            binary_path: "npx".into(),
        }
    }

    #[test]
    fn version_comparison_handles_semver_prerelease_and_downgrades() {
        assert!(version_is_newer("1.0.0", "1.0.1"));
        assert!(version_is_newer("1.0.0", "1.1.0"));
        assert!(version_is_newer("1.0.0-rc.1", "1.0.0"));
        assert!(!version_is_newer("1.0.0", "1.0.0"));
        assert!(!version_is_newer("2.0.0", "1.9.9"));
        assert!(!version_is_newer("1.0.0", "1.0.0-rc.1"));
        assert!(version_is_newer("rev-a", "rev-b"));
    }

    #[test]
    fn diff_registry_updates_flags_only_newer_versions() {
        let receipts = vec![
            sample_receipt("alpha", "1.0.0"),
            sample_receipt("beta", "2.0.0"),
            sample_receipt("gamma", "3.0.0"),
            sample_receipt("orphan", "0.1.0"),
        ];
        let agents = vec![
            sample_agent("alpha", "1.2.0"),
            sample_agent("beta", "2.0.0"),
            sample_agent("gamma", "2.9.0"),
        ];
        let updates = diff_registry_updates(&receipts, &agents);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].agent_id, "alpha");
        assert_eq!(updates[0].engine_id, "acp-alpha");
        assert_eq!(updates[0].installed_version, "1.0.0");
        assert_eq!(updates[0].latest_version, "1.2.0");
    }
}
