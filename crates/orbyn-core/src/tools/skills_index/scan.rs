//! Filesystem scanning for the skills index: digests, stamps, change detection and the
//! failed/partial scan rules.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;

use crate::error::Result;
use crate::tools::local_skills::{LocalSkills, MAX_SKILL_BYTES};
use crate::tools::skills::parse_frontmatter;
use crate::util::sha256_hex;

use super::types::{IndexedSkill, SkillFileDigest, SkillIndex, SkillOmission, SkillOrigin};
/// Files beside SKILL.md hashed for a versioned identity.
const MAX_REFERENCED_FILES: usize = 128;
/// Largest referenced file whose digest is tracked.
const MAX_REFERENCED_BYTES: u64 = 4 * 1024 * 1024;
/// Longest skill name the index records as a path component.
const MAX_NAME_BYTES: usize = 255;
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
pub(super) struct Fingerprint {
    library_root: Option<PathBuf>,
    catalog: Option<(PathBuf, Option<FileStamp>)>,
    library_files: Vec<(PathBuf, Option<FileStamp>)>,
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
        let (readable, names) = local_names(local);
        if readable != self.local_readable || names != self.local_names {
            return false;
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
