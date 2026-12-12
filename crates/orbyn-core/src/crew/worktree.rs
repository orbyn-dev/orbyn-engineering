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

use super::leases::internal;
use super::tool::invalid;
use crate::app::Core;
use crate::error::Result;
use crate::source_control::git;

/// The purpose a writing worker's worktree is made under: `crew-<member>`, so it cannot take a
/// purpose a person's thread would use. The member's id is kept whole, so two ids never name one
/// checkout: an id that adds a character git's name cannot hold, or one longer than the name, would
/// otherwise be given a name another id also gets, and two workers would write in one folder and on
/// one branch.
fn purpose(member: &CrewMember) -> Result<String, CrewError> {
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
fn parse_target_repo_slug(target_repo: &str) -> std::result::Result<String, String> {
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
    pub(super) fn writer_worktree_wanted(&self, brief: &Brief, correction: Option<&str>) -> bool {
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
    pub(super) async fn resolve_verified_nested_target_repo(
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
    pub(super) async fn crew_bot_worktree(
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
    pub(super) async fn crew_writer_worktree(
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

    async fn ensure_crew_worktree(
        &self,
        project_id: &str,
        repo: &Path,
        primary: &Path,
        purpose: &str,
        base: Option<&str>,
    ) -> Result<WriterWorktree, CrewError> {
        let target = git::worktree_path(primary, purpose).map_err(internal)?;
        let root = git::worktree_root(primary).map_err(internal)?;
        // A folder a person deleted by hand keeps its registration, and git then refuses any add at
        // that path ("missing but already registered worktree"), so every retry would fail the same
        // way. Only this member's stale registration goes; a folder that still exists, and a locked
        // registration, are left as they are.
        git::clear_missing_worktree(repo, &target).await;
        let options = self
            .worktree_options_for(project_id, base, None)
            .map_err(internal)?;
        // Git keeps one checkout for each branch, so a checkout that holds the member's branch is the
        // worker's wherever it is: it is reused where it is and keeps what it holds, and a start that
        // fails leaves it alone.
        let branch = branch_exists(repo, purpose).await.map_err(internal)?;
        let checkout = match branch {
            true => checkout_of(repo, purpose).await.map_err(internal)?,
            false => None,
        };
        if let Some(checkout) = &checkout
            && checkout.path.exists()
        {
            // Git lists its own registration, not what is in the folder: a checkout of another
            // repository placed at the path is not this member's, and the worker would write there.
            if !points_at_this_repository(repo, &checkout.path).await {
                return Err(invalid(format!(
                    "The checkout that holds this member's branch is not this repository's: {}; \
                     move or remove it yourself.",
                    checkout.path.display()
                )));
            }
            let start = self.member_base(repo, purpose, base).await?;
            return Ok(WriterWorktree {
                worktree: Worktree {
                    path: checkout.path.to_string_lossy().into_owned(),
                    branch: purpose.to_owned(),
                    base: start,
                },
                created: false,
            });
        }
        // Pause creating any new worktree folder when free space falls below crew_min_free_gb.
        self.refuse_low_disk_at(&root, Some(repo)).await?;
        if target.exists() {
            // A worker may have switched branches. The folder alone does not prove ownership.
            if let Some(occupied) = checkout_at(repo, &target).await.map_err(internal)? {
                let branch = occupied.branch.as_deref().unwrap_or("detached HEAD");
                return Err(invalid(format!(
                    "{} is another checkout on {branch}, not this member's worktree; \
                     preserve its work and move or remove it yourself before retrying.",
                    target.display()
                )));
            }
            // Clear an unregistered folder only when Orbyn made it and it still belongs here.
            if !made_by_orbyn(&root, purpose) || !points_at_this_repository(repo, &target).await {
                return Err(invalid(format!(
                    "The folder {} is in the way of the worker's worktree, and Orbyn did not make it \
                     or it is no longer this clone's checkout; move or remove it yourself.",
                    target.display()
                )));
            }
            std::fs::remove_dir_all(&target).map_err(|why| {
                invalid(format!(
                    "A folder in the way of the worker's worktree could not be removed: {why}"
                ))
            })?;
        }
        let path = target.to_string_lossy().into_owned();
        if branch {
            let start = self.member_base(repo, purpose, base).await?;
            // The member's branch is no checkout's, because a person removed the folder by hand and
            // git kept the registration it calls prunable: that registration goes, and the branch is
            // taken back here instead of refused.
            if let Some(checkout) = &checkout {
                git::clear_missing_worktree(repo, &checkout.path).await;
            }
            record_made(&root, purpose, &target)?;
            if let Err(error) = git::git(repo, &["worktree", "add", &path, purpose]).await {
                forget_made(&root, purpose);
                return Err(internal(error));
            }
            // A recovered checkout is populated like a new one, so a worker in it sees the same files.
            git::populate_submodules(&target, &options.submodules).await;
            return Ok(WriterWorktree {
                worktree: Worktree {
                    path,
                    branch: purpose.to_owned(),
                    base: start,
                },
                created: true,
            });
        }
        // A worker's branch is the crew's own: `crew-<member>`, never the person's
        // `branch_name_prefix`, and never the mode that reads a person's title.
        let start = match git::worktree_start(repo, &options).await {
            Some(start) => start,
            None => text(
                &git::git(repo, &["rev-parse", "HEAD"])
                    .await
                    .map_err(internal)?,
            ),
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|why| {
                invalid(format!(
                    "The folder of the worker's worktree could not be made: {why}"
                ))
            })?;
        }
        record_made(&root, purpose, &target)?;
        if let Err(error) = git::git(repo, &["worktree", "add", "-b", purpose, &path, &start]).await
        {
            forget_made(&root, purpose);
            return Err(internal(error));
        }
        git::populate_submodules(&target, &options.submodules).await;
        Ok(WriterWorktree {
            worktree: Worktree {
                path,
                branch: purpose.to_owned(),
                base: start,
            },
            created: true,
        })
    }

    /// The base a run records for a member's checkout when this start admitted no commit of its own:
    /// the admitted commit when the task named one, else where the member's branch forked from this
    /// clone's HEAD, which is the commit the worker's work began at.
    async fn member_base(
        &self,
        repo: &Path,
        purpose: &str,
        base: Option<&str>,
    ) -> Result<String, CrewError> {
        match base {
            Some(base) => Ok(base.to_owned()),
            None => Ok(text(
                &git::git(repo, &["merge-base", "HEAD", purpose])
                    .await
                    .map_err(internal)?,
            )),
        }
    }

    /// Removes a writing worker's worktree when its start failed, so a refused start leaves no
    /// checkout behind. A forced `git worktree remove` takes the folder even from a worker that had
    /// written in it; the branch is left, as the explorer's own worktree removal leaves it. Only a
    /// folder under this project's own `<repo>-wt` root is ever removed.
    pub(super) async fn discard_crew_worktree(&self, lead: &Thread, path: &Path) {
        let Ok(project) = self.store.project(&lead.project_id) else {
            return;
        };
        let repo = PathBuf::from(&project.path);
        let Ok(primary) = git::primary_checkout(&repo).await else {
            return;
        };
        let Ok(owner_root) = git::worktree_root(&primary) else {
            return;
        };
        // Git's spelling of a path differs on Windows, so both sides are canonicalized first.
        let (Ok(root), Ok(wanted)) = (
            crate::util::canonicalize(&owner_root),
            crate::util::canonicalize(path),
        ) else {
            return;
        };
        if !wanted.starts_with(&root) {
            return;
        }
        let text = wanted.to_string_lossy().into_owned();
        if let Err(error) = git::git(&repo, &["worktree", "remove", "--force", &text]).await {
            tracing::warn!(%error, "could not remove a crew writer's worktree");
        }
        if wanted.exists()
            && let Err(error) = std::fs::remove_dir_all(&wanted)
        {
            tracing::warn!(%error, "could not remove a crew writer's worktree folder");
        }
        // The folder is gone, so the record that says Orbyn made it has nothing left to describe.
        if !wanted.exists()
            && let Some(name) = wanted.file_name()
        {
            forget_made(&owner_root, &name.to_string_lossy());
        }
    }
}

/// Where the record that Orbyn made a member's folder is kept: a folder beside the worktrees it
/// describes, `<repo>-wt/.orbyn/<purpose>`. Names Orbyn gives are lowercase letters, digits and
/// hyphens, so no worktree folder can be mistaken for it.
fn record_dir(root: &Path) -> PathBuf {
    root.join(".orbyn")
}

fn record_path(root: &Path, purpose: &str) -> PathBuf {
    record_dir(root).join(purpose)
}

/// Writes the record before the folder is made, so a crash during `git worktree add` still leaves
/// the proof the next start clears the folder with.
fn record_made(root: &Path, purpose: &str, made: &Path) -> Result<(), CrewError> {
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
fn forget_made(root: &Path, purpose: &str) {
    if let Err(error) = std::fs::remove_file(record_path(root, purpose))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "could not remove the record of a crew writer's worktree");
    }
}

/// Whether Orbyn's own record says it made this member's folder.
fn made_by_orbyn(root: &Path, purpose: &str) -> bool {
    record_path(root, purpose).is_file()
}

/// Whether `folder` is a checkout of this repository: its `.git` file points at this repository's
/// worktree records. Git lists a worktree from its own metadata, so it still lists the registration
/// when another repository's checkout sits at the path; the folder on disk is what the worker would
/// write in, and it is only this member's when the pointer returns here.
async fn points_at_this_repository(repo: &Path, folder: &Path) -> bool {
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
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// The checkout a writing worker runs in, and whether this start made it: an earlier attempt's or
/// another task's registered checkout is reused, and a start that fails then leaves it alone.
#[derive(Debug)]
pub(super) struct WriterWorktree {
    pub worktree: Worktree,
    /// `true` when this start created the folder, so only that one is removed on a failed start.
    pub created: bool,
}

/// Whether the repository already has the local branch `name`. `git rev-parse --verify --quiet`
/// answers exit code 1 for a branch that is not there; any other failure is a broken repository and is
/// reported instead of being read as "no branch", which would make the caller try to create one.
async fn branch_exists(repo: &Path, name: &str) -> Result<bool> {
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
async fn checkout_of(repo: &Path, branch: &str) -> Result<Option<git::RegisteredWorktree>> {
    Ok(git::linked_worktrees(repo)
        .await?
        .into_iter()
        .find(|worktree| worktree.branch.as_deref() == Some(branch)))
}

/// The checkout git lists at `path`, if any. Git spells a path differently on Windows,
/// so the canonicalized paths are compared too.
async fn checkout_at(repo: &Path, path: &Path) -> Result<Option<git::RegisteredWorktree>> {
    let wanted = crate::util::canonicalize(path).ok();
    Ok(git::linked_worktrees(repo)
        .await?
        .into_iter()
        .find(|worktree| {
            worktree.path == path
                || (wanted.is_some() && crate::util::canonicalize(&worktree.path).ok() == wanted)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CoreConfig;
    use crate::store::NewProject;
    use crate::testing::TempDir;
    use std::process::Command;

    fn init_git(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?} failed: {out:?}");
        };
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test"]);
        run(&["config", "commit.gpgsign", "false"]);
        std::fs::write(dir.join("README.md"), "# demo\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "initial"]);
    }

    #[test]
    fn resolve_nested_target_repo_extracts_single_nested_git_root_and_strips_prefix() {
        let dir = TempDir::new();
        let outer = dir.path().join("workspace");
        let nested_a = outer.join("repo").join("app-a");
        let nested_b = outer.join("repo").join("app-b");
        let non_git = outer.join("repo").join("plain");
        std::fs::create_dir_all(nested_a.join(".git")).unwrap();
        std::fs::create_dir_all(nested_b.join(".git")).unwrap();
        std::fs::create_dir_all(&non_git).unwrap();

        let (root, stripped) = resolve_nested_target_repo(
            &outer,
            &[
                "repo/app-a/crates/core/**".to_owned(),
                "repo/app-a/Cargo.toml".to_owned(),
            ],
        )
        .expect("single nested git repo must resolve");
        assert_eq!(root, crate::util::canonicalize(&nested_a).unwrap());
        assert_eq!(
            stripped,
            vec!["crates/core/**".to_owned(), "Cargo.toml".to_owned()]
        );

        // Bare repo/<slug> and repo/<slug>/** map to "**".
        let (_, bare) = resolve_nested_target_repo(&outer, &["repo/app-a".to_owned()]).unwrap();
        assert_eq!(bare, vec!["**".to_owned()]);
        let (_, glob_all) =
            resolve_nested_target_repo(&outer, &["repo/app-a/**".to_owned()]).unwrap();
        assert_eq!(glob_all, vec!["**".to_owned()]);

        // A `.git` file (gitdir pointer / linked worktree) is rejected so it cannot escape.
        let linked = outer.join("repo").join("linked-wt");
        std::fs::create_dir_all(&linked).unwrap();
        std::fs::write(
            linked.join(".git"),
            "gitdir: /outside/repo/.git/worktrees/x\n",
        )
        .unwrap();
        assert!(
            resolve_nested_target_repo(&outer, &["repo/linked-wt/src/**".to_owned()]).is_none()
        );

        // Mixed outer + nested, multi-repo, traversal, or non-git all return None.
        assert!(resolve_nested_target_repo(&outer, &[]).is_none());
        assert!(
            resolve_nested_target_repo(
                &outer,
                &["repo/app-a/src/**".to_owned(), "AGENTS.md".to_owned()]
            )
            .is_none()
        );
        assert!(
            resolve_nested_target_repo(
                &outer,
                &[
                    "repo/app-a/src/**".to_owned(),
                    "repo/app-b/src/**".to_owned()
                ]
            )
            .is_none()
        );
        assert!(
            resolve_nested_target_repo(&outer, &["repo/app-a/../outside/x".to_owned()]).is_none()
        );
        assert!(resolve_nested_target_repo(&outer, &["repo/plain/a.txt".to_owned()]).is_none());
    }

    #[tokio::test]
    async fn crew_bot_worktree_uses_nested_repo_wt_and_respects_untrusted_nested_registration() {
        let dir = TempDir::new();
        let outer = dir.path().join("outer-skills");
        init_git(&outer);
        let nested = outer.join("repo").join("target-app");
        init_git(&nested);

        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        let core = std::sync::Arc::new(Core::open(config).unwrap());

        let outer_proj = core
            .store
            .add_project(NewProject {
                path: outer.to_string_lossy().as_ref(),
                name: "outer-skills",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&outer_proj.id, "test").unwrap();

        // 1. Scoped owned_paths inside repo/target-app create target-app-wt/crew-bot-build-<hash>
        //    and strip the repo/target-app/ prefix.
        let (wt, scoped) = core
            .crew_bot_worktree(
                &outer_proj.id,
                "thread-1",
                "build",
                &["repo/target-app/src/**".to_owned()],
                None,
            )
            .await
            .unwrap()
            .expect("nested repo worktree created");
        assert!(
            wt.path.contains("target-app-wt"),
            "worktree must live under target-app-wt, got {}",
            wt.path
        );
        assert_eq!(scoped, vec!["src/**".to_owned()]);

        // 1b. A second parent thread delegating to the same bot gets its own distinct worktree and branch.
        let (wt2, scoped2) = core
            .crew_bot_worktree(&outer_proj.id, "thread-2", "build", &[], Some("target-app"))
            .await
            .unwrap()
            .expect("explicit target_repo worktree created");
        assert!(
            wt2.path.contains("target-app-wt"),
            "explicit target_repo worktree must live under target-app-wt, got {}",
            wt2.path
        );
        assert_ne!(wt.path, wt2.path, "two threads must not share one worktree");
        assert_ne!(
            wt.branch, wt2.branch,
            "two threads must not share one branch"
        );
        assert!(scoped2.is_empty());

        // 2. If nested repo is registered as its own untrusted project, fail closed.
        let _nested_untrusted = core
            .store
            .add_project(NewProject {
                path: nested.to_string_lossy().as_ref(),
                name: "target-app",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let err = core
            .crew_bot_worktree(
                &outer_proj.id,
                "thread-1",
                "build",
                &["repo/target-app/src/**".to_owned()],
                None,
            )
            .await
            .unwrap_err();
        assert!(err.contains("not trusted"), "expected trust refusal: {err}");
        let err_explicit = core
            .crew_bot_worktree(&outer_proj.id, "thread-1", "build", &[], Some("target-app"))
            .await
            .unwrap_err();
        assert!(
            err_explicit.contains("not trusted"),
            "expected trust refusal for explicit target_repo: {err_explicit}"
        );

        core.runs.shutdown().await;
    }

    #[test]
    fn bot_worktree_purpose_scopes_per_thread_and_avoids_punctuation_or_truncation_collisions() {
        let t1_build = bot_worktree_purpose("thread-1", "build").unwrap();
        let t1_build_repeat = bot_worktree_purpose("thread-1", "build").unwrap();
        let t2_build = bot_worktree_purpose("thread-2", "build").unwrap();
        assert_eq!(t1_build, t1_build_repeat);
        assert_ne!(t1_build, t2_build);

        let underscore = bot_worktree_purpose("thread-1", "bot_a").unwrap();
        let hyphen = bot_worktree_purpose("thread-1", "bot-a").unwrap();
        assert_ne!(underscore, hyphen);

        let long_a = bot_worktree_purpose("thread-1", &"a".repeat(60)).unwrap();
        let long_b = bot_worktree_purpose("thread-1", &format!("{}b", "a".repeat(59))).unwrap();
        assert_ne!(long_a, long_b);

        for p in [&t1_build, &t2_build, &underscore, &hyphen, &long_a, &long_b] {
            assert!(git::valid_purpose(p), "invalid purpose: {p}");
            assert!(p.len() <= git::MAX_PURPOSE_CHARS, "too long: {p}");
        }
    }

    #[test]
    fn resolve_explicit_target_repo_handles_slug_prefix_empty_paths_and_conflicts() {
        let dir = TempDir::new();
        let outer = dir.path().join("workspace");
        let app_a = outer.join("repo").join("app-a");
        let app_b = outer.join("repo").join("app-b");
        std::fs::create_dir_all(app_a.join(".git")).unwrap();
        std::fs::create_dir_all(app_b.join(".git")).unwrap();

        // Bare slug + empty owned_paths
        let (root, scoped) = resolve_explicit_target_repo(&outer, "app-a", &[]).unwrap();
        assert_eq!(root, crate::util::canonicalize(&app_a).unwrap());
        assert!(scoped.is_empty());

        // Prefixed `repo/app-a` + repo-relative owned_paths
        let (root2, scoped2) =
            resolve_explicit_target_repo(&outer, "repo/app-a", &["src/**".to_owned()]).unwrap();
        assert_eq!(root2, root);
        assert_eq!(scoped2, vec!["src/**".to_owned()]);

        // Prefixed owned_paths matching target_repo get stripped cleanly
        let (_, scoped3) = resolve_explicit_target_repo(
            &outer,
            "app-a",
            &["repo/app-a/crates/core/**".to_owned()],
        )
        .unwrap();
        assert_eq!(scoped3, vec!["crates/core/**".to_owned()]);

        // Conflicting nested repo in owned_paths is rejected
        let err = resolve_explicit_target_repo(&outer, "app-a", &["repo/app-b/src/**".to_owned()])
            .unwrap_err();
        assert!(err.contains("conflicts with target_repo"), "{err}");

        // Traversal and invalid slugs are rejected
        assert!(resolve_explicit_target_repo(&outer, "../outside", &[]).is_err());
        assert!(resolve_explicit_target_repo(&outer, "app-a/sub", &[]).is_err());
        assert!(resolve_explicit_target_repo(&outer, "missing", &[]).is_err());
    }
}
