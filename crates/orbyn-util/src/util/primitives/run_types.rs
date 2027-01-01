//! Pure run, scope, and preparation DTOs shared between `store` and domain modules.

use std::path::{Component, Path, PathBuf};

use orbyn_contracts::{ModelSelection, PermissionMode, ProjectScript};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct ItemRecord {
    pub id: String,
    pub kind: String,
    pub raw: Value,
    pub exit_code: Option<i64>,
}

/// What this run asks of the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunKind {
    Turn,
    /// `/compact`.
    Compact,
    Goal(GoalAction),
}

/// What a `/goal` message asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoalAction {
    Set(String),
    Clear,
    Pause,
    Resume,
}

fn compact_remainder(text: &str) -> Option<&str> {
    let prefix = text.get(..8)?;
    if !prefix.eq_ignore_ascii_case("/compact") {
        return None;
    }
    let rest = &text[8..];
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest)
    } else {
        None
    }
}

impl RunKind {
    pub fn parse(prompt: &str) -> Self {
        let text = prompt.trim();
        if compact_remainder(text).is_some() {
            return Self::Compact;
        }
        match text.strip_prefix("/goal ").map(str::trim) {
            Some("clear") => Self::Goal(GoalAction::Clear),
            Some("pause") => Self::Goal(GoalAction::Pause),
            Some("resume") => Self::Goal(GoalAction::Resume),
            Some(objective) if !objective.is_empty() => {
                Self::Goal(GoalAction::Set(objective.to_owned()))
            }
            _ => Self::Turn,
        }
    }

    /// Returns the trimmed non-empty remainder after `/compact` when `prompt` parses as `Self::Compact`.
    pub fn compact_instructions(prompt: &str) -> Option<&str> {
        let rest = compact_remainder(prompt.trim())?.trim();
        (!rest.is_empty()).then_some(rest)
    }
}

/// Where a run may write.
#[derive(Clone, Debug)]
pub struct WriteScope {
    pub checkout: PathBuf,
    /// Where this engine resolves a relative path: the library for Claude, which
    /// runs there, and the checkout for an engine whose turn runs in it.
    pub engine_cwd: PathBuf,
    /// Inside `checkout` but still off limits: a library thread's `repo/`.
    pub excluded: Vec<PathBuf>,
    /// The core's data folder, when this scope belongs to a live core. Its
    /// protected account files are never writable, even through a checkout
    /// that is a parent of the folder. `None` only in tests.
    pub data_dir: Option<PathBuf>,
}

/// The local API's service token file.
pub const PROTECTED_SERVICE_FILE: &str = "service.json";
/// This device's Crew run-proof signing key.
const PROTECTED_CREW_SIGNING_KEY: &str = "crew-signing.key";
const PROTECTED_ACCOUNT_PREFIX: &str = "account-";
const PROTECTED_ACCOUNT_SUFFIXES: [&str; 2] = [".store", ".sealed"];

/// Case folding for the platforms whose filesystems and paths are case-insensitive.
pub fn fold_path(text: &str) -> String {
    #[cfg(any(target_os = "macos", windows))]
    {
        text.to_lowercase()
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        text.to_owned()
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    #[cfg(any(target_os = "macos", windows))]
    {
        fold_path(&left.to_string_lossy()) == fold_path(&right.to_string_lossy())
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        left == right
    }
}

/// True when `name` matches one of the data folder's protected file names.
pub fn is_protected_name(name: &str) -> bool {
    let name = fold_path(name);
    name == PROTECTED_SERVICE_FILE
        || matches!(name.as_str(), "planner-link.json" | "planner-token.json")
        || name == PROTECTED_CREW_SIGNING_KEY
        || (name.starts_with(PROTECTED_ACCOUNT_PREFIX)
            && PROTECTED_ACCOUNT_SUFFIXES
                .iter()
                .any(|suffix| name.ends_with(suffix)))
}

/// Resolves `.`, `..`, and symlinks left-to-right against the real filesystem,
/// canonicalizing every existing prefix before applying `..` so `symlink/../target`
/// follows the symlink first rather than collapsing lexically.
pub fn resolve_existing(path: &Path) -> Option<PathBuf> {
    let (mut cur, mut resolved_any, mut missing) = (PathBuf::new(), false, false);
    for part in path.components() {
        match part {
            Component::Prefix(prefix) => cur.push(prefix.as_os_str()),
            Component::RootDir => {
                cur.push(part.as_os_str());
                if let Ok(real) = crate::util::canonicalize(&cur) {
                    (cur, resolved_any) = (real, true);
                }
            }
            Component::CurDir => {
                if !missing
                    && cur.as_os_str().is_empty()
                    && let Ok(real) = crate::util::canonicalize(Path::new("."))
                {
                    (cur, resolved_any) = (real, true);
                }
            }
            Component::ParentDir => {
                if missing || cur.as_os_str().is_empty() || !cur.pop() {
                    return None;
                }
                (cur, resolved_any) = (crate::util::canonicalize(&cur).ok()?, true);
            }
            Component::Normal(seg) => {
                cur.push(seg);
                if missing {
                    continue;
                }
                match std::fs::symlink_metadata(&cur) {
                    Ok(_) => (cur, resolved_any) = (crate::util::canonicalize(&cur).ok()?, true),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => missing = true,
                    Err(_) => return None,
                }
            }
        }
    }
    resolved_any.then_some(cur)
}

/// True for protected files and the private Harness credential directory.
pub fn is_protected(data_dir: &Path, path: &Path) -> bool {
    let (Some(path), Some(data_dir)) = (resolve_existing(path), resolve_existing(data_dir)) else {
        return false;
    };
    is_protected_resolved(&data_dir, &path)
}

/// For recursive checkout copies with canonical roots and no symlink traversal.
pub fn is_protected_resolved(data_dir: &Path, path: &Path) -> bool {
    // Protect the whole store, including the lock and any staged replacements.
    let harness = data_dir.join("harness");
    if path
        .ancestors()
        .any(|ancestor| same_path(ancestor, &harness))
    {
        return true;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    same_path(parent, data_dir)
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(is_protected_name)
}

impl WriteScope {
    /// Check the actual file target again after opening it.
    pub fn protects(&self, path: &Path) -> bool {
        self.data_dir
            .as_deref()
            .is_some_and(|root| is_protected(root, path))
    }

    /// `path` as this engine means it, so a person reads the real target and a
    /// relative path can never be taken for one in the checkout.
    pub fn absolute(&self, path: &str) -> String {
        self.engine_cwd.join(path).to_string_lossy().into_owned()
    }

    /// Where `path` really lands, links followed.
    pub fn resolved(&self, path: &str) -> Option<PathBuf> {
        resolve_existing(&self.engine_cwd.join(path))
    }

    /// True when `path` lands inside the checkout after resolving `..` and any
    /// symlink in the part of the path that exists, and is not one of the data
    /// folder's protected files.
    pub fn permits(&self, path: &str) -> bool {
        if self.protects(&self.engine_cwd.join(path)) {
            return false;
        }
        let Some(resolved) = self.resolved(path) else {
            return false;
        };
        let inside = crate::util::canonicalize(&self.checkout)
            .is_ok_and(|checkout| resolved.starts_with(checkout));
        inside
            && !self.excluded.iter().any(|excluded| {
                crate::util::canonicalize(excluded).is_ok_and(|e| resolved.starts_with(e))
            })
    }
}

/// Identifies the run an action belongs to.
#[derive(Clone, Debug)]
pub struct RunScope {
    pub run_id: String,
    pub thread_id: String,
    /// The thread's project, for callers that resolve a per-project setting.
    pub project_id: String,
    pub engine: String,
    /// The engine an instance is a setup of, which is what a rule names.
    pub family: String,
    /// `None` only for callers with no file access at all.
    pub write_scope: Option<WriteScope>,
    pub mode: PermissionMode,
}

/// Immutable preparation input. Runtime authority and current thread preferences
/// stay outside this capture.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparationCapture {
    pub script: ProjectScript,
    pub prompt: String,
    pub attachments: Vec<String>,
    pub engine: String,
    pub selection: ModelSelection,
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn resolve_existing_and_write_scope_reject_symlink_parent_traversal() {
        let dir = TempDir::new();
        let root = crate::util::canonicalize(dir.path()).unwrap();
        let (checkout, outside) = (root.join("checkout"), root.join("outside"));
        std::fs::create_dir_all(checkout.join("nested/dir")).unwrap();
        std::fs::create_dir_all(outside.join("dir")).unwrap();
        std::fs::write(outside.join("secret"), "top secret").unwrap();
        std::os::unix::fs::symlink(outside.join("dir"), checkout.join("link")).unwrap();
        std::os::unix::fs::symlink(checkout.join("nested/dir"), checkout.join("inside_link"))
            .unwrap();
        std::os::unix::fs::symlink(outside.join("missing"), checkout.join("dangling")).unwrap();

        let scope = WriteScope {
            checkout: checkout.clone(),
            engine_cwd: checkout.clone(),
            excluded: Vec::new(),
            data_dir: None,
        };
        assert_eq!(
            resolve_existing(&checkout.join("link/../secret")),
            Some(outside.join("secret"))
        );
        assert_eq!(
            resolve_existing(&checkout.join("link/../new_secret")),
            Some(outside.join("new_secret"))
        );
        assert!(!scope.permits("link/../secret"));
        assert!(!scope.permits("link/../new_secret"));
        assert!(!scope.permits("dangling"));
        assert!(scope.permits("deep/new/file.rs"));
        assert!(scope.permits("inside_link/../sibling.rs"));
    }
}
