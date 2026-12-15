use std::path::{Path, PathBuf};

use crate::crew::autopilot::merge::check_words;
use crate::governance::approvals::ActionAsk;

/// One validated `owned_paths` entry for a channel bot delegation.
pub(crate) enum ValidatedChannelOwnedPath {
    WholeWorktree,
    Pattern(orbyn_contracts::CrewPathPattern),
}

impl ValidatedChannelOwnedPath {
    /// Git reports repository-relative paths, including deletions that no longer
    /// exist on disk. Match those names with the same patterns as file approvals.
    pub(in crate::crew) fn covers_git_path(&self, path: &str) -> bool {
        match self {
            Self::WholeWorktree => true,
            Self::Pattern(pattern) => crate::crew::checks::covers(pattern, path),
        }
    }
}

/// Validates a single `owned_paths` entry using the exact rules `parse_channel_write_lease`
/// enforces at the approval gate, so `crew_delegate` rejects malformed globs upfront.
pub(crate) fn validate_channel_owned_path(
    raw: &str,
) -> std::result::Result<ValidatedChannelOwnedPath, String> {
    let normalized = raw.trim().replace('\\', "/");
    if normalized.is_empty() {
        return Err("owned_paths: every entry must be a non-empty string".to_owned());
    }
    if normalized == "**" || normalized == "." || normalized == "./" {
        return Ok(ValidatedChannelOwnedPath::WholeWorktree);
    }
    let trimmed = normalized.trim_start_matches("./");
    if trimmed.is_empty() {
        return Err(format!("owned_paths entry '{raw}' is empty"));
    }
    if trimmed == "**" || trimmed == "." {
        return Ok(ValidatedChannelOwnedPath::WholeWorktree);
    }
    let candidate = if trimmed.ends_with('/') {
        format!("{trimmed}**")
    } else {
        trimmed.to_owned()
    };
    orbyn_contracts::CrewPathPattern::new(candidate)
        .map(ValidatedChannelOwnedPath::Pattern)
        .map_err(|why| {
            format!(
                "owned_paths entry '{raw}' is invalid ({why}); use exact relative paths, \
                 directory prefixes ending in `/` or `/**`, or `**` for the whole worktree \
                 (single-`*` globs such as `src/*.rs` are not supported)"
            )
        })
}

/// Parsed write lease for an active `crew_delegate` channel bot.
pub(super) enum ChannelWriteLease {
    /// No `owned_paths` were supplied; writes stay subject to policy / person.
    Unscoped,
    /// Whole-worktree grant (`"**"` or `"."`), e.g. a nested repo delegation for `repo/<slug>`.
    WholeWorktree,
    /// One or more validated path patterns inside the worktree.
    Patterns(Vec<orbyn_contracts::CrewPathPattern>),
    /// Non-empty `owned_paths` contained an unparseable pattern; fail closed on writes.
    Invalid,
}

/// Describe file targets only; command summaries and tool input can contain secrets.
pub(super) fn channel_write_denial(prefix: &str, ask: &ActionAsk, grants: &[String]) -> String {
    let targets = if ask.paths.is_empty() {
        std::slice::from_ref(&ask.target)
    } else {
        ask.paths.as_slice()
    };
    let display = |values: &[String]| {
        let mut text = String::new();
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                text.push_str(", ");
            }
            for c in value.chars() {
                if c.is_control() {
                    text.extend(c.escape_default());
                } else {
                    text.push(c);
                }
            }
        }
        text
    };
    format!(
        "{prefix} Write targets: {}; lease: {}.",
        display(targets),
        display(grants)
    )
}

/// Parses `owned_paths` strings from a channel bot delegation into a [`ChannelWriteLease`].
pub(super) fn parse_channel_write_lease(owned_paths: &[String]) -> ChannelWriteLease {
    if owned_paths.is_empty() {
        return ChannelWriteLease::Unscoped;
    }
    let mut patterns = Vec::new();
    let mut whole_worktree = false;
    for raw in owned_paths {
        match validate_channel_owned_path(raw) {
            Ok(ValidatedChannelOwnedPath::WholeWorktree) => whole_worktree = true,
            Ok(ValidatedChannelOwnedPath::Pattern(pattern)) => patterns.push(pattern),
            Err(_) => return ChannelWriteLease::Invalid,
        }
    }
    if whole_worktree {
        ChannelWriteLease::WholeWorktree
    } else if patterns.is_empty() {
        ChannelWriteLease::Invalid
    } else {
        ChannelWriteLease::Patterns(patterns)
    }
}

/// True for `.env` / `.env.*` filenames that a channel bot must never auto-approve without human review.
pub(super) fn is_env_file_path(path: &str) -> bool {
    let normalized = path.trim().replace('\\', "/");
    let name = normalized
        .rsplit('/')
        .next()
        .unwrap_or(&normalized)
        .to_ascii_lowercase();
    name == ".env" || name.starts_with(".env.")
}

/// Manifests, lockfiles, scripts, and check-runner configuration files that a `WholeWorktree`
/// grant must route through `tier()` rather than auto-approving via its whole-worktree shortcut.
pub(super) fn is_sensitive_whole_worktree_path(path: &str, check_commands: &[String]) -> bool {
    const MANIFESTS_AND_LOCKFILES: [&str; 31] = [
        "cargo.toml",
        "cargo.lock",
        "package.json",
        "package-lock.json",
        "pnpm-lock.yaml",
        "pnpm-workspace.yaml",
        "yarn.lock",
        "bun.lock",
        "bun.lockb",
        "go.mod",
        "go.sum",
        "go.work",
        "pyproject.toml",
        "poetry.lock",
        "uv.lock",
        "pipfile",
        "pipfile.lock",
        "setup.py",
        "setup.cfg",
        "gemfile",
        "gemfile.lock",
        "composer.json",
        "composer.lock",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "settings.gradle",
        "settings.gradle.kts",
        "package.swift",
        "build.rs",
        "rust-toolchain.toml",
    ];
    const SCRIPT_NAMES: [&str; 8] = [
        "makefile",
        "gnumakefile",
        "justfile",
        ".justfile",
        "dockerfile",
        ".npmrc",
        ".yarnrc.yml",
        ".pypirc",
    ];
    const SCRIPT_EXTENSIONS: [&str; 7] = [".sh", ".bash", ".zsh", ".ps1", ".bat", ".cmd", ".mk"];

    let normalized = path.trim().replace('\\', "/");
    let rel = normalized.trim_start_matches("./");
    let lower = rel.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    if MANIFESTS_AND_LOCKFILES.contains(&base)
        || SCRIPT_NAMES.contains(&base)
        || SCRIPT_EXTENSIONS.iter().any(|ext| base.ends_with(ext))
        || (base.starts_with("requirements") && base.ends_with(".txt"))
        || lower.ends_with("/.cargo/config.toml")
        || lower == ".cargo/config.toml"
        || lower.ends_with("/.cargo/config")
        || lower == ".cargo/config"
    {
        return true;
    }
    if check_words(check_commands)
        .iter()
        .any(|word| rel == word || rel.ends_with(&format!("/{word}")))
    {
        return true;
    }
    false
}

/// Returns true only when every write target in `ask` resolves inside `worktree`.
pub(super) fn channel_write_in_worktree(
    ask: &ActionAsk,
    worktree: &Path,
    lease_base: &Path,
) -> bool {
    let targets: Vec<&str> = if ask.paths.is_empty() {
        vec![ask.target.as_str()]
    } else {
        ask.paths.iter().map(String::as_str).collect()
    };
    if targets.is_empty() {
        return false;
    }
    let root = crate::util::canonicalize(worktree).unwrap_or_else(|_| worktree.to_path_buf());
    for raw in targets {
        let candidate = if Path::new(raw).is_absolute() {
            PathBuf::from(raw)
        } else {
            lease_base.join(raw)
        };
        let Some(resolved) = crate::governance::approvals::resolve_existing(&candidate) else {
            return false;
        };
        if !resolved.starts_with(&root) {
            return false;
        }
    }
    true
}

/// Returns true only when every write target in `ask` resolves inside `worktree` and is covered
/// by at least one pattern in `grants`.
pub(super) fn channel_write_in_lease(
    ask: &ActionAsk,
    worktree: &Path,
    lease_base: &Path,
    grants: &[orbyn_contracts::CrewPathPattern],
) -> bool {
    let targets: Vec<&str> = if ask.paths.is_empty() {
        vec![ask.target.as_str()]
    } else {
        ask.paths.iter().map(String::as_str).collect()
    };
    if targets.is_empty() {
        return false;
    }
    let root = crate::util::canonicalize(worktree).unwrap_or_else(|_| worktree.to_path_buf());
    for raw in targets {
        let candidate = if Path::new(raw).is_absolute() {
            PathBuf::from(raw)
        } else {
            lease_base.join(raw)
        };
        let Some(resolved) = crate::governance::approvals::resolve_existing(&candidate) else {
            return false;
        };
        let Ok(rel) = resolved.strip_prefix(&root) else {
            return false;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if !grants
            .iter()
            .any(|pattern| crate::crew::checks::covers(pattern, &rel_str))
        {
            return false;
        }
    }
    true
}
