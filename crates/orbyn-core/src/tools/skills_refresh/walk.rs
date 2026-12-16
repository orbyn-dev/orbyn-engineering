//! Tree validation for a staged skill library: names, links, manifest, SKILL.md,
//! reference files, per-file hashes and caps.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use crate::error::Result;
use crate::tools::skills::parse_frontmatter;
use crate::util::sha256_hex;

use super::validate::{
    KeptFile, MAX_LIBRARY_BYTES, MAX_LIBRARY_FILES, MAX_REFERENCED_BYTES, MAX_REFERENCED_FILES,
    MAX_SKILL_BYTES, MAX_SKILLS, MAX_TREE_ENTRIES, ValidatedLibrary, read_bounded_regular, refused,
    tree_digest,
};

const MAX_NAME_BYTES: usize = 255;

/// Root instruction files kept in the validated manifest. `AGENTS.md` is required;
/// the others are included when present, matching the workspace's instruction list.
const KEPT_ROOT_FILES: &[&str] = &[
    "AGENTS.md",
    "AGENT.md",
    "CLAUDE.md",
    "GEMINI.md",
    ".cursorrules",
    "codex.md",
    "CONTRIBUTING.md",
    "SECURITY.md",
    "LICENSE",
];

/// Native-discovery link roots an upstream library may carry. Only links directly under
/// these roots, pointing at a listed `skills/<name>` folder, are allowed.
const HOST_LINK_ROOTS: &[&str] = &[
    ".claude/skills",
    ".agents/skills",
    ".cursor/skills",
    ".junie/skills",
    ".kiro/skills",
    ".gemini/skills",
    ".opencode/skills",
    ".continue/skills",
];

#[derive(Deserialize)]
struct Catalog {
    skills: Vec<CatalogEntry>,
}

#[derive(Deserialize)]
struct CatalogEntry {
    name: String,
}

fn valid_name(name: &str, max: usize) -> bool {
    !name.is_empty()
        && name.len() <= max
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

fn valid_file_name(name: &str) -> bool {
    valid_name(name, MAX_NAME_BYTES) && !name.contains('\\')
}

fn entry_name(path: &Path) -> Option<&str> {
    path.file_name().and_then(|name| name.to_str())
}

/// Resolve a link target lexically from its parent, refusing absolute targets and
/// anything that leaves `root`.
fn link_target_inside(root: &Path, link: &Path, target: &Path) -> Option<PathBuf> {
    let mut place = link.parent()?.to_path_buf();
    for part in target.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => place.push(name),
            Component::ParentDir => {
                if !place.pop() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    place.starts_with(root).then_some(place)
}

/// Whether a symlink at `link` is an allowed host skill link to a listed skill folder.
fn is_allowed_host_link(root: &Path, link: &Path, listed: &BTreeSet<String>) -> bool {
    let Ok(relative) = link.strip_prefix(root) else {
        return false;
    };
    let parts: Vec<String> = relative
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => name.to_str().map(str::to_owned),
            _ => None,
        })
        .collect();
    if parts.len() != 3 || parts[1] != "skills" {
        return false;
    }
    let root_name = format!("{}/skills", parts[0]);
    if !HOST_LINK_ROOTS.contains(&root_name.as_str()) || !listed.contains(&parts[2]) {
        return false;
    }
    let Ok(target) = std::fs::read_link(link) else {
        return false;
    };
    let Some(target) = link_target_inside(root, link, &target) else {
        return false;
    };
    let expected = root.join("skills").join(&parts[2]);
    target == expected
}

struct TreeWalk<'a> {
    root: &'a Path,
    listed: &'a BTreeSet<String>,
    entries: usize,
    files: Vec<KeptFile>,
    bytes: u64,
}

impl TreeWalk<'_> {
    fn walk_root(&mut self, at: &Path, relative: &Path) -> Result<()> {
        let entries =
            std::fs::read_dir(at).map_err(|_| refused("a library folder is unreadable"))?;
        let mut entries: Vec<_> = entries
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| refused("a library folder is unreadable"))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let name =
                entry_name(&path).ok_or_else(|| refused("a library entry has a non-UTF-8 name"))?;
            if !valid_file_name(name) {
                return Err(refused(format!(
                    "the library holds an unsafe path component {name:?}"
                )));
            }
            let child = relative.join(name);
            // Fetchers never publish these top-level folders; a source digest computed on a
            // checked-out library must not walk its Git metadata or project checkouts.
            if relative.as_os_str().is_empty()
                && matches!(name, ".git" | "repo" | "node_modules" | "target")
            {
                continue;
            }
            let meta = std::fs::symlink_metadata(&path)
                .map_err(|_| refused(format!("{} is unreadable", child.display())))?;
            let kind = meta.file_type();
            if kind.is_symlink() {
                if !is_allowed_host_link(self.root, &path, self.listed) {
                    return Err(refused(format!(
                        "the library holds a symlink at {} that is not a host skill link inside skills/",
                        child.display()
                    )));
                }
                continue;
            }
            self.entries += 1;
            if self.entries > MAX_TREE_ENTRIES {
                return Err(refused(format!(
                    "the library has more than {MAX_TREE_ENTRIES} entries"
                )));
            }
            if kind.is_dir() {
                let is_skills = relative.as_os_str().is_empty() && name == "skills";
                if is_skills {
                    self.walk_skills(&path, &child)?;
                } else {
                    self.walk_root(&path, &child)?;
                }
            } else if !kind.is_file() {
                return Err(refused(format!(
                    "the library holds {} as something other than a file or folder",
                    child.display()
                )));
            }
        }
        Ok(())
    }

    fn add_file(&mut self, path: &Path, relative: &str, limit: u64, label: &str) -> Result<()> {
        let bytes = read_bounded_regular(path, limit, label)?;
        self.files.push(KeptFile {
            path: relative.to_owned(),
            sha256: sha256_hex(&bytes),
            bytes: bytes.len() as u64,
        });
        self.bytes = self.bytes.saturating_add(bytes.len() as u64);
        if self.files.len() > MAX_LIBRARY_FILES {
            return Err(refused(format!(
                "the library has more than {MAX_LIBRARY_FILES} tracked files"
            )));
        }
        if self.bytes > MAX_LIBRARY_BYTES {
            return Err(refused(format!(
                "the tracked library files exceed the {MAX_LIBRARY_BYTES}-byte cap"
            )));
        }
        Ok(())
    }

    fn walk_skills(&mut self, skills: &Path, relative: &Path) -> Result<()> {
        let mut listed_dirs = BTreeSet::new();
        for name in self.listed {
            listed_dirs.insert(name.clone());
        }
        let entries = std::fs::read_dir(skills).map_err(|_| refused("skills/ is unreadable"))?;
        let mut entries: Vec<_> = entries
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| refused("skills/ is unreadable"))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let name =
                entry_name(&path).ok_or_else(|| refused("a skills/ entry has a non-UTF-8 name"))?;
            if !valid_file_name(name) {
                return Err(refused(format!(
                    "skills/ holds an unsafe path component {name:?}"
                )));
            }
            let child = relative.join(name);
            let meta = std::fs::symlink_metadata(&path)
                .map_err(|_| refused(format!("{} is unreadable", child.display())))?;
            let kind = meta.file_type();
            if kind.is_symlink() {
                return Err(refused(format!(
                    "skills/ holds a symlink at {}",
                    child.display()
                )));
            }
            if kind.is_dir() {
                if !listed_dirs.contains(name) {
                    return Err(refused(format!(
                        "skills/{} is a folder the catalog does not list",
                        child.display()
                    )));
                }
                self.walk_skill(&path, name)?;
            } else if kind.is_file() {
                // catalog.json and files such as skills/README.md are tracked root files.
                let relative_text = child
                    .components()
                    .filter_map(|part| match part {
                        Component::Normal(value) => value.to_str(),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("/");
                self.add_file(&path, &relative_text, MAX_SKILL_BYTES, &relative_text)?;
            } else {
                return Err(refused(format!(
                    "skills/ holds {} as something other than a file or folder",
                    child.display()
                )));
            }
        }
        for name in self.listed {
            if !skills.join(name).is_dir() {
                return Err(refused(format!(
                    "the catalog lists {name} but skills/{name}/ is missing"
                )));
            }
        }
        Ok(())
    }

    fn walk_skill(&mut self, folder: &Path, name: &str) -> Result<()> {
        let skill_md = folder.join("SKILL.md");
        let skill_path = format!("skills/{name}/SKILL.md");
        let meta = std::fs::symlink_metadata(&skill_md)
            .map_err(|_| refused(format!("skills/{name}/SKILL.md is missing")))?;
        if meta.file_type().is_symlink() {
            return Err(refused(format!("skills/{name}/SKILL.md is a symlink")));
        }
        if !meta.file_type().is_file() {
            return Err(refused(format!(
                "skills/{name}/SKILL.md is not a regular file"
            )));
        }
        let bytes = read_bounded_regular(
            &skill_md,
            MAX_SKILL_BYTES,
            &format!("skills/{name}/SKILL.md"),
        )?;
        let text = String::from_utf8(bytes.clone())
            .map_err(|_| refused(format!("skills/{name}/SKILL.md is not UTF-8")))?;
        let Some((parsed, _description)) = parse_frontmatter(&text) else {
            return Err(refused(format!(
                "skills/{name}/SKILL.md has no skill frontmatter"
            )));
        };
        if parsed != name {
            return Err(refused(format!(
                "skills/{name}/SKILL.md names the skill {parsed:?}, not {name:?}"
            )));
        }
        self.files.push(KeptFile {
            path: skill_path,
            sha256: sha256_hex(&bytes),
            bytes: bytes.len() as u64,
        });
        self.bytes = self.bytes.saturating_add(bytes.len() as u64);
        if self.bytes > MAX_LIBRARY_BYTES {
            return Err(refused(format!(
                "the tracked library files exceed the {MAX_LIBRARY_BYTES}-byte cap"
            )));
        }

        let mut referenced = 0usize;
        self.walk_references(folder, folder, name, &mut referenced)?;
        if referenced > MAX_REFERENCED_FILES {
            return Err(refused(format!(
                "skills/{name} has more than {MAX_REFERENCED_FILES} reference files"
            )));
        }
        Ok(())
    }

    fn walk_references(
        &mut self,
        folder: &Path,
        at: &Path,
        skill_name: &str,
        referenced: &mut usize,
    ) -> Result<()> {
        let entries = std::fs::read_dir(at)
            .map_err(|_| refused(format!("skills/{skill_name} is unreadable")))?;
        let mut entries: Vec<_> = entries
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| refused(format!("skills/{skill_name} is unreadable")))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let name = entry_name(&path)
                .ok_or_else(|| refused("a skill reference has a non-UTF-8 name"))?;
            if !valid_file_name(name) {
                return Err(refused(format!(
                    "skill {skill_name} holds an unsafe path component {name:?}"
                )));
            }
            let child = at.join(name);
            let meta = std::fs::symlink_metadata(&path)
                .map_err(|_| refused(format!("{} is unreadable", child.display())))?;
            let kind = meta.file_type();
            if kind.is_symlink() {
                return Err(refused(format!(
                    "skill {skill_name} holds a symlink at {}",
                    child.display()
                )));
            }
            if kind.is_dir() {
                self.walk_references(folder, &path, skill_name, referenced)?;
                continue;
            }
            if !kind.is_file() {
                return Err(refused(format!(
                    "skill {skill_name} holds {} as something other than a file or folder",
                    child.display()
                )));
            }
            let relative_path = child
                .strip_prefix(folder)
                .ok()
                .and_then(|path| path.to_str())
                .map(|path| path.replace('\\', "/"))
                .ok_or_else(|| refused("a skill reference has an unsafe path"))?;
            if relative_path == "SKILL.md" || relative_path == ".orbyn-skill-library.json" {
                continue;
            }
            *referenced += 1;
            if *referenced > MAX_REFERENCED_FILES {
                return Err(refused(format!(
                    "a skill has more than {MAX_REFERENCED_FILES} reference files"
                )));
            }
            let label = child.display().to_string();
            self.add_file(
                &path,
                &format!("skills/{skill_name}/{relative_path}"),
                MAX_REFERENCED_BYTES,
                &label,
            )?;
        }
        Ok(())
    }
}

/// Validate a staged library tree. Returns the tracked files, their tree digest and the
/// listed skills. Never follows a symlink.
pub(super) fn validate_library_tree(root: &Path) -> Result<ValidatedLibrary> {
    let meta =
        std::fs::symlink_metadata(root).map_err(|_| refused("the staged folder is missing"))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(refused("the staged library is not a real folder"));
    }
    let root = root
        .canonicalize()
        .map_err(|_| refused("the staged folder cannot be resolved"))?;

    // Required root manifest and catalog.
    let manifest_path = root.join("AGENTS.md");
    let agents = read_bounded_regular(&manifest_path, MAX_REFERENCED_BYTES, "AGENTS.md")?;
    if agents.is_empty() {
        return Err(refused("AGENTS.md is empty"));
    }
    let catalog_path = root.join("skills/catalog.json");
    let catalog_meta = std::fs::symlink_metadata(&catalog_path)
        .map_err(|_| refused("skills/catalog.json is missing"))?;
    if catalog_meta.file_type().is_symlink() || !catalog_meta.file_type().is_file() {
        return Err(refused("skills/catalog.json is not a regular file"));
    }
    let catalog_bytes =
        read_bounded_regular(&catalog_path, MAX_REFERENCED_BYTES, "skills/catalog.json")?;
    let catalog: Catalog = serde_json::from_slice(&catalog_bytes)
        .map_err(|error| refused(format!("skills/catalog.json is not valid: {error}")))?;
    if catalog.skills.len() > MAX_SKILLS {
        return Err(refused(format!(
            "the catalog lists more than {MAX_SKILLS} skills"
        )));
    }
    let mut listed = BTreeSet::new();
    let mut skills = Vec::with_capacity(catalog.skills.len());
    for entry in &catalog.skills {
        if !valid_name(&entry.name, MAX_NAME_BYTES) {
            return Err(refused(format!(
                "the catalog holds an unsafe skill name {:?}",
                entry.name
            )));
        }
        if !listed.insert(entry.name.clone()) {
            return Err(refused(format!(
                "the catalog lists {:?} more than once",
                entry.name
            )));
        }
        skills.push(entry.name.clone());
    }

    let mut walk = TreeWalk {
        root: &root,
        listed: &listed,
        entries: 0,
        files: Vec::new(),
        bytes: 0,
    };
    // Kept root files first; required AGENTS.md and the optional instruction files.
    for name in KEPT_ROOT_FILES {
        let path = root.join(name);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            if *name == "AGENTS.md" {
                return Err(refused("AGENTS.md is missing"));
            }
            continue;
        };
        if meta.file_type().is_symlink() {
            return Err(refused(format!("{name} is a symlink")));
        }
        if !meta.file_type().is_file() {
            return Err(refused(format!("{name} is not a regular file")));
        }
        let label = name.to_string();
        walk.add_file(&path, name, MAX_REFERENCED_BYTES, &label)?;
    }
    // Walk the rest of the tree for unsafe names, unlisted folders and escaping links.
    walk.entries += 1;
    walk.walk_root(&root, Path::new(""))?;
    walk.files.sort_by(|left, right| left.path.cmp(&right.path));
    let digest = tree_digest(&walk.files);
    Ok(ValidatedLibrary {
        files: walk.files,
        tree_digest: digest,
        skills,
        bytes: walk.bytes,
    })
}
