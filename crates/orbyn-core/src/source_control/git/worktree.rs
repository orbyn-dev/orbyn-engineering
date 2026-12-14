use std::path::{Path, PathBuf};

use orbyn_contracts::Worktree;

use super::super::branch_names::{self, MAX_EXISTING_BRANCHES, Naming, NamingMode};
use super::exec::{git, git_hardened, primary_checkout, text};
use crate::error::{CoreError, Result};

/// The refusal for a purpose that cannot be a worktree folder name.
pub(crate) const PURPOSE_RULE: &str =
    "Use lowercase letters, digits and hyphens for the worktree name.";

/// The longest purpose, in characters: the length git keeps a worktree folder and branch name at.
pub(crate) const MAX_PURPOSE_CHARS: usize = 64;

pub(crate) fn valid_purpose(purpose: &str) -> bool {
    !purpose.is_empty()
        && purpose.len() <= MAX_PURPOSE_CHARS
        && purpose
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !purpose.starts_with('-')
}

/// `<repo>-wt` beside the primary clone: where Orbyn makes its worktrees.
pub(crate) fn worktree_root(repo: &Path) -> Result<PathBuf> {
    let name = repo
        .file_name()
        .ok_or_else(|| CoreError::Git("This repository has no folder name.".into()))?;
    let mut root = name.to_owned();
    root.push("-wt");
    Ok(repo.with_file_name(root))
}

/// `<repo>-wt/<purpose>` beside the primary clone.
pub(crate) fn worktree_path(repo: &Path, purpose: &str) -> Result<PathBuf> {
    Ok(worktree_root(repo)?.join(purpose))
}

/// A registered worktree of a primary clone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisteredWorktree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub revision: String,
}

/// One entry of `git worktree list`, with the flags that say whether it can be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorktreeRecord {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub revision: String,
    pub detached: bool,
    pub locked: bool,
    pub prunable: bool,
    /// The entry is a bare repository, not a checkout.
    pub bare: bool,
}

/// Every worktree of the repository, the primary checkout first.
pub(crate) async fn worktree_records(repo: &Path) -> Result<Vec<WorktreeRecord>> {
    let listing = git(repo, &["worktree", "list", "--porcelain", "-z"]).await?;
    Ok(parse_worktrees(&listing))
}

/// Like [`worktree_records`] for a reader that shows what it finds to a person: through
/// the hardened runner, so no repository setting can start a program.
pub(crate) async fn worktree_records_hardened(repo: &Path) -> Result<Vec<WorktreeRecord>> {
    let listing = git_hardened(repo, &["worktree", "list", "--porcelain", "-z"]).await?;
    Ok(parse_worktrees(&listing))
}

fn parse_worktrees(listing: &[u8]) -> Vec<WorktreeRecord> {
    let mut worktrees = Vec::new();
    let mut current: Option<WorktreeRecord> = None;
    for field in listing.split(|byte| *byte == 0) {
        let line = String::from_utf8_lossy(field);
        if let Some(path) = line.strip_prefix("worktree ") {
            worktrees.extend(current.take());
            current = Some(WorktreeRecord {
                path: PathBuf::from(path),
                branch: None,
                revision: String::new(),
                detached: false,
                locked: false,
                prunable: false,
                bare: false,
            });
        } else if let Some(entry) = current.as_mut() {
            if let Some(head) = line.strip_prefix("HEAD ") {
                entry.revision = head.to_owned();
            } else if let Some(branch) = line.strip_prefix("branch refs/heads/") {
                entry.branch = Some(branch.to_owned());
            } else if line == "detached" {
                entry.detached = true;
            } else if line == "bare" {
                entry.bare = true;
            } else if line == "locked" || line.starts_with("locked ") {
                entry.locked = true;
            } else if line == "prunable" || line.starts_with("prunable ") {
                entry.prunable = true;
            }
        }
    }
    worktrees.extend(current);
    worktrees
}

/// Linked worktrees, without the primary checkout.
pub(crate) async fn linked_worktrees(repo: &Path) -> Result<Vec<RegisteredWorktree>> {
    Ok(worktree_records(repo)
        .await?
        .into_iter()
        .skip(1)
        .map(|record| RegisteredWorktree {
            path: record.path,
            branch: record.branch,
            revision: record.revision,
        })
        .collect())
}

/// Whether `purpose` already names a registered worktree beside `repo`. Creation finds
/// and reuses it, so a naming option that spends an engine call must not run for it.
pub(crate) async fn reuses_worktree(repo: &Path, purpose: &str) -> Result<bool> {
    Ok(linked_worktrees(repo).await?.iter().any(|registered| {
        registered.path.exists()
            && registered.path.file_name() == Some(std::ffi::OsStr::new(purpose))
    }))
}

/// How a new worktree starts, from the settings and the project file.
#[derive(Clone, Debug)]
pub struct WorktreeOptions {
    pub naming: Naming,
    pub base: Option<String>,
    pub from_origin: bool,
    /// `recursive`, `top-level` or `none`; legacy spellings remain readable.
    pub submodules: String,
    /// The thread's real title, when the creation request had one; semantic naming uses it
    /// before the purpose.
    pub seed: Option<String>,
}

impl Default for WorktreeOptions {
    fn default() -> Self {
        Self {
            naming: Naming::default(),
            base: None,
            from_origin: false,
            submodules: "none".to_owned(),
            seed: None,
        }
    }
}

/// Clears the registration git keeps for a checkout whose folder is gone. A folder a person deleted
/// by hand leaves its registration behind, and git then refuses every `worktree add` at that path
/// ("missing but already registered worktree"), so each retry fails the same way. Only that one
/// registration is cleared, and only once git calls it prunable: a folder that still exists is never
/// touched, and neither is a locked registration, which its person owns. Best effort — the add that
/// follows reports whatever is still in the way.
pub(crate) async fn clear_missing_worktree(repo: &Path, path: &Path) {
    let Ok(records) = worktree_records(repo).await else {
        return;
    };
    if !records
        .iter()
        .any(|record| record.prunable && same_checkout_path(&record.path, path))
    {
        return;
    }
    let path_text = path.to_string_lossy().into_owned();
    if let Err(error) = git(repo, &["worktree", "remove", "--force", &path_text]).await {
        tracing::warn!(%error, "could not clear a deleted worktree's registration");
    }
}

/// Whether two spellings name the same checkout folder. `path` may be gone, so the folders that hold
/// them are what the filesystem resolves: git's Windows spelling differs from ours.
fn same_checkout_path(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    let (Some(left_holder), Some(right_holder)) = (
        left.parent()
            .and_then(|parent| crate::util::canonicalize(parent).ok()),
        right
            .parent()
            .and_then(|parent| crate::util::canonicalize(parent).ok()),
    ) else {
        return false;
    };
    left.file_name() == right.file_name() && left_holder == right_holder
}

/// Finds or creates the purpose's worktree at `<repo>-wt/<purpose>`. A registered
/// worktree already at that path is reused; its base is the base this call admits,
/// and where its branch forked from this clone's HEAD when it admits none.
pub(crate) async fn create_worktree(
    repo: &Path,
    purpose: &str,
    options: &WorktreeOptions,
) -> Result<Worktree> {
    if !valid_purpose(purpose) {
        return Err(CoreError::Invalid(PURPOSE_RULE.into()));
    }
    let path = worktree_path(&primary_checkout(repo).await?, purpose)?;
    let path_text = path.to_string_lossy().into_owned();
    let head = text(&git(repo, &["rev-parse", "HEAD"]).await?);
    for registered in linked_worktrees(repo).await? {
        // Keep already registered worktrees in place, including earlier layouts.
        if registered.path.exists()
            && registered.path.file_name() == Some(std::ffi::OsStr::new(purpose))
        {
            // The base this call admits, exactly as a new worktree records it: the run's repository
            // checks are read at that commit, so the verifier must read that same one. Only a base
            // the call named counts: an origin preference decides where a new checkout starts, and
            // changes nothing here, because this checkout stays where it is and never picks that
            // commit up. With none named, the reused branch's fork point is where its work began.
            let admitted = match &options.base {
                Some(_) => worktree_start(repo, options).await,
                None => None,
            };
            let base = match admitted {
                Some(start) => start,
                None => text(&git(repo, &["merge-base", "HEAD", &registered.revision]).await?),
            };
            // Git's spelling of a path differs on Windows, so keep ours when it is the same place.
            let same = crate::util::canonicalize(&registered.path).ok().as_ref()
                == crate::util::canonicalize(&path).ok().as_ref();
            return Ok(Worktree {
                path: if same {
                    path_text
                } else {
                    registered.path.to_string_lossy().into_owned()
                },
                branch: registered.branch.unwrap_or_else(|| "HEAD".to_owned()),
                base,
            });
        }
    }
    if path.exists() {
        return Err(CoreError::Invalid(format!(
            "{} already exists.",
            path.display()
        )));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // The branch name is chosen from the thread and the naming mode, never taken from
    // the request as a ref. Semantic naming and a written custom name read the project's
    // local branches first: semantic naming numbers a taken slug, and a custom name that
    // is already a branch is unusable, so the purpose stays its complete name.
    let existing = if options.naming.mode == NamingMode::Semantic || options.naming.custom.is_some()
    {
        local_branch_names(repo).await?
    } else {
        Vec::new()
    };
    let branch =
        branch_names::branch_name(&options.naming, options.seed.as_deref(), purpose, &existing);
    if git(repo, &["check-ref-format", "--branch", &branch])
        .await
        .is_err()
    {
        return Err(CoreError::Invalid("That branch name is not valid.".into()));
    }
    let start = worktree_start(repo, options).await.unwrap_or(head);
    // A folder deleted by hand still holds this path in git's records, and the add below would be
    // refused for it: that registration goes first.
    clear_missing_worktree(repo, &path).await;
    git(
        repo,
        &["worktree", "add", "-b", &branch, &path_text, &start],
    )
    .await?;
    populate_submodules(&path, &options.submodules).await;
    Ok(Worktree {
        path: path_text,
        branch,
        base: start,
    })
}

/// Populates a worktree's submodules the way the `submodules` mode asks (`recursive`, `top-level`, or
/// none). Every path that makes a worktree calls it, so a checkout recovered from a branch an earlier
/// attempt left out has the same contents as a new one. A submodule that cannot be fetched leaves the
/// worktree usable.
pub(crate) async fn populate_submodules(path: &Path, mode: &str) {
    let submodules: &[&str] = match mode {
        "none" | "skip" => &[],
        "top-level" | "top_level" => &["submodule", "update", "--init"],
        _ => &["submodule", "update", "--init", "--recursive"],
    };
    if submodules.is_empty() || !path.join(".gitmodules").exists() {
        return;
    }
    if let Err(error) = git(path, submodules).await {
        tracing::warn!(%error, "could not populate submodules");
    }
}

/// The project's local branches, capped. Semantic naming avoids them; a listing past the
/// cap is cut rather than read unbounded, and a name past it is left to Git to refuse.
async fn local_branch_names(repo: &Path) -> Result<Vec<String>> {
    let listing = git(
        repo,
        &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
    )
    .await?;
    let listing = String::from_utf8_lossy(&listing);
    Ok(listing
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .take(MAX_EXISTING_BRANCHES)
        .map(str::to_owned)
        .collect())
}

/// A chosen base, or the remote's head when asked for. `None` means this clone's HEAD.
pub(crate) async fn worktree_start(repo: &Path, options: &WorktreeOptions) -> Option<String> {
    if let Some(base) = &options.base {
        if base.starts_with('-') {
            return None;
        }
        return Some(text(
            &git(repo, &["rev-parse", "--verify", base]).await.ok()?,
        ));
    }
    if !options.from_origin {
        return None;
    }
    let default = git(
        repo,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )
    .await
    .ok()?;
    let default = text(&default);
    let branch = default.strip_prefix("origin/")?;
    git(repo, &["fetch", "-q", "origin", branch]).await.ok()?;
    Some(text(
        &git(repo, &["rev-parse", "--verify", &default]).await.ok()?,
    ))
}
