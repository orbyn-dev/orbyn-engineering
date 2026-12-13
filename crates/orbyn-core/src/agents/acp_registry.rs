//! The public ACP registry: finding agents and installing one as a custom engine,
//! with no account and no credential. Agents sign in through their own commands. Reading
//! the registry and installing happen only when asked. The registry is someone else's
//! file, so an entry that does not parse is left out, names that reach a path are
//! checked, and a binary runs only if its archive matches the digest the entry gives.
//! An `npx` or `uvx` agent installs nothing here: the tool fetches it on first run.

use std::collections::HashMap;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use flate2::read::GzDecoder;
use futures_util::StreamExt;
use orbyn_contracts::{
    AcpRegistryEntry, CustomEngine, EngineStatus, EngineTier, EngineUpdateProgress, InstallKind,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::process::Command;

use crate::agents::engines::Finish;
use crate::agents::engines::outcomes::{Attempt, Ran, hide};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::host::process::resolve;
use crate::store::AuditRecord;
use crate::util::new_id;

pub const REGISTRY_URL: &str =
    "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";
const MAX_REGISTRY_BYTES: usize = 8 * 1024 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
const REGISTRY_TIMEOUT: Duration = Duration::from_secs(15);
const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(300);
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_ENTRIES: usize = 200;
const MAX_ARGS: usize = 64;
const AGENTS_DIR: &str = "acp-agents";
const REGISTRY_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const REGISTRY_STALE_TTL: Duration = Duration::from_secs(60 * 60);
const MAX_REGISTRY_CACHE_URLS: usize = 32;
const MAX_ARCHIVE_ENTRIES: usize = 100_000;
const MAX_ZIP_CENTRAL_DIR_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone)]
struct CachedRegistry {
    agents: Vec<Agent>,
    fetched_at: Instant,
}

#[derive(Default)]
struct RegistryCache {
    entries: std::sync::Mutex<HashMap<String, CachedRegistry>>,
}

impl RegistryCache {
    fn get_fresh(&self, url: &str, now: Instant) -> Option<Vec<Agent>> {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = entries.get(url)?;
        (now.saturating_duration_since(entry.fetched_at) < REGISTRY_CACHE_TTL)
            .then(|| entry.agents.clone())
    }

    fn get_stale(&self, url: &str, now: Instant) -> Option<Vec<Agent>> {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = entries.get(url)?;
        (now.saturating_duration_since(entry.fetched_at) <= REGISTRY_STALE_TTL)
            .then(|| entry.agents.clone())
    }

    fn put(&self, url: &str, agents: Vec<Agent>, now: Instant) {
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

static REGISTRY_CACHE: LazyLock<RegistryCache> = LazyLock::new(RegistryCache::default);

#[derive(Clone, Debug, Default, Deserialize)]
struct Registry {
    #[serde(default)]
    agents: Vec<serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize)]
struct Agent {
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    distribution: Distribution,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Distribution {
    #[serde(default)]
    binary: std::collections::BTreeMap<String, BinaryTarget>,
    npx: Option<Package>,
    uvx: Option<Package>,
}

#[derive(Clone, Debug, Deserialize)]
struct BinaryTarget {
    archive: String,
    cmd: String,
    sha256: Option<String>,
    #[serde(default)]
    args: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct Package {
    package: String,
    #[serde(default)]
    args: Vec<String>,
}

/// One folder name: nothing that could climb out of where it is put.
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte))
}

/// A package name for `npx` or `uvx`, which must not read as one of their flags.
fn safe_package(package: &str) -> bool {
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

fn binary_target(agent: &Agent) -> Option<&BinaryTarget> {
    platform_candidates()
        .into_iter()
        .find_map(|key| agent.distribution.binary.get(&key))
}

/// Only entries that parse and whose names are safe. One bad entry costs itself.
fn parse_agents(registry: Registry) -> Vec<Agent> {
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
fn installable(agent: &Agent) -> Vec<&'static str> {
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

fn engine_id(agent: &str) -> String {
    format!("acp-{agent}")
}

/// Maps an ACP registry agent id to the matching built-in known engine id, if any.
pub(crate) fn built_in_engine_for_registry_agent(agent_id: &str) -> Option<&'static str> {
    match agent_id {
        "gemini" | "gemini-cli" => Some("gemini"),
        other => crate::agents::engines::known::known_engine(other).map(|known| known.id),
    }
}

fn resolved_registry_engine(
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
fn launch_line(agent: &Agent, chosen: &str) -> String {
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
fn fetchable(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    match parsed.scheme() {
        "https" => true,
        "http" => matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")),
        _ => false,
    }
}

/// A relative command inside the install folder.
fn command_path(root: &Path, cmd: &str) -> Result<PathBuf> {
    let refused = || CoreError::Unsupported("That agent's command is not inside its files.".into());
    let relative = Path::new(cmd);
    let plain = relative
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    if !plain {
        return Err(refused());
    }
    let full = crate::util::canonicalize(&root.join(relative)).map_err(|_| refused())?;
    let base = crate::util::canonicalize(root)?;
    if !full.starts_with(&base) || !full.is_file() {
        return Err(refused());
    }
    Ok(full)
}

/// Fails if anything extracted is a link leading out, so a bad archive cannot aim the
/// install at another file.
fn check_tree(root: &Path) -> Result<()> {
    let base = crate::util::canonicalize(root)?;
    let mut folders = vec![base.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                let target = crate::util::canonicalize(&entry.path());
                if !target.is_ok_and(|target| target.starts_with(&base)) {
                    return Err(CoreError::Unsupported(
                        "That archive holds a link out of its own folder.".into(),
                    ));
                }
            } else if kind.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    Ok(())
}

fn unsafe_archive_error() -> CoreError {
    CoreError::Unsupported("That agent's archive contains an unsafe path.".into())
}

fn validate_archive_entry_name(name: &str) -> Result<()> {
    if name.is_empty() || name.contains('\0') || name.starts_with('/') || name.starts_with('\\') {
        return Err(unsafe_archive_error());
    }
    let bytes = name.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(unsafe_archive_error());
    }
    if name.split(['/', '\\']).any(|segment| segment == "..") {
        return Err(unsafe_archive_error());
    }
    if Path::new(name).components().any(|component| {
        matches!(
            component,
            Component::Prefix(_) | Component::RootDir | Component::ParentDir
        )
    }) {
        return Err(unsafe_archive_error());
    }
    Ok(())
}

fn validate_tar_gz_entries(archive: &Path) -> Result<()> {
    let file = std::fs::File::open(archive)?;
    let decoder = GzDecoder::new(BufReader::new(file));
    let mut tar = tar::Archive::new(decoder);
    let entries = tar.entries().map_err(|_| {
        CoreError::EngineUnavailable("That agent's archive could not be read.".into())
    })?;
    for (count, entry) in entries.enumerate() {
        if count >= MAX_ARCHIVE_ENTRIES {
            return Err(CoreError::Unsupported(
                "That agent's archive has too many entries.".into(),
            ));
        }
        let entry = entry.map_err(|_| {
            CoreError::EngineUnavailable("That agent's archive could not be read.".into())
        })?;
        let path_bytes = entry.path_bytes();
        let name = std::str::from_utf8(&path_bytes).map_err(|_| unsafe_archive_error())?;
        validate_archive_entry_name(name)?;
        if entry.header().entry_type().is_hard_link()
            && let Some(link_bytes) = entry.link_name_bytes()
        {
            let link = std::str::from_utf8(&link_bytes).map_err(|_| unsafe_archive_error())?;
            validate_archive_entry_name(link)?;
        }
    }
    Ok(())
}

fn zip_entry_names(archive: &Path) -> Result<Vec<String>> {
    let invalid = || CoreError::EngineUnavailable("That agent's archive could not be read.".into());
    let mut file = std::fs::File::open(archive)?;
    let file_len = file.metadata()?.len();
    if file_len < 22 {
        return Err(invalid());
    }
    let tail_len = usize::try_from(file_len.min(22 + 65_535)).unwrap_or(22 + 65_535);
    file.seek(SeekFrom::Start(file_len - tail_len as u64))?;
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail)?;

    let eocd_pos = (0..=tail.len().saturating_sub(22))
        .rev()
        .find(|&pos| {
            &tail[pos..pos + 4] == b"PK\x05\x06"
                && usize::from(u16::from_le_bytes([tail[pos + 20], tail[pos + 21]]))
                    == tail.len() - pos - 22
        })
        .ok_or_else(invalid)?;

    let total_entries = u16::from_le_bytes([tail[eocd_pos + 10], tail[eocd_pos + 11]]);
    let cd_size = u32::from_le_bytes([
        tail[eocd_pos + 12],
        tail[eocd_pos + 13],
        tail[eocd_pos + 14],
        tail[eocd_pos + 15],
    ]);
    let cd_offset = u32::from_le_bytes([
        tail[eocd_pos + 16],
        tail[eocd_pos + 17],
        tail[eocd_pos + 18],
        tail[eocd_pos + 19],
    ]);
    if total_entries == u16::MAX || cd_size == u32::MAX || cd_offset == u32::MAX {
        return Err(CoreError::Unsupported(
            "That agent's archive format is not supported.".into(),
        ));
    }
    let cd_size_usize = usize::try_from(cd_size).map_err(|_| invalid())?;
    if cd_size_usize > MAX_ZIP_CENTRAL_DIR_BYTES
        || u64::from(cd_offset)
            .checked_add(u64::from(cd_size))
            .is_none_or(|end| end > file_len)
    {
        return Err(invalid());
    }

    file.seek(SeekFrom::Start(u64::from(cd_offset)))?;
    let mut cd = vec![0u8; cd_size_usize];
    file.read_exact(&mut cd)?;

    let mut names = Vec::with_capacity(usize::from(total_entries));
    let mut cursor = 0usize;
    for _ in 0..total_entries {
        if cursor + 46 > cd.len() || &cd[cursor..cursor + 4] != b"PK\x01\x02" {
            return Err(invalid());
        }
        let name_len = usize::from(u16::from_le_bytes([cd[cursor + 28], cd[cursor + 29]]));
        let extra_len = usize::from(u16::from_le_bytes([cd[cursor + 30], cd[cursor + 31]]));
        let comment_len = usize::from(u16::from_le_bytes([cd[cursor + 32], cd[cursor + 33]]));
        let name_start = cursor + 46;
        let next = name_start
            .checked_add(name_len)
            .and_then(|v| v.checked_add(extra_len))
            .and_then(|v| v.checked_add(comment_len))
            .ok_or_else(invalid)?;
        if next > cd.len() {
            return Err(invalid());
        }
        let name = std::str::from_utf8(&cd[name_start..name_start + name_len])
            .map_err(|_| unsafe_archive_error())?;
        names.push(name.to_owned());
        cursor = next;
    }
    Ok(names)
}

fn validate_zip_entries(archive: &Path) -> Result<()> {
    for name in zip_entry_names(archive)? {
        validate_archive_entry_name(&name)?;
    }
    Ok(())
}

async fn validate_archive(archive: &Path, lower_name: &str) -> Result<()> {
    if lower_name.ends_with(".tar.gz") || lower_name.ends_with(".tgz") {
        let archive = archive.to_path_buf();
        return tokio::task::spawn_blocking(move || validate_tar_gz_entries(&archive))
            .await
            .map_err(|_| CoreError::Internal("Archive check failed.".into()))?;
    }
    if lower_name.ends_with(".zip") {
        let archive = archive.to_path_buf();
        return tokio::task::spawn_blocking(move || validate_zip_entries(&archive))
            .await
            .map_err(|_| CoreError::Internal("Archive check failed.".into()))?;
    }
    if lower_name.ends_with(".tar.bz2") || lower_name.ends_with(".tbz2") {
        let mut command = Command::new("tar");
        command.arg("-tf").arg(archive);
        crate::host::child_env::for_tool(command.as_std_mut());
        command.kill_on_drop(true);
        let output = tokio::time::timeout(EXTRACT_TIMEOUT, command.output())
            .await
            .map_err(|_| {
                CoreError::EngineUnavailable(
                    "Inspecting that agent's archive took too long.".into(),
                )
            })??;
        if !output.status.success() {
            return Err(CoreError::EngineUnavailable(
                "That agent's archive could not be read.".into(),
            ));
        }
        for (count, line) in String::from_utf8_lossy(&output.stdout).lines().enumerate() {
            if count >= MAX_ARCHIVE_ENTRIES {
                return Err(CoreError::Unsupported(
                    "That agent's archive has too many entries.".into(),
                ));
            }
            let entry = line.trim_end_matches('\r');
            if !entry.is_empty() {
                validate_archive_entry_name(entry)?;
            }
        }
    }
    Ok(())
}

/// `tar` reads every form on macOS and Windows, and refuses `..` in names by default.
/// GNU `tar` has no zip, so Linux uses `unzip` for those.
async fn extract(archive: &Path, name: &str, into: &Path) -> Result<()> {
    let lower = name.to_ascii_lowercase();
    let zip = lower.ends_with(".zip");
    let packed = zip
        || [".tar.gz", ".tgz", ".tar.bz2", ".tbz2"]
            .iter()
            .any(|end| lower.ends_with(end));
    if !packed {
        validate_archive_entry_name(name)?;
        let target = into.join(name);
        std::fs::rename(archive, target)?;
        return Ok(());
    }
    validate_archive(archive, &lower).await?;
    let mut command = if zip && cfg!(target_os = "linux") {
        let mut unzip = Command::new("unzip");
        unzip.arg("-q").arg(archive).arg("-d").arg(into);
        unzip
    } else {
        let mut tar = Command::new("tar");
        tar.arg("-xf").arg(archive).arg("-C").arg(into);
        tar
    };
    crate::host::child_env::for_tool(command.as_std_mut());
    command.kill_on_drop(true);
    let run = command.output();
    let finished = tokio::time::timeout(EXTRACT_TIMEOUT, run)
        .await
        .map_err(|_| {
            CoreError::EngineUnavailable("Unpacking that agent took too long.".into())
        })??;
    if !finished.status.success() {
        return Err(CoreError::EngineUnavailable(
            "That agent's archive could not be unpacked.".into(),
        ));
    }
    let _ = std::fs::remove_file(archive);
    Ok(())
}

fn make_runnable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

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

fn rank_agents(mut agents: Vec<Agent>, query: &str) -> Vec<Agent> {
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

async fn fetch_registry_agents(http: &reqwest::Client, url: &str) -> Result<Vec<Agent>> {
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

impl Core {
    async fn registry_agents(&self) -> Result<Vec<Agent>> {
        let url = &self.config.acp_registry_url;
        if !fetchable(url) {
            return Err(CoreError::Invalid(
                "The ACP registry URL is not usable.".into(),
            ));
        }
        let now = Instant::now();
        if let Some(fresh) = REGISTRY_CACHE.get_fresh(url, now) {
            return Ok(fresh);
        }
        match fetch_registry_agents(&self.http, url).await {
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

    /// Agents matching every word of `query`, by name, id or description.
    pub async fn search_acp_registry(&self, query: &str) -> Result<Vec<AcpRegistryEntry>> {
        let engines = self.store.list_custom_engines()?;
        let agents = rank_agents(self.registry_agents().await?, query);
        Ok(agents
            .into_iter()
            .map(|agent| {
                let engine = resolved_registry_engine(&agent.id, &engines, |id| {
                    crate::agents::engines::known::known_engine(id)
                        .is_some_and(crate::agents::engines::known::KnownEngine::is_installed)
                });
                AcpRegistryEntry {
                    installable: installable(&agent).into_iter().map(str::to_owned).collect(),
                    engine,
                    id: agent.id,
                    name: agent.name,
                    version: agent.version,
                    description: agent.description,
                }
            })
            .collect())
    }

    async fn fetch_archive(&self, url: &str, to: &Path, digest: &str) -> Result<()> {
        if !fetchable(url) {
            return Err(CoreError::Unsupported(
                "That agent's archive is not on https.".into(),
            ));
        }
        let failed =
            || CoreError::EngineUnavailable("That agent's archive could not be downloaded.".into());
        let response = self
            .http
            .get(url)
            .timeout(ARCHIVE_TIMEOUT)
            .send()
            .await
            .map_err(|_| failed())?;
        if !response.status().is_success() {
            return Err(failed());
        }
        let mut file = tokio::fs::File::create(to).await?;
        let (mut hasher, mut size) = (Sha256::new(), 0u64);
        let mut chunks = response.bytes_stream();
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk.map_err(|_| failed())?;
            size += chunk.len() as u64;
            if size > MAX_ARCHIVE_BYTES {
                return Err(CoreError::Unsupported(
                    "That agent's archive is too large.".into(),
                ));
            }
            hasher.update(&chunk);
            tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await?;
        }
        tokio::io::AsyncWriteExt::flush(&mut file).await?;
        if !crate::util::hex(&hasher.finalize()).eq_ignore_ascii_case(digest) {
            return Err(CoreError::Unsupported(
                "That agent's archive does not match its digest, so it was not installed.".into(),
            ));
        }
        Ok(())
    }

    /// Downloads, checks and unpacks into a staging folder, which becomes the install
    /// only once everything passed. Returns the command and its arguments.
    async fn install_binary(&self, agent: &Agent) -> Result<(String, Vec<String>)> {
        let target = binary_target(agent)
            .ok_or_else(|| CoreError::Unsupported("No build for this machine.".into()))?;
        let digest = target.sha256.as_deref().ok_or_else(|| {
            CoreError::Unsupported("That build gives no digest, so it cannot be checked.".into())
        })?;
        let parent = self.config.data_dir.join(AGENTS_DIR).join(&agent.id);
        std::fs::create_dir_all(&parent)?;
        let staging = parent.join(format!(".staging-{}", new_id()));
        std::fs::create_dir_all(&staging)?;
        let done = self.unpack(target, digest, &staging).await;
        let installed = done.and_then(|()| {
            let final_dir = parent.join(&agent.version);
            if final_dir.exists() {
                std::fs::remove_dir_all(&final_dir)?;
            }
            std::fs::rename(&staging, &final_dir)?;
            let command = command_path(&final_dir, &target.cmd)?;
            make_runnable(&command)?;
            Ok(command.to_string_lossy().into_owned())
        });
        match installed {
            Ok(command) => Ok((command, target.args.clone())),
            Err(error) => {
                let _ = std::fs::remove_dir_all(&staging);
                Err(error)
            }
        }
    }

    async fn unpack(&self, target: &BinaryTarget, digest: &str, staging: &Path) -> Result<()> {
        let name = reqwest::Url::parse(&target.archive)
            .ok()
            .and_then(|url| url.path_segments()?.next_back().map(str::to_owned))
            .filter(|name| safe_name(name))
            .unwrap_or_else(|| "agent.bin".to_owned());
        // Outside the staging folder's tree, so `check_tree` sees only what it unpacked.
        let archive = staging.with_extension(format!("{}.download", new_id()));
        let fetched = self.fetch_archive(&target.archive, &archive, digest).await;
        let unpacked = match fetched {
            Ok(()) => extract(&archive, &name, staging).await,
            Err(error) => Err(error),
        };
        let _ = std::fs::remove_file(&archive);
        unpacked?;
        check_tree(staging)?;
        command_path(staging, &target.cmd).map(|_| ())
    }

    /// Makes a registry agent a custom engine. It starts with no credential: an agent
    /// that needs a login says so when run, and that login stays its own.
    pub async fn install_acp_agent(
        &self,
        id: &str,
        distribution: Option<&str>,
        actor: &str,
    ) -> Result<EngineStatus> {
        let agent = self
            .registry_agents()
            .await?
            .into_iter()
            .find(|agent| agent.id == id)
            .ok_or_else(|| CoreError::NotFound("agent".into()))?;
        if let Some(known_id) = built_in_engine_for_registry_agent(&agent.id) {
            let in_custom = self
                .store
                .list_custom_engines()?
                .iter()
                .any(|engine| engine.id == known_id);
            let installed = crate::agents::engines::known::known_engine(known_id)
                .is_some_and(crate::agents::engines::known::KnownEngine::is_installed);
            if in_custom || installed {
                return self.engines.status(known_id).await;
            }
        }
        let usable = installable(&agent);
        let chosen = match distribution {
            Some(wanted) => usable.iter().copied().find(|kind| *kind == wanted),
            None => usable.first().copied(),
        }
        .ok_or_else(|| {
            CoreError::Unsupported("This machine cannot install that agent that way.".into())
        })?;
        let engine = engine_id(&agent.id);
        // One install of an agent at a time, and none while a thread runs on it: a reinstall
        // replaces the folder the run would be using. Both are refusals, not attempts.
        let lock = self.engines.installer_lock(&format!("acp:{}", agent.id));
        let Ok(_one_at_a_time) = lock.try_lock() else {
            return Err(CoreError::EngineBusy(engine));
        };
        if self.store.active_runs_for_engine(&engine)? > 0 {
            return Err(CoreError::EngineBusy(engine));
        }
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "acp.install".into(),
            target: agent.id.clone(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: serde_json::json!({ "version": agent.version, "distribution": chosen }),
        })?;
        let command = launch_line(&agent, chosen);
        // Anything that went wrong from here on is an attempt that failed, and is kept.
        let attempt = Attempt::begin(&engine, InstallKind::Install, Some(&command), None);
        self.engines.emit(EngineUpdateProgress::Started {
            engine: engine.clone(),
            command: hide(&command),
        });
        // A dropped request still ends the attempt, so nothing is left showing "installing".
        let mut finish = Finish {
            engines: &self.engines,
            id: engine.clone(),
            attempt: Some(attempt),
            sent: false,
        };
        let result = self.install_chosen(agent, chosen, actor).await;
        finish.sent = true;
        if let Some(attempt) = finish.attempt.take() {
            self.engines.keep_outcome(
                &attempt.finish(
                    &Ran::default(),
                    result.as_ref().err(),
                    result
                        .as_ref()
                        .ok()
                        .and_then(|status| status.version.clone()),
                ),
            );
        }
        self.engines.emit(EngineUpdateProgress::Finished {
            engine,
            version: result
                .as_ref()
                .ok()
                .and_then(|status| status.version.clone()),
            error: result
                .as_ref()
                .err()
                .map(|error| hide(&error.public_message())),
        });
        result
    }

    /// Fetches or registers what `chosen` names, and makes it a custom engine.
    async fn install_chosen(
        &self,
        agent: Agent,
        chosen: &str,
        actor: &str,
    ) -> Result<EngineStatus> {
        let (target, args) = match chosen {
            "binary" => self.install_binary(&agent).await?,
            tool => {
                let package = if tool == "npx" {
                    agent.distribution.npx.as_ref()
                } else {
                    agent.distribution.uvx.as_ref()
                }
                .ok_or_else(|| CoreError::Internal("A listed package vanished.".into()))?;
                if !safe_package(&package.package) {
                    return Err(CoreError::Unsupported(
                        "That agent's package name is not usable.".into(),
                    ));
                }
                let mut args = if tool == "npx" {
                    vec!["-y".to_owned()]
                } else {
                    Vec::new()
                };
                args.push(package.package.clone());
                args.extend(package.args.iter().cloned());
                (tool.to_owned(), args)
            }
        };
        if args.len() > MAX_ARGS {
            return Err(CoreError::Unsupported(
                "That agent has too many arguments.".into(),
            ));
        }
        let engine = CustomEngine {
            id: engine_id(&agent.id),
            name: agent.name,
            tier: EngineTier::Acp,
            target,
            args,
        };
        self.store.save_custom_engine(&engine, actor)?;
        self.engines.invalidate().await;
        self.engines.status(&engine.id).await
    }

    /// Removes the engine and any files it installed. Threads keep their history. Refused
    /// while a thread runs on it; a refusal is not an attempt and is not kept.
    pub async fn remove_acp_agent(&self, id: &str, actor: &str) -> Result<()> {
        if !safe_name(id) {
            return Err(CoreError::NotFound("agent".into()));
        }
        let engine = engine_id(id);
        if !self
            .store
            .list_custom_engines()?
            .iter()
            .any(|known| known.id == engine)
        {
            return Err(CoreError::NotFound("agent".into()));
        }
        self.remove_engine(&engine, actor, || {
            let files = self.config.data_dir.join(AGENTS_DIR).join(id);
            match std::fs::remove_dir_all(files) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            }
        })
        .await
    }

    /// Removes a custom engine from Orbyn's list. Its own sign-in and sessions stay with it.
    pub async fn remove_custom_engine(&self, id: &str, actor: &str) -> Result<()> {
        self.remove_engine(id, actor, || Ok(())).await
    }

    /// The one removal: the engine's row goes (refused in the same transaction while a thread
    /// runs on it), then `files`. The attempt is kept whichever way it ended, except a refusal
    /// or an engine that is not there, which are not attempts.
    async fn remove_engine(
        &self,
        engine: &str,
        actor: &str,
        files: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let attempt = Attempt::begin(engine, InstallKind::Remove, None, None);
        let result = async {
            self.store.delete_custom_engine(engine, actor)?;
            self.engines.invalidate().await;
            files()
        }
        .await;
        if !matches!(
            result,
            Err(CoreError::EngineBusy(_) | CoreError::NotFound(_))
        ) {
            self.engines.keep_outcome(&attempt.finish(
                &Ran::default(),
                result.as_ref().err(),
                None,
            ));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_that_reach_a_path_are_checked() {
        for bad in ["", ".", "..", "a/b", "a\\b", "../x", "a b", &"x".repeat(65)] {
            assert!(!safe_name(bad), "{bad}");
        }
        assert!(safe_name("agent-1.2.3+build"));
        for bad in ["-rf", "--registry=evil", "a b", "a;b", "$(x)"] {
            assert!(!safe_package(bad), "{bad}");
        }
        assert!(safe_package("@scope/agent@1.2.3"));
        assert!(safe_package("agent==1.2"));
    }

    #[test]
    fn a_bad_entry_costs_only_itself() {
        let registry = Registry {
            agents: vec![
                json!({ "id": "good", "name": "Good", "version": "1.0" }),
                json!({ "id": "no-name" }),
                json!({ "id": "../up", "name": "Up", "version": "1.0" }),
                json!({ "id": "bad-version", "name": "V", "version": "../../x" }),
                json!("nonsense"),
            ],
        };
        let agents = parse_agents(registry);
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].id, "good");
    }

    #[test]
    fn only_https_or_this_machine_is_fetched() {
        assert!(fetchable("https://example.com/a.tgz"));
        assert!(fetchable("http://127.0.0.1:9/a.tgz"));
        for bad in [
            "http://example.com/a",
            "file:///etc/passwd",
            "ftp://x/y",
            "nonsense",
        ] {
            assert!(!fetchable(bad), "{bad}");
        }
    }

    #[test]
    fn a_binary_without_a_digest_cannot_be_installed() {
        let key = platform_candidates().into_iter().next().unwrap();
        let agent: Agent = serde_json::from_value(json!({
            "id": "a", "name": "A", "version": "1",
            "distribution": { "binary": { key: { "archive": "https://x/a.tgz", "cmd": "a" } } },
        }))
        .unwrap();
        assert!(!installable(&agent).contains(&"binary"));
    }

    #[test]
    fn a_command_stays_inside_its_folder() {
        let dir = crate::testing::TempDir::new();
        std::fs::write(dir.path().join("agent"), "x").unwrap();
        assert!(command_path(dir.path(), "./agent").is_ok());
        for bad in ["../agent", "/bin/sh", "missing", "."] {
            assert!(command_path(dir.path(), bad).is_err(), "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_an_archive_is_refused() {
        let dir = crate::testing::TempDir::new();
        std::os::unix::fs::symlink("/etc/hosts", dir.path().join("agent")).unwrap();
        assert!(check_tree(dir.path()).is_err());
        assert!(command_path(dir.path(), "agent").is_err());
    }

    #[test]
    fn platform_candidates_include_musl_and_windows_arm64_fallbacks() {
        assert_eq!(
            platform_candidates_for("linux", "x86_64", true),
            vec!["linux-x86_64-musl", "linux-x86_64"]
        );
        assert_eq!(
            platform_candidates_for("linux", "aarch64", true),
            vec!["linux-aarch64-musl", "linux-aarch64"]
        );
        assert_eq!(
            platform_candidates_for("linux", "x86_64", false),
            vec!["linux-x86_64"]
        );
        assert_eq!(
            platform_candidates_for("windows", "aarch64", false),
            vec!["windows-aarch64", "windows-x86_64"]
        );
        assert_eq!(
            platform_candidates_for("macos", "aarch64", false),
            vec!["darwin-aarch64"]
        );
        assert!(platform_candidates_for("freebsd", "x86_64", false).is_empty());

        if let Some(fallback) = platform_candidates().into_iter().last() {
            let agent: Agent = serde_json::from_value(json!({
                "id": "a", "name": "A", "version": "1",
                "distribution": {
                    "binary": {
                        fallback: {
                            "archive": "https://example.com/agent.tgz",
                            "cmd": "agent",
                            "sha256": "deadbeef"
                        }
                    }
                },
            }))
            .unwrap();
            assert!(installable(&agent).contains(&"binary"));
            assert_eq!(
                launch_line(&agent, "binary"),
                "Download and verify https://example.com/agent.tgz"
            );
        }
    }

    #[test]
    fn search_ranking_orders_exact_prefix_word_substring_then_id() {
        let make = |id: &str, name: &str, description: &str| Agent {
            id: id.into(),
            name: name.into(),
            version: "1.0.0".into(),
            description: description.into(),
            distribution: Distribution::default(),
        };
        let ranked = rank_agents(
            vec![
                make("supercodexing", "Supercodexing", "substring match"),
                make("my-codex-b", "My Codex B", "word match b"),
                make("my-codex-a", "My Codex A", "word match a"),
                make("codex-cli", "Codex CLI", "prefix match"),
                make("codex", "Codex", "exact match"),
                make("unrelated", "Other", "no match"),
            ],
            "codex",
        );
        let ids: Vec<&str> = ranked.iter().map(|agent| agent.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "codex",
                "codex-cli",
                "my-codex-a",
                "my-codex-b",
                "supercodexing"
            ]
        );
    }

    #[test]
    fn registry_cache_respects_fresh_ttl_and_stale_window() {
        let cache = RegistryCache::default();
        let url = "https://example.test/registry.json";
        let t0 = Instant::now();
        let sample = vec![Agent {
            id: "alpha".into(),
            name: "Alpha".into(),
            version: "1.0.0".into(),
            description: String::new(),
            distribution: Distribution::default(),
        }];
        cache.put(url, sample, t0);

        let before_ttl = t0 + REGISTRY_CACHE_TTL - Duration::from_secs(1);
        assert_eq!(cache.get_fresh(url, before_ttl).unwrap().len(), 1);

        let after_ttl = t0 + REGISTRY_CACHE_TTL + Duration::from_secs(1);
        assert!(cache.get_fresh(url, after_ttl).is_none());
        assert_eq!(cache.get_stale(url, after_ttl).unwrap().len(), 1);

        let after_stale = t0 + REGISTRY_STALE_TTL + Duration::from_secs(1);
        assert!(cache.get_stale(url, after_stale).is_none());
    }

    #[tokio::test]
    async fn registry_agents_cache_serves_fresh_hit_and_stale_fallback_on_error() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let hits = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_hits = hits.clone();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;
                let n = server_hits.fetch_add(1, Ordering::SeqCst);
                let body =
                    r#"{"agents":[{"id":"cached-agent","name":"Cached","version":"1.0.0"}]}"#;
                let reply = if n == 0 {
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                        body.len()
                    )
                } else {
                    "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n".to_owned()
                };
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });

        let dir = crate::testing::TempDir::new();
        let mut config =
            crate::app::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        let url = format!("http://{addr}/registry.json");
        config.acp_registry_url = url.clone();
        let core = Core::open(config).unwrap();

        let first = core.search_acp_registry("").await.unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // Fresh cache hit does not hit the server again.
        let second = core.search_acp_registry("").await.unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // Expire fresh TTL (keeping within 1h stale window): server returns 503 -> stale fallback succeeds.
        {
            let mut entries = REGISTRY_CACHE
                .entries
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(entry) = entries.get_mut(&url)
                && let Some(aged) =
                    Instant::now().checked_sub(REGISTRY_CACHE_TTL + Duration::from_secs(5))
            {
                entry.fetched_at = aged;
            } else {
                // On systems with very low uptime, Instant::now() - 305s would underflow; skip the aged test part cleanly.
                server.abort();
                return;
            }
        }
        let stale = core.search_acp_registry("").await.unwrap();
        assert_eq!(stale.len(), 1);
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        server.abort();
    }

    fn build_raw_tar_gz(entry_name: &str, payload: &[u8]) -> Vec<u8> {
        let mut header = [0u8; 512];
        let name_bytes = entry_name.as_bytes();
        header[..name_bytes.len()].copy_from_slice(name_bytes);
        header[100..108].copy_from_slice(b"0000644\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        let size_octal = format!("{:011o}\0", payload.len());
        header[124..136].copy_from_slice(size_octal.as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[148..156].copy_from_slice(b"        ");
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let cksum: u32 = header.iter().map(|&b| u32::from(b)).sum();
        let cksum_field = format!("{cksum:06o}\0 ");
        header[148..156].copy_from_slice(cksum_field.as_bytes());

        let mut tar_bytes = Vec::new();
        tar_bytes.extend_from_slice(&header);
        tar_bytes.extend_from_slice(payload);
        let pad = (512 - (payload.len() % 512)) % 512;
        tar_bytes.extend(std::iter::repeat_n(0u8, pad));
        tar_bytes.extend(std::iter::repeat_n(0u8, 1024));

        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar_bytes).unwrap();
        gz.finish().unwrap()
    }

    fn build_raw_zip(entry_name: &str, payload: &[u8]) -> Vec<u8> {
        let name = entry_name.as_bytes();
        let name_len = u16::try_from(name.len()).unwrap();
        let payload_len = u32::try_from(payload.len()).unwrap();
        let mut out = Vec::new();
        // Local file header
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method: store
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&0u32.to_le_bytes()); // crc32 (unused by entry scanner)
        out.extend_from_slice(&payload_len.to_le_bytes()); // compressed
        out.extend_from_slice(&payload_len.to_le_bytes()); // uncompressed
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name);
        out.extend_from_slice(payload);

        let cd_offset = u32::try_from(out.len()).unwrap();
        // Central directory header
        out.extend_from_slice(b"PK\x01\x02");
        out.extend_from_slice(&20u16.to_le_bytes()); // version made by
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&0u32.to_le_bytes()); // crc32
        out.extend_from_slice(&payload_len.to_le_bytes());
        out.extend_from_slice(&payload_len.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out.extend_from_slice(&0u16.to_le_bytes()); // disk number
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // local header offset
        out.extend_from_slice(name);

        let cd_size = u32::try_from(out.len()).unwrap() - cd_offset;
        // EOCD
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&0u16.to_le_bytes()); // cd disk
        out.extend_from_slice(&1u16.to_le_bytes()); // entries on disk
        out.extend_from_slice(&1u16.to_le_bytes()); // total entries
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out
    }

    #[tokio::test]
    async fn pre_extract_guard_rejects_traversal_and_absolute_entries_before_staging() {
        for bad in [
            "../escape",
            "sub/../../escape",
            "/etc/passwd",
            "C:\\evil.exe",
        ] {
            assert!(validate_archive_entry_name(bad).is_err(), "{bad}");

            let dir = crate::testing::TempDir::new();
            let staging = dir.path().join("staging");
            std::fs::create_dir_all(&staging).unwrap();

            let tgz = dir.path().join("bad.tar.gz");
            std::fs::write(&tgz, build_raw_tar_gz(bad, b"x")).unwrap();
            assert!(extract(&tgz, "bad.tar.gz", &staging).await.is_err());
            assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);

            let zip = dir.path().join("bad.zip");
            std::fs::write(&zip, build_raw_zip(bad, b"x")).unwrap();
            assert!(extract(&zip, "bad.zip", &staging).await.is_err());
            assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);
        }

        let dir = crate::testing::TempDir::new();
        let staging = dir.path().join("staging");
        std::fs::create_dir_all(&staging).unwrap();
        let good_tgz = dir.path().join("good.tar.gz");
        std::fs::write(&good_tgz, build_raw_tar_gz("bin/agent", b"ok")).unwrap();
        extract(&good_tgz, "good.tar.gz", &staging).await.unwrap();
        assert!(staging.join("bin/agent").is_file());
    }

    #[test]
    fn registry_agent_maps_and_dedups_built_in_engines() {
        assert_eq!(built_in_engine_for_registry_agent("gemini"), Some("gemini"));
        assert_eq!(
            built_in_engine_for_registry_agent("gemini-cli"),
            Some("gemini")
        );
        assert_eq!(built_in_engine_for_registry_agent("kiro"), Some("kiro"));
        assert_eq!(built_in_engine_for_registry_agent("unknown-agent"), None);

        let acp_gemini = CustomEngine {
            id: "acp-gemini".into(),
            name: "Gemini".into(),
            tier: EngineTier::Acp,
            target: "npx".into(),
            args: vec!["-y".into(), "@google/gemini-cli".into(), "--acp".into()],
        };
        let custom_gemini = CustomEngine {
            id: "gemini".into(),
            name: "Gemini".into(),
            tier: EngineTier::Acp,
            target: "gemini".into(),
            args: vec!["--acp".into()],
        };

        assert_eq!(
            resolved_registry_engine("gemini-cli", &[], |id| id == "gemini").as_deref(),
            Some("gemini")
        );
        assert_eq!(
            resolved_registry_engine("gemini", std::slice::from_ref(&acp_gemini), |id| {
                id == "gemini"
            })
            .as_deref(),
            Some("gemini")
        );
        assert_eq!(
            resolved_registry_engine("gemini", std::slice::from_ref(&acp_gemini), |_| false)
                .as_deref(),
            Some("acp-gemini")
        );
        assert_eq!(
            resolved_registry_engine("gemini-cli", &[custom_gemini], |_| false).as_deref(),
            Some("gemini")
        );
        assert_eq!(resolved_registry_engine("gemini", &[], |_| false), None);
    }

    #[tokio::test]
    async fn install_acp_agent_returns_existing_built_in_without_duplicate_custom_entry() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let body = r#"{"agents":[{"id":"gemini-cli","name":"Gemini CLI","version":"0.20.0","distribution":{"npx":{"package":"@google/gemini-cli","args":["--acp"]}}}]}"#;
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });

        let dir = crate::testing::TempDir::new();
        let mut config =
            crate::app::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.acp_registry_url = format!("http://{addr}/registry.json");
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        core.store
            .save_custom_engine(
                &CustomEngine {
                    id: "gemini".into(),
                    name: "Gemini".into(),
                    tier: EngineTier::Acp,
                    target: "gemini".into(),
                    args: vec!["--acp".into()],
                },
                "tester",
            )
            .unwrap();

        let entries = core.search_acp_registry("gemini").await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].engine.as_deref(), Some("gemini"));

        let status = core
            .install_acp_agent("gemini-cli", None, "tester")
            .await
            .unwrap();
        assert_eq!(status.id, "gemini");
        let custom_ids: Vec<String> = core
            .store
            .list_custom_engines()
            .unwrap()
            .into_iter()
            .map(|engine| engine.id)
            .collect();
        assert_eq!(custom_ids, vec!["gemini"]);
        server.abort();
    }
}
