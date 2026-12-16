//! Trusted-checkout instruction discovery for run context.
//!
//! Orbyn resolves the repository instruction files at the checkout root and in the
//! directories in scope from the actual worktree before a run starts or continues.
//! A nested file refines its own folder; a missing file is simply absent, a file that
//! cannot be read is recorded as omitted (never as delivered), and nothing here grants
//! a permission. Only metadata (relative path, scope, digest, size) leaves this module.
//! The repository root is expected to be the trusted checkout already checked by
//! project admission; target file text is never executed.

use std::path::{Path, PathBuf};

use crate::util::sha256_hex;

/// Instruction files resolved for a run, in priority order inside each directory.
/// Mirrors the project policy list; SECURITY.md stays reported by workspace status only.
pub const INSTRUCTION_FILES: &[&str] = &[
    "AGENTS.md",
    "AGENT.md",
    "CLAUDE.md",
    "codex.md",
    ".cursorrules",
    "CONTRIBUTING.md",
];

/// Largest instruction file Orbyn records a digest for.
pub const MAX_INSTRUCTION_BYTES: u64 = 256 * 1024;
/// Most instruction files recorded for one attempt.
pub const MAX_INSTRUCTION_FILES: usize = 64;
/// Most directories in scope considered for one attempt.
pub const MAX_SCOPE_DIRS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstructionReadState {
    /// The file was read and its digest recorded; the provider may read it in place.
    Available,
    /// The file exists or was expected but could not be read; never counted as delivered.
    Omitted,
}

impl InstructionReadState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Omitted => "omitted",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredInstruction {
    /// Path relative to the checkout, with forward slashes (for example src/AGENTS.md).
    pub path: String,
    /// Directory in scope relative to the checkout; empty for the root.
    pub scope: String,
    /// Nested depth: 0 for the root, 1 for a direct subdirectory, and so on.
    pub depth: usize,
    pub state: InstructionReadState,
    pub digest: Option<String>,
    pub bytes: Option<u64>,
    pub reason: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstructionDiscovery {
    /// Root files first, then nested scopes by depth and path; within a scope in
    /// INSTRUCTION_FILES order.
    pub files: Vec<DiscoveredInstruction>,
    /// False when a directory in scope or a candidate file could not be inspected, so
    /// absence of a path is not a confirmed removal.
    pub complete: bool,
    /// Available files by relative path.
    pub available: Vec<String>,
    /// Omitted files by relative path.
    pub omitted: Vec<String>,
}

fn depth_of(scope: &str) -> usize {
    if scope.is_empty() {
        0
    } else {
        scope.split('/').count()
    }
}

/// Turn an owned path, glob or directory hint into a checkout-relative scope directory.
/// Returns None for absolute paths, parent segments, drive prefixes and hints that
/// reduce to the root (the root is always scanned).
pub fn scope_dir_for(checkout: &Path, raw: &str) -> Option<String> {
    let normalized = raw.replace('\\', "/");
    let normalized = normalized.strip_prefix("./").unwrap_or(&normalized);
    if normalized.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".."
            || part.contains(':')
            || part.len() > 128
            || part.chars().any(char::is_control)
        {
            return None;
        }
        parts.push(part);
    }
    // A glob or a file path names its directory as the scope.
    while parts
        .last()
        .is_some_and(|part| part.contains('*') || part.contains('?') || part.contains('['))
    {
        parts.pop();
    }
    while parts.len() > MAX_SCOPE_DIRS {
        parts.pop();
    }
    while let Some(last) = parts.last() {
        if last.contains('.') && !checkout.join(parts.join("/")).is_dir() {
            parts.pop();
        } else {
            break;
        }
    }
    if parts.is_empty() || parts.len() > MAX_SCOPE_DIRS {
        return None;
    }
    Some(parts.join("/"))
}

fn boundary(ok: &mut bool) {
    *ok = false;
}

fn inspect_file(
    checkout: &Path,
    scope: &str,
    depth: usize,
    name: &str,
    files: &mut Vec<DiscoveredInstruction>,
    complete: &mut bool,
) {
    let relative = if scope.is_empty() {
        name.to_owned()
    } else {
        format!("{scope}/{name}")
    };
    let path: PathBuf = checkout.join(&relative);
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(_) => {
            boundary(complete);
            files.push(DiscoveredInstruction {
                path: relative,
                scope: scope.to_owned(),
                depth,
                state: InstructionReadState::Omitted,
                digest: None,
                bytes: None,
                reason: Some("unreadable"),
            });
            return;
        }
    };
    if files.len() >= MAX_INSTRUCTION_FILES {
        boundary(complete);
        files.push(DiscoveredInstruction {
            path: relative,
            scope: scope.to_owned(),
            depth,
            state: InstructionReadState::Omitted,
            digest: None,
            bytes: None,
            reason: Some("limit_reached"),
        });
        return;
    }
    if metadata.len() > MAX_INSTRUCTION_BYTES {
        boundary(complete);
        files.push(DiscoveredInstruction {
            path: relative,
            scope: scope.to_owned(),
            depth,
            state: InstructionReadState::Omitted,
            digest: None,
            bytes: Some(metadata.len()),
            reason: Some("too_large"),
        });
        return;
    }
    match std::fs::read(&path) {
        Ok(bytes) => {
            let length = bytes.len() as u64;
            let digest = sha256_hex(&bytes);
            files.push(DiscoveredInstruction {
                path: relative,
                scope: scope.to_owned(),
                depth,
                state: InstructionReadState::Available,
                digest: Some(digest),
                bytes: Some(length),
                reason: None,
            });
        }
        Err(_) => {
            boundary(complete);
            files.push(DiscoveredInstruction {
                path: relative,
                scope: scope.to_owned(),
                depth,
                state: InstructionReadState::Omitted,
                digest: None,
                bytes: None,
                reason: Some("unreadable"),
            });
        }
    }
}

/// Discover the instruction files at the trusted checkout root and in each scope
/// directory derived from "scope_hints" (owned paths, directories or globs).
pub fn discover(checkout: &Path, scope_hints: &[String]) -> InstructionDiscovery {
    let mut scopes: Vec<String> = vec![String::new()];
    for hint in scope_hints {
        if let Some(scope) = scope_dir_for(checkout, hint)
            && !scopes.contains(&scope)
            && scopes.len() < MAX_SCOPE_DIRS
        {
            scopes.push(scope);
        }
    }
    scopes.sort_by(|left, right| {
        depth_of(left)
            .cmp(&depth_of(right))
            .then_with(|| left.cmp(right))
    });

    let mut files = Vec::new();
    let mut complete = true;
    let root_meta = std::fs::metadata(checkout);
    if !root_meta.is_ok_and(|metadata| metadata.is_dir()) {
        let readable = std::fs::read_dir(checkout).is_ok();
        if !readable {
            complete = false;
            return InstructionDiscovery {
                files: Vec::new(),
                complete,
                available: Vec::new(),
                omitted: Vec::new(),
            };
        }
    }
    for scope in &scopes {
        let directory = if scope.is_empty() {
            checkout.to_path_buf()
        } else {
            checkout.join(scope)
        };
        match std::fs::metadata(&directory) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                complete = false;
                continue;
            }
        }
        let depth = depth_of(scope);
        for name in INSTRUCTION_FILES {
            inspect_file(checkout, scope, depth, name, &mut files, &mut complete);
        }
    }
    let available: Vec<String> = files
        .iter()
        .filter(|file| file.state == InstructionReadState::Available)
        .map(|file| file.path.clone())
        .collect();
    let omitted: Vec<String> = files
        .iter()
        .filter(|file| file.state == InstructionReadState::Omitted)
        .map(|file| file.path.clone())
        .collect();
    InstructionDiscovery {
        files,
        complete,
        available,
        omitted,
    }
}

#[cfg(test)]
mod tests;
