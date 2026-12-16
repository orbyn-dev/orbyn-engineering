//! A local metadata index of the skills library and the device-local skills area.
//!
//! The index is built outside the chat render path from the library catalog and the
//! device area, and published as one complete immutable snapshot. Search and discovery
//! read the snapshot; file metadata is checked before a lookup, and only a changed
//! library is rescanned. A failed scan keeps the previous good snapshot. A partial scan
//! carries forward a previously known entry and reports the inventory as incomplete
//! instead of treating the failed read as a confirmed removal.
//!
//! Every entry records its origin, stable identity (origin + name), relative path,
//! description digest, body digest and the digests of the files beside its SKILL.md, so
//! an assignment can pin source, path and content rather than a name alone.
//!
//! Optional discovery is bounded: a rendered catalog carries at most
//! DISCOVERY_MAX_SUGGESTIONS suggestions and DISCOVERY_MAX_TOKENS tokens, whichever
//! binds first. With no tokenizer, each rendered byte is counted as at most half a
//! token (CONSERVATIVE_BYTES_PER_TOKEN), including JSON formatting and page metadata.
//! Entries left out stay reachable through pagination.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::SystemTime;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::Result;
use crate::tools::local_skills::{LocalSkills, MAX_SKILL_BYTES};
use crate::tools::skills::parse_frontmatter;
use crate::util::sha256_hex;

/// Most suggestions one rendered catalog page may carry.
pub const DISCOVERY_MAX_SUGGESTIONS: usize = 8;
/// Largest rendered catalog, in conservative token units.
pub const DISCOVERY_MAX_TOKENS: usize = 1_000;
/// With no tokenizer, one token is counted as at most this many rendered bytes. The
/// bound is deliberately below the common four-bytes-per-token heuristic.
pub const CONSERVATIVE_BYTES_PER_TOKEN: usize = 2;
/// Files beside SKILL.md hashed for a versioned identity.
const MAX_REFERENCED_FILES: usize = 128;
/// Largest referenced file whose digest is tracked.
const MAX_REFERENCED_BYTES: u64 = 4 * 1024 * 1024;
/// Longest skill name the index records as a path component.
const MAX_NAME_BYTES: usize = 255;

/// Where a skill came from. A library name always wins over a device name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SkillOrigin {
    Library,
    Device,
}

impl SkillOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::Device => "device",
        }
    }
}

/// One tracked file beside a skill's SKILL.md, relative to the skill folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillFileDigest {
    pub relative_path: String,
    pub digest: String,
    pub bytes: u64,
}

/// The metadata a discovery result exposes for one skill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoverySkill {
    pub name: String,
    pub origin: SkillOrigin,
    pub path: String,
    pub category: Option<String>,
    pub description: String,
    pub description_digest: String,
    pub body_digest: String,
    pub body_bytes: u64,
    pub referenced_files: Vec<SkillFileDigest>,
}

impl DiscoverySkill {
    /// Stable identity: the same skill name under a different origin is a different skill.
    pub fn identity(&self) -> String {
        format!("{}:{}", self.origin.as_str(), self.name)
    }
}

/// A validated entry in the index.
#[derive(Clone, Debug)]
pub struct IndexedSkill {
    pub name: String,
    pub origin: SkillOrigin,
    /// Relative path shown to callers: skills/<name>/SKILL.md or skills-local/<name>/SKILL.md.
    pub path: String,
    /// Skill folder relative to its origin root: skills/<name> for the library,
    /// <name> under skills-local.
    pub folder: String,
    pub category: Option<String>,
    pub description: String,
    pub description_digest: String,
    pub body_digest: String,
    pub body_bytes: u64,
    pub referenced_files: Vec<SkillFileDigest>,
}

impl IndexedSkill {
    pub fn identity(&self) -> String {
        format!("{}:{}", self.origin.as_str(), self.name)
    }

    pub fn discovery(&self) -> DiscoverySkill {
        DiscoverySkill {
            name: self.name.clone(),
            origin: self.origin,
            path: self.path.clone(),
            category: self.category.clone(),
            description: self.description.clone(),
            description_digest: self.description_digest.clone(),
            body_digest: self.body_digest.clone(),
            body_bytes: self.body_bytes,
            referenced_files: self.referenced_files.clone(),
        }
    }
}

/// A skill that could not be read in the latest scan. Never served as available.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillOmission {
    pub name: String,
    pub origin: SkillOrigin,
    pub reason: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

fn stamp(path: &Path) -> Option<FileStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        len: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

fn stamp_matches(path: &Path, expected: Option<FileStamp>) -> bool {
    let Some(expected) = expected else {
        return false;
    };
    // A filesystem without modification times cannot prove a file is unchanged.
    if expected.modified.is_none() {
        return false;
    }
    stamp(path) == Some(expected)
}

#[derive(Clone, Debug)]
struct Fingerprint {
    library_root: Option<PathBuf>,
    catalog: Option<(PathBuf, Option<FileStamp>)>,
    library_files: Vec<(PathBuf, Option<FileStamp>)>,
    local_readable: bool,
    local_names: Vec<String>,
    local_files: Vec<(PathBuf, Option<FileStamp>)>,
}

impl Fingerprint {
    fn matches(&self, library_root: Option<&Path>, local: &LocalSkills) -> bool {
        if self.library_root.as_deref() != library_root {
            return false;
        }
        if let Some((path, expected)) = &self.catalog {
            if !stamp_matches(path, *expected) {
                return false;
            }
        }
        if self
            .library_files
            .iter()
            .any(|(path, expected)| !stamp_matches(path, *expected))
        {
            return false;
        }
        let (readable, names) = local_names(local);
        if readable != self.local_readable || names != self.local_names {
            return false;
        }
        self.local_files
            .iter()
            .all(|(path, expected)| stamp_matches(path, *expected))
    }
}

/// One immutable, atomically published index snapshot.
#[derive(Clone, Debug)]
pub struct SkillIndex {
    /// Increases with every successful scan publication.
    pub generation: u64,
    /// False when any entry or referenced file could not be read (or the device area
    /// was unreadable). The snapshot is still usable, but callers must not treat an
    /// absent entry as a confirmed removal.
    pub complete: bool,
    pub entries: Vec<IndexedSkill>,
    /// Valid library names in catalog order, including entries that failed to scan:
    /// a same-named device skill never shadows one of these.
    listed_library: Vec<String>,
    pub omitted: Vec<SkillOmission>,
    /// Scans started for this store, cumulative.
    pub scans: u64,
    /// SKILL.md content reads, cumulative.
    pub body_reads: u64,
    /// Referenced file content reads, cumulative.
    pub referenced_reads: u64,
    fingerprint: Fingerprint,
}

impl SkillIndex {
    /// The one entry for name: a library entry always wins over a device entry.
    pub fn find(&self, name: &str) -> Option<&IndexedSkill> {
        self.entries
            .iter()
            .find(|entry| entry.origin == SkillOrigin::Library && entry.name == name)
            .or_else(|| {
                self.entries
                    .iter()
                    .find(|entry| entry.origin == SkillOrigin::Device && entry.name == name)
            })
    }

    /// Whether the library catalog currently lists name, even when its files could
    /// not be read in this scan.
    pub fn library_listed(&self, name: &str) -> bool {
        self.listed_library.iter().any(|listed| listed == name)
    }

    /// Every library name the catalog lists, in catalog order.
    pub fn library_names(&self) -> &[String] {
        &self.listed_library
    }

    /// A digest of the whole current inventory, for comparing assignments and showing a
    /// revision change once.
    pub fn inventory_digest(&self) -> String {
        let mut text = String::new();
        for entry in &self.entries {
            text.push_str(&entry.identity());
            text.push(':');
            text.push_str(&entry.body_digest);
            text.push(':');
            for file in &entry.referenced_files {
                text.push_str(&file.relative_path);
                text.push('=');
                text.push_str(&file.digest);
                text.push(',');
            }
            text.push('\n');
        }
        sha256_hex(text.as_bytes())
    }

    pub fn discovery_skills(&self) -> Vec<DiscoverySkill> {
        self.entries.iter().map(IndexedSkill::discovery).collect()
    }

    fn is_current(&self, library_root: Option<&Path>, local: &LocalSkills) -> bool {
        // An incomplete inventory is rescanned so a recovered read is picked up.
        self.complete && self.fingerprint.matches(library_root, local)
    }
}

/// The one index owner inside a SkillService. Concurrent callers share one scan; a scan
/// is published only after it completes.
#[derive(Default)]
pub struct SkillIndexStore {
    cached: RwLock<Option<Arc<SkillIndex>>>,
    scanning: Mutex<()>,
}

impl SkillIndexStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// The current index, rescanning only when file metadata changed or the last scan
    /// was incomplete.
    pub fn snapshot(
        &self,
        library_root: Option<&Path>,
        local: &LocalSkills,
    ) -> Result<Arc<SkillIndex>> {
        self.load(library_root, local, false)
    }

    /// Rescan even when metadata looks unchanged, for a recovery or digest mismatch.
    pub fn refresh(
        &self,
        library_root: Option<&Path>,
        local: &LocalSkills,
    ) -> Result<Arc<SkillIndex>> {
        self.load(library_root, local, true)
    }

    fn current(&self) -> Option<Arc<SkillIndex>> {
        self.cached
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn load(
        &self,
        library_root: Option<&Path>,
        local: &LocalSkills,
        force: bool,
    ) -> Result<Arc<SkillIndex>> {
        if !force
            && let Some(index) = self.current()
            && index.is_current(library_root, local)
        {
            return Ok(index);
        }
        let _scanning = self
            .scanning
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Another worker may have published while this one waited.
        if !force
            && let Some(index) = self.current()
            && index.is_current(library_root, local)
        {
            return Ok(index);
        }
        let previous = self.current();
        let scans = previous.as_ref().map_or(0, |index| index.scans) + 1;
        let body_reads = previous.as_ref().map_or(0, |index| index.body_reads);
        let referenced_reads = previous.as_ref().map_or(0, |index| index.referenced_reads);
        match build(
            library_root,
            local,
            previous.as_deref(),
            body_reads,
            referenced_reads,
        ) {
            Ok(built) => {
                let index = Arc::new(SkillIndex {
                    generation: previous.as_ref().map_or(1, |index| index.generation + 1),
                    complete: built.complete,
                    entries: built.entries,
                    listed_library: built.listed_library,
                    omitted: built.omitted,
                    scans,
                    body_reads: built.body_reads,
                    referenced_reads: built.referenced_reads,
                    fingerprint: built.fingerprint,
                });
                *self
                    .cached
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(index.clone());
                Ok(index)
            }
            Err(error) => match previous {
                Some(previous) => {
                    tracing::warn!(%error, "the skills index scan failed; keeping the previous index");
                    Ok(previous)
                }
                None => Err(error),
            },
        }
    }
}

#[derive(Deserialize)]
struct Catalog {
    skills: Vec<CatalogEntry>,
}

#[derive(Deserialize)]
struct CatalogEntry {
    name: String,
    category: String,
}

struct Built {
    entries: Vec<IndexedSkill>,
    listed_library: Vec<String>,
    omitted: Vec<SkillOmission>,
    complete: bool,
    fingerprint: Fingerprint,
    body_reads: u64,
    referenced_reads: u64,
}

struct ScannedSkill {
    skill: IndexedSkill,
    referenced_omitted: usize,
}

fn valid_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

fn local_names(local: &LocalSkills) -> (bool, Vec<String>) {
    match std::fs::read_dir(local.root()) {
        Ok(entries) => {
            let mut names: Vec<String> = entries
                .filter_map(std::result::Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
                .collect();
            names.sort();
            (true, names)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (true, Vec::new()),
        Err(_) => (false, Vec::new()),
    }
}

fn slash_path(path: &Path) -> String {
    path.components()
        .filter_map(|part| match part {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[allow(clippy::too_many_arguments)]
fn scan_skill(
    origin: SkillOrigin,
    name: &str,
    folder: &Path,
    skill_file: &Path,
    category: Option<String>,
    fingerprint_files: &mut Vec<(PathBuf, Option<FileStamp>)>,
    body_reads: &mut u64,
    referenced_reads: &mut u64,
) -> std::result::Result<ScannedSkill, &'static str> {
    fingerprint_files.push((skill_file.to_path_buf(), stamp(skill_file)));
    let bytes = std::fs::read(skill_file).map_err(|_| "unreadable")?;
    *body_reads += 1;
    if origin == SkillOrigin::Device && bytes.len() > MAX_SKILL_BYTES {
        return Err("too_large");
    }
    let text = String::from_utf8(bytes).map_err(|_| "not_utf8")?;
    let (parsed_name, description) = parse_frontmatter(&text).ok_or("invalid_frontmatter")?;
    if parsed_name != name {
        return Err("name_mismatch");
    }
    let mut referenced_files = Vec::new();
    let mut referenced_omitted = 0usize;
    walk_referenced(
        folder,
        folder,
        &mut referenced_files,
        &mut referenced_omitted,
        fingerprint_files,
        referenced_reads,
    );
    let path = match origin {
        SkillOrigin::Library => format!("skills/{name}/SKILL.md"),
        SkillOrigin::Device => format!("skills-local/{name}/SKILL.md"),
    };
    let folder_relative = match origin {
        SkillOrigin::Library => format!("skills/{name}"),
        SkillOrigin::Device => name.to_owned(),
    };
    Ok(ScannedSkill {
        skill: IndexedSkill {
            name: name.to_owned(),
            origin,
            path,
            folder: folder_relative,
            category,
            description_digest: sha256_hex(description.as_bytes()),
            description,
            body_digest: sha256_hex(text.as_bytes()),
            body_bytes: text.len() as u64,
            referenced_files,
        },
        referenced_omitted,
    })
}

fn walk_referenced(
    folder: &Path,
    at: &Path,
    out: &mut Vec<SkillFileDigest>,
    omitted: &mut usize,
    fingerprint_files: &mut Vec<(PathBuf, Option<FileStamp>)>,
    referenced_reads: &mut u64,
) {
    let Ok(entries) = std::fs::read_dir(at) else {
        *omitted += 1;
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(std::result::Result::ok).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            walk_referenced(
                folder,
                &path,
                out,
                omitted,
                fingerprint_files,
                referenced_reads,
            );
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        let Ok(relative) = path.strip_prefix(folder) else {
            continue;
        };
        let relative = slash_path(relative);
        if relative == "SKILL.md" {
            continue;
        }
        if out.len() >= MAX_REFERENCED_FILES {
            *omitted += 1;
            continue;
        }
        fingerprint_files.push((path.clone(), stamp(&path)));
        let metadata = std::fs::metadata(&path);
        if !metadata.is_ok_and(|metadata| metadata.len() <= MAX_REFERENCED_BYTES) {
            *omitted += 1;
            continue;
        }
        match std::fs::read(&path) {
            Ok(bytes) => {
                *referenced_reads += 1;
                out.push(SkillFileDigest {
                    relative_path: relative,
                    digest: sha256_hex(&bytes),
                    bytes: bytes.len() as u64,
                });
            }
            Err(_) => *omitted += 1,
        }
    }
}

fn build(
    library_root: Option<&Path>,
    local: &LocalSkills,
    previous: Option<&SkillIndex>,
    mut body_reads: u64,
    mut referenced_reads: u64,
) -> Result<Built> {
    let mut entries = Vec::new();
    let mut listed_library = Vec::new();
    let mut omitted = Vec::new();
    let mut complete = true;
    let mut fingerprint = Fingerprint {
        library_root: library_root.map(Path::to_path_buf),
        catalog: None,
        library_files: Vec::new(),
        local_readable: true,
        local_names: Vec::new(),
        local_files: Vec::new(),
    };

    if let Some(root) = library_root {
        let skills_dir = root.join("skills");
        let catalog_path = skills_dir.join("catalog.json");
        let catalog_bytes = std::fs::read(&catalog_path)?;
        let catalog_stamp = stamp(&catalog_path);
        fingerprint.catalog = Some((catalog_path, catalog_stamp));
        if fingerprint
            .catalog
            .as_ref()
            .is_some_and(|(_, stamp)| stamp.is_none())
        {
            complete = false;
        }
        let catalog: Catalog = serde_json::from_slice(&catalog_bytes)?;
        for catalog_entry in catalog.skills {
            if !valid_skill_name(&catalog_entry.name) {
                omitted.push(SkillOmission {
                    name: catalog_entry.name.clone(),
                    origin: SkillOrigin::Library,
                    reason: "invalid_name",
                });
                complete = false;
                continue;
            }
            listed_library.push(catalog_entry.name.clone());
            let folder = skills_dir.join(&catalog_entry.name);
            let skill_file = folder.join("SKILL.md");
            match scan_skill(
                SkillOrigin::Library,
                &catalog_entry.name,
                &folder,
                &skill_file,
                Some(catalog_entry.category.clone()),
                &mut fingerprint.library_files,
                &mut body_reads,
                &mut referenced_reads,
            ) {
                Ok(scanned) => {
                    if scanned.referenced_omitted > 0 {
                        complete = false;
                        omitted.push(SkillOmission {
                            name: catalog_entry.name.clone(),
                            origin: SkillOrigin::Library,
                            reason: "referenced_file_unreadable",
                        });
                    }
                    entries.push(scanned.skill);
                }
                Err(reason) => {
                    complete = false;
                    omitted.push(SkillOmission {
                        name: catalog_entry.name.clone(),
                        origin: SkillOrigin::Library,
                        reason,
                    });
                    // A failed read of a listed entry is not a confirmed removal: keep
                    // the previous known entry while the inventory is incomplete.
                    if let Some(previous) = previous.and_then(|index| {
                        index
                            .entries
                            .iter()
                            .find(|entry| {
                                entry.origin == SkillOrigin::Library
                                    && entry.name == catalog_entry.name
                            })
                            .cloned()
                    }) {
                        entries.push(previous);
                    }
                }
            }
        }
    }

    let library_names: HashSet<&str> = listed_library.iter().map(String::as_str).collect();
    let (local_readable, raw_names) = local_names(local);
    fingerprint.local_readable = local_readable;
    fingerprint.local_names = raw_names.clone();
    let mut device_entries = Vec::new();
    if local_readable {
        for raw_name in raw_names {
            if !valid_skill_name(&raw_name) || library_names.contains(raw_name.as_str()) {
                continue;
            }
            let folder = local.root().join(&raw_name);
            let skill_file = folder.join("SKILL.md");
            match scan_skill(
                SkillOrigin::Device,
                &raw_name,
                &folder,
                &skill_file,
                None,
                &mut fingerprint.local_files,
                &mut body_reads,
                &mut referenced_reads,
            ) {
                Ok(scanned) => {
                    if scanned.referenced_omitted > 0 {
                        complete = false;
                        omitted.push(SkillOmission {
                            name: raw_name.clone(),
                            origin: SkillOrigin::Device,
                            reason: "referenced_file_unreadable",
                        });
                    }
                    device_entries.push(scanned.skill);
                }
                Err(reason) => {
                    complete = false;
                    omitted.push(SkillOmission {
                        name: raw_name.clone(),
                        origin: SkillOrigin::Device,
                        reason,
                    });
                    if let Some(previous) = previous.and_then(|index| {
                        index
                            .entries
                            .iter()
                            .find(|entry| {
                                entry.origin == SkillOrigin::Device && entry.name == raw_name
                            })
                            .cloned()
                    }) {
                        device_entries.push(previous);
                    }
                }
            }
        }
    } else {
        complete = false;
        if let Some(previous) = previous {
            device_entries.extend(
                previous
                    .entries
                    .iter()
                    .filter(|entry| entry.origin == SkillOrigin::Device)
                    .cloned(),
            );
        }
    }
    device_entries.sort_by(|left, right| left.name.cmp(&right.name));
    entries.extend(device_entries);

    Ok(Built {
        entries,
        listed_library,
        omitted,
        complete,
        fingerprint,
        body_reads,
        referenced_reads,
    })
}

fn rendered_len(value: &Value) -> usize {
    serde_json::to_string(value)
        .map(|text| text.len())
        .unwrap_or(usize::MAX)
}

fn conservative_tokens(bytes: usize) -> usize {
    bytes.div_ceil(CONSERVATIVE_BYTES_PER_TOKEN)
}

fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn suggestion_value(skill: &DiscoverySkill, description_chars: Option<usize>) -> Value {
    let char_count = skill.description.chars().count();
    let truncated = description_chars.is_some_and(|max| max < char_count);
    let description = match description_chars {
        Some(max) if truncated => {
            let mut text = truncate_chars(&skill.description, max);
            text.push('\u{2026}');
            text
        }
        _ => skill.description.clone(),
    };
    let mut value = json!({
        "name": skill.name,
        "description": description,
        "source": skill.origin.as_str(),
        "path": skill.path,
        "digest": skill.body_digest,
        "description_digest": skill.description_digest,
    });
    if let Some(category) = &skill.category {
        value["category"] = json!(category);
    }
    if truncated {
        value["description_truncated"] = json!(true);
    }
    value
}

fn page_value(
    suggestions: Vec<Value>,
    total: usize,
    offset: usize,
    next_offset: Option<usize>,
    complete: bool,
) -> Value {
    json!({
        "suggestions": suggestions,
        "total": total,
        "offset": offset,
        "next_offset": next_offset,
        "inventory_complete": complete,
        "budget": {
            "max_suggestions": DISCOVERY_MAX_SUGGESTIONS,
            "max_tokens": DISCOVERY_MAX_TOKENS,
            "conservative_bytes_per_token": CONSERVATIVE_BYTES_PER_TOKEN,
        },
        "guide": "Ranked optional suggestions. Load one with skill_load(name); pass offset to see more.",
    })
}

/// Rank eligible entries for query. Every query term must appear in the name or
/// description (empty query matches all). Name matches rank above description matches;
/// ties keep the catalog order (library first, then device by name).
fn ranked<'a>(
    skills: &'a [DiscoverySkill],
    allowed: &[String],
    query: &str,
) -> Vec<&'a DiscoverySkill> {
    let allowed: HashSet<&str> = allowed.iter().map(String::as_str).collect();
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let joined = terms.join(" ");
    let mut matched: Vec<(i64, &'a DiscoverySkill)> = Vec::new();
    for skill in skills {
        if !allowed.contains(skill.name.as_str()) {
            continue;
        }
        let text = format!("{} {}", skill.name, skill.description).to_lowercase();
        if !terms.iter().all(|term| text.contains(term.as_str())) {
            continue;
        }
        matched.push((
            if terms.is_empty() {
                0
            } else {
                score(skill, &terms, &joined)
            },
            skill,
        ));
    }
    matched.sort_by(|left, right| right.0.cmp(&left.0));
    matched.into_iter().map(|(_, skill)| skill).collect()
}

fn score(skill: &DiscoverySkill, terms: &[String], joined: &str) -> i64 {
    let name = skill.name.to_lowercase();
    let description = skill.description.to_lowercase();
    let mut score = 0i64;
    if name == joined {
        score += 1000;
    } else if name.starts_with(joined) {
        score += 500;
    } else if name.contains(joined) {
        score += 300;
    }
    let name_hits = terms
        .iter()
        .filter(|term| name.contains(term.as_str()))
        .count();
    let description_hits = terms
        .iter()
        .filter(|term| description.contains(term.as_str()))
        .count();
    score += if name_hits == terms.len() {
        200
    } else {
        60 * name_hits as i64
    };
    score += if description_hits == terms.len() {
        100
    } else {
        20 * description_hits as i64
    };
    score
}

/// Every matching suggestion, ranked, without the discovery budget. Used by internal
/// callers and the settings/futures views that are not an agent-facing catalog.
pub fn search_all(skills: &[DiscoverySkill], allowed: &[String], query: &str) -> Vec<Value> {
    ranked(skills, allowed, query)
        .into_iter()
        .map(|skill| suggestion_value(skill, None))
        .collect()
}

/// One bounded, ranked, paginated discovery page. The rendered JSON (including
/// formatting and page metadata) is kept within DISCOVERY_MAX_TOKENS conservative
/// tokens and the page carries at most DISCOVERY_MAX_SUGGESTIONS suggestions, whichever
/// binds first.
pub fn discovery(
    skills: &[DiscoverySkill],
    allowed: &[String],
    query: &str,
    offset: usize,
    limit: usize,
    complete: bool,
) -> Value {
    let matched = ranked(skills, allowed, query);
    let total = matched.len();
    let offset = offset.min(total);
    let page_limit = limit.clamp(1, DISCOVERY_MAX_SUGGESTIONS);
    let end = (offset + page_limit).min(total);
    let chosen: Vec<&DiscoverySkill> = matched[offset..end].to_vec();
    let max_bytes = DISCOVERY_MAX_TOKENS * CONSERVATIVE_BYTES_PER_TOKEN;
    let mut kept: Vec<(usize, Option<usize>)> =
        (0..chosen.len()).map(|index| (index, None)).collect();
    let next_offset = |kept: &[(usize, Option<usize>)], total: usize| {
        let next = offset + kept.len();
        (next < total).then_some(next)
    };
    loop {
        let suggestions: Vec<Value> = kept
            .iter()
            .map(|(index, cap)| suggestion_value(chosen[*index], *cap))
            .collect();
        let value = page_value(
            suggestions,
            total,
            offset,
            next_offset(&kept, total),
            complete,
        );
        let len = rendered_len(&value);
        if len <= max_bytes || kept.is_empty() {
            return value;
        }
        if kept.len() > 1 {
            kept.pop();
            continue;
        }
        // One suggestion is still too large: trim its description on a character
        // boundary, marking the truncation, until the rendered page fits.
        let (index, current_cap) = kept[0];
        let skill = chosen[index];
        let char_count = skill.description.chars().count();
        let start_cap = current_cap.unwrap_or(char_count);
        if start_cap == 0 {
            // Even an empty description cannot fit (pathologically long name): return
            // an empty page whose next offset advances past it rather than looping.
            return page_value(
                Vec::new(),
                total,
                offset,
                (offset + 1 < total).then_some(offset + 1),
                complete,
            );
        }
        let mut low = 0usize;
        let mut high = start_cap;
        let mut best: Option<usize> = None;
        while low <= high {
            let mid = (low + high) / 2;
            kept[0].1 = Some(mid.min(char_count));
            let suggestions = vec![suggestion_value(skill, kept[0].1)];
            let value = page_value(
                suggestions,
                total,
                offset,
                next_offset(&kept, total),
                complete,
            );
            if rendered_len(&value) <= max_bytes {
                best = Some(mid.min(char_count));
                low = mid + 1;
            } else if mid == 0 {
                break;
            } else {
                high = mid - 1;
            }
        }
        match best {
            Some(best) => kept[0].1 = Some(best),
            None => kept.clear(),
        }
    }
}

/// Conservative token bound for already-rendered discovery JSON.
pub fn token_bound(rendered: &str) -> usize {
    conservative_tokens(rendered.len())
}

#[cfg(test)]
mod tests;
