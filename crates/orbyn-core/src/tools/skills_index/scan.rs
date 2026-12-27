//! Filesystem scanning for the skills index: digests, stamps, change detection and the
//! failed/partial scan rules.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;

use crate::error::Result;
use crate::tools::local_skills::{LocalSkills, MAX_SKILL_BYTES as MAX_DEVICE_SKILL_BYTES};
use crate::tools::skills::parse_frontmatter;
use crate::tools::skills_refresh::{
    MAX_LIBRARY_BYTES, MAX_LIBRARY_FILES, MAX_REFERENCED_BYTES,
    MAX_SKILL_BYTES as MAX_LIBRARY_SKILL_BYTES,
};
use crate::util::sha256_hex;

use super::types::{IndexedSkill, SkillFileDigest, SkillIndex, SkillOmission, SkillOrigin};

/// One budget per origin per scan. A large skill can use the spare capacity of
/// its own library without crowding out separately installed device skills.
struct ReferenceBudget {
    files: usize,
    bytes: u64,
    reads: u64,
}

impl ReferenceBudget {
    fn new() -> Self {
        Self {
            files: MAX_LIBRARY_FILES,
            bytes: MAX_LIBRARY_BYTES,
            reads: 0,
        }
    }

    fn read(&mut self, path: &Path) -> Option<Vec<u8>> {
        self.files = self.files.checked_sub(1)?;
        let limit = self.bytes.min(MAX_REFERENCED_BYTES);
        let meta = std::fs::symlink_metadata(path).ok()?;
        if !meta.is_file() || meta.len() > limit {
            return None;
        }
        // A concurrent writer can grow the file after the metadata check.
        let mut bytes = Vec::new();
        let file = std::fs::File::open(path).ok()?;
        let result = file.take(limit + 1).read_to_end(&mut bytes);
        let size = bytes.len() as u64;
        self.bytes = self.bytes.saturating_sub(size);
        result.ok()?;
        if size > limit {
            return None;
        }
        self.reads += 1;
        Some(bytes)
    }
}

/// Longest skill name the index records as a path component.
const MAX_NAME_BYTES: usize = 255;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    is_dir: bool,
    len: Option<u64>,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    unix_meta: ((i64, i64), u32),
}

fn is_racy_dir(modified: Option<SystemTime>, now: SystemTime) -> bool {
    modified
        .and_then(|m| now.duration_since(m).ok())
        .is_none_or(|age| age < std::time::Duration::from_secs(2))
}

fn dir_count(path: &Path) -> Option<u64> {
    Some(std::fs::read_dir(path).ok()?.filter_map(Result::ok).count() as u64)
}

fn stamp(path: &Path) -> Option<FileStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    let is_dir = metadata.is_dir();
    let modified = metadata.modified().ok();
    let len = if !is_dir {
        Some(metadata.len())
    } else if is_racy_dir(modified, SystemTime::now()) {
        Some(dir_count(path)?)
    } else {
        None
    };
    #[cfg(unix)]
    let unix_meta = {
        use std::os::unix::fs::MetadataExt;
        ((metadata.ctime(), metadata.ctime_nsec()), metadata.mode())
    };
    Some(FileStamp {
        is_dir,
        len,
        modified,
        #[cfg(unix)]
        unix_meta,
    })
}

fn stamp_matches(path: &Path, expected: Option<FileStamp>) -> bool {
    // A filesystem without modification times cannot prove a file is unchanged.
    let Some(expected) = expected.filter(|e| e.modified.is_some()) else {
        return false;
    };
    let Some(mut cur) = stamp(path) else {
        return false;
    };
    if expected.is_dir && cur.is_dir && cur.len.is_none() && expected.len.is_some() {
        cur.len = dir_count(path);
    }
    cur == expected
}

#[derive(Clone, Debug)]
pub(super) struct Fingerprint {
    library_root: Option<PathBuf>,
    catalog: Option<(PathBuf, Option<FileStamp>)>,
    library_files: Vec<(PathBuf, Option<FileStamp>)>,
    local_root_stamp: Option<FileStamp>,
    local_readable: bool,
    local_names: Vec<String>,
    local_files: Vec<(PathBuf, Option<FileStamp>)>,
}

impl Fingerprint {
    pub(super) fn matches(&self, library_root: Option<&Path>, local: &LocalSkills) -> bool {
        if self.library_root.as_deref() != library_root {
            return false;
        }
        if let Some((path, expected)) = &self.catalog
            && !stamp_matches(path, *expected)
        {
            return false;
        }
        if self
            .library_files
            .iter()
            .any(|(path, expected)| !stamp_matches(path, *expected))
        {
            return false;
        }
        let local_dir_unchanged = if self.local_root_stamp.is_some() {
            stamp_matches(local.root(), self.local_root_stamp)
        } else {
            self.local_readable && missing_area(local.root())
        };
        if !local_dir_unchanged {
            let (readable, names) = local_names(local);
            if readable != self.local_readable || names != self.local_names {
                return false;
            }
        }
        self.local_files
            .iter()
            .all(|(path, expected)| stamp_matches(path, *expected))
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

pub(super) struct Built {
    pub(super) entries: Vec<IndexedSkill>,
    pub(super) listed_library: Vec<String>,
    pub(super) omitted: Vec<SkillOmission>,
    pub(super) complete: bool,
    pub(super) fingerprint: Fingerprint,
    pub(super) body_reads: u64,
    pub(super) referenced_reads: u64,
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

// Windows can report NotFound for a child of a regular file. Only a missing
// path below a directory counts as an empty device area, including on cache hits.
fn missing_area(root: &Path) -> bool {
    for path in root.ancestors() {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) => {
                return path != root
                    && (metadata.is_dir() || (metadata.is_symlink() && path.is_dir()));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
    }
    true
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
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (missing_area(local.root()), Vec::new())
        }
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

fn read_bounded_body(path: &Path, limit: u64) -> std::result::Result<Vec<u8>, &'static str> {
    let err = |_| "unreadable";
    let meta = std::fs::symlink_metadata(path).map_err(err)?;
    if !meta.file_type().is_file() {
        return Err("unreadable");
    }
    if meta.len() > limit {
        return Err("too_large");
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(err)?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(err)?;
    (bytes.len() as u64 <= limit)
        .then_some(bytes)
        .ok_or("too_large")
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
    budget: &mut ReferenceBudget,
) -> std::result::Result<ScannedSkill, &'static str> {
    fingerprint_files.push((skill_file.to_path_buf(), stamp(skill_file)));
    let limit = match origin {
        SkillOrigin::Library => MAX_LIBRARY_SKILL_BYTES,
        SkillOrigin::Device => MAX_DEVICE_SKILL_BYTES as u64,
    };
    let bytes = read_bounded_body(skill_file, limit)?;
    *body_reads += 1;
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
        budget,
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
    budget: &mut ReferenceBudget,
) {
    let Ok(entries) = std::fs::read_dir(at) else {
        fingerprint_files.push((at.to_path_buf(), None));
        *omitted += 1;
        return;
    };
    fingerprint_files.push((at.to_path_buf(), stamp(at)));
    let mut entries: Vec<_> = entries.filter_map(std::result::Result::ok).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let Ok(kind) = entry.file_type() else {
            *omitted += 1;
            continue;
        };
        if kind.is_symlink() {
            *omitted += 1;
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            walk_referenced(folder, &path, out, omitted, fingerprint_files, budget);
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
        if budget.files == 0 {
            *omitted += 1;
            return;
        }
        fingerprint_files.push((path.clone(), stamp(&path)));
        match budget.read(&path) {
            Some(bytes) => {
                out.push(SkillFileDigest {
                    relative_path: relative,
                    digest: sha256_hex(&bytes),
                    bytes: bytes.len() as u64,
                });
            }
            None => *omitted += 1,
        }
    }
}

pub(super) fn build(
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
        local_root_stamp: stamp(local.root()),
        local_readable: true,
        local_names: Vec::new(),
        local_files: Vec::new(),
    };

    if let Some(root) = library_root {
        let mut budget = ReferenceBudget::new();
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
                &mut budget,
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
        referenced_reads += budget.reads;
    }

    let library_names: HashSet<&str> = listed_library.iter().map(String::as_str).collect();
    let (local_readable, raw_names) = local_names(local);
    fingerprint.local_readable = local_readable;
    fingerprint.local_names = raw_names.clone();
    let mut device_entries = Vec::new();
    if local_readable {
        let mut budget = ReferenceBudget::new();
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
                &mut budget,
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
        referenced_reads += budget.reads;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_limits_span_folders_and_report_omitted_files() {
        let dir = crate::testing::TempDir::new();
        let mut budget = ReferenceBudget {
            files: 3,
            bytes: 5,
            reads: 0,
        };
        let (mut omitted, mut out, mut stamps) = (0, Vec::new(), Vec::new());
        for name in ["first", "second"] {
            let folder = dir.path().join(name);
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("a.md"), "abc").unwrap();
            std::fs::write(folder.join("b.md"), "de").unwrap();
            walk_referenced(
                &folder,
                &folder,
                &mut out,
                &mut omitted,
                &mut stamps,
                &mut budget,
            );
        }
        assert_eq!(
            (budget.reads, budget.bytes, budget.files, out.len(), omitted),
            (2, 0, 0, 2, 2)
        );
    }

    #[test]
    fn dir_stamp_uses_mtime_without_read_dir_and_detects_new_entries() {
        let (dir, now) = (crate::testing::TempDir::new(), SystemTime::now());
        let sub = dir.path().join("skill");
        std::fs::create_dir(&sub).unwrap();
        let initial = stamp(&sub).unwrap();
        assert!(initial.is_dir && initial.len == Some(0) && stamp_matches(&sub, Some(initial)));
        std::fs::write(sub.join("extra.md"), "x").unwrap();
        assert!(!stamp_matches(&sub, Some(initial)));
        let old = now - std::time::Duration::from_secs(3);
        assert!(is_racy_dir(Some(now), now) && !is_racy_dir(Some(old), now));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let warm = stamp(&sub).unwrap();
            std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o000)).unwrap();
            let changed = stamp_matches(&sub, Some(warm));
            std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(!changed);
        }
    }
}
