//! The public ACP registry: finding agents and installing one as a custom engine,
//! with no account and no credential. Agents sign in through their own commands. Reading
//! the registry and installing happen only when asked. The registry is someone else's
//! file, so an entry that does not parse is left out, names that reach a path are
//! checked, and a binary runs only if its archive matches the digest the entry gives.
//! An `npx` or `uvx` agent installs nothing here: the tool fetches it on first run.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use orbyn_contracts::CustomEngine;
use serde::Deserialize;

use crate::error::{CoreError, Result};
use crate::host::process::resolve;

pub const REGISTRY_URL: &str =
    "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";
pub(super) const MAX_REGISTRY_BYTES: usize = 8 * 1024 * 1024;
pub(super) const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
pub(super) const REGISTRY_TIMEOUT: Duration = Duration::from_secs(15);
pub(super) const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(300);
pub(super) const EXTRACT_TIMEOUT: Duration = Duration::from_secs(120);
pub(super) const MAX_ENTRIES: usize = 200;
pub(super) const MAX_ARGS: usize = 64;
pub(super) const AGENTS_DIR: &str = "acp-agents";
const REGISTRY_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const REGISTRY_STALE_TTL: Duration = Duration::from_secs(60 * 60);
const MAX_REGISTRY_CACHE_URLS: usize = 32;
pub(super) const MAX_ARCHIVE_ENTRIES: usize = 100_000;
pub(super) const MAX_ZIP_CENTRAL_DIR_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone)]
struct CachedRegistry {
    agents: Vec<Agent>,
    fetched_at: Instant,
}

#[derive(Default)]
pub(super) struct RegistryCache {
    entries: std::sync::Mutex<HashMap<String, CachedRegistry>>,
}

impl RegistryCache {
    pub(super) fn get_fresh(&self, url: &str, now: Instant) -> Option<Vec<Agent>> {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = entries.get(url)?;
        (now.saturating_duration_since(entry.fetched_at) < REGISTRY_CACHE_TTL)
            .then(|| entry.agents.clone())
    }

    pub(super) fn get_stale(&self, url: &str, now: Instant) -> Option<Vec<Agent>> {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = entries.get(url)?;
        (now.saturating_duration_since(entry.fetched_at) <= REGISTRY_STALE_TTL)
            .then(|| entry.agents.clone())
    }

    pub(super) fn put(&self, url: &str, agents: Vec<Agent>, now: Instant) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !entries.contains_key(url)
            && entries.len() >= MAX_REGISTRY_CACHE_URLS
            && let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, entry)| entry.fetched_at)
                .map(|(key, _)| key.clone())
        {
            entries.remove(&oldest);
        }
        entries.insert(
            url.to_owned(),
            CachedRegistry {
                agents,
                fetched_at: now,
            },
        );
    }
}

pub(super) static REGISTRY_CACHE: LazyLock<RegistryCache> = LazyLock::new(RegistryCache::default);

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Registry {
    #[serde(default)]
    agents: Vec<serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Agent {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) version: String,
    #[serde(default)]
    pub(super) description: String,
    #[serde(default)]
    pub(super) distribution: Distribution,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Distribution {
    #[serde(default)]
    pub(super) binary: std::collections::BTreeMap<String, BinaryTarget>,
    pub(super) npx: Option<Package>,
    pub(super) uvx: Option<Package>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct BinaryTarget {
    pub(super) archive: String,
    pub(super) cmd: String,
    pub(super) sha256: Option<String>,
    #[serde(default)]
    pub(super) args: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Package {
    pub(super) package: String,
    #[serde(default)]
    pub(super) args: Vec<String>,
}

/// One folder name: nothing that could climb out of where it is put.
pub(super) fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte))
}

/// A package name for `npx` or `uvx`, which must not read as one of their flags.
pub(super) fn safe_package(package: &str) -> bool {
    !package.is_empty()
        && package.len() <= 214
        && !package.starts_with('-')
        && package
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"@/._+-=<>~^[],".contains(&byte))
}

fn platform_candidates_for(os: &str, arch: &str, musl: bool) -> Vec<String> {
    let os = match os {
        "macos" => "darwin",
        "linux" => "linux",
        "windows" => "windows",
        _ => return Vec::new(),
    };
    let arch = match arch {
        "aarch64" => "aarch64",
        "x86_64" => "x86_64",
        _ => return Vec::new(),
    };
    let key = format!("{os}-{arch}");
    if os == "linux" && musl {
        vec![format!("{key}-musl"), key]
    } else if os == "windows" && arch == "aarch64" {
        vec![key, "windows-x86_64".to_owned()]
    } else {
        vec![key]
    }
}

fn platform_candidates() -> Vec<String> {
    platform_candidates_for(
        std::env::consts::OS,
        std::env::consts::ARCH,
        cfg!(target_env = "musl"),
    )
}

pub(super) fn binary_target(agent: &Agent) -> Option<&BinaryTarget> {
    platform_candidates()
        .into_iter()
        .find_map(|key| agent.distribution.binary.get(&key))
}

/// Only entries that parse and whose names are safe. One bad entry costs itself.
pub(super) fn parse_agents(registry: Registry) -> Vec<Agent> {
    registry
        .agents
        .into_iter()
        .take(MAX_ENTRIES * 4)
        .filter_map(|agent| serde_json::from_value::<Agent>(agent).ok())
        .filter(|agent| safe_name(&agent.id) && safe_name(&agent.version))
        .collect()
}

/// What this machine can install an agent through, best first. A binary with no digest
/// cannot be checked, so it does not count.
pub(super) fn installable(agent: &Agent) -> Vec<&'static str> {
    let mut found = Vec::new();
    if binary_target(agent).is_some_and(|target| target.sha256.is_some()) {
        found.push("binary");
    }
    if agent.distribution.npx.is_some() && resolve("npx").is_some() {
        found.push("npx");
    }
    if agent.distribution.uvx.is_some() && resolve("uvx").is_some() {
        found.push("uvx");
    }
    found
}

pub(super) fn engine_id(agent: &str) -> String {
    format!("acp-{agent}")
}

/// Maps an ACP registry agent id to the matching built-in known engine id, if any.
pub(crate) fn built_in_engine_for_registry_agent(agent_id: &str) -> Option<&'static str> {
    match agent_id {
        "gemini" | "gemini-cli" => Some("gemini"),
        other => crate::agents::engines::known::known_engine(other).map(|known| known.id),
    }
}

pub(super) fn resolved_registry_engine(
    agent_id: &str,
    custom_engines: &[CustomEngine],
    is_known_installed: impl Fn(&str) -> bool,
) -> Option<String> {
    if let Some(known_id) = built_in_engine_for_registry_agent(agent_id)
        && (custom_engines.iter().any(|engine| engine.id == known_id)
            || is_known_installed(known_id))
    {
        return Some(known_id.to_owned());
    }
    let acp_id = engine_id(agent_id);
    custom_engines
        .iter()
        .any(|engine| engine.id == acp_id)
        .then_some(acp_id)
}

/// What an install does, as shown to a person: the launch command an `npx` or `uvx` agent
/// is registered with, or the address a binary is fetched from, without credentials or query.
pub(super) fn launch_line(agent: &Agent, chosen: &str) -> String {
    let package = match chosen {
        "npx" => agent
            .distribution
            .npx
            .as_ref()
            .map(|package| ("npx -y", package)),
        "uvx" => agent
            .distribution
            .uvx
            .as_ref()
            .map(|package| ("uvx", package)),
        _ => None,
    };
    if let Some((tool, package)) = package {
        let args: Vec<&str> = package.args.iter().map(String::as_str).collect();
        return [&[tool, package.package.as_str()][..], &args[..]]
            .concat()
            .join(" ");
    }
    let archive = binary_target(agent).and_then(|target| reqwest::Url::parse(&target.archive).ok());
    match archive {
        Some(mut url) => {
            let _ = url.set_username("");
            let _ = url.set_password(None);
            url.set_query(None);
            url.set_fragment(None);
            format!("Download and verify {url}")
        }
        None => "Download and verify the agent's archive".to_owned(),
    }
}

/// `https`, or plain `http` to this machine, which only a test or a local mirror uses.
pub(super) fn fetchable(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    match parsed.scheme() {
        "https" => true,
        "http" => matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")),
        _ => false,
    }
}

mod archive;
pub mod auth;
mod auth_types;
mod core;
pub mod tool_dirs;
pub mod updates;
use archive::*;

pub use auth::{
    AcpAuthEnvVar, AcpAuthLoginRequest, AcpAuthLoginResponse, AcpAuthLogoutResponse, AcpAuthMethod,
    AcpAuthMethodKind, AcpAuthStatus, AcpProviderDisableRequest, AcpProviderSetRequest,
};
pub use tool_dirs::{
    InstallReceipt, PinnedPackage, parse_pinned_npm_package, parse_pinned_python_package,
};
pub use updates::AcpRegistryUpdate;
pub(crate) use updates::{
    cached_latest_version, installed_version_for_engine, spawn_background_update_check,
};

fn has_whole_word(haystack: &str, word: &str) -> bool {
    haystack
        .split(|c: char| !c.is_alphanumeric())
        .any(|token| !token.is_empty() && token == word)
}

fn search_rank(agent: &Agent, query: &str) -> (u8, String, String) {
    let q = query.trim().to_ascii_lowercase();
    let id_lower = agent.id.to_ascii_lowercase();
    if q.is_empty() {
        return (0, id_lower, agent.id.clone());
    }
    let name_lower = agent.name.to_ascii_lowercase();
    let tier = if id_lower == q || name_lower == q {
        0
    } else if id_lower.starts_with(&q) || name_lower.starts_with(&q) {
        1
    } else {
        let combined = format!(
            "{name_lower} {id_lower} {}",
            agent.description.to_ascii_lowercase()
        );
        if q.split_whitespace()
            .all(|word| has_whole_word(&combined, word))
        {
            2
        } else {
            3
        }
    };
    (tier, id_lower, agent.id.clone())
}

pub(super) fn rank_agents(mut agents: Vec<Agent>, query: &str) -> Vec<Agent> {
    let trimmed = query.trim();
    if !trimmed.is_empty() {
        agents.retain(|agent| {
            crate::tools::mcp_tools::matches_words(
                &format!("{} {} {}", agent.name, agent.id, agent.description),
                trimmed,
            )
        });
    }
    agents.sort_by_cached_key(|agent| search_rank(agent, trimmed));
    agents.truncate(MAX_ENTRIES);
    agents
}

pub(super) async fn fetch_registry_agents(http: &reqwest::Client, url: &str) -> Result<Vec<Agent>> {
    let unreachable =
        || CoreError::EngineUnavailable("The ACP registry could not be reached.".into());
    let response = http
        .get(url)
        .timeout(REGISTRY_TIMEOUT)
        .send()
        .await
        .map_err(|_| unreachable())?;
    if !response.status().is_success() {
        return Err(unreachable());
    }
    let mut body = Vec::new();
    let mut chunks = response.bytes_stream();
    while let Some(chunk) = chunks.next().await {
        body.extend_from_slice(&chunk.map_err(|_| unreachable())?);
        if body.len() > MAX_REGISTRY_BYTES {
            return Err(CoreError::EngineUnavailable(
                "The ACP registry answered with too much.".into(),
            ));
        }
    }
    let registry = serde_json::from_slice(&body).map_err(|_| {
        CoreError::EngineUnavailable("The ACP registry sent something unreadable.".into())
    })?;
    Ok(parse_agents(registry))
}

pub(super) async fn cached_registry_agents(
    http: &reqwest::Client,
    url: &str,
) -> Result<Vec<Agent>> {
    if let Some(fresh) = REGISTRY_CACHE.get_fresh(url, Instant::now()) {
        return Ok(fresh);
    }
    match fetch_registry_agents(http, url).await {
        Ok(agents) => {
            REGISTRY_CACHE.put(url, agents.clone(), Instant::now());
            Ok(agents)
        }
        Err(error) => {
            if let Some(stale) = REGISTRY_CACHE.get_stale(url, Instant::now()) {
                return Ok(stale);
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod auth_tests;
#[cfg(test)]
mod tests;
