//! A writing worker's own worktree (issue #436).
//!
//! A brief that writes gets a checkout of its own under the sibling `<repo>-wt` root Orbyn already
//! uses for every worktree, so a change in the lead's checkout is not the worker's; a brief that
//! writes nothing keeps the lead's checkout (docs/crew.md, "Isolation"). The worktree is made before
//! the worker's thread and removed when that start fails, so a refused start leaves no checkout
//! behind.
//!
//! It is one folder per crew member, `<repo>-wt/crew-<member>`, on branch `crew-<member>`: a member
//! that works a second task reuses its own checkout (git's own rule for a registered worktree at the
//! path), so the folders cannot pile up one per task. A folder git no longer lists, left by a crash,
//! is cleared by the next start for that member instead of blocking every retry forever, and so is the
//! registration a hand-deleted folder leaves behind: git refuses an add at a path a missing worktree
//! still holds. Only a folder Orbyn's own record says it made is cleared that way; any other folder is
//! kept and the start says what is in the way. A branch that another checkout already holds is reused
//! there, because git keeps one checkout for each branch.

use std::path::{Path, PathBuf};

use orbyn_contracts::{Brief, CrewError, CrewMember, Thread, Worktree};

use crate::app::Core;
use crate::crew::leases::internal;
use crate::crew::tool::invalid;
use crate::error::Result;
use crate::source_control::git;

/// The purpose a writing worker's worktree is made under: `crew-<member>`, so it cannot take a
/// purpose a person's thread would use. The member's id is kept whole, so two ids never name one
/// checkout: an id that adds a character git's name cannot hold, or one longer than the name, would
/// otherwise be given a name another id also gets, and two workers would write in one folder and on
/// one branch.
pub(super) fn purpose(member: &CrewMember) -> Result<String, CrewError> {
    const PREFIX: &str = "crew-";
    let name = format!("{PREFIX}{}", member.as_str());
    if !git::valid_purpose(&name) {
        return Err(invalid(format!(
            "The member {} cannot name a writer's checkout: use lowercase letters, digits and \
             hyphens, at most {} characters.",
            member.as_str(),
            git::MAX_PURPOSE_CHARS - PREFIX.len()
        )));
    }
    Ok(name)
}

/// Builds a valid `<repo>-wt/` worktree purpose and branch name
/// (`crew-bot-<slug>-<hash16>`) scoped per `(thread_id, bot_id)` so:
/// - two parent threads delegating to the same bot never collide or contaminate each other's checkout
/// - custom bot IDs whose punctuation folds identically (e.g. `bot_a` vs `bot-a`) or long IDs
///   never collide after slug truncation
/// - follow-up turns for the same `(thread_id, bot_id)` deterministically reuse the same worktree.
pub(crate) fn bot_worktree_purpose(
    thread_id: &str,
    bot_id: &str,
) -> std::result::Result<String, String> {
    const PREFIX: &str = "crew-bot-";
    const HASH_LEN: usize = 16;
    const MAX_SLUG_LEN: usize = git::MAX_PURPOSE_CHARS - PREFIX.len() - 1 - HASH_LEN;

    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in bot_id.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !slug.is_empty() && !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
    }
    if slug.len() > MAX_SLUG_LEN {
        slug.truncate(MAX_SLUG_LEN);
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        slug.push_str("bot");
    }
    // Length-prefixed input prevents boundary ambiguity between `(thread_id, bot_id)` pairs.
    let hash_input = format!("{}:{thread_id}:{}:{bot_id}", thread_id.len(), bot_id.len());
    let digest = crate::util::sha256_hex(hash_input.as_bytes());
    let suffix = &digest[..HASH_LEN];
    let purpose = format!("{PREFIX}{slug}-{suffix}");
    if !git::valid_purpose(&purpose) {
        return Err(format!("invalid bot worktree purpose: {purpose}"));
    }
    Ok(purpose)
}

/// Validates and extracts `<slug>` from an explicit `target_repo` argument (`"<slug>"` or
/// `"repo/<slug>"`).
pub(in crate::crew) fn parse_target_repo_slug(
    target_repo: &str,
) -> std::result::Result<String, String> {
    let normalized = target_repo.trim().replace('\\', "/");
    let normalized = normalized.trim_start_matches("./");
    let normalized = normalized.strip_prefix("repo/").unwrap_or(normalized);
    let slug = normalized.trim_end_matches('/');
    if slug.is_empty()
        || slug == "."
        || slug == ".."
        || slug.starts_with('.')
        || slug.contains('/')
        || slug.contains('\\')
    {
        return Err(format!(
            "target_repo '{target_repo}' must be a valid nested repository slug under repo/<slug>"
        ));
    }
    Ok(slug.to_owned())
}

/// Resolves an explicit `target_repo` (`"<slug>"` or `"repo/<slug>"`) under
/// `<project_root>/repo/<slug>` and scopes `owned_paths` relative to that nested repository.
/// Rejects invalid slugs, non-git / `.git`-file-pointer folders, symlink escapes outside
/// `project_root`, or `owned_paths` entries targeting a different nested `repo/<other>`.
pub(crate) fn resolve_explicit_target_repo(
    project_root: &Path,
    target_repo: &str,
    owned_paths: &[String],
) -> std::result::Result<(PathBuf, Vec<String>), String> {
    let slug = parse_target_repo_slug(target_repo)?;
    let candidate = project_root.join("repo").join(&slug);
    // Require a primary `.git` directory (never a `.git` gitdir pointer file that could escape
    // `project_root` or resolve to an untrusted repository outside the workspace).
    if !candidate.join(".git").is_dir() {
        return Err(format!(
            "target_repo '{slug}' was not found as a nested Git repository under repo/{slug}"
        ));
    }
    let root_canon = crate::util::canonicalize(project_root)
        .map_err(|_| "project root could not be resolved".to_owned())?;
    let cand_canon = crate::util::canonicalize(&candidate)
        .map_err(|_| format!("target_repo '{slug}' could not be resolved"))?;
    if !cand_canon.starts_with(&root_canon) || cand_canon == root_canon {
        return Err(format!(
            "target_repo '{slug}' resolves outside the trusted project root"
        ));
    }
    let mut scoped = Vec::with_capacity(owned_paths.len());
    for raw in owned_paths {
        let normalized = raw.trim().replace('\\', "/");
        let normalized = normalized.trim_start_matches("./");
        if let Some(rest) = normalized.strip_prefix("repo/") {
            let (entry_slug, tail) = match rest.split_once('/') {
                Some((s, t)) => (s, t),
                None => (rest, ""),
            };
            if entry_slug != slug {
                return Err(format!(
                    "owned_paths entry '{raw}' targets nested repo '{entry_slug}', which conflicts with target_repo '{slug}'"
                ));
            }
            if tail.split('/').any(|part| part == "..") {
                return Err(format!("owned_paths entry '{raw}' must not contain '..'"));
            }
            let rel = tail.trim_start_matches('/');
            scoped.push(if rel.is_empty() || rel == "**" {
                "**".to_owned()
            } else {
                rel.to_owned()
            });
        } else {
            scoped.push(raw.clone());
        }
    }
    Ok((cand_canon, scoped))
}

/// Resolves a single nested Git repository under `<project_root>/repo/<slug>` when every
/// non-empty entry in `owned_paths` targets that nested repo. Returns the nested repository
/// path and the `owned_paths` stripped of their `repo/<slug>/` prefix (mapping bare `repo/<slug>`
/// to `"**"`). Returns `None` when paths target the outer repository, span multiple repos, escape
/// `project_root`, or do not point at a Git repository.
pub(crate) fn resolve_nested_target_repo(
    project_root: &Path,
    owned_paths: &[String],
) -> Option<(PathBuf, Vec<String>)> {
    if owned_paths.is_empty() {
        return None;
    }
    let mut shared_slug: Option<String> = None;
    let mut stripped = Vec::with_capacity(owned_paths.len());
    for raw in owned_paths {
        let normalized = raw.trim().replace('\\', "/");
        let normalized = normalized.trim_start_matches("./");
        let rest = normalized.strip_prefix("repo/")?;
        let (slug, tail) = match rest.split_once('/') {
            Some((s, t)) => (s, t),
            None => (rest, ""),
        };
        if slug.is_empty()
            || slug == "."
            || slug == ".."
            || slug.starts_with('.')
            || slug.contains('/')
            || slug.contains('\\')
        {
            return None;
        }
        if tail.split('/').any(|part| part == "..") {
            return None;
        }
        match &shared_slug {
            None => shared_slug = Some(slug.to_owned()),
            Some(existing) if existing == slug => {}
            Some(_) => return None,
        }
        let rel = tail.trim_start_matches('/');
        stripped.push(if rel.is_empty() || rel == "**" {
            "**".to_owned()
        } else {
            rel.to_owned()
        });
    }
    let slug = shared_slug?;
    let candidate = project_root.join("repo").join(slug);
    // Require a primary `.git` directory (never a `.git` gitdir pointer file that could escape
    // `project_root` or resolve to an untrusted repository outside the workspace).
    if !candidate.join(".git").is_dir() {
        return None;
    }
    let root_canon = crate::util::canonicalize(project_root).ok()?;
    let cand_canon = crate::util::canonicalize(&candidate).ok()?;
    if !cand_canon.starts_with(&root_canon) || cand_canon == root_canon {
        return None;
    }
    Some((cand_canon, stripped))
}

impl Core {
    /// Whether this start gives its worker a checkout of its own (issue #436): a brief whose lease
    /// writes something, under the flag, and not a correction review, which keeps the checkout it
    /// recorded for its subject. A start decides this before it records the protected-file and
    /// index-flag baselines, because they are the ones the checkout its checks read holds: its own
    /// when it has one, the lead's otherwise.
    pub(in crate::crew) fn writer_worktree_wanted(
        &self,
        brief: &Brief,
        correction: Option<&str>,
    ) -> bool {
        self.config.crew_writer_worktrees
            && correction.is_none()
            && brief.write_paths().next().is_some()
    }

    /// Verifies that a nested repository candidate stays inside `project_root` and is not
    /// explicitly registered as an untrusted project, checking both the candidate path and its
    /// resolved Git primary checkout.
    async fn verify_nested_repo_trust(
        &self,
        project_root: &Path,
        nested: &Path,
    ) -> std::result::Result<PathBuf, String> {
        let root_canon = crate::util::canonicalize(project_root)
            .map_err(|_| "project root could not be resolved".to_owned())?;
        let projects = self.store.list_projects().map_err(|e| e.public_message())?;
        let untrusted_nested = projects.iter().any(|p| {
            !p.trusted
                && crate::util::canonicalize(Path::new(&p.path))
                    .is_ok_and(|p_canon| p_canon == nested)
        });
        if untrusted_nested {
            return Err("nested target repository is not trusted".to_owned());
        }
        let primary = git::primary_checkout(nested)
            .await
            .map_err(|_| "nested target repository is not a valid Git checkout".to_owned())?;
        let primary_canon = crate::util::canonicalize(&primary)
            .map_err(|_| "nested target repository could not be resolved".to_owned())?;
        if !primary_canon.starts_with(&root_canon) || primary_canon == root_canon {
            return Err("nested target repository resolves outside trusted project".to_owned());
        }
        let untrusted_primary = projects.iter().any(|p| {
            !p.trusted
                && crate::util::canonicalize(Path::new(&p.path))
                    .is_ok_and(|p_canon| p_canon == primary_canon)
        });
        if untrusted_primary {
            return Err("nested target repository is not trusted".to_owned());
        }
        Ok(primary)
    }

    /// Resolves and trust-checks an explicit `target_repo` (`"<slug>"` or `"repo/<slug>"`) under
    /// `project_id`'s root, returning `(nested_repo_path, scoped_owned_paths)`.
    pub(in crate::crew) async fn resolve_verified_nested_target_repo(
        &self,
        project_id: &str,
        target_repo: &str,
        owned_paths: &[String],
    ) -> std::result::Result<(PathBuf, Vec<String>), String> {
        let project = self
            .store
            .project(project_id)
            .map_err(|e| e.public_message())?;
        let project_root = PathBuf::from(&project.path);
        let (nested, scoped) =
            resolve_explicit_target_repo(&project_root, target_repo, owned_paths)?;
        let _ = self
            .verify_nested_repo_trust(&project_root, &nested)
            .await?;
        Ok((nested, scoped))
    }

    /// Creates or reuses a worktree under sibling `<repo>-wt/` for a channel-delegated Crew bot,
    /// scoped per `(thread_id, bot_id)`. When `target_repo` is given or all `owned_paths` target
    /// a single nested Git repository under `repo/<slug>`, creates
    /// `<nested>-wt/crew-bot-<slug>-<hash>` against that nested repository and returns the
    /// scoped `owned_paths` relative to that worktree. Returns `Ok(None)` when the resolved
    /// folder is not a Git repository (e.g. non-git temp dir).
    pub(in crate::crew) async fn crew_bot_worktree(
        &self,
        project_id: &str,
        thread_id: &str,
        bot_id: &str,
        owned_paths: &[String],
        target_repo: Option<&str>,
    ) -> std::result::Result<Option<(Worktree, Vec<String>)>, String> {
        let project = self
            .store
            .project(project_id)
            .map_err(|e| e.public_message())?;
        let project_root = PathBuf::from(&project.path);
        let (repo, primary, effective_owned_paths) = if let Some(explicit) = target_repo {
            let (nested, scoped) =
                resolve_explicit_target_repo(&project_root, explicit, owned_paths)?;
            let primary = self
                .verify_nested_repo_trust(&project_root, &nested)
                .await?;
            (nested, primary, scoped)
        } else if let Some((nested, stripped)) =
            resolve_nested_target_repo(&project_root, owned_paths)
        {
            let primary = self
                .verify_nested_repo_trust(&project_root, &nested)
                .await?;
            (nested, primary, stripped)
        } else {
            if !project_root.join(".git").exists() {
                return Ok(None);
            }
            let Ok(primary) = git::primary_checkout(&project_root).await else {
                return Ok(None);
            };
            (project_root, primary, owned_paths.to_vec())
        };
        let purpose = bot_worktree_purpose(thread_id, bot_id)?;
        self.ensure_crew_worktree(&project.id, &repo, &primary, &purpose, None)
            .await
            .map(|wt| Some((wt.worktree, effective_owned_paths)))
            .map_err(|e| e.message)
    }

    /// The worktree a writing worker runs in, or `None` for a brief whose lease writes nothing,
    /// which keeps a read-only worker in the lead's checkout. It starts at `base` when the start
    /// named a commit, and this clone's HEAD otherwise, as every other worktree does.
    pub(in crate::crew) async fn crew_writer_worktree(
        &self,
        lead: &Thread,
        brief: &Brief,
        member: &CrewMember,
        base: Option<&str>,
    ) -> Result<Option<WriterWorktree>, CrewError> {
        // The caller asks `writer_worktree_wanted` first, so a start never reaches this with a
        // brief that writes nothing; the guard keeps a direct call safe too.
        if brief.write_paths().next().is_none() {
            return Ok(None);
        }
        let project = self.store.project(&lead.project_id).map_err(internal)?;
        let repo = PathBuf::from(&project.path);
        let purpose = purpose(member)?;
        let primary = git::primary_checkout(&repo).await.map_err(internal)?;
        self.ensure_crew_worktree(&project.id, &repo, &primary, &purpose, base)
            .await
            .map(Some)
    }
}

pub(super) fn record_dir(root: &Path) -> PathBuf {
    root.join(".orbyn")
}

pub(super) fn record_path(root: &Path, purpose: &str) -> PathBuf {
    record_dir(root).join(purpose)
}

/// Writes the record before the folder is made, so a crash during `git worktree add` still leaves
/// the proof the next start clears the folder with.
pub(super) fn record_made(root: &Path, purpose: &str, made: &Path) -> Result<(), CrewError> {
    std::fs::create_dir_all(record_dir(root)).map_err(|why| {
        invalid(format!(
            "The record of the worker's worktree could not be prepared: {why}"
        ))
    })?;
    std::fs::write(
        record_path(root, purpose),
        made.to_string_lossy().as_bytes(),
    )
    .map_err(|why| {
        invalid(format!(
            "The record of the worker's worktree could not be written: {why}"
        ))
    })
}

/// Forgets the record once the folder it describes is gone.
pub(super) fn forget_made(root: &Path, purpose: &str) {
    if let Err(error) = std::fs::remove_file(record_path(root, purpose))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "could not remove the record of a crew writer's worktree");
    }
}

/// Whether Orbyn's own record says it made this member's folder.
pub(super) fn made_by_orbyn(root: &Path, purpose: &str) -> bool {
    record_path(root, purpose).is_file()
}

/// Whether `folder` is a checkout of this repository: its `.git` file points at this repository's
/// worktree records. Git lists a worktree from its own metadata, so it still lists the registration
/// when another repository's checkout sits at the path; the folder on disk is what the worker would
/// write in, and it is only this member's when the pointer returns here.
pub(super) async fn points_at_this_repository(repo: &Path, folder: &Path) -> bool {
    let Ok(git_dir) = git::git(repo, &["rev-parse", "--absolute-git-dir"]).await else {
        return false;
    };
    let Ok(pointer) = std::fs::read_to_string(folder.join(".git")) else {
        return false;
    };
    let Some(target) = pointer.trim().strip_prefix("gitdir:") else {
        return false;
    };
    // Git spells paths with forward slashes in both places; the comparison ignores case because the
    // same folder is spelled differently by the two sources on Windows and macOS.
    let target = target.trim().replace('\\', "/").to_lowercase();
    let here = format!(
        "{}/worktrees/",
        text(&git_dir).replace('\\', "/").to_lowercase()
    );
    target.starts_with(&here)
}

/// Git's answer as text, trimmed.
pub(super) fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// The checkout a writing worker runs in, and whether this start made it: an earlier attempt's or
/// another task's registered checkout is reused, and a start that fails then leaves it alone.
#[derive(Debug)]
pub(in crate::crew) struct WriterWorktree {
    pub worktree: Worktree,
    /// `true` when this start created the folder, so only that one is removed on a failed start.
    pub created: bool,
}

/// Whether the repository already has the local branch `name`. `git rev-parse --verify --quiet`
/// answers exit code 1 for a branch that is not there; any other failure is a broken repository and is
/// reported instead of being read as "no branch", which would make the caller try to create one.
pub(super) async fn branch_exists(repo: &Path, name: &str) -> Result<bool> {
    let reference = format!("refs/heads/{name}");
    let output = git::git_raw(repo, &["rev-parse", "--verify", "--quiet", &reference]).await?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(crate::error::CoreError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        )),
    }
}

/// The registered checkout `branch` is on, if there is one: git keeps one checkout for each branch,
/// so a branch another checkout holds is that checkout's to keep.
pub(super) async fn checkout_of(
    repo: &Path,
    branch: &str,
) -> Result<Option<git::RegisteredWorktree>> {
    Ok(git::linked_worktrees(repo)
        .await?
        .into_iter()
        .find(|worktree| worktree.branch.as_deref() == Some(branch)))
}

/// The checkout git lists at `path`, if any. Git spells a path differently on Windows,
/// so the canonicalized paths are compared too.
pub(super) async fn checkout_at(
    repo: &Path,
    path: &Path,
) -> Result<Option<git::RegisteredWorktree>> {
    let wanted = crate::util::canonicalize(path).ok();
    Ok(git::linked_worktrees(repo)
        .await?
        .into_iter()
        .find(|worktree| {
            worktree.path == path
                || (wanted.is_some() && crate::util::canonicalize(&worktree.path).ok() == wanted)
        }))
}

mod git_ops;

#[cfg(test)]
mod tests;
